//! UwUDocs server: HTTP API over an SQLite database and encrypted files in the data directory.

pub mod accounts;
pub mod anyview;
pub mod areas;
pub mod ct;
pub mod db;
pub mod dicom;
pub mod documents;
pub mod extract;
pub mod health;
pub mod immich;
pub mod imports;
pub mod intake;
pub mod pdf;
pub mod picture;
pub mod related;
pub mod review;
mod same;
pub mod sealed;
pub mod search;
pub mod updates;
pub mod vehicles;
pub mod view;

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
    /// Unix seconds of the last request; sessions idle longer than SESSION_IDLE_SECS end.
    pub last_used: std::sync::atomic::AtomicI64,
}

/// Logins stay for 30 days after the last request, also across restarts.
pub const SESSION_IDLE_SECS: i64 = 30 * 24 * 3600;
/// 1 GiB for sealed requests in flight; an upload holds about three copies of its size.
pub const MEMORY_BUDGET_KIB: usize = 1024 * 1024;

#[derive(Clone)]
pub struct AppState {
    pub db: Arc<Mutex<rusqlite::Connection>>,
    pub data_dir: PathBuf,
    // Unlocked sessions; after a restart each comes back on its next request (accounts::restore).
    pub sessions: Arc<Mutex<HashMap<String, Arc<Session>>>>,
    pub kdf: KdfParams,
    /// Failed logins per account name: (count, unix seconds until which logins are refused).
    pub login_failures: Arc<Mutex<HashMap<String, (u32, i64)>>>,
    /// Password checks running at once; each takes about 19 MiB.
    pub kdf_slots: Arc<tokio::sync::Semaphore>,
    pub transport: Arc<ServerKey>,
    /// The server's own key: wraps each person's data key for work without a session (`accounts::held`).
    pub storage: Arc<Key>,
    /// Encapsulated keys of recent sealed requests, against replays.
    pub seen_requests: Arc<Mutex<sealed::SeenRequests>>,
    /// Sealed requests older than this are refused: the replay memory starts empty on each start.
    pub started_at: i64,
    /// Bytes (in KiB) that sealed requests may hold in memory at once, against exhaustion.
    pub memory_budget: Arc<tokio::sync::Semaphore>,
    /// Share of `memory_budget` (KiB) each client network holds now, capped by `sealed::MAX_SHARE_KIB`.
    pub budget_by_client: Arc<Mutex<HashMap<Option<std::net::IpAddr>, u32>>>,
    pub extractor: Arc<extract::Extractor>,
    /// Reverse proxies (Caddy) whose `X-Forwarded-For` is believed: addresses or CIDR ranges
    /// (UWUDOCS_TRUSTED_PROXY).
    pub trusted_proxies: Vec<(std::net::IpAddr, u8)>,
    /// Documents read at once, each with its plaintext in memory; as many as the extractor runs programs.
    pub processing: Arc<tokio::sync::Semaphore>,
    /// One export at a time, apart from `processing`: OCR runs must not hold it up.
    pub exports: Arc<tokio::sync::Semaphore>,
    /// One-time code for creating the first account, printed to the log while there is none.
    pub setup_code: String,
    /// The built web interface (`web/dist`), served at `/` (UWUDOCS_WEB_DIR). None: API only.
    pub web_dir: Option<PathBuf>,
    /// Owners whose waiting agent files are being taken in right now.
    pub taking_in: Arc<Mutex<std::collections::HashSet<i64>>>,
    /// Background jobs per (kind, owner) running now; true: run once more when done.
    pub jobs: Arc<Mutex<HashMap<(&'static str, i64), bool>>>,
    /// Importer: NAS folders (UWUDOCS_IMPORT_FOLDERS) and its runs per owner.
    pub imports: Arc<imports::Shared>,
    /// The newest version and the helper that installs it.
    pub updates: Arc<updates::Updates>,
}

impl AppState {
    pub fn open(data_dir: &Path) -> anyhow::Result<Self> {
        // 0700: the database holds password-wrapped keys, open to offline guessing if read.
        let mut dirs = std::fs::DirBuilder::new();
        dirs.recursive(true);
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut dirs, 0o700);
        // The image runs as uid 10001; a bind-mounted data directory must belong to it.
        anyhow::Context::with_context(dirs.create(data_dir.join("blobs")), || {
            format!("cannot write data directory {} (owned by uid 10001?)", data_dir.display())
        })?;
        dirs.create(data_dir.join("inbox"))?;
        #[cfg(unix)]
        std::fs::set_permissions(data_dir, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
        let conn = db::open(&data_dir.join("uwudocs.sqlite3"))?;
        let transport = Arc::new(load_or_create_server_key(&data_dir.join("server-key"))?);
        // A path outside the data volume (Docker secret) keeps it out of the volume's backups.
        let storage_file =
            std::env::var_os("UWUDOCS_STORAGE_KEY_FILE").map_or_else(|| data_dir.join("storage-key"), PathBuf::from);
        let replace = std::env::var_os("UWUDOCS_NEW_STORAGE_KEY").is_some_and(|v| v == "1");
        let storage = Arc::new(load_or_create_storage_key(&storage_file, &conn, replace)?);
        Ok(Self {
            transport,
            storage,
            seen_requests: Arc::default(),
            started_at: now(),
            memory_budget: Arc::new(tokio::sync::Semaphore::new(MEMORY_BUDGET_KIB)),
            budget_by_client: Arc::default(),
            setup_code: random_token()[..16].to_owned(),
            extractor: Arc::default(),
            trusted_proxies: sealed::parse_proxies(&std::env::var("UWUDOCS_TRUSTED_PROXY").unwrap_or_default())?,
            processing: Arc::new(tokio::sync::Semaphore::new(2)),
            exports: Arc::new(tokio::sync::Semaphore::new(1)),
            login_failures: Arc::default(),
            kdf_slots: Arc::new(tokio::sync::Semaphore::new(4)),
            db: Arc::new(Mutex::new(conn)),
            data_dir: data_dir.to_owned(),
            sessions: Arc::default(),
            kdf: KdfParams::DEFAULT,
            web_dir: std::env::var_os("UWUDOCS_WEB_DIR").map(PathBuf::from),
            taking_in: Arc::default(),
            jobs: Arc::default(),
            updates: Arc::default(),
            imports: Arc::new(imports::Shared::new(&std::env::var("UWUDOCS_IMPORT_FOLDERS").unwrap_or_default())),
        })
    }

