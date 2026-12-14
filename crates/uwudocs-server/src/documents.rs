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
}

fn extracted_aad(id: &str) -> Vec<u8> {
    [id.as_bytes(), b":extracted"].concat()
}

/// Reads the text and recognises fields while the owner's key is unlocked; only the sealed
/// result is stored.
async fn process(st: AppState, s: Arc<Session>, id: String, body: Bytes) {
    let text = st.extractor.text(&body).await;
    drop(body);
    let status = if text.is_some() { "done" } else { "unreadable" };
    let text = text.unwrap_or_default();
    let fields = tokio::task::spawn_blocking({
        let text = text.clone();
        move || uwudocs_recognize::recognize(&text)
    })
    .await
    .unwrap_or_default();
    let Ok(json) = serde_json::to_vec(&Extracted { text, fields, edited: false }) else { return };
    let sealed = s.data_key.seal(&extracted_aad(&id), &json);
    let res = st.db.lock().expect("db lock").execute(
        "UPDATE documents SET status = ?1, extracted = ?2 WHERE id = ?3",
        rusqlite::params![status, sealed, id],
    );
    if let Err(e) = res {
        tracing::error!("saving recognised fields: {e}");
    }
}

fn open_extracted(s: &Session, id: &str, sealed: Option<&[u8]>) -> Result<Option<Extracted>, ApiError> {
    let Some(sealed) = sealed else { return Ok(None) };
    let plain = s.data_key.open(&extracted_aad(id), sealed).map_err(anyhow::Error::from)?;
    Ok(Some(serde_json::from_slice(&plain)?))
}

#[derive(Serialize, Deserialize)]
struct Meta {
    filename: String,
    content_type: String,
}

fn blob_path(st: &AppState, id: &str) -> std::path::PathBuf {
    st.data_dir.join("blobs").join(id)
}

fn valid_id(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

/// Body = the file. Its name comes in `X-Filename` (percent-encoded UTF-8 allowed), its type in
/// `Content-Type`.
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
    let id = random_token();
    let meta = s.data_key.seal(id.as_bytes(), &serde_json::to_vec(&Meta { filename, content_type })?);
    let (key_session, id2, plain) = (s.clone(), id.clone(), body.clone());
    let blob =
        tokio::task::spawn_blocking(move || key_session.data_key.encrypt_chunked(id2.as_bytes(), &plain)).await?;
    let size = blob.len();
    // Write to a temporary name first, so a crash never leaves a half-written file under the real one.
    let tmp = blob_path(&st, &format!("{id}.tmp"));
    tokio::fs::write(&tmp, &blob).await?;
    tokio::fs::rename(&tmp, blob_path(&st, &id)).await?;
    st.db.lock().expect("db lock").execute(
        "INSERT INTO documents (id, owner, size, meta) VALUES (?1, ?2, ?3, ?4)",
        rusqlite::params![id, s.user_id, i64::try_from(size)?, meta],
    )?;
    tokio::spawn(process(st.clone(), s, id.clone(), body));
    Ok(Json(json!({ "id": id, "status": "pending" })))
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
    let rows = rows(&st, s.user_id)?;
    let found = tokio::task::spawn_blocking(move || -> Result<Vec<Value>, ApiError> {
        let mut out = Vec::new();
        for r in &rows {
            let (v, ex) = summary(&s, r)?;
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
    use rusqlite::OptionalExtension;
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
    owned_meta(st, s.user_id, id)?;
    let (status, sealed): (String, Option<Vec<u8>>) = st.db.lock().expect("db lock").query_row(
        "SELECT status, extracted FROM documents WHERE id = ?1",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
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

/// The person corrects the fields; the text stays.
pub async fn set_fields(
    State(st): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(fields): Json<Fields>,
) -> Result<Json<Value>, ApiError> {
    let s = st.session(&headers)?;
    let (_, ex) = owned_extracted(&st, &s, &id)?;
    let text = ex.map(|e| e.text).unwrap_or_default();
    let sealed = s.data_key.seal(&extracted_aad(&id), &serde_json::to_vec(&Extracted { text, fields, edited: true })?);
    st.db
        .lock()
        .expect("db lock")
        .execute("UPDATE documents SET extracted = ?1, status = 'done' WHERE id = ?2", rusqlite::params![sealed, id])?;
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
