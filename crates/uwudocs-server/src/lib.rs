//! UwUDocs server: HTTP API over an SQLite database and encrypted files in the data directory.

pub mod accounts;
pub mod db;
pub mod documents;
pub mod sealed;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router, extract::State};
use serde_json::{Value, json};
use uwudocs_crypto::transport::ServerKey;
use uwudocs_crypto::{KdfParams, Key};

/// A logged-in session: whose it is and the unlocked data key, held only in memory.
pub struct Session {
    pub user_id: i64,
    pub data_key: Key,
}

#[derive(Clone)]
pub struct AppState {
    pub db: Arc<Mutex<rusqlite::Connection>>,
    pub data_dir: PathBuf,
    // shortcut: sessions live in memory with no expiry, so a restart logs everybody out; add
    // idle expiry with the session work in M1.
    pub sessions: Arc<Mutex<HashMap<String, Arc<Session>>>>,
    pub kdf: KdfParams,
    pub transport: Arc<ServerKey>,
    /// Encapsulated keys of recent sealed requests, against replays.
    pub seen_requests: Arc<Mutex<HashMap<[u8; 32], i64>>>,
}

impl AppState {
    pub fn open(data_dir: &Path) -> anyhow::Result<Self> {
        std::fs::create_dir_all(data_dir.join("blobs"))?;
        let conn = db::open(&data_dir.join("uwudocs.sqlite3"))?;
        let transport = Arc::new(load_or_create_server_key(&data_dir.join("server-key"))?);
        Ok(Self {
            transport,
            seen_requests: Arc::default(),
            db: Arc::new(Mutex::new(conn)),
            data_dir: data_dir.to_owned(),
            sessions: Arc::default(),
            kdf: KdfParams::DEFAULT,
        })
    }

    fn session(&self, headers: &HeaderMap) -> Result<Arc<Session>, ApiError> {
        let token = headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .ok_or(ApiError::Unauthorized)?;
        self.sessions.lock().expect("sessions lock").get(token).cloned().ok_or(ApiError::Unauthorized)
    }
}

/// What the server exposes: health, its transport public key, and the sealed API door.
pub fn app(state: AppState) -> Router {
    let inner = api(state.clone());
    Router::new()
        .route("/healthz", get(health))
        .route("/api/server-key", get(server_key))
        .with_state(state.clone())
        .route("/api/sealed", post(sealed::handle))
        .layer(axum::extract::DefaultBodyLimit::max(documents::MAX_UPLOAD + 64 * 1024))
        .with_state((state, inner))
}

async fn server_key(State(state): State<AppState>) -> Json<Value> {
    Json(json!({ "public_key": hex(&state.transport.public_bytes()) }))
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn load_or_create_server_key(path: &Path) -> anyhow::Result<ServerKey> {
    if let Ok(bytes) = std::fs::read(path) {
        return ServerKey::from_secret_bytes(&bytes).map_err(|e| anyhow::anyhow!("{}: {e}", path.display()));
    }
    let key = ServerKey::generate();
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    std::io::Write::write_all(&mut opts.open(path)?, &key.secret_bytes())?;
    Ok(key)
}

/// The API itself. Only reachable through `/api/sealed`.
fn api(state: AppState) -> Router {
    Router::new()
        .route("/api/setup", post(accounts::setup))
        .route("/api/login", post(accounts::login))
        .route("/api/logout", post(accounts::logout))
        .route("/api/recover", post(accounts::recover))
        .route("/api/documents", get(documents::list).post(documents::upload))
        .route("/api/documents/{id}", get(documents::download).delete(documents::delete))
        .layer(axum::extract::DefaultBodyLimit::max(documents::MAX_UPLOAD))
        .with_state(state)
}

async fn health(State(state): State<AppState>) -> Json<Value> {
    let schema = state.db.lock().expect("db lock").query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)).ok();
    Json(json!({ "ok": schema.is_some(), "version": env!("CARGO_PKG_VERSION"), "schema": schema }))
}

pub fn data_dir() -> PathBuf {
    std::env::var_os("UWUDOCS_DATA_DIR").map_or_else(|| PathBuf::from("data"), PathBuf::from)
}

pub fn random_token() -> String {
    let mut b = [0u8; 32];
    getrandom::fill(&mut b).expect("system random number generator");
    hex(&b)
}

#[derive(Debug)]
pub enum ApiError {
    Unauthorized,
    NotFound,
    Conflict(&'static str),
    BadRequest(&'static str),
    Internal(anyhow::Error),
}

impl<E: Into<anyhow::Error>> From<E> for ApiError {
    fn from(e: E) -> Self {
        ApiError::Internal(e.into())
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, msg) = match self {
            ApiError::Unauthorized => (StatusCode::UNAUTHORIZED, "unauthorized"),
            ApiError::NotFound => (StatusCode::NOT_FOUND, "not found"),
            ApiError::Conflict(m) => (StatusCode::CONFLICT, m),
            ApiError::BadRequest(m) => (StatusCode::BAD_REQUEST, m),
            ApiError::Internal(e) => {
                tracing::error!("{e:#}");
                (StatusCode::INTERNAL_SERVER_ERROR, "internal error")
            }
        };
        (status, Json(json!({ "error": msg }))).into_response()
    }
}
