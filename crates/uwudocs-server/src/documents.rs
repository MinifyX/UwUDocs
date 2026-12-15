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
    /// Ids of the areas (see `areas`) it sits in; none, one or several.
    #[serde(default)]
    areas: Vec<String>,
    /// Before several areas: the one area. Read once into `areas`.
    #[serde(default, skip_serializing)]
    area: Option<String>,
    /// The person chose `areas` (maybe none) by hand.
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

/// A live session of the owner: a background job carries on with it after its own one ended.
fn session_of(st: &AppState, user_id: i64) -> Option<Arc<Session>> {
    st.sessions.lock().expect("sessions lock").values().find(|x| x.user_id == user_id).cloned()
}

/// Marks the owner's job as running; when it already runs, asks it to run once more and says false.
fn start_job(st: &AppState, key: (&'static str, i64)) -> bool {
    let mut jobs = st.jobs.lock().expect("jobs lock");
    if let Some(again) = jobs.get_mut(&key) {
        *again = true;
        return false;
    }
    jobs.insert(key, false);
    true
}

/// After a run: true when the job was asked for again meanwhile; otherwise it ends.
fn job_again(st: &AppState, key: (&'static str, i64)) -> bool {
    let mut jobs = st.jobs.lock().expect("jobs lock");
    if jobs.get(&key) == Some(&true) {
        jobs.insert(key, false);
        return true;
    }
    jobs.remove(&key);
    false
}

/// Missing or broken file: nothing can ever read it.
fn give_up(st: &AppState, id: &str) {
    tracing::warn!("document {id} cannot be decrypted, marking it unreadable");
    let res = st
        .db
        .lock()
        .expect("db lock")
        .execute("UPDATE documents SET status = 'unreadable' WHERE id = ?1 AND status = 'pending'", [id]);
    if let Err(e) = res {
        tracing::error!("marking document unreadable: {e}");
    }
}

/// Reads one pending document's text and recognises fields while the owner's key is unlocked;
/// only the sealed result is stored. Holds one of the server's processing slots throughout.
async fn process(st: &AppState, s: &Arc<Session>, id: &str) {
    let Ok(_turn) = st.processing.clone().acquire_owned().await else { return };
    let blob = match tokio::fs::read(blob_path(st, id)).await {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return give_up(st, id),
        Err(e) => return tracing::error!("reading document {id}: {e}"),
    };
    let (key, aad) = (s.clone(), id.to_owned());
    let Ok(Ok(plain)) = tokio::task::spawn_blocking(move || key.data_key.decrypt_chunked(aad.as_bytes(), &blob)).await
    else {
        return give_up(st, id);
    };
    // No waiting inside the deadline (as many slots as extractor programs), so too slow stays too
    // slow: unreadable, instead of holding back the owner's newer documents in every later run.
    let text = if is_mail(st, s, id) {
        // Off the runtime: a large mail must not stall other requests, a hostile one not the worker.
        tokio::task::spawn_blocking(move || crate::extract::mail_text(&plain)).await.ok().flatten()
    } else {
        let text = tokio::time::timeout(PROCESS_TIMEOUT, st.extractor.text(&plain)).await.ok().flatten();
        drop(plain);
        text
    };
    // Logged out or expired meanwhile: leave it pending, the next login picks it up again.
    if !st.sessions.lock().expect("sessions lock").values().any(|x| Arc::ptr_eq(x, s)) {
        return;
    }
    let status = if text.is_some() { "done" } else { "unreadable" };
    if text.is_none() {
        tracing::warn!("document {id}: no text found, marking it unreadable");
    }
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
    let sealed = s.data_key.seal(&extracted_aad(id), &json);
    // Only while still pending: a correction made meanwhile wins.
    let res = st.db.lock().expect("db lock").execute(
        "UPDATE documents SET status = ?1, extracted = ?2 WHERE id = ?3 AND status = 'pending'",
        rusqlite::params![status, sealed, id],
    );
    if let Err(e) = res {
        tracing::error!("saving recognised fields: {e}");
    }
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
        sort_into_areas(&st, &s);
    });
}

