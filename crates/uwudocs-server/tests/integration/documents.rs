use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode};
use serde_json::{Value, json};
use tower::ServiceExt;
use uwudocs_crypto::KdfParams;
use uwudocs_server::{AppState, app};

struct T {
    app: Router,
    _dir: tempfile::TempDir,
    data: std::path::PathBuf,
}

fn setup() -> T {
    let dir = tempfile::tempdir().unwrap();
    let mut st = AppState::open(dir.path()).unwrap();
    st.kdf = KdfParams::INSECURE_FAST;
    T { app: app(st), data: dir.path().to_owned(), _dir: dir }
}

async fn call(t: &T, req: Request<Body>) -> (StatusCode, Vec<u8>) {
    let res = t.app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    (status, to_bytes(res.into_body(), 1 << 24).await.unwrap().to_vec())
}

async fn post_json(t: &T, path: &str, body: Value) -> (StatusCode, Value) {
    let req =
        Request::post(path).header("content-type", "application/json").body(Body::from(body.to_string())).unwrap();
    let (s, b) = call(t, req).await;
    (s, serde_json::from_slice(&b).unwrap())
}

fn authed(method: &str, path: &str, token: &str) -> axum::http::request::Builder {
    Request::builder().method(method).uri(path).header("authorization", format!("Bearer {token}"))
}

const PW: &str = "correct horse battery";

#[tokio::test]
async fn upload_is_encrypted_on_disk_and_comes_back() {
    let t = setup();
    let (s, r) = post_json(&t, "/api/setup", json!({"name": "mini", "password": PW})).await;
    assert_eq!(s, StatusCode::OK);
    assert!(r["recovery_key"].as_str().unwrap().len() > 50);
    let (s, _) = post_json(&t, "/api/setup", json!({"name": "other", "password": PW})).await;
    assert_eq!(s, StatusCode::CONFLICT);

    let (s, _) = post_json(&t, "/api/login", json!({"name": "mini", "password": "wrong password!!"})).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let (s, _) = post_json(&t, "/api/login", json!({"name": "nobody", "password": PW})).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let (_, r) = post_json(&t, "/api/login", json!({"name": "mini", "password": PW})).await;
    let token = r["token"].as_str().unwrap().to_owned();

    let secret = b"Arztbericht: Befund unauffaellig".repeat(5000);
    let req = authed("POST", "/api/documents", &token)
        .header("x-filename", "Befund%20M%C3%BCller.pdf")
        .header("content-type", "application/pdf")
        .body(Body::from(secret.clone()))
        .unwrap();
    let (s, b) = call(&t, req).await;
    assert_eq!(s, StatusCode::OK);
    let id = serde_json::from_slice::<Value>(&b).unwrap()["id"].as_str().unwrap().to_owned();

    // Neither the file nor its name is readable on disk.
    let on_disk = std::fs::read(t.data.join("blobs").join(&id)).unwrap();
    assert!(!on_disk.windows(11).any(|w| w == b"Arztbericht"));
    let db = std::fs::read(t.data.join("uwudocs.sqlite3")).unwrap();
    assert!(!db.windows(6).any(|w| w == b"Befund"));

    let (_, b) = call(&t, authed("GET", "/api/documents", &token).body(Body::empty()).unwrap()).await;
    let list: Value = serde_json::from_slice(&b).unwrap();
    assert_eq!(list["documents"][0]["filename"], "Befund Müller.pdf");

    let (s, b) = call(&t, authed("GET", &format!("/api/documents/{id}"), &token).body(Body::empty()).unwrap()).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(b, secret);

    let (s, _) = call(&t, authed("GET", "/api/documents", "nope").body(Body::empty()).unwrap()).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let (s, _) = call(&t, authed("GET", "/api/documents/..%2Fx", &token).body(Body::empty()).unwrap()).await;
    assert_eq!(s, StatusCode::NOT_FOUND);

    let (s, _) = call(&t, authed("DELETE", &format!("/api/documents/{id}"), &token).body(Body::empty()).unwrap()).await;
    assert_eq!(s, StatusCode::OK);
    assert!(!t.data.join("blobs").join(&id).exists());
}

#[tokio::test]
async fn recovery_key_sets_new_password_and_keeps_documents() {
    let t = setup();
    let (_, r) = post_json(&t, "/api/setup", json!({"name": "mini", "password": PW})).await;
    let recovery = r["recovery_key"].as_str().unwrap().to_owned();
    let (_, r) = post_json(&t, "/api/login", json!({"name": "mini", "password": PW})).await;
    let old = r["token"].as_str().unwrap().to_owned();
    let req = authed("POST", "/api/documents", &old).header("x-filename", "a.txt").body(Body::from("hallo")).unwrap();
    call(&t, req).await;

    let (s, _) = post_json(
        &t,
        "/api/recover",
        json!({"name": "mini", "recovery_key": "AAAA-BBBB", "new_password": "a new password!"}),
    )
    .await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let (s, r) = post_json(
        &t,
        "/api/recover",
        json!({"name": "mini", "recovery_key": recovery, "new_password": "a new password!"}),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    let new = r["token"].as_str().unwrap().to_owned();

    let (s, _) = call(&t, authed("GET", "/api/documents", &old).body(Body::empty()).unwrap()).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED, "old sessions end");
    let (s, _) = post_json(&t, "/api/login", json!({"name": "mini", "password": PW})).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED, "old password no longer works");
    let (_, b) = call(&t, authed("GET", "/api/documents", &new).body(Body::empty()).unwrap()).await;
    let list: Value = serde_json::from_slice(&b).unwrap();
    assert_eq!(list["documents"][0]["filename"], "a.txt");
}
