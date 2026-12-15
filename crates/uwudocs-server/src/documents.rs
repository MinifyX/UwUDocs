//! Upload, list, download and delete documents. Files and their names are stored encrypted with
//! the owner's data key; the document id is bound into the ciphertext so files cannot be swapped.

use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, header};
use axum::response::IntoResponse;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use std::sync::Arc;

use uwudocs_recognize::Fields;

use rusqlite::OptionalExtension;

use crate::{ApiError, AppState, Session, random_token};

pub const MAX_UPLOAD: usize = 100 * 1024 * 1024;

/// Text and fields, sealed together in `documents.extracted`.
#[derive(Serialize, Deserialize, Default)]
struct Extracted {
    text: String,
    fields: Fields,
    /// The person changed the fields by hand.
    #[serde(default)]
    edited: bool,
    /// `uwudocs_recognize::VERSION` that found the fields; older ones are sorted again at login.
    #[serde(default)]
    version: u32,
    /// Id of the area (see `areas`), if any.
    #[serde(default)]
    area: Option<String>,
    /// The person put it into `area` (or out of every area) by hand.
    #[serde(default)]
    area_by_hand: bool,
}

fn extracted_aad(id: &str) -> Vec<u8> {
    [id.as_bytes(), b":extracted"].concat()
}

/// Text kept per document, and how much of it the recognition reads.
const MAX_TEXT: usize = 1024 * 1024;
const RECOGNIZE_CHARS: usize = 64 * 1024;
/// Total time for reading one document.
const PROCESS_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(300);

fn truncate(mut s: String, max: usize) -> String {
    if s.len() > max {
        let mut end = max;
        while !s.is_char_boundary(end) {
            end -= 1;
        }
        s.truncate(end);
    }
    s
}

/// Reads the text and recognises fields while the owner's key is unlocked; only the sealed
/// result is stored. Holds `_turn`, one of the server's slots for waiting documents.
async fn process(st: AppState, s: Arc<Session>, id: String, body: Bytes, _turn: tokio::sync::OwnedSemaphorePermit) {
    let text = tokio::time::timeout(PROCESS_TIMEOUT, st.extractor.text(&body)).await.ok().flatten();
    drop(body);
    // Logged out or expired meanwhile: leave it pending, the next login picks it up again.
    if !st.sessions.lock().expect("sessions lock").values().any(|x| Arc::ptr_eq(x, &s)) {
        return;
    }
    let status = if text.is_some() { "done" } else { "unreadable" };
    let text = truncate(text.unwrap_or_default(), MAX_TEXT);
    let fields = tokio::task::spawn_blocking({
        let head = truncate(text.clone(), RECOGNIZE_CHARS);
        move || uwudocs_recognize::recognize(&head)
    })
    .await
    .unwrap_or_default();
    let Ok(json) =
        serde_json::to_vec(&Extracted { text, fields, version: uwudocs_recognize::VERSION, ..Default::default() })
    else {
        return;
    };
    let sealed = s.data_key.seal(&extracted_aad(&id), &json);
    // Only while still pending: a correction made meanwhile wins.
    let res = st.db.lock().expect("db lock").execute(
        "UPDATE documents SET status = ?1, extracted = ?2 WHERE id = ?3 AND status = 'pending'",
        rusqlite::params![status, sealed, id],
    );
    match res {
        Err(e) => tracing::error!("saving recognised fields: {e}"),
        Ok(_) => sort_into_areas(&st, &s, Some(id)),
    }
}

/// Takes one slot for a document waiting to be read; refused when the server is busy.
fn processing_turn(st: &AppState) -> Option<tokio::sync::OwnedSemaphorePermit> {
    st.processing.clone().try_acquire_owned().ok()
}

