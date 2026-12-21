//! Intake without a session (NAS folder, scanner): the agent seals each file to the owner's intake
//! key. The server keeps it sealed in `inbox/` and turns it into a normal document right away with
//! the owner's data key (from a live session or held by the server, see `accounts::held`). The
//! intake secret key is stored sealed with the owner's data key, the agent holds only an upload
//! token (stored as a hash).

use std::sync::Arc;

use axum::Json;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::HeaderMap;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use uwudocs_core::wire::{IntakeHead, unframe};
use uwudocs_crypto::transport::ServerKey;

use crate::documents::{MAX_UPLOAD, Meta, store};
use crate::{ApiError, AppState, Session, hex, now, random_token};

/// Sealed files waiting per owner (before the owner's key is held); more are refused until the owner logs in.
pub const MAX_WAITING: i64 = 1000;
/// Bytes waiting per owner, so a leaked agent token cannot fill the disk.
pub const MAX_WAITING_BYTES: u64 = 4 * 1024 * 1024 * 1024;
/// Files and bytes per owner in 24 hours: taken in at once, the inbox no longer fills up, so this
/// keeps a leaked agent token from filling the disk and the OCR queue. The agent tries again later.
pub const MAX_PER_DAY: i64 = 1000;
pub const MAX_BYTES_PER_DAY: i64 = 4 * 1024 * 1024 * 1024;
/// Body limit of `POST /api/intake`: a file plus head and sealing.
pub const MAX_INTAKE_BODY: usize = MAX_UPLOAD + 16 * 1024;
const SECRET_AAD: &[u8] = b"intake-key";

