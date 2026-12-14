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

#[tokio::test]
async fn serves_the_web_interface_with_its_policy() {
    let dir = tempfile::tempdir().unwrap();
    let web = tempfile::tempdir().unwrap();
    std::fs::write(web.path().join("index.html"), "<!doctype html>docs").unwrap();
    let mut state = AppState::open(dir.path()).unwrap();
    state.web_dir = Some(web.path().to_owned());
    let app = app(state);
    // Any path the API does not own gets the page, so a reload keeps working.
    for path in ["/", "/some/view"] {
        let res = app.clone().oneshot(Request::get(path).body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK, "{path}");
        assert!(res.headers()["content-security-policy"].to_str().unwrap().contains("frame-ancestors 'none'"));
        assert_eq!(&to_bytes(res.into_body(), 1 << 16).await.unwrap()[..], b"<!doctype html>docs");
    }
    let res = app.oneshot(Request::get("/healthz").body(Body::empty()).unwrap()).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
}
