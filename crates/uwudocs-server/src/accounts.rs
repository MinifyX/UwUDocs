//! First account, login, logout and recovery with the printed recovery key.

use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use axum::http::HeaderMap;
use rusqlite::OptionalExtension;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use uwudocs_crypto::{Key, PasswordWrapped, RecoveryKey};

use crate::{ApiError, AppState, Session, now, random_token};

/// Failed logins before an address is locked, and the first lock; each further failure doubles it.
const FREE_FAILURES: u32 = 5;
/// Failed logins on one name from all addresses together, before the name itself is locked. Higher,
/// so somebody who only knows the name cannot easily lock its owner out.
const FREE_FAILURES_PER_NAME: u32 = 20;
const FIRST_LOCK_SECS: i64 = 60;
const MAX_LOCK_SECS: i64 = 3600;

const MIN_PASSWORD: usize = 12;
/// Upper bounds before anything is looked up or hashed.
const MAX_NAME: usize = 64;
const MAX_PASSWORD: usize = 1024;
/// Names and addresses with recorded failures; when full, the lock ending first is dropped.
const MAX_TRACKED_NAMES: usize = 10_000;
/// How long a login waits for a free password check before it is refused as busy.
const KDF_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

#[derive(Deserialize)]
pub struct Credentials {
    name: String,
    password: String,
    /// Only for setup: the one-time code the server printed to its log.
    #[serde(default)]
    setup_code: String,
}

fn check_lengths(name: &str, password: &str) -> Result<(), ApiError> {
    if name.is_empty() || name.len() > MAX_NAME || password.len() > MAX_PASSWORD {
        return Err(ApiError::BadRequest("name or password too long"));
    }
    Ok(())
}