/// After login: recognises again, from the stored text, every document read by older rules and
/// not corrected by hand. Text only, no OCR, one document at a time.
pub fn refresh_fields(st: &AppState, s: &Arc<Session>) {
    let (st, s) = (st.clone(), s.clone());
    tokio::task::spawn_blocking(move || {
        let ids: Vec<String> = {
            let db = st.db.lock().expect("db lock");
            let Ok(mut q) = db.prepare("SELECT id FROM documents WHERE owner = ?1 AND extracted IS NOT NULL") else {
                return;
            };
            q.query_map([s.user_id], |r| r.get(0)).map(|r| r.filter_map(Result::ok).collect()).unwrap_or_default()
        };
        for id in ids {
            let old: Option<Vec<u8>> = st
                .db
                .lock()
                .expect("db lock")
                .query_row(
                    "SELECT extracted FROM documents WHERE id = ?1 AND owner = ?2",
                    rusqlite::params![id, s.user_id],
                    |r| r.get(0),
                )
                .ok()
                .flatten();
            let Some(old) = old else { continue };
            let Ok(Some(ex)) = open_extracted(&s, &id, Some(&old)) else { continue };
            if ex.edited || ex.version >= uwudocs_recognize::VERSION {
                continue;
            }
            let fields = uwudocs_recognize::recognize(&truncate(ex.text.clone(), RECOGNIZE_CHARS));
            let new = Extracted { fields, version: uwudocs_recognize::VERSION, ..ex };
            let Ok(json) = serde_json::to_vec(&new) else { continue };
            let sealed = s.data_key.seal(&extracted_aad(&id), &json);
            // Only if nobody changed it meanwhile: a correction made now wins.
            let res = st.db.lock().expect("db lock").execute(
                "UPDATE documents SET extracted = ?1 WHERE id = ?2 AND extracted = ?3",
                rusqlite::params![sealed, id, old],
            );
            if let Err(e) = res {
                tracing::error!("sorting documents again: {e}");
                return;
            }
        }
        sort_blocking(&st, &s, None);
    });
}

/// Sorts documents not sorted by hand into areas; `only` limits it to one document.
pub fn sort_into_areas(st: &AppState, s: &Arc<Session>, only: Option<String>) {
    let (st, s) = (st.clone(), s.clone());
    tokio::task::spawn_blocking(move || sort_blocking(&st, &s, only.as_deref()));
}

fn sealed_extracted(st: &AppState, s: &Session, id: &str) -> Option<(Vec<u8>, Extracted)> {
    let old: Vec<u8> = st
        .db
        .lock()
        .expect("db lock")
        .query_row(
            "SELECT extracted FROM documents WHERE id = ?1 AND owner = ?2",
            rusqlite::params![id, s.user_id],
            |r| r.get(0),
        )
        .ok()
        .flatten()?;
    let ex = open_extracted(s, id, Some(&old)).ok().flatten()?;
    Some((old, ex))
}

// shortcut: decrypts every document twice per run, like search; fine for thousands of documents.
fn sort_blocking(st: &AppState, s: &Session, only: Option<&str>) {
    let Ok(areas) = crate::areas::load(st, s) else { return };
    let ids: Vec<String> = {
        let db = st.db.lock().expect("db lock");
        let Ok(mut q) = db.prepare("SELECT id FROM documents WHERE owner = ?1 AND extracted IS NOT NULL") else {
            return;
        };
        q.query_map([s.user_id], |r| r.get(0)).map(|r| r.filter_map(Result::ok).collect()).unwrap_or_default()
    };
    // First the hand-sorted documents, one at a time, as examples; then the others.
    let mut examples = Vec::new();
    let mut targets = Vec::new();
    for id in ids {
        let Some((_, ex)) = sealed_extracted(st, s, &id) else { continue };
        match (ex.area_by_hand, ex.area) {
            (true, Some(area)) => examples.push(crate::areas::Example {
                area,
                sender: ex.fields.sender.as_deref().map(crate::areas::fold),
                words: crate::areas::words(&ex.text),
            }),
            (true, None) => {}
            (false, _) if only.is_none_or(|o| o == id) => targets.push(id),
            _ => {}
        }
    }
    for id in targets {
        let Some((old, ex)) = sealed_extracted(st, s, &id) else { continue };
        let area = crate::areas::guess(&areas, &examples, ex.fields.sender.as_deref(), &ex.text);
        if ex.area_by_hand || area == ex.area {
            continue;
        }
        let Ok(json) = serde_json::to_vec(&Extracted { area, ..ex }) else { continue };
        let sealed = s.data_key.seal(&extracted_aad(&id), &json);
        // Only if nobody changed it meanwhile.
        let res = st.db.lock().expect("db lock").execute(
            "UPDATE documents SET extracted = ?1 WHERE id = ?2 AND extracted = ?3",
            rusqlite::params![sealed, id, old],
        );
        if let Err(e) = res {
            tracing::error!("sorting into areas: {e}");
            return;
        }
    }
}

