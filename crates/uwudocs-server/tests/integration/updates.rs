//! Updates from the web interface: who may see and start them, and what reaches the helper.

use std::sync::Arc;

use axum::body::Body;
use axum::http::StatusCode;
use axum::{Json, Router, routing::get};
use serde_json::{Value, json};
use uwudocs_crypto::KdfParams;
use uwudocs_server::updates::Updates;
use uwudocs_server::{AppState, app};

use crate::documents::{PW, T, authed, call, post_json};

/// A stand-in for GitHub: `main` is two commits ahead.
async fn github() -> String {
    let compare = json!({"ahead_by": 2, "commits": [
        {"commit": {"message": "Erstes\n\nLang und breit"}}, {"commit": {"message": "Zweites"}},
    ]});
    let routes = Router::new()
        .route("/repos/MinifyX/UwUDocs/compare/{range}", get(move || async move { Json(compare) }))
        .route("/repos/MinifyX/UwUDocs/tags", get(|| async { Json(json!([{"name": "v0.1.0"}, {"name": "v99.0.0"}])) }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, routes).await });
    format!("http://{addr}")
}

async fn start(change: impl FnOnce(&mut Updates)) -> (T, String) {
    let dir = tempfile::tempdir().unwrap();
    let mut st = AppState::open(&dir.path().join("data")).unwrap();
    st.kdf = KdfParams::INSECURE_FAST;
    std::fs::create_dir(dir.path().join("host")).unwrap();
    let mut updates = Updates::default();
    updates.dir = dir.path().join("host");
    updates.api = github().await;
    updates.commit = Some("ca243e1d707cd2b8");
    updates.release = false;
    updates.check = true;
    change(&mut updates);
    st.updates = Arc::new(updates);
    let t = T { code: st.setup_code.clone(), app: app(st), data: dir.path().join("data"), _dir: dir };
    post_json(&t, "/api/setup", json!({"name": "mini", "password": PW, "setup_code": t.code})).await;
    let (_, r) = post_json(&t, "/api/login", json!({"name": "mini", "password": PW})).await;
    let token = r["token"].as_str().unwrap().to_owned();
    (t, token)
}

async fn ask(t: &T, token: &str, method: &str, path: &str, body: Value) -> (StatusCode, Value) {
    let req = authed(method, path, token)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let (status, body) = call(t, req).await;
    (status, serde_json::from_slice(&body).unwrap_or_default())
}

#[tokio::test]
async fn shows_what_is_new_and_starts_it_only_with_the_password() {
    let (t, token) = start(|_| ()).await;
    let job = t.data.parent().unwrap().join("host/job");

    let (s, r) = ask(&t, &token, "GET", "/api/updates", Value::Null).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!((&r["found"]["behind"], &r["helper"], &r["commit"]), (&json!(2), &json!(true), &json!("ca243e1")));
    assert_eq!(r["found"]["commits"], json!(["Zweites", "Erstes"]), "newest first, only the titles");
    assert_eq!(r["found"]["version"], Value::Null);

    let (s, r) = ask(&t, &token, "POST", "/api/updates/run", json!({"password": "wrong password"})).await;
    assert_eq!((s, &r["ok"]), (StatusCode::OK, &json!(false)));
    assert!(!job.exists());

    let (s, r) = ask(&t, &token, "POST", "/api/updates/run", json!({"password": PW})).await;
    assert_eq!((s, &r["ok"]), (StatusCode::OK, &json!(true)));
    assert!(std::fs::read_to_string(&job).unwrap().contains(" update edge "));
    let (_, r) = ask(&t, &token, "GET", "/api/updates", Value::Null).await;
    assert_eq!(r["job"]["state"], "waiting");

    let (s, _) = ask(&t, &token, "POST", "/api/updates/run", json!({"password": PW})).await;
    assert_eq!(s, StatusCode::CONFLICT, "one at a time");
}

#[tokio::test]
async fn a_release_follows_releases() {
    let (t, token) = start(|u| u.release = true).await;
    let (_, r) = ask(&t, &token, "GET", "/api/updates", Value::Null).await;
    assert_eq!(r["found"]["version"], "99.0.0");
    ask(&t, &token, "POST", "/api/updates/run", json!({"password": PW})).await;
    let job = std::fs::read_to_string(t.data.parent().unwrap().join("host/job")).unwrap();
    assert!(job.contains(" update latest "));
}

#[tokio::test]
async fn only_for_the_admin() {
    let (t, token) = start(|_| ()).await;
    let none = authed("GET", "/api/updates", "0000").body(Body::empty()).unwrap();
    assert_eq!(call(&t, none).await.0, StatusCode::UNAUTHORIZED);
    // There is only one way to an account yet, and it makes an admin.
    let db = rusqlite::Connection::open(t.data.join("uwudocs.sqlite3")).unwrap();
    db.execute("UPDATE users SET is_admin = 0", []).unwrap();
    for (method, path) in [("GET", "/api/updates"), ("POST", "/api/updates/check"), ("POST", "/api/updates/run")] {
        let (s, _) = ask(&t, &token, method, path, json!({"password": PW})).await;
        assert_eq!(s, StatusCode::NOT_FOUND, "{path}");
    }
    assert!(!t.data.parent().unwrap().join("host/job").exists());
}

#[tokio::test]
async fn without_helper_or_github_it_says_so() {
    let (t, token) = start(|u| {
        u.dir = "/nowhere".into();
        u.api = "http://127.0.0.1:1".into();
    })
    .await;
    let (s, r) = ask(&t, &token, "GET", "/api/updates", Value::Null).await;
    assert_eq!((s, &r["helper"]), (StatusCode::OK, &json!(false)));
    assert_eq!(r["found"]["error"], "GitHub ist nicht erreichbar.");
    assert!(r["command"].as_str().unwrap().ends_with("| sudo bash -s install"));
    let (s, _) = ask(&t, &token, "POST", "/api/updates/run", json!({"password": PW})).await;
    assert_eq!(s, StatusCode::CONFLICT);
}

#[tokio::test]
async fn github_is_left_alone_when_told_so() {
    let (t, token) = start(|u| u.check = false).await;
    let (_, r) = ask(&t, &token, "GET", "/api/updates", Value::Null).await;
    assert_eq!(r["found"], Value::Null);
}
