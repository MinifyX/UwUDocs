//! Upload, list, download and delete documents. Files and their names are stored encrypted with
//! the owner's data key; the document id is bound into the ciphertext so files cannot be swapped.

use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, header};
use axum::response::IntoResponse;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{ApiError, AppState, random_token};

pub const MAX_UPLOAD: usize = 100 * 1024 * 1024;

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
    let (key_session, id2) = (s.clone(), id.clone());
    let blob = tokio::task::spawn_blocking(move || key_session.data_key.encrypt_chunked(id2.as_bytes(), &body)).await?;
    let size = blob.len();
    // Write to a temporary name first, so a crash never leaves a half-written file under the real one.
    let tmp = blob_path(&st, &format!("{id}.tmp"));
    tokio::fs::write(&tmp, &blob).await?;
    tokio::fs::rename(&tmp, blob_path(&st, &id)).await?;
    st.db.lock().expect("db lock").execute(
        "INSERT INTO documents (id, owner, size, meta) VALUES (?1, ?2, ?3, ?4)",
        rusqlite::params![id, s.user_id, i64::try_from(size)?, meta],
    )?;
    Ok(Json(json!({ "id": id })))
}

pub async fn list(State(st): State<AppState>, headers: HeaderMap) -> Result<Json<Value>, ApiError> {
    let s = st.session(&headers)?;
    let rows: Vec<(String, Vec<u8>, i64)> = {
        let db = st.db.lock().expect("db lock");
        let mut q =
            db.prepare("SELECT id, meta, created_at FROM documents WHERE owner = ?1 ORDER BY created_at DESC")?;
        q.query_map([s.user_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<Result<_, _>>()?
    };
    let mut out = Vec::with_capacity(rows.len());
    for (id, meta, created_at) in rows {
        let m: Meta = serde_json::from_slice(&s.data_key.open(id.as_bytes(), &meta).map_err(anyhow::Error::from)?)?;
        out.push(json!({ "id": id, "filename": m.filename, "content_type": m.content_type, "created_at": created_at }));
    }
    Ok(Json(json!({ "documents": out })))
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