/// After login: reads the user's documents left pending (server restart, logout, busy server).
pub fn resume_pending(st: &AppState, s: &Arc<Session>) {
    let ids: Vec<String> = {
        let db = st.db.lock().expect("db lock");
        let Ok(mut q) = db.prepare("SELECT id FROM documents WHERE owner = ?1 AND status = 'pending' LIMIT 20") else {
            return;
        };
        q.query_map([s.user_id], |r| r.get(0)).map(|r| r.filter_map(Result::ok).collect()).unwrap_or_default()
    };
    for id in ids {
        let Some(turn) = processing_turn(st) else { return };
        let (st, s) = (st.clone(), s.clone());
        tokio::spawn(async move {
            let Ok(blob) = tokio::fs::read(blob_path(&st, &id)).await else { return };
            let key = s.clone();
            let aad = id.clone();
            let Ok(Ok(plain)) =
                tokio::task::spawn_blocking(move || key.data_key.decrypt_chunked(aad.as_bytes(), &blob)).await
            else {
                return;
            };
            process(st, s, id, Bytes::from(plain.to_vec()), turn).await;
        });
    }
}

fn open_extracted(s: &Session, id: &str, sealed: Option<&[u8]>) -> Result<Option<Extracted>, ApiError> {
    let Some(sealed) = sealed else { return Ok(None) };
    let plain = s.data_key.open(&extracted_aad(id), sealed).map_err(anyhow::Error::from)?;
    Ok(Some(serde_json::from_slice(&plain)?))
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Meta {
    pub filename: String,
    pub content_type: String,
}

fn blob_path(st: &AppState, id: &str) -> std::path::PathBuf {
    st.data_dir.join("blobs").join(id)
}

fn valid_id(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

/// Body = the file. Its name comes in `X-Filename` (percent-encoded UTF-8 allowed), its type in
/// `Content-Type`. `X-Created-At` (Unix seconds, optional) keeps the date of an import.
pub async fn upload(State(st): State<AppState>, headers: HeaderMap, body: Bytes) -> Result<Json<Value>, ApiError> {
    let s = st.session(&headers)?;
    let filename = headers
        .get("x-filename")
        .and_then(|v| v.to_str().ok())
        .map(percent_decode)
        .filter(|n| !n.is_empty() && n.len() <= 255)
        .ok_or(ApiError::BadRequest("X-Filename header missing or too long"))?;
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("application/octet-stream")
        .to_owned();
    let created_at = match headers.get("x-created-at") {
        None => crate::now(),
        Some(v) => v
            .to_str()
            .ok()
            .and_then(|v| v.parse::<i64>().ok())
            .filter(|t| (1..=crate::now()).contains(t))
            .ok_or(ApiError::BadRequest("X-Created-At must be Unix seconds in the past"))?,
    };
    let id = store(&st, &s, Meta { filename, content_type }, created_at, body).await?;
    Ok(Json(json!({ "id": id, "status": "pending" })))
}

/// Stores a document encrypted for the session's owner and starts reading it.
pub(crate) async fn store(
    st: &AppState,
    s: &Arc<Session>,
    meta: Meta,
    created_at: i64,
    body: Bytes,
) -> Result<String, ApiError> {
    // Without a slot the document is still stored and read at the next login.
    let turn = processing_turn(st);
    let id = random_token();
    let meta = s.data_key.seal(id.as_bytes(), &serde_json::to_vec(&meta)?);
    let (key_session, id2, plain) = (s.clone(), id.clone(), body.clone());
    let blob =
        tokio::task::spawn_blocking(move || key_session.data_key.encrypt_chunked(id2.as_bytes(), &plain)).await?;
    let size = blob.len();
    // Write to a temporary name first, so a crash never leaves a half-written file under the real one.
    let tmp = blob_path(st, &format!("{id}.tmp"));
    tokio::fs::write(&tmp, &blob).await?;
    tokio::fs::rename(&tmp, blob_path(st, &id)).await?;
    st.db.lock().expect("db lock").execute(
        "INSERT INTO documents (id, owner, size, meta, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
        rusqlite::params![id, s.user_id, i64::try_from(size)?, meta, created_at],
    )?;
    if let Some(turn) = turn {
        tokio::spawn(process(st.clone(), s.clone(), id.clone(), body, turn));
    }
    Ok(id)
}

type Row = (String, Vec<u8>, i64, String, Option<Vec<u8>>);

fn rows(st: &AppState, user_id: i64) -> Result<Vec<Row>, ApiError> {
    let db = st.db.lock().expect("db lock");
    let mut q = db.prepare(
        "SELECT id, meta, created_at, status, extracted FROM documents WHERE owner = ?1 ORDER BY created_at DESC",
    )?;
    Ok(q.query_map([user_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
        .collect::<Result<_, _>>()?)
}

fn summary(
    s: &Session,
    (id, meta, created_at, status, extracted): &Row,
) -> Result<(Value, Option<Extracted>), ApiError> {
    let m: Meta = serde_json::from_slice(&s.data_key.open(id.as_bytes(), meta).map_err(anyhow::Error::from)?)?;
    let ex = open_extracted(s, id, extracted.as_deref())?;
    let v = json!({
        "id": id,
        "filename": m.filename,
        "content_type": m.content_type,
        "created_at": created_at,
        "status": status,
        "fields": ex.as_ref().map(|e| &e.fields),
        "area": ex.as_ref().and_then(|e| e.area.as_ref()),
        "area_by_hand": ex.as_ref().is_some_and(|e| e.area_by_hand),
    });
    Ok((v, ex))
}

pub async fn list(State(st): State<AppState>, headers: HeaderMap) -> Result<Json<Value>, ApiError> {
    let s = st.session(&headers)?;
    let out = rows(&st, s.user_id)?.iter().map(|r| summary(&s, r).map(|(v, _)| v)).collect::<Result<Vec<_>, _>>()?;
    Ok(Json(json!({ "documents": out })))
}

#[derive(Deserialize)]
pub struct Search {
    q: String,
}

/// Lower case, umlauts and ß spelled out, so "Mueller" finds "Müller".
fn fold(s: &str) -> String {
    s.to_lowercase().replace('ä', "ae").replace('ö', "oe").replace('ü', "ue").replace('ß', "ss")
}

/// Finds documents whose name, title or text contains every word of `q`.
// shortcut: decrypts all of the user's texts per search; fine for thousands of documents, add an
// encrypted index (tantivy) when that gets slow.
pub async fn search(
    State(st): State<AppState>,
    headers: HeaderMap,
    axum::extract::Query(q): axum::extract::Query<Search>,
) -> Result<Json<Value>, ApiError> {
    let s = st.session(&headers)?;
    let words: Vec<String> = fold(&q.q).split_whitespace().take(16).map(str::to_owned).collect();
    if words.is_empty() || q.q.len() > 256 {
        return Err(ApiError::BadRequest("search needs 1 to 256 characters"));
    }
    let ids: Vec<String> = {
        let db = st.db.lock().expect("db lock");
        let mut q = db.prepare("SELECT id FROM documents WHERE owner = ?1 ORDER BY created_at DESC")?;
        q.query_map([s.user_id], |r| r.get(0))?.collect::<Result<_, _>>()?
    };
    let found = tokio::task::spawn_blocking(move || -> Result<Vec<Value>, ApiError> {
        let mut out = Vec::new();
        // One document in memory at a time.
        for id in ids {
            let row: Option<Row> = st
                .db
                .lock()
                .expect("db lock")
                .query_row(
                    "SELECT id, meta, created_at, status, extracted FROM documents WHERE id = ?1 AND owner = ?2",
                    rusqlite::params![id, s.user_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                )
                .optional()?;
            let Some(r) = row else { continue };
            let (v, ex) = summary(&s, &r)?;
            let hay = fold(&format!(
                "{} {} {}",
                v["filename"].as_str().unwrap_or(""),
                ex.as_ref().and_then(|e| e.fields.title.as_deref()).unwrap_or(""),
                ex.as_ref().map_or("", |e| e.text.as_str())
            ));
            if words.iter().all(|w| hay.contains(w.as_str())) {
                out.push(v);
            }
        }
        Ok(out)
    })
    .await??;
    Ok(Json(json!({ "documents": found })))
}

fn owned_meta(st: &AppState, user_id: i64, id: &str) -> Result<Vec<u8>, ApiError> {
    if !valid_id(id) {
        return Err(ApiError::NotFound);
    }
    st.db
        .lock()
        .expect("db lock")
        .query_row("SELECT meta FROM documents WHERE id = ?1 AND owner = ?2", rusqlite::params![id, user_id], |r| {
            r.get(0)
        })
        .optional()?
        .ok_or(ApiError::NotFound)
}

pub async fn download(
    State(st): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let s = st.session(&headers)?;
    let meta = owned_meta(&st, s.user_id, &id)?;
    let m: Meta = serde_json::from_slice(&s.data_key.open(id.as_bytes(), &meta).map_err(anyhow::Error::from)?)?;
    let blob = tokio::fs::read(blob_path(&st, &id)).await?;
    let plain = tokio::task::spawn_blocking(move || s.data_key.decrypt_chunked(id.as_bytes(), &blob))
        .await?
        .map_err(anyhow::Error::from)?;
    // shortcut: the plaintext is copied out of its zeroizing buffer for the response body.
    Ok((
        [
            (header::CONTENT_TYPE, m.content_type),
            (header::CONTENT_DISPOSITION, format!("attachment; filename*=UTF-8''{}", percent_encode(&m.filename))),
            (header::CACHE_CONTROL, "no-store".to_owned()),
        ],
        plain.to_vec(),
    ))
}

fn owned_extracted(st: &AppState, s: &Session, id: &str) -> Result<(String, Option<Extracted>), ApiError> {
    if !valid_id(id) {
        return Err(ApiError::NotFound);
    }
    let (status, sealed): (String, Option<Vec<u8>>) = st
        .db
        .lock()
        .expect("db lock")
        .query_row(
            "SELECT status, extracted FROM documents WHERE id = ?1 AND owner = ?2",
            rusqlite::params![id, s.user_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .ok_or(ApiError::NotFound)?;
    Ok((status, open_extracted(s, id, sealed.as_deref())?))
}

/// Recognised fields and the full text.
pub async fn details(
    State(st): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let s = st.session(&headers)?;
    let (status, ex) = owned_extracted(&st, &s, &id)?;
    let ex = ex.unwrap_or_default();
    Ok(Json(json!({ "status": status, "fields": ex.fields, "text": ex.text, "edited": ex.edited })))
}

/// Most related documents shown for one document.
const MAX_RELATED: usize = 8;

/// Documents that belong with this one, strongest link first, each with the reason.
// shortcut: decrypts all of the user's documents per call, like search; fine for thousands.
pub async fn related(
    State(st): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let s = st.session(&headers)?;
    let (_, target) = owned_extracted(&st, &s, &id)?;
    let Some(target) = target else { return Ok(Json(json!({ "related": [] }))) };
    let found = tokio::task::spawn_blocking(move || -> Result<Vec<Value>, ApiError> {
        use crate::related::{compact, features, link};
        let mine = features(&target.text, &target.fields);
        let my_text = compact(&target.text);
        drop(target);
        let ids: Vec<(String, i64)> = {
            let db = st.db.lock().expect("db lock");
            let mut q =
                db.prepare("SELECT id, created_at FROM documents WHERE owner = ?1 AND extracted IS NOT NULL")?;
            q.query_map([s.user_id], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?
        };
        let my_time = ids.iter().find(|(x, _)| *x == id).map_or(0, |(_, t)| *t);
        // One document's text in memory at a time; only its small features are kept.
        let mut others = Vec::new();
        let mut counts = std::collections::HashMap::<String, usize>::new();
        for (other, time) in ids {
            let Some((_, ex)) = sealed_extracted(&st, &s, &other) else { continue };
            let f = features(&ex.text, &ex.fields);
            for (_, n) in &f.refs {
                *counts.entry(n.clone()).or_default() += 1;
            }
            if other == id {
                continue;
            }
            let names_me = mine.invoice_number.as_ref().is_some_and(|n| compact(&ex.text).contains(n.as_str()));
            let named = f.invoice_number.as_ref().is_some_and(|n| my_text.contains(n.as_str()));
            others.push((other, time, f, named, names_me));
        }
        let mut links: Vec<(u8, i64, String, String)> = others
            .iter()
            .filter_map(|(other, time, f, named, names_me)| {
                let (strength, why) = link(&mine, f, *named, *names_me, &counts)?;
                Some((strength, (time - my_time).abs(), other.clone(), why))
            })
            .collect();
        links.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        let mut out = Vec::new();
        for (_, _, other, why) in links.into_iter().take(MAX_RELATED) {
            let row: Option<Row> = st
                .db
                .lock()
                .expect("db lock")
                .query_row(
                    "SELECT id, meta, created_at, status, extracted FROM documents WHERE id = ?1 AND owner = ?2",
                    rusqlite::params![other, s.user_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                )
                .optional()?;
            if let Some(r) = row {
                let (mut v, _) = summary(&s, &r)?;
                v["reason"] = json!(why);
                out.push(v);
            }
        }
        Ok(out)
    })
    .await??;
    Ok(Json(json!({ "related": found })))
}

pub const MAX_FIELDS_BODY: usize = 16 * 1024;

fn check_fields(f: &Fields) -> Result<(), ApiError> {
    let texts = [&f.title, &f.sender, &f.doctor, &f.iban, &f.invoice_number];
    if texts.iter().any(|t| t.as_ref().is_some_and(|t| t.chars().count() > 200)) {
        return Err(ApiError::BadRequest("fields are limited to 200 characters"));
    }
    let date_ok = |d: &Option<String>| d.as_deref().is_none_or(uwudocs_recognize::valid_iso_date);
    if !date_ok(&f.date) || !date_ok(&f.due) {
        return Err(ApiError::BadRequest("dates must be YYYY-MM-DD"));
    }
    Ok(())
}

/// The person corrects the fields; the text stays.
pub async fn set_fields(
    State(st): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(fields): Json<Fields>,
) -> Result<Json<Value>, ApiError> {
    let s = st.session(&headers)?;
    check_fields(&fields)?;
    let (status, ex) = owned_extracted(&st, &s, &id)?;
    if status == "pending" {
        return Err(ApiError::Conflict("document is still being read"));
    }
    let ex = ex.unwrap_or_default();
    let sealed = s.data_key.seal(
        &extracted_aad(&id),
        &serde_json::to_vec(&Extracted { fields, edited: true, version: uwudocs_recognize::VERSION, ..ex })?,
    );
    st.db
        .lock()
        .expect("db lock")
        .execute("UPDATE documents SET extracted = ?1, status = 'done' WHERE id = ?2", rusqlite::params![sealed, id])?;
    Ok(Json(json!({})))
}

#[derive(Deserialize)]
pub struct SetArea {
    area: Option<String>,
}

/// Puts the document into an area by hand; `null` hands it back to automatic sorting.
pub async fn set_area(
    State(st): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<SetArea>,
) -> Result<Json<Value>, ApiError> {
    let s = st.session(&headers)?;
    if let Some(a) = &body.area
        && !crate::areas::load(&st, &s)?.iter().any(|x| &x.id == a)
    {
        return Err(ApiError::BadRequest("unknown area"));
    }
    let (_, ex) = owned_extracted(&st, &s, &id)?;
    let Some(ex) = ex else { return Err(ApiError::Conflict("document is still being read")) };
    let new = Extracted { area_by_hand: body.area.is_some(), area: body.area, ..ex };
    let sealed = s.data_key.seal(&extracted_aad(&id), &serde_json::to_vec(&new)?);
    st.db
        .lock()
        .expect("db lock")
        .execute("UPDATE documents SET extracted = ?1 WHERE id = ?2", rusqlite::params![sealed, id])?;
    sort_into_areas(&st, &s, None);
    Ok(Json(json!({})))
}

pub async fn delete(
    State(st): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let s = st.session(&headers)?;
    owned_meta(&st, s.user_id, &id)?;
    st.db.lock().expect("db lock").execute("DELETE FROM documents WHERE id = ?1", [&id])?;
    // The row is gone first: a leftover file is unreadable garbage, a leftover row would be a broken document.
    let _ = tokio::fs::remove_file(blob_path(&st, &id)).await;
    Ok(Json(json!({})))
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && let Some(v) = s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn percent_encode(s: &str) -> String {
    s.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}
