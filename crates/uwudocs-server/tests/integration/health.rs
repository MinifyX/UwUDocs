use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode};
use tower::ServiceExt;
use uwudocs_server::{AppState, app};

#[tokio::test]
async fn health_reports_schema() {
    let dir = tempfile::tempdir().unwrap();
    let state = AppState::open(dir.path()).unwrap();
    let res = app(state).oneshot(Request::get("/healthz").body(Body::empty()).unwrap()).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body: serde_json::Value = serde_json::from_slice(&to_bytes(res.into_body(), 1 << 16).await.unwrap()).unwrap();
    assert_eq!(body["ok"], true);
    assert!(body["schema"].as_i64().unwrap() >= 2);
}

#[test]
fn reopening_keeps_schema_and_refuses_newer() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("db");
    drop(uwudocs_server::db::open(&path).unwrap());
    drop(uwudocs_server::db::open(&path).unwrap());
    rusqlite::Connection::open(&path).unwrap().pragma_update(None, "user_version", 99).unwrap();
    assert!(uwudocs_server::db::open(&path).is_err());
}
