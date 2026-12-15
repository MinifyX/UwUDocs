//! Intake without a session (NAS folder, scanner): the agent seals each file to the owner's intake
//! key. The server keeps it sealed in `inbox/` and turns it into a normal document as soon as the
//! owner is logged in; only then can it read name or content. The intake secret key is stored
//! sealed with the owner's data key, the agent holds only an upload token (stored as a hash).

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

/// Sealed files waiting per owner; more are refused until the owner logs in.
pub const MAX_WAITING: i64 = 1000;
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
    let owner = {
        let db = st.db.lock().expect("db lock");
        let owner: i64 = db
            .query_row("SELECT owner FROM intake_tokens WHERE hash = ?1", [token_hash(token)], |r| r.get(0))
            .map_err(|_| ApiError::Unauthorized)?;
        let waiting: i64 = db.query_row("SELECT count(*) FROM inbox WHERE owner = ?1", [owner], |r| r.get(0))?;
        if waiting >= MAX_WAITING {
            return Err(ApiError::Conflict("inbox full, log in to take the waiting files"));
        }
        owner
    };
    // Write to a temporary name first, so a crash never leaves a half-written file under the real one.
    let tmp = inbox_path(&st, &format!("{id}.tmp"));
    tokio::fs::write(&tmp, &body).await?;
    tokio::fs::rename(&tmp, inbox_path(&st, &id)).await?;
    st.db
        .lock()
        .expect("db lock")
        .execute("INSERT INTO inbox (id, owner) VALUES (?1, ?2)", rusqlite::params![id, owner])?;
    // The owner is logged in right now: take it in at once.
    let session = st.sessions.lock().expect("sessions lock").values().find(|x| x.user_id == owner).cloned();
    if let Some(s) = session {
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
    loop {
        let (secret, ids): (Option<Vec<u8>>, Vec<(String, i64)>) = {
            let db = st.db.lock().expect("db lock");
            let secret = db.query_row("SELECT intake_secret FROM users WHERE id = ?1", [s.user_id], |r| r.get(0))?;
            let mut q = db.prepare("SELECT id, created_at FROM inbox WHERE owner = ?1 ORDER BY created_at LIMIT 50")?;
            let ids = q.query_map([s.user_id], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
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
        for (id, received_at) in ids {
            let wire = tokio::fs::read(inbox_path(st, &id)).await?;
            let key = key.clone();
            let opened =
                tokio::task::spawn_blocking(move || key.open_request(&wire).ok().map(|(plain, _, _)| plain)).await?;
            let file = opened.as_deref().and_then(|p| unframe(p)).and_then(|(head, file)| {
                let head: IntakeHead = serde_json::from_slice(head).ok()?;
                let ok = !head.filename.is_empty() && head.filename.len() <= 255 && head.content_type.len() <= 255;
                ok.then(|| (head, Bytes::copy_from_slice(file)))
            });
            match file {
                Some((head, file)) => {
                    let created_at = if (1..=now()).contains(&head.created_at) { head.created_at } else { received_at };
                    let meta = Meta { filename: head.filename, content_type: head.content_type };
                    store(st, s, meta, created_at, file).await?;
                }
                // Not sealed for this key or broken: nobody can ever read it.
                None => tracing::warn!("dropping unreadable agent file {id}"),
            }
            st.db.lock().expect("db lock").execute("DELETE FROM inbox WHERE id = ?1", [&id])?;
            let _ = tokio::fs::remove_file(inbox_path(st, &id)).await;
        }
    }
}
