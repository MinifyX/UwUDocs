//! UwUDocs server: HTTP API over an SQLite database in the data directory.

pub mod db;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use axum::{Json, Router, extract::State, routing::get};
use serde_json::{Value, json};

#[derive(Clone)]
pub struct AppState {
    pub db: Arc<Mutex<rusqlite::Connection>>,
}

impl AppState {
    pub fn open(data_dir: &std::path::Path) -> anyhow::Result<Self> {
        std::fs::create_dir_all(data_dir)?;
        let conn = db::open(&data_dir.join("uwudocs.sqlite3"))?;
        Ok(Self { db: Arc::new(Mutex::new(conn)) })
    }
}

pub fn app(state: AppState) -> Router {
    Router::new().route("/healthz", get(health)).with_state(state)
}

async fn health(State(state): State<AppState>) -> Json<Value> {
    let schema = state.db.lock().expect("db lock").query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)).ok();
    Json(json!({ "ok": schema.is_some(), "version": env!("CARGO_PKG_VERSION"), "schema": schema }))
}

pub fn data_dir() -> PathBuf {
    std::env::var_os("UWUDOCS_DATA_DIR").map_or_else(|| PathBuf::from("data"), PathBuf::from)
}