    fn session(&self, headers: &HeaderMap) -> Result<Arc<Session>, ApiError> {
        let token = headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .ok_or(ApiError::Unauthorized)?;
        let now = now();
        let found = {
            let mut sessions = self.sessions.lock().expect("sessions lock");
            let expired =
                |s: &Session| now - s.last_used.load(std::sync::atomic::Ordering::Relaxed) > SESSION_IDLE_SECS;
            sessions.retain(|_, s| !expired(s));
            sessions.get(token).cloned()
        };
        let s = match found {
            Some(s) => s,
            None => accounts::restore(self, token)?.ok_or(ApiError::Unauthorized)?,
        };
        let before = s.last_used.swap(now, std::sync::atomic::Ordering::Relaxed);
        // The stored time only needs to be about right; one write per hour at most.
        if now - before > 3600 {
            accounts::touch(self, token, now)?;
        }
        Ok(s)
    }
}

/// What the server exposes: health, its transport public key, the sealed API door and the web
/// interface.
pub fn app(state: AppState) -> Router {
    let inner = api(state.clone());
    let web_dir = state.web_dir.clone();
    let router = Router::new()
        .route("/healthz", get(health))
        .route("/api/server-key", get(server_key))
        .with_state(state.clone())
        .route("/api/sealed", post(sealed::handle))
        .layer(axum::extract::DefaultBodyLimit::max(documents::MAX_UPLOAD + 64 * 1024))
        .with_state((state, inner));
    match web_dir {
        Some(dir) => router.fallback_service(web(&dir)),
        None => router,
    }
}

/// Only the page's own files; WebAssembly for the sealed transport; blob: for opened documents and the
/// PDF preview frame.
const WEB_CSP: &str = "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; \
    img-src 'self' data: blob:; frame-src blob:; connect-src 'self'; object-src 'none'; base-uri 'none'; form-action 'self'; \
    frame-ancestors 'none'";

/// The single-page web interface: its files, and index.html for every other path.
fn web(dir: &Path) -> Router {
    use axum::http::HeaderValue;
    use tower_http::set_header::SetResponseHeaderLayer as Set;
    let files =
        tower_http::services::ServeDir::new(dir).fallback(tower_http::services::ServeFile::new(dir.join("index.html")));
    // Names with a hash in them: a file never changes, and one of an older version is gone (404), not
    // the page in its place, which a browser would try to run.
    let hashed = Router::new().fallback_service(tower_http::services::ServeDir::new(dir.join("assets"))).layer(
        Set::if_not_present(header::CACHE_CONTROL, |r: &Response| {
            r.status().is_success().then(|| HeaderValue::from_static("public, max-age=31536000, immutable"))
        }),
    );
    Router::new()
        .nest("/assets", hashed)
        .fallback_service(files)
        // Always asked for anew, so an update of the server reaches the browser at the next load.
        .layer(Set::if_not_present(header::CACHE_CONTROL, HeaderValue::from_static("no-cache")))
        .layer(Set::overriding(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(WEB_CSP)))
        .layer(Set::overriding(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff")))
        .layer(Set::overriding(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer")))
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
    write_secret(path, &key.secret_bytes())?;
    Ok(key)
}

/// Loads the storage key, or creates it on first start. Missing while data keys are wrapped with
/// it: refused, so a lost file is noticed instead of silently replaced; nothing is changed.
pub fn load_or_create_storage_key(path: &Path, db: &rusqlite::Connection, replace: bool) -> anyhow::Result<Key> {
    match std::fs::read(path) {
        Ok(bytes) => {
            if replace {
                tracing::warn!("{} exists: remove UWUDOCS_NEW_STORAGE_KEY again", path.display());
            }
            return Key::from_bytes(&bytes).map_err(|e| anyhow::anyhow!("{}: {e}", path.display()));
        }
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            return Err(anyhow::Error::from(e).context(format!("reading {}", path.display())));
        }
        Err(_) => {}
    }
    let in_use: bool =
        db.query_row("SELECT EXISTS(SELECT 1 FROM users WHERE key_by_server IS NOT NULL)", [], |r| r.get(0))?;
    anyhow::ensure!(
        !in_use || replace,
        "{} is missing: restore it from the backup (nothing was changed). If it is lost for good, start \
         once with UWUDOCS_NEW_STORAGE_KEY=1: no document is lost, but intake and recognition wait until \
         each person has logged in once more",
        path.display()
    );
    let mut bytes = zeroize::Zeroizing::new([0u8; 32]);
    getrandom::fill(&mut *bytes).expect("system random number generator");
    write_secret(path, &*bytes)?;
    let key = Key::from_bytes(&*bytes)?;
    if in_use {
        // Wrapped with the lost key: useless now, wrapped again at each person's next login.
        db.execute("UPDATE users SET key_by_server = NULL", [])?;
    }
    Ok(key)
}

/// Writes a new secret file readable only by the server (0600). Via a temporary file, so a crash
/// never leaves an empty key file that blocks every later start.
fn write_secret(path: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    let tmp = path.with_extension("tmp");
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    let mut file = opts.open(&tmp)?;
    std::io::Write::write_all(&mut file, bytes)?;
    file.sync_all()?;
    // Never over an existing key (a second server on the same directory).
    std::fs::hard_link(&tmp, path)?;
    std::fs::remove_file(&tmp)?;
    Ok(())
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
        .route("/api/documents/{id}/details", get(documents::details))
        .route("/api/documents/{id}/related", get(documents::related))
        .route("/api/documents/{id}/restore", post(documents::restore))
        .route("/api/documents/{id}/undo", post(documents::undo))
        .route(
            "/api/documents/{id}/merge",
            post(documents::merge).layer(axum::extract::DefaultBodyLimit::max(documents::MAX_FIELDS_BODY)),
        )
        .route(
            "/api/documents/{id}/split",
            post(documents::split_document).layer(axum::extract::DefaultBodyLimit::max(documents::MAX_FIELDS_BODY)),
        )
        .route(
            "/api/documents/{id}/remove-pages",
            post(documents::remove_pages).layer(axum::extract::DefaultBodyLimit::max(documents::MAX_FIELDS_BODY)),
        )
        .route(
            "/api/documents/{id}/crop",
            post(documents::crop)
                .delete(documents::uncrop)
                .layer(axum::extract::DefaultBodyLimit::max(documents::MAX_FIELDS_BODY)),
        )
        .route("/api/documents/{id}/pages/{n}", get(documents::page_picture))
        .route("/api/documents/{id}/pdf", get(view::pdf))
        .route("/api/documents/{id}/ct", get(view::ct))
        .route("/api/documents/{id}/ct/{series}", get(view::ct_volume))
        .route("/api/documents/{id}/ct/{series}/{slice}", get(view::ct_slice))
        .route("/api/documents/{id}/quality", get(view::quality))
        .route("/api/documents/{id}/mail", get(view::mail))
        .route("/api/documents/{id}/mail/{index}", get(view::attachment))
        .route(
            "/api/documents/{id}/dismiss",
            post(documents::dismiss).layer(axum::extract::DefaultBodyLimit::max(documents::MAX_FIELDS_BODY)),
        )
        .route("/api/trash", get(documents::list_trash))
        .route(
            "/api/immich",
            get(immich::get)
                .put(immich::set)
                .delete(immich::remove)
                .layer(axum::extract::DefaultBodyLimit::max(immich::MAX_BODY)),
        )
        .route("/api/immich/retry", post(immich::retry))
        .route("/api/documents/{id}/immich", post(immich::send_anyway))
        .route("/api/imports", get(imports::status))
        .route(
            "/api/imports/immich",
            axum::routing::put(imports::set_immich).layer(axum::extract::DefaultBodyLimit::max(imports::MAX_BODY)),
        )
        .route("/api/imports/immich/library", post(imports::library))
        .route("/api/imports/suggestions", get(imports::suggestions))
        .route("/api/imports/suggestions/{id}/picture", get(imports::picture))
        .route("/api/imports/suggestions/{id}/accept", post(imports::accept))
        .route("/api/imports/suggestions/{id}/reject", post(imports::reject))
        .route("/api/trash/{id}", axum::routing::delete(documents::purge))
        .route(
            "/api/vehicles",
            get(vehicles::list).put(vehicles::set).layer(axum::extract::DefaultBodyLimit::max(vehicles::MAX_BODY)),
        )
        .route(
            "/api/documents/{id}/fields",
            axum::routing::put(documents::set_fields)
                .layer(axum::extract::DefaultBodyLimit::max(documents::MAX_FIELDS_BODY)),
        )
        .route(
            "/api/documents/{id}/area",
            axum::routing::put(documents::set_area)
                .layer(axum::extract::DefaultBodyLimit::max(documents::MAX_FIELDS_BODY)),
        )
        .route(
            "/api/areas",
            get(areas::list).put(areas::set).layer(axum::extract::DefaultBodyLimit::max(areas::MAX_AREAS_BODY)),
        )
        .route("/api/search", get(documents::search))
        .route(
            "/api/documents/{id}/important",
            axum::routing::put(documents::set_important)
                .layer(axum::extract::DefaultBodyLimit::max(documents::MAX_FIELDS_BODY)),
        )
        .route(
            "/api/export",
            post(documents::export).layer(axum::extract::DefaultBodyLimit::max(documents::MAX_FIELDS_BODY)),
        )
        .route("/api/updates", get(updates::get))
        .route("/api/updates/check", post(updates::check))
        .route("/api/updates/run", post(updates::run))
        .route("/api/intake/pair", post(intake::pair))
        .route("/api/intake/revoke", post(intake::revoke))
        .route("/api/intake/status", get(intake::status))
        .route(
            "/api/intake",
            post(intake::receive).layer(axum::extract::DefaultBodyLimit::max(intake::MAX_INTAKE_BODY)),
        )
        .layer(axum::extract::DefaultBodyLimit::max(documents::MAX_UPLOAD))
        .with_state(state)
}

async fn health(State(state): State<AppState>) -> Json<Value> {
    let schema = state.db.lock().expect("db lock").query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)).ok();
    Json(json!({ "ok": schema.is_some(), "version": env!("CARGO_PKG_VERSION"), "schema": schema }))
}

pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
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
    TooManyAttempts,
    Busy,
    NotFound,
    Conflict(&'static str),
    BadRequest(&'static str),
    /// The file is there but cannot be shown this way, e.g. an Office file LibreOffice fails on.
    Unprocessable(&'static str),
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
            ApiError::TooManyAttempts => (StatusCode::TOO_MANY_REQUESTS, "too many failed attempts, try again later"),
            ApiError::Busy => (StatusCode::SERVICE_UNAVAILABLE, "busy, try again"),
            ApiError::NotFound => (StatusCode::NOT_FOUND, "not found"),
            ApiError::Conflict(m) => (StatusCode::CONFLICT, m),
            ApiError::BadRequest(m) => (StatusCode::BAD_REQUEST, m),
            ApiError::Unprocessable(m) => (StatusCode::UNPROCESSABLE_ENTITY, m),
            ApiError::Internal(e) => {
                tracing::error!("{e:#}");
                (StatusCode::INTERNAL_SERVER_ERROR, "internal error")
            }
        };
        (status, Json(json!({ "error": msg }))).into_response()
    }
}
