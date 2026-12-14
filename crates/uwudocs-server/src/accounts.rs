//! First account, login, logout and recovery with the printed recovery key.

use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use axum::http::HeaderMap;
use rusqlite::OptionalExtension;
use serde::Deserialize;
use serde_json::{Value, json};
use uwudocs_crypto::{Key, PasswordWrapped, RecoveryKey};

use crate::{ApiError, AppState, Session, random_token};

const MIN_PASSWORD: usize = 12;

#[derive(Deserialize)]
pub struct Credentials {
    name: String,
    password: String,
}

/// Creates the first account, which becomes admin. Refused once any account exists.
// shortcut: no invitations yet, so only one account; family accounts come with M4.
pub async fn setup(State(st): State<AppState>, Json(c): Json<Credentials>) -> Result<Json<Value>, ApiError> {
    let name = c.name.trim().to_owned();
    if name.is_empty() || name.len() > 64 {
        return Err(ApiError::BadRequest("name must be 1 to 64 characters"));
    }
    if c.password.chars().count() < MIN_PASSWORD {
        return Err(ApiError::BadRequest("password must have at least 12 characters"));
    }
    let kdf = st.kdf;
    let (wrapped, recovery, recovery_sealed) = tokio::task::spawn_blocking(move || {
        let data_key = Key::generate();
        let recovery = RecoveryKey::generate();
        let sealed = recovery.wrap(&data_key);
        PasswordWrapped::wrap(&data_key, c.password.as_bytes(), kdf).map(|w| (w, recovery, sealed))
    })
    .await??;
    let db = st.db.lock().expect("db lock");
    let inserted = db.execute(
        "INSERT INTO users (name, is_admin, key_by_password, key_by_recovery)
         SELECT ?1, 1, ?2, ?3 WHERE NOT EXISTS (SELECT 1 FROM users)",
        rusqlite::params![name, serde_json::to_string(&wrapped)?, recovery_sealed],
    )?;
    if inserted == 0 {
        return Err(ApiError::Conflict("already set up"));
    }
    // Shown once; the server keeps only what it wraps.
    Ok(Json(json!({ "recovery_key": recovery.to_display().as_str() })))
}

fn wrapped_key(st: &AppState, name: &str) -> Result<Option<(i64, PasswordWrapped)>, ApiError> {
    let row: Option<(i64, String)> = st
        .db
        .lock()
        .expect("db lock")
        .query_row("SELECT id, key_by_password FROM users WHERE name = ?1", [name], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    Ok(match row {
        Some((id, w)) => Some((id, serde_json::from_str(&w)?)),
        None => None,
    })
}

fn start_session(st: &AppState, user_id: i64, data_key: Key) -> String {
    let token = random_token();
    st.sessions.lock().expect("sessions lock").insert(token.clone(), Arc::new(Session { user_id, data_key }));
    token
}

pub async fn login(State(st): State<AppState>, Json(c): Json<Credentials>) -> Result<Json<Value>, ApiError> {
    let found = wrapped_key(&st, c.name.trim())?;
    let kdf = st.kdf;
    let unlocked = tokio::task::spawn_blocking(move || match found {
        Some((id, w)) => w.unwrap(c.password.as_bytes()).ok().map(|k| (id, k)),
        None => {
            // Same work for unknown names, so response time does not tell which names exist.
            let dummy = PasswordWrapped { kdf, salt: [0; 16], sealed: vec![0; 72] };
            let _ = dummy.unwrap(c.password.as_bytes());
            None
        }
    })
    .await?;
    let (id, key) = unlocked.ok_or(ApiError::Unauthorized)?;
    Ok(Json(json!({ "token": start_session(&st, id, key) })))
}

pub async fn logout(State(st): State<AppState>, headers: HeaderMap) -> Result<Json<Value>, ApiError> {
    st.session(&headers)?;
    let token = headers["authorization"].to_str()?.trim_start_matches("Bearer ").to_owned();
    st.sessions.lock().expect("sessions lock").remove(&token);
    Ok(Json(json!({})))
}

#[derive(Deserialize)]
pub struct Recovery {
    name: String,
    recovery_key: String,
    new_password: String,
}

/// Sets a new password with the recovery key. Other sessions of that user end.
pub async fn recover(State(st): State<AppState>, Json(r): Json<Recovery>) -> Result<Json<Value>, ApiError> {
    if r.new_password.chars().count() < MIN_PASSWORD {
        return Err(ApiError::BadRequest("password must have at least 12 characters"));
    }
    let row: Option<(i64, Vec<u8>)> = st
        .db
        .lock()
        .expect("db lock")
        .query_row("SELECT id, key_by_recovery FROM users WHERE name = ?1", [r.name.trim()], |x| {
            Ok((x.get(0)?, x.get(1)?))
        })
        .optional()?;
    let (id, sealed) = row.ok_or(ApiError::Unauthorized)?;
    let rk = RecoveryKey::parse(&r.recovery_key).map_err(|_| ApiError::Unauthorized)?;
    let key = rk.unwrap(&sealed).map_err(|_| ApiError::Unauthorized)?;
    let kdf = st.kdf;
    let (wrapped, key) = tokio::task::spawn_blocking(move || {
        PasswordWrapped::wrap(&key, r.new_password.as_bytes(), kdf).map(|w| (w, key))
    })
    .await??;
    st.db.lock().expect("db lock").execute(
        "UPDATE users SET key_by_password = ?1 WHERE id = ?2",
        rusqlite::params![serde_json::to_string(&wrapped)?, id],
    )?;
    st.sessions.lock().expect("sessions lock").retain(|_, s| s.user_id != id);
    Ok(Json(json!({ "token": start_session(&st, id, key) })))
}