fn token_hash(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

fn inbox_path(st: &AppState, id: &str) -> std::path::PathBuf {
    st.data_dir.join("inbox").join(id)
}

/// Logged in: creates the intake key on first use and a new agent token. Returns the token (shown
/// once) and the public key the agent seals to.
pub async fn pair(State(st): State<AppState>, headers: HeaderMap) -> Result<Json<Value>, ApiError> {
    let s = st.session(&headers)?;
    let db = st.db.lock().expect("db lock");
    let public: Option<Vec<u8>> =
        db.query_row("SELECT intake_public FROM users WHERE id = ?1", [s.user_id], |r| r.get(0))?;
    let public = match public {
        Some(p) => p,
        None => {
            let key = ServerKey::generate();
            let sealed = s.data_key.seal(SECRET_AAD, &key.secret_bytes());
            db.execute(
                "UPDATE users SET intake_public = ?1, intake_secret = ?2 WHERE id = ?3",
                rusqlite::params![key.public_bytes(), sealed, s.user_id],
            )?;
            key.public_bytes()
        }
    };
    let token = random_token();
    db.execute(
        "INSERT INTO intake_tokens (hash, owner) VALUES (?1, ?2)",
        rusqlite::params![token_hash(&token), s.user_id],
    )?;
    Ok(Json(json!({ "token": token, "public_key": hex(&public) })))
}

/// Logged in: how many agents (UwUMail, scanner) can currently hand in files.
pub async fn status(State(st): State<AppState>, headers: HeaderMap) -> Result<Json<Value>, ApiError> {
    let s = st.session(&headers)?;
    let n: i64 = st.db.lock().expect("db lock").query_row(
        "SELECT count(*) FROM intake_tokens WHERE owner = ?1",
        [s.user_id],
        |r| r.get(0),
    )?;
    Ok(Json(json!({ "connections": n })))
}

/// Logged in: every agent token of the owner stops working.
pub async fn revoke(State(st): State<AppState>, headers: HeaderMap) -> Result<Json<Value>, ApiError> {
    let s = st.session(&headers)?;
    st.db.lock().expect("db lock").execute("DELETE FROM intake_tokens WHERE owner = ?1", [s.user_id])?;
    Ok(Json(json!({})))
}

/// The agent: body = a file sealed to the owner's intake key; the token in `X-Intake-Token`.
pub async fn receive(State(st): State<AppState>, headers: HeaderMap, body: Bytes) -> Result<Json<Value>, ApiError> {
    let token = headers.get("x-intake-token").and_then(|v| v.to_str().ok()).ok_or(ApiError::Unauthorized)?;
    let id = random_token();
    let owner: i64 = st
        .db
        .lock()
        .expect("db lock")
        .query_row("SELECT owner FROM intake_tokens WHERE hash = ?1", [token_hash(token)], |r| r.get(0))
        .map_err(|_| ApiError::Unauthorized)?;
    // Write to a temporary name first, so a crash never leaves a half-written file under the real one.
    let tmp = inbox_path(&st, &format!("{id}.tmp"));
    tokio::fs::write(&tmp, &body).await?;
    tokio::fs::rename(&tmp, inbox_path(&st, &id)).await?;
    // Checked and added under one lock, so parallel uploads cannot pass the limits together.
    let added = (|| -> Result<bool, ApiError> {
        let db = st.db.lock().expect("db lock");
        let mut q = db.prepare("SELECT id FROM inbox WHERE owner = ?1")?;
        let waiting: Vec<String> = q.query_map([owner], |r| r.get(0))?.collect::<Result<_, _>>()?;
        let bytes: u64 =
            waiting.iter().filter_map(|w| std::fs::metadata(inbox_path(&st, w)).ok()).map(|m| m.len()).sum();
        db.execute("DELETE FROM intake_log WHERE at < ?1", [now() - 24 * 3600])?;
        let (today, today_bytes): (i64, i64) =
            db.query_row("SELECT count(*), coalesce(sum(bytes), 0) FROM intake_log WHERE owner = ?1", [owner], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?;
        let len = i64::try_from(body.len())?;
        if i64::try_from(waiting.len())? >= MAX_WAITING
            || bytes + body.len() as u64 > MAX_WAITING_BYTES
            || today >= MAX_PER_DAY
            || today_bytes + len > MAX_BYTES_PER_DAY
        {
            return Ok(false);
        }
        db.execute("INSERT INTO inbox (id, owner) VALUES (?1, ?2)", rusqlite::params![id, owner])?;
        db.execute("INSERT INTO intake_log (owner, bytes) VALUES (?1, ?2)", rusqlite::params![owner, len])?;
        Ok(true)
    })();
    if !matches!(added, Ok(true)) {
        let _ = tokio::fs::remove_file(inbox_path(&st, &id)).await;
        added?;
        return Err(ApiError::Conflict("inbox full or daily limit reached, try again later"));
    }
    // Taken in at once; an account that never logged in since the update waits for its next login.
    if let Some(s) = crate::documents::session_of(&st, owner) {
        take_in(&st, &s);
    }
    Ok(Json(json!({})))
}

/// Turns the owner's waiting files into documents, in the background. One run per owner at a time.
pub fn take_in(st: &AppState, s: &Arc<Session>) {
    if !st.taking_in.lock().expect("intake lock").insert(s.user_id) {
        return;
    }
    let (st, s) = (st.clone(), s.clone());
    tokio::spawn(async move {
        if let Err(e) = take_in_all(&st, &s).await {
            tracing::error!("taking in agent files: {e:?}");
        }
        st.taking_in.lock().expect("intake lock").remove(&s.user_id);
    });
}

async fn take_in_all(st: &AppState, s: &Arc<Session>) -> Result<(), ApiError> {
    // Files that failed for now (disk, database): tried again in the next run, not blocking the rest.
    let mut skipped = std::collections::HashSet::new();
    loop {
        let (secret, ids): (Option<Vec<u8>>, Vec<(String, i64)>) = {
            let db = st.db.lock().expect("db lock");
            let secret = db.query_row("SELECT intake_secret FROM users WHERE id = ?1", [s.user_id], |r| r.get(0))?;
            // Files skipped in this run stay at the front: offset past them.
            let mut q = db.prepare(
                "SELECT id, created_at FROM inbox WHERE owner = ?1 ORDER BY created_at, id LIMIT 50 OFFSET ?2",
            )?;
            let ids = q
                .query_map(rusqlite::params![s.user_id, skipped.len() as i64], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()?;
            (secret, ids)
        };
        let Some(secret) = secret else { return Ok(()) };
        if ids.is_empty() {
            return Ok(());
        }
        let key = Arc::new(
            ServerKey::from_secret_bytes(&s.data_key.open(SECRET_AAD, &secret).map_err(anyhow::Error::from)?)
                .map_err(anyhow::Error::from)?,
        );
        let mut progress = false;
        for (id, received_at) in ids {
            if skipped.contains(&id) {
                continue;
            }
            let wire = match tokio::fs::read(inbox_path(st, &id)).await {
                Ok(w) => Some(w),
                // Lost (crash, restore): nothing to take in, the row goes.
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                Err(e) => {
                    tracing::error!("reading agent file {id}: {e}");
                    skipped.insert(id);
                    continue;
                }
            };
            let key = key.clone();
            let opened =
                tokio::task::spawn_blocking(move || key.open_request(&wire?).ok().map(|(plain, _, _)| plain)).await?;
            let file = opened.as_deref().and_then(|p| unframe(p)).and_then(|(head, file)| {
                let head: IntakeHead = serde_json::from_slice(head).ok()?;
                let ok = !head.filename.is_empty() && head.filename.len() <= 255 && head.content_type.len() <= 255;
                ok.then(|| (head, Bytes::copy_from_slice(file)))
            });
            match file {
                // Nothing in it to keep; agents before 0.7 sent files a scanner had only just created.
                Some((_, file)) if file.is_empty() => tracing::warn!("dropping empty agent file {id}"),
                Some((head, file)) => {
                    let created_at = if (1..=now()).contains(&head.created_at) { head.created_at } else { received_at };
                    // The type goes into a header when downloaded: anything else is a plain file.
                    let valid = head.content_type.contains('/')
                        && axum::http::HeaderValue::from_str(&head.content_type).is_ok();
                    let content_type = if valid { head.content_type } else { "application/octet-stream".to_owned() };
                    // Shown, never trusted: anything outside the documented form is dropped, the file kept.
                    let source = head.source.filter(|x| uwudocs_core::wire::valid_source(x));
                    let meta = Meta { filename: head.filename, content_type, source, ..Meta::default() };
                    if let Err(e) = store(st, s, meta, created_at, file).await {
                        tracing::error!("taking in agent file {id}: {e:?}");
                        skipped.insert(id);
                        continue;
                    }
                }
                // Not sealed for this key or broken: nobody can ever read it.
                None => tracing::warn!("dropping unreadable agent file {id}"),
            }
            st.db.lock().expect("db lock").execute("DELETE FROM inbox WHERE id = ?1", [&id])?;
            let _ = tokio::fs::remove_file(inbox_path(st, &id)).await;
            progress = true;
        }
        if !progress {
            return Ok(());
        }
    }
}