/// Sorts the documents not sorted by hand into areas, in the background. One run per owner at a
/// time; asked again meanwhile, it runs once more afterwards.
pub fn sort_into_areas(st: &AppState, s: &Arc<Session>) {
    let key = ("sort", s.user_id);
    if !start_job(st, key) {
        return;
    }
    let (st, s) = (st.clone(), s.clone());
    tokio::task::spawn_blocking(move || {
        sort_blocking(&st, &s);
        while job_again(&st, key) {
            sort_blocking(&st, &s);
        }
    });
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
fn sort_blocking(st: &AppState, s: &Session) {
    let Ok(areas) = crate::areas::load(st, s) else { return };
    // Put by hand only into areas removed since: sorted automatically again.
    let by_hand = |ex: &Extracted| {
        ex.area_by_hand && (ex.areas.is_empty() || ex.areas.iter().any(|a| areas.iter().any(|x| &x.id == a)))
    };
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
        if !by_hand(&ex) {
            targets.push(id);
        } else {
            let sender = ex.fields.sender.as_deref().map(crate::areas::fold);
            let words = crate::areas::words(&ex.text);
            for area in ex.areas {
                examples.push(crate::areas::Example { area, sender: sender.clone(), words: words.clone() });
            }
        }
    }
    for id in targets {
        let Some((old, ex)) = sealed_extracted(st, s, &id) else { continue };
        if by_hand(&ex) {
            continue;
        }
        // shortcut: automatic sorting picks at most one area; several only by hand.
        let guessed: Vec<String> =
            crate::areas::guess(&areas, &examples, ex.fields.sender.as_deref(), &ex.text).into_iter().collect();
        if guessed == ex.areas && !ex.area_by_hand {
            continue;
        }
        let Ok(json) = serde_json::to_vec(&Extracted { areas: guessed, area_by_hand: false, ..ex }) else { continue };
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

/// The owner's oldest pending document not tried in this run.
fn next_pending(st: &AppState, user_id: i64, tried: &std::collections::HashSet<String>) -> Option<String> {
    let db = st.db.lock().expect("db lock");
    let mut q = db.prepare("SELECT id FROM documents WHERE owner = ?1 AND status = 'pending' ORDER BY rowid").ok()?;
    q.query_map([user_id], |r| r.get::<_, String>(0)).ok()?.filter_map(Result::ok).find(|id| !tried.contains(id))
}

/// Reads the owner's pending documents one at a time, oldest first (after upload, intake, login,
/// server restart). One run per owner; it carries on with any live session of the owner.
pub fn resume_pending(st: &AppState, s: &Arc<Session>) {
    let key = ("read", s.user_id);
    if !start_job(st, key) {
        return;
    }
    let st = st.clone();
    tokio::spawn(async move {
        let mut tried = std::collections::HashSet::new();
        loop {
            while let Some(s) = session_of(&st, key.1)
                && let Some(id) = next_pending(&st, key.1, &tried)
            {
                process(&st, &s, &id).await;
                tried.insert(id);
            }
            if !job_again(&st, key) {
                break;
            }
        }
        if !tried.is_empty()
            && let Some(s) = session_of(&st, key.1)
        {
            sort_into_areas(&st, &s);
        }
    });
}

fn open_extracted(s: &Session, id: &str, sealed: Option<&[u8]>) -> Result<Option<Extracted>, ApiError> {
    let Some(sealed) = sealed else { return Ok(None) };
    let plain = s.data_key.open(&extracted_aad(id), sealed).map_err(anyhow::Error::from)?;
    let mut ex: Extracted = serde_json::from_slice(&plain)?;
    ex.areas.extend(ex.area.take());
    Ok(Some(ex))
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Meta {
    pub filename: String,
    pub content_type: String,
    /// Where the intake agent took it from, e.g. `uwumail:<emailId>`; see `IntakeHead::source`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

/// Filed mails (`message/rfc822`, `.eml`) are read as mails, not as their raw source text.
fn is_mail(st: &AppState, s: &Session, id: &str) -> bool {
    let meta = owned_meta(st, s.user_id, id).ok().and_then(|m| s.data_key.open(id.as_bytes(), &m).ok());
    meta.and_then(|m| serde_json::from_slice::<Meta>(&m).ok()).is_some_and(|m| {
        m.content_type.eq_ignore_ascii_case("message/rfc822") || m.filename.to_ascii_lowercase().ends_with(".eml")
    })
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
    let id = store(&st, &s, Meta { filename, content_type, source: None }, created_at, body).await?;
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
    let id = random_token();
    let meta = s.data_key.seal(id.as_bytes(), &serde_json::to_vec(&meta)?);
    let (key_session, id2, plain) = (s.clone(), id.clone(), body);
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
    resume_pending(st, s);
    Ok(id)
}

type Row = (String, Vec<u8>, i64, String, Option<Vec<u8>>);

fn row(st: &AppState, user_id: i64, id: &str) -> Result<Option<Row>, ApiError> {
    Ok(st
        .db
        .lock()
        .expect("db lock")
        .query_row(
            "SELECT id, meta, created_at, status, extracted FROM documents WHERE id = ?1 AND owner = ?2",
            rusqlite::params![id, user_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .optional()?)
}

/// Every document of the user, newest first, with one sealed text in memory at a time. Blocking.
fn each_document(st: &AppState, s: &Session, mut f: impl FnMut(Value, Option<Extracted>)) -> Result<(), ApiError> {
    let ids: Vec<String> = {
        let db = st.db.lock().expect("db lock");
        let mut q = db.prepare("SELECT id FROM documents WHERE owner = ?1 ORDER BY created_at DESC")?;
        q.query_map([s.user_id], |r| r.get(0))?.collect::<Result<_, _>>()?
    };
    for id in ids {
        if let Some(r) = row(st, s.user_id, &id)? {
            let (v, ex) = summary(s, &r)?;
            f(v, ex);
        }
    }
    Ok(())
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
        "areas": ex.as_ref().map_or(&[][..], |e| &e.areas[..]),
        "area_by_hand": ex.as_ref().is_some_and(|e| e.area_by_hand),
        "source": m.source,
    });
    Ok((v, ex))
}

pub async fn list(State(st): State<AppState>, headers: HeaderMap) -> Result<Json<Value>, ApiError> {
    let s = st.session(&headers)?;
    let out = tokio::task::spawn_blocking(move || -> Result<Vec<Value>, ApiError> {
        let mut out = Vec::new();
        each_document(&st, &s, |v, _| out.push(v))?;
        Ok(out)
    })
    .await??;
    Ok(Json(json!({ "documents": out })))
}

#[derive(Deserialize)]
pub struct Search {
    q: String,
}

/// Finds documents for the search field's text (see `search`).
// shortcut: decrypts all of the user's texts per search; fine for thousands of documents, add an
// encrypted index (tantivy) when that gets slow.
pub async fn search(
    State(st): State<AppState>,
    headers: HeaderMap,
    axum::extract::Query(q): axum::extract::Query<Search>,
) -> Result<Json<Value>, ApiError> {
    let s = st.session(&headers)?;
    if q.q.len() > 1024 {
        return Err(ApiError::BadRequest("search needs at most 1024 characters"));
    }
    let query = crate::search::parse(&q.q);
    let areas: std::collections::HashMap<String, String> =
        crate::areas::load(&st, &s)?.into_iter().map(|a| (a.id, a.name)).collect();
    let found = tokio::task::spawn_blocking(move || -> Result<Vec<Value>, ApiError> {
        let mut out = Vec::new();
        each_document(&st, &s, |mut v, ex| {
            let ex = ex.unwrap_or_default();
            let found = query.test(&crate::search::Candidate {
                filename: v["filename"].as_str().unwrap_or(""),
                text: &ex.text,
                fields: &ex.fields,
                areas: &ex.areas.iter().filter_map(|a| areas.get(a)).map(String::as_str).collect::<Vec<_>>(),
                created_at: v["created_at"].as_i64().unwrap_or(0),
            });
            if let Some(shown) = found {
                v["match"] = json!(shown);
                out.push(v);
            }
        })?;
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
    let mut plain = tokio::task::spawn_blocking(move || s.data_key.decrypt_chunked(id.as_bytes(), &blob))
        .await?
        .map_err(anyhow::Error::from)?;
    // A type that is no valid header (older intake files) would turn the whole reply into an error.
    let content_type = if header::HeaderValue::from_str(&m.content_type).is_ok() {
        m.content_type
    } else {
        "application/octet-stream".to_owned()
    };
    // shortcut: the plaintext leaves its zeroizing buffer (moved, not copied) for the response body.
    Ok((
        [
            (header::CONTENT_TYPE, content_type),
            (header::CONTENT_DISPOSITION, format!("attachment; filename*=UTF-8''{}", percent_encode(&m.filename))),
            (header::CACHE_CONTROL, "no-store".to_owned()),
        ],
        std::mem::take(&mut *plain),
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
    let meta = owned_meta(&st, s.user_id, &id)?;
    let m: Meta = serde_json::from_slice(&s.data_key.open(id.as_bytes(), &meta).map_err(anyhow::Error::from)?)?;
    Ok(Json(json!({ "status": status, "fields": ex.fields, "text": ex.text, "edited": ex.edited, "source": m.source })))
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
        use crate::related::{features, link, names};
        let mine = features(&target.text, &target.fields);
        let my_text = target.text.to_uppercase();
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
            let names_me = mine.invoice_number.as_ref().is_some_and(|n| names(&ex.text.to_uppercase(), n));
            let named = f.invoice_number.as_ref().is_some_and(|n| names(&my_text, n));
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
            if let Some(r) = row(&st, s.user_id, &other)? {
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
    areas: Option<Vec<String>>,
}

/// Puts the document into these areas by hand (`[]`: into none); `null` hands it back to
/// automatic sorting.
pub async fn set_area(
    State(st): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<SetArea>,
) -> Result<Json<Value>, ApiError> {
    let s = st.session(&headers)?;
    if let Some(chosen) = &body.areas {
        let known = crate::areas::load(&st, &s)?;
        if chosen.len() > known.len() || chosen.iter().any(|a| !known.iter().any(|x| &x.id == a)) {
            return Err(ApiError::BadRequest("unknown area"));
        }
    }
    let (_, ex) = owned_extracted(&st, &s, &id)?;
    let Some(ex) = ex else { return Err(ApiError::Conflict("document is still being read")) };
    let mut areas = body.areas.clone().unwrap_or_default();
    areas.sort();
    areas.dedup();
    let new = Extracted { area_by_hand: body.areas.is_some(), areas, ..ex };
    let sealed = s.data_key.seal(&extracted_aad(&id), &serde_json::to_vec(&new)?);
    st.db
        .lock()
        .expect("db lock")
        .execute("UPDATE documents SET extracted = ?1 WHERE id = ?2", rusqlite::params![sealed, id])?;
    sort_into_areas(&st, &s);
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
