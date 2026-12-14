use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode};
use serde_json::{Value, json};
use tower::ServiceExt;
use uwudocs_crypto::KdfParams;
use uwudocs_crypto::transport::{ResponseKey, seal_request};
use uwudocs_server::sealed::{RequestHead, ResponseHead, frame, unframe};
use uwudocs_server::{AppState, app};

struct T {
    app: Router,
    code: String,
    _dir: tempfile::TempDir,
    data: std::path::PathBuf,
}

fn setup() -> T {
    let dir = tempfile::tempdir().unwrap();
    let mut st = AppState::open(dir.path()).unwrap();
    st.kdf = KdfParams::INSECURE_FAST;
    T { code: st.setup_code.clone(), app: app(st), data: dir.path().to_owned(), _dir: dir }
}

/// Sends `req` the way an app does: sealed to the server key through `/api/sealed`.
async fn call(t: &T, req: Request<Body>) -> (StatusCode, Vec<u8>) {
    let (wire, rk) = seal(t, req).await;
    let res = t.app.clone().oneshot(Request::post("/api/sealed").body(Body::from(wire)).unwrap()).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK, "sealed door");
    let sealed = to_bytes(res.into_body(), 1 << 26).await.unwrap();
    let plain = rk.open(&sealed).unwrap();
    let (head, body) = unframe(&plain).unwrap();
    let head: ResponseHead = serde_json::from_slice(head).unwrap();
    (StatusCode::from_u16(head.status).unwrap(), body.to_vec())
}

async fn seal(t: &T, req: Request<Body>) -> (Vec<u8>, ResponseKey) {
    let res = t.app.clone().oneshot(Request::get("/api/server-key").body(Body::empty()).unwrap()).await.unwrap();
    let v: Value = serde_json::from_slice(&to_bytes(res.into_body(), 1 << 16).await.unwrap()).unwrap();
    let pk: Vec<u8> = (0..32)
        .map(|i| u8::from_str_radix(&v["public_key"].as_str().unwrap()[2 * i..2 * i + 2], 16).unwrap())
        .collect();
    let (parts, body) = req.into_parts();
    let head = RequestHead {
        method: parts.method.to_string(),
        path: parts.uri.to_string(),
        headers: parts.headers.iter().map(|(n, v)| (n.to_string(), v.to_str().unwrap().to_owned())).collect(),
        ts: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64,
    };
    let body = to_bytes(body, 1 << 26).await.unwrap();
    seal_request(&pk, &frame(&serde_json::to_vec(&head).unwrap(), &body)).unwrap()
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
    let (s, _) = post_json(&t, "/api/setup", json!({"name": "mini", "password": PW, "setup_code": "wrong"})).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED, "setup needs the code from the log");
    let (s, r) = post_json(&t, "/api/setup", json!({"name": "mini", "password": PW, "setup_code": t.code})).await;
    assert_eq!(s, StatusCode::OK);
    assert!(r["recovery_key"].as_str().unwrap().len() > 50);
    let (s, _) = post_json(&t, "/api/setup", json!({"name": "other", "password": PW, "setup_code": t.code})).await;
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
    let (_, r) = post_json(&t, "/api/setup", json!({"name": "mini", "password": PW, "setup_code": t.code})).await;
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

#[tokio::test]
async fn api_is_only_reachable_sealed_and_once() {
    let t = setup();
    let res = t.app.clone().oneshot(Request::get("/api/documents").body(Body::empty()).unwrap()).await.unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND, "no plaintext API");

    let (wire, _) = seal(&t, Request::post("/api/login").body(Body::from("{}")).unwrap()).await;
    let send = |w: Vec<u8>| t.app.clone().oneshot(Request::post("/api/sealed").body(Body::from(w)).unwrap());
    assert_eq!(send(wire.clone()).await.unwrap().status(), StatusCode::OK);
    // The replay is refused inside the sealed reply, which only the original sender can open.
    let res = send(wire.clone()).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let sealed = to_bytes(res.into_body(), 1 << 16).await.unwrap();
    let (_, rk) = seal(&t, Request::get("/api/documents").body(Body::empty()).unwrap()).await;
    assert!(rk.open(&sealed).is_err(), "not readable by others");
    let mut flipped = wire;
    flipped[40] ^= 1;
    assert_eq!(send(flipped).await.unwrap().status(), StatusCode::BAD_REQUEST, "tampered");
}

#[tokio::test]
async fn repeated_wrong_passwords_lock_the_name() {
    let t = setup();
    post_json(&t, "/api/setup", json!({"name": "mini", "password": PW, "setup_code": t.code})).await;
    for _ in 0..5 {
        let (s, _) = post_json(&t, "/api/login", json!({"name": "mini", "password": "wrong password!!"})).await;
        assert_eq!(s, StatusCode::UNAUTHORIZED);
    }
    let (s, _) = post_json(&t, "/api/login", json!({"name": "mini", "password": PW})).await;
    assert_eq!(s, StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn replay_is_refused_for_the_sender() {
    let t = setup();
    let (wire, rk) = seal(&t, Request::post("/api/login").body(Body::from("{}")).unwrap()).await;
    let send = || t.app.clone().oneshot(Request::post("/api/sealed").body(Body::from(wire.clone())).unwrap());
    send().await.unwrap();
    let sealed = to_bytes(send().await.unwrap().into_body(), 1 << 16).await.unwrap();
    let plain = rk.open(&sealed).unwrap();
    let (head, _) = unframe(&plain).unwrap();
    assert_eq!(serde_json::from_slice::<ResponseHead>(head).unwrap().status, 400);
}