/// Creates the first account, which becomes admin. Refused once any account exists.
// shortcut: no invitations yet, so only one account; family accounts come with M4.
pub async fn setup(State(st): State<AppState>, Json(c): Json<Credentials>) -> Result<Json<Value>, ApiError> {
    let name = c.name.trim().to_owned();
    check_lengths(&name, &c.password)?;
    if c.password.chars().count() < MIN_PASSWORD {
        return Err(ApiError::BadRequest("password must have at least 12 characters"));
    }
    let exists: bool =
        st.db.lock().expect("db lock").query_row("SELECT EXISTS(SELECT 1 FROM users)", [], |r| r.get(0))?;
    if exists {
        return Err(ApiError::Conflict("already set up"));
    }
    // Whoever reaches a fresh server first must not become its admin: the code is in the log.
    if !crate::constant_time_eq(c.setup_code.trim().as_bytes(), st.setup_code.as_bytes()) {
        return Err(ApiError::Unauthorized);
    }
    let _slot = st.kdf_slots.acquire().await?;
    let kdf = st.kdf;
    let (wrapped, recovery, recovery_sealed, data_key) = tokio::task::spawn_blocking(move || {
        let data_key = Key::generate();
        let recovery = RecoveryKey::generate();
        let sealed = recovery.wrap(&data_key);
        PasswordWrapped::wrap(&data_key, c.password.as_bytes(), kdf).map(|w| (w, recovery, sealed, data_key))
    })
    .await??;
    let db = st.db.lock().expect("db lock");
    // One transaction: a half-made account would lose the recovery key and block a second try.
    let tx = db.unchecked_transaction()?;
    let inserted = tx.execute(
        "INSERT INTO users (name, is_admin, key_by_password, key_by_recovery)
         SELECT ?1, 1, ?2, ?3 WHERE NOT EXISTS (SELECT 1 FROM users)",
        rusqlite::params![name, serde_json::to_string(&wrapped)?, recovery_sealed],
    )?;
    if inserted == 0 {
        return Err(ApiError::Conflict("already set up"));
    }
    let id = tx.last_insert_rowid();
    tx.execute(
        "UPDATE users SET key_by_server = ?1 WHERE id = ?2",
        rusqlite::params![st.storage.wrap(&held_aad(id), &data_key), id],
    )?;
    tx.commit()?;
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

const SESSION_AAD: &[u8] = b"session";

/// Where a kept login is stored: a hash of its token, unlike the key that unwraps it.
fn session_id(token: &str) -> Vec<u8> {
    Sha256::digest([b"uwudocs session id\0", token.as_bytes()].concat()).to_vec()
}

fn session_key(token: &str) -> Key {
    let mut hash = Sha256::digest([b"uwudocs session key\0", token.as_bytes()].concat());
    let key = Key::from_bytes(&hash).expect("32-byte hash");
    hash.fill(0);
    key
}

fn start_session(st: &AppState, user_id: i64, data_key: Key) -> Result<String, ApiError> {
    let token = random_token();
    let t = now();
    let db = st.db.lock().expect("db lock");
    db.execute("DELETE FROM sessions WHERE last_used < ?1", [t - crate::SESSION_IDLE_SECS])?;
    db.execute(
        "INSERT INTO sessions (id, user_id, wrapped, last_used) VALUES (?1, ?2, ?3, ?4)",
        rusqlite::params![session_id(&token), user_id, session_key(&token).wrap(SESSION_AAD, &data_key), t],
    )?;
    drop(db);
    let session = Arc::new(Session { user_id, data_key, last_used: t.into() });
    st.sessions.lock().expect("sessions lock").insert(token.clone(), session.clone());
    begin(st, &session);
    Ok(token)
}

/// At login: the server keeps the key from now on (accounts from before, or a replaced storage
/// key), then starts all work for the owner; the importer runs only while logged in.
fn begin(st: &AppState, session: &Arc<Session>) {
    if held(st, session.user_id).is_none() {
        let res = st.db.lock().expect("db lock").execute(
            "UPDATE users SET key_by_server = ?1 WHERE id = ?2",
            rusqlite::params![st.storage.wrap(&held_aad(session.user_id), &session.data_key), session.user_id],
        );
        if let Err(e) = res {
            tracing::error!("keeping the data key: {e}");
        }
    }
    background(st, session);
    crate::immich::start(st, session);
    crate::imports::start(st, session);
}

/// Work that needs the owner's key but nobody logged in: unfinished uploads, re-reading, the bin,
/// the agent inbox.
fn background(st: &AppState, s: &Arc<Session>) {
    crate::documents::resume_pending(st, s);
    // A new version may see more copies among the documents already there.
    crate::review::start(st, s);
    crate::documents::refresh_fields(st, s);
    crate::documents::check_streaks(st, s);
    crate::documents::purge_old(st, s);
    crate::intake::take_in(st, s);
}

/// After a start: the background work of every person whose key the server holds.
pub fn resume_all(st: &AppState) -> Result<(), ApiError> {
    let ids: Vec<i64> = {
        let db = st.db.lock().expect("db lock");
        let mut q = db.prepare("SELECT id FROM users WHERE key_by_server IS NOT NULL")?;
        q.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?
    };
    for s in ids.into_iter().filter_map(|id| held(st, id)) {
        background(st, &s);
    }
    Ok(())
}

fn held_aad(user_id: i64) -> Vec<u8> {
    format!("uwudocs data key held by server v1 {user_id}").into_bytes()
}

/// The owner's data key as the server holds it, wrapped with its storage key: a session without a
/// token, for background work only, never for requests. None before the owner's next login.
pub(crate) fn held(st: &AppState, user_id: i64) -> Option<Arc<Session>> {
    let sealed: Vec<u8> = st
        .db
        .lock()
        .expect("db lock")
        .query_row("SELECT key_by_server FROM users WHERE id = ?1", [user_id], |r| r.get(0))
        .ok()
        .flatten()?;
    let data_key = match st.storage.unwrap(&held_aad(user_id), &sealed) {
        Ok(k) => k,
        Err(_) => {
            tracing::warn!("held data key of user {user_id} does not open with this storage key: waits for a login");
            return None;
        }
    };
    Some(Arc::new(Session { user_id, data_key, last_used: now().into() }))
}

/// Unlocks a kept login after a restart with the token the browser sent.
pub(crate) fn restore(st: &AppState, token: &str) -> Result<Option<Arc<Session>>, ApiError> {
    if token.len() != 64 {
        return Ok(None);
    }
    let row: Option<(i64, Vec<u8>, i64)> = st
        .db
        .lock()
        .expect("db lock")
        .query_row(
            "SELECT user_id, wrapped, last_used FROM sessions WHERE id = ?1 AND last_used >= ?2",
            rusqlite::params![session_id(token), now() - crate::SESSION_IDLE_SECS],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((user_id, wrapped, last_used)) = row else { return Ok(None) };
    let Ok(data_key) = session_key(token).unwrap(SESSION_AAD, &wrapped) else { return Ok(None) };
    let fresh = Arc::new(Session { user_id, data_key, last_used: last_used.into() });
    // Two requests may restore at once: keep one session, so background work is not dropped.
    let (session, new) = match st.sessions.lock().expect("sessions lock").entry(token.to_owned()) {
        std::collections::hash_map::Entry::Occupied(e) => (e.get().clone(), false),
        std::collections::hash_map::Entry::Vacant(e) => (e.insert(fresh).clone(), true),
    };
    if new {
        begin(st, &session);
    }
    Ok(Some(session))
}

pub(crate) fn touch(st: &AppState, token: &str, t: i64) -> Result<(), ApiError> {
    st.db
        .lock()
        .expect("db lock")
        .execute("UPDATE sessions SET last_used = ?1 WHERE id = ?2", rusqlite::params![t, session_id(token)])?;
    Ok(())
}

/// Counts a login attempt under `key` before the password is checked, so parallel guesses
/// cannot slip past the lock. Undone on success.
fn reserve_attempt(st: &AppState, key: &str, free: u32) -> Result<(), ApiError> {
    let t = now();
    let mut failures = st.login_failures.lock().expect("failures lock");
    if failures.get(key).is_some_and(|(_, until)| *until > t) {
        return Err(ApiError::TooManyAttempts);
    }
    if failures.len() >= MAX_TRACKED_NAMES && !failures.contains_key(key) {
        failures.retain(|_, (_, until)| *until > t);
        // Full of live locks (a flood): dropping the mildest beats refusing every new address.
        if failures.len() >= MAX_TRACKED_NAMES
            && let Some(k) = failures.iter().min_by_key(|(_, (_, until))| *until).map(|(k, _)| k.clone())
        {
            failures.remove(&k);
        }
    }
    let f = failures.entry(key.to_owned()).or_insert((0, 0));
    f.0 += 1;
    if f.0 >= free {
        f.1 = t + (FIRST_LOCK_SECS << (f.0 - free).min(6)).min(MAX_LOCK_SECS);
    }
    Ok(())
}

/// Lock keys for a login: the address (strict) and the name (lenient). Without a known address
/// only the name, strictly.
fn attempt_keys(headers: &HeaderMap, name: &str) -> Vec<(String, u32)> {
    match headers.get(crate::sealed::CLIENT_IP_HEADER).and_then(|v| v.to_str().ok()) {
        Some(ip) => vec![(format!("ip:{ip}"), FREE_FAILURES), (format!("name:{name}"), FREE_FAILURES_PER_NAME)],
        None => vec![(format!("name:{name}"), FREE_FAILURES)],
    }
}

pub async fn login(
    State(st): State<AppState>,
    headers: HeaderMap,
    Json(c): Json<Credentials>,
) -> Result<Json<Value>, ApiError> {
    let name = c.name.trim().to_owned();
    let (id, key) = unlock(&st, &headers, &name, c.password).await?.ok_or(ApiError::Unauthorized)?;
    Ok(Json(json!({ "token": start_session(&st, id, key)? })))
}

/// Whether this is the password of a logged-in person, asked again before something far-reaching.
pub(crate) async fn confirm(
    st: &AppState,
    headers: &HeaderMap,
    user_id: i64,
    password: String,
) -> Result<bool, ApiError> {
    let name: String =
        st.db.lock().expect("db lock").query_row("SELECT name FROM users WHERE id = ?1", [user_id], |r| r.get(0))?;
    Ok(unlock(st, headers, &name, password).await?.is_some())
}

/// The account and data key behind name and password; None when they do not match. Wrong ones count
/// towards the lock.
async fn unlock(
    st: &AppState,
    headers: &HeaderMap,
    name: &str,
    password: String,
) -> Result<Option<(i64, Key)>, ApiError> {
    check_lengths(name, &password)?;
    let _slot = tokio::time::timeout(KDF_WAIT, st.kdf_slots.acquire()).await.map_err(|_| ApiError::Busy)??;
    // Unknown names count too, so the lock does not reveal which names exist.
    let keys = attempt_keys(headers, name);
    for (key, free) in &keys {
        reserve_attempt(st, key, *free)?;
    }
    let found = wrapped_key(st, name)?;
    let kdf = st.kdf;
    let unlocked = tokio::task::spawn_blocking(move || match found {
        Some((id, w)) => w.unwrap(password.as_bytes()).ok().map(|k| (id, k)),
        None => {
            // Same work for unknown names, so response time does not tell which names exist.
            let dummy = PasswordWrapped { kdf, salt: [0; 16], sealed: vec![0; 72] };
            let _ = dummy.unwrap(password.as_bytes());
            None
        }
    })
    .await?;
    if unlocked.is_some() {
        let mut failures = st.login_failures.lock().expect("failures lock");
        for (k, _) in &keys {
            failures.remove(k);
        }
    }
    Ok(unlocked)
}

pub async fn logout(State(st): State<AppState>, headers: HeaderMap) -> Result<Json<Value>, ApiError> {
    st.session(&headers)?;
    let token = headers["authorization"].to_str()?.trim_start_matches("Bearer ").to_owned();
    st.sessions.lock().expect("sessions lock").remove(&token);
    st.db.lock().expect("db lock").execute("DELETE FROM sessions WHERE id = ?1", [session_id(&token)])?;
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
    check_lengths(r.name.trim(), &r.new_password)?;
    if r.new_password.chars().count() < MIN_PASSWORD || r.recovery_key.len() > 128 {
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
    let _slot = st.kdf_slots.acquire().await?;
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
    st.db.lock().expect("db lock").execute("DELETE FROM sessions WHERE user_id = ?1", [id])?;
    // The recovery key proves ownership, so it also lifts a lock others caused by guessing.
    st.login_failures.lock().expect("failures lock").remove(&format!("name:{}", r.name.trim()));
    Ok(Json(json!({ "token": start_session(&st, id, key)? })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_lock_table_still_admits_new_addresses() {
        let dir = tempfile::tempdir().unwrap();
        let st = AppState::open(dir.path()).unwrap();
        let t = now();
        st.login_failures
            .lock()
            .unwrap()
            .extend((0..MAX_TRACKED_NAMES as i64).map(|i| (format!("ip:flood{i}"), (5, t + 60 + i))));
        assert!(reserve_attempt(&st, "ip:192.0.2.1", FREE_FAILURES).is_ok());
        let failures = st.login_failures.lock().unwrap();
        assert_eq!(failures.len(), MAX_TRACKED_NAMES);
        assert!(!failures.contains_key("ip:flood0"), "the lock ending first made room");
    }
}
