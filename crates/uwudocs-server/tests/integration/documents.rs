use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode};
use serde_json::{Value, json};
use tower::ServiceExt;
use uwudocs_crypto::KdfParams;
use uwudocs_crypto::transport::{ResponseKey, seal_request};
use uwudocs_server::sealed::{RequestHead, ResponseHead, frame, unframe};
use uwudocs_server::{AppState, app};

pub(crate) struct T {
    pub(crate) app: Router,
    pub(crate) code: String,
    pub(crate) _dir: tempfile::TempDir,
    pub(crate) data: std::path::PathBuf,
}

/// Stand-ins for the OCR programs: each swallows its input and prints a fixed text.
pub(crate) fn fake_program(dir: &std::path::Path, name: &str, output: &str) -> String {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join(name);
    std::fs::write(&path, format!("#!/bin/sh\ncat >/dev/null\nprintf '%s' '{output}'\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path.to_str().unwrap().to_owned()
}

const SCANNED: &str = "Praxis Dr. med. Erika Musterfrau\nRechnungsdatum: 03.11.2026\nPrivatrechnung nach GOÄ\nGesamtbetrag: 87,12 €\nZahlbar bis: 03.12.2026";

fn setup() -> T {
    setup_with("")
}

/// `layer`: what the stand-in pdftotext prints (pages ended by form feeds, like the real one).
fn setup_with(layer: &str) -> T {
    setup_drawing(layer, None)
}

/// With a stand-in pdftoppm that draws every page as the picture in the file `page`.
fn setup_drawing(layer: &str, page: Option<&std::path::Path>) -> T {
    let dir = tempfile::tempdir().unwrap();
    let mut st = AppState::open(&dir.path().join("data")).unwrap();
    st.kdf = KdfParams::INSECURE_FAST;
    let bin = dir.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let pdftoppm = fake_program(&bin, "pdftoppm", "PNG");
    if let Some(page) = page {
        std::fs::write(&pdftoppm, format!("#!/bin/sh\ncat >/dev/null\ncat '{}'\n", page.display())).unwrap();
    }
    let mut ex = uwudocs_server::extract::Extractor::with_programs(
        &fake_program(&bin, "tesseract", SCANNED),
        &fake_program(&bin, "pdftotext", layer),
        &pdftoppm,
    );
    // PDF changes run in the real server binary, as in production.
    ex.pdftool = env!("CARGO_BIN_EXE_uwudocs-server").into();
    st.extractor = std::sync::Arc::new(ex);
    T { code: st.setup_code.clone(), app: app(st), data: dir.path().join("data"), _dir: dir }
}

/// With stand-ins for pdftoppm and tesseract that are these shell scripts.
fn setup_programs(layer: &str, pdftoppm: &str, tesseract: &str) -> T {
    let t = setup_drawing(layer, Some(std::path::Path::new("/dev/null")));
    for (name, script) in [("pdftoppm", pdftoppm), ("tesseract", tesseract)] {
        std::fs::write(t._dir.path().join("bin").join(name), format!("#!/bin/sh\n{script}")).unwrap();
    }
    t
}

/// Sends `req` the way an app does: sealed to the server key through `/api/sealed`.
pub(crate) async fn call(t: &T, req: Request<Body>) -> (StatusCode, Vec<u8>) {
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

pub(crate) async fn post_json(t: &T, path: &str, body: Value) -> (StatusCode, Value) {
    let req =
        Request::post(path).header("content-type", "application/json").body(Body::from(body.to_string())).unwrap();
    let (s, b) = call(t, req).await;
    (s, serde_json::from_slice(&b).unwrap())
}

pub(crate) fn authed(method: &str, path: &str, token: &str) -> axum::http::request::Builder {
    Request::builder().method(method).uri(path).header("authorization", format!("Bearer {token}"))
}

pub(crate) const PW: &str = "correct horse battery";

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

    // Deleting puts it into the bin, from where it comes back or goes for good.
    let get = |path: String| authed("GET", &path, &token).body(Body::empty()).unwrap();
    let (s, _) = call(&t, authed("DELETE", &format!("/api/documents/{id}"), &token).body(Body::empty()).unwrap()).await;
    assert_eq!(s, StatusCode::OK);
    let (_, b) = call(&t, get("/api/documents".into())).await;
    assert_eq!(serde_json::from_slice::<Value>(&b).unwrap()["documents"].as_array().unwrap().len(), 0);
    let (_, b) = call(&t, get("/api/trash".into())).await;
    assert_eq!(serde_json::from_slice::<Value>(&b).unwrap()["documents"][0]["id"], id.as_str());
    let restore = authed("POST", &format!("/api/documents/{id}/restore"), &token).body(Body::empty()).unwrap();
    assert_eq!(call(&t, restore).await.0, StatusCode::OK);
    let (_, b) = call(&t, get("/api/documents".into())).await;
    assert_eq!(serde_json::from_slice::<Value>(&b).unwrap()["documents"].as_array().unwrap().len(), 1);
    let purge = authed("DELETE", &format!("/api/trash/{id}"), &token).body(Body::empty()).unwrap();
    assert_eq!(call(&t, purge).await.0, StatusCode::CONFLICT, "only from the bin");
    call(&t, authed("DELETE", &format!("/api/documents/{id}"), &token).body(Body::empty()).unwrap()).await;
    let purge = authed("DELETE", &format!("/api/trash/{id}"), &token).body(Body::empty()).unwrap();
    assert_eq!(call(&t, purge).await.0, StatusCode::OK);
    assert!(!t.data.join("blobs").join(&id).exists());
}

/// A real PDF with one page per text.
fn pdf(texts: &[&str]) -> Vec<u8> {
    use lopdf::{Document, Object, Stream, dictionary};
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let kids: Vec<Object> = texts
        .iter()
        .map(|t| {
            let c = doc.add_object(Stream::new(dictionary! {}, format!("BT ({t}) Tj ET").into_bytes()));
            doc.add_object(dictionary! {"Type" => "Page", "Parent" => pages_id, "Contents" => c}).into()
        })
        .collect();
    let count = i64::try_from(kids.len()).unwrap();
    let mediabox = vec![0.into(), 0.into(), 595.into(), 842.into()];
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {"Type" => "Pages", "Kids" => kids, "Count" => count, "MediaBox" => mediabox}),
    );
    let catalog = doc.add_object(dictionary! {"Type" => "Catalog", "Pages" => pages_id});
    doc.trailer.set("Root", catalog);
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    out
}

async fn list(t: &T, token: &str, path: &str) -> Vec<Value> {
    let (_, b) = call(t, authed("GET", path, token).body(Body::empty()).unwrap()).await;
    serde_json::from_slice::<Value>(&b).unwrap()["documents"].as_array().unwrap().clone()
}

#[tokio::test]
async fn a_pile_is_split_into_its_letters_and_back() {
    let a = "Beispiel GmbH · Musterweg 1 · 12345 Musterstadt\nRechnung\nDatum: 03.11.2026\nSehr geehrte Damen und Herren,\nanbei die Rechnung.\nMit freundlichen Grüßen";
    let b = "Muster Versicherung AG · Postfach 1 · 54321 Beispielstadt\nBeitragsmitteilung\nDatum: 12.12.2026\nSehr geehrter Herr Muster,\nIhr Beitrag ändert sich ab Januar.";
    let t = setup_with(&format!("{a}\x0c{b}\x0c").replace("\\n", "\n"));
    post_json(&t, "/api/setup", json!({"name": "mini", "password": PW, "setup_code": t.code})).await;
    let (_, r) = post_json(&t, "/api/login", json!({"name": "mini", "password": PW})).await;
    let token = r["token"].as_str().unwrap().to_owned();
    let req = authed("POST", "/api/documents", &token)
        .header("x-filename", "Stapel.pdf")
        .header("content-type", "application/pdf")
        .body(Body::from(pdf(&["A", "B"])))
        .unwrap();
    let (_, body) = call(&t, req).await;
    let pile = serde_json::from_slice::<Value>(&body).unwrap()["id"].as_str().unwrap().to_owned();
    processed(&t, &token, &pile).await;
    let mut docs = Vec::new();
    for _ in 0..3000 {
        docs = list(&t, &token, "/api/documents").await;
        if docs.len() == 2 && docs.iter().all(|d| d["status"] != "pending") {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let mut names: Vec<&str> = docs.iter().map(|d| d["filename"].as_str().unwrap()).collect();
    names.sort_unstable();
    assert_eq!(names, ["Stapel (Teil 1 von 2).pdf", "Stapel (Teil 2 von 2).pdf"]);
    assert!(docs.iter().all(|d| d["split_from"] == pile.as_str()));
    // (Blank pages are left out: see `pages::split_points`; the stand-in OCR reads text on any.)
    let part = docs[0]["id"].as_str().unwrap();
    let (_, file) =
        call(&t, authed("GET", &format!("/api/documents/{part}"), &token).body(Body::empty()).unwrap()).await;
    assert_eq!(lopdf::Document::load_mem(&file).unwrap().get_pages().len(), 1);
    assert_eq!(list(&t, &token, "/api/trash").await[0]["id"], pile.as_str());
    // Undo from a part: the pile comes back, the parts go to the bin.
    let undo = authed("POST", &format!("/api/documents/{part}/undo"), &token).body(Body::empty()).unwrap();
    assert_eq!(call(&t, undo).await.0, StatusCode::OK);
    let docs = list(&t, &token, "/api/documents").await;
    assert_eq!(docs.len(), 1);
    assert_eq!(docs[0]["id"], pile.as_str());
    assert_eq!(list(&t, &token, "/api/trash").await.len(), 2);
}

#[tokio::test]
async fn an_unsure_cut_is_asked_and_split_by_hand() {
    // The second page only may begin another document (another date, nothing else): a question.
    let a = "Beispiel GmbH\nRechnung\nDatum: 14.09.2026\nVielen Dank für Ihren Auftrag und die gute Zusammenarbeit.";
    let b = "Anlage\nDatum: 01.06.2026\nÜbersicht der Leistungen im Abrechnungszeitraum mit allen Positionen.";
    let t = setup_with(&format!("{a}\x0c{b}\x0c").replace("\\n", "\n"));
    post_json(&t, "/api/setup", json!({"name": "mini", "password": PW, "setup_code": t.code})).await;
    let (_, r) = post_json(&t, "/api/login", json!({"name": "mini", "password": PW})).await;
    let token = r["token"].as_str().unwrap().to_owned();
    let req = authed("POST", "/api/documents", &token)
        .header("x-filename", "Scan.pdf")
        .header("content-type", "application/pdf")
        .body(Body::from(pdf(&["A", "B"])))
        .unwrap();
    let (_, body) = call(&t, req).await;
    let id = serde_json::from_slice::<Value>(&body).unwrap()["id"].as_str().unwrap().to_owned();
    processed(&t, &token, &id).await;
    let docs = list(&t, &token, "/api/documents").await;
    assert_eq!(docs.len(), 1, "an unsure cut is not split without asking");
    assert_eq!(docs[0]["split_at"], json!([2]));
    // Pages outside the PDF are refused.
    let bad = authed("POST", &format!("/api/documents/{id}/split"), &token)
        .header("content-type", "application/json")
        .body(Body::from(r#"{"at":[1]}"#))
        .unwrap();
    assert_eq!(call(&t, bad).await.0, StatusCode::BAD_REQUEST);
    // "One document" is kept; splitting by hand still works.
    let no = authed("POST", &format!("/api/documents/{id}/dismiss"), &token)
        .header("content-type", "application/json")
        .body(Body::from(r#"{"what":"split"}"#))
        .unwrap();
    assert_eq!(call(&t, no).await.0, StatusCode::OK);
    assert_eq!(list(&t, &token, "/api/documents").await[0]["split_at"], json!([]));
    let cut = authed("POST", &format!("/api/documents/{id}/split"), &token)
        .header("content-type", "application/json")
        .body(Body::from(r#"{"at":[2]}"#))
        .unwrap();
    let (status, body) = call(&t, cut).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(serde_json::from_slice::<Value>(&body).unwrap()["ids"].as_array().unwrap().len(), 2);
    assert_eq!(list(&t, &token, "/api/trash").await[0]["id"], id.as_str());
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

/// Waits until the document has been processed (no fixed sleep: polls the real status).
async fn processed(t: &T, token: &str, id: &str) -> Value {
    for _ in 0..3000 {
        let (_, b) =
            call(t, authed("GET", &format!("/api/documents/{id}/details"), token).body(Body::empty()).unwrap()).await;
        let v: Value = serde_json::from_slice(&b).unwrap();
        if v["status"] != "pending" {
            return v;
        }
        tokio::task::yield_now().await;
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("document {id} was never processed");
}

#[tokio::test]
async fn scanned_pdf_is_read_recognised_searchable_and_correctable() {
    let t = setup();
    post_json(&t, "/api/setup", json!({"name": "mini", "password": PW, "setup_code": t.code})).await;
    let (_, r) = post_json(&t, "/api/login", json!({"name": "mini", "password": PW})).await;
    let token = r["token"].as_str().unwrap().to_owned();
    let req = authed("POST", "/api/documents", &token)
        .header("x-filename", "scan.pdf")
        .header("content-type", "application/pdf")
        .body(Body::from("%PDF-1.4 scanned"))
        .unwrap();
    let (_, b) = call(&t, req).await;
    let id = serde_json::from_slice::<Value>(&b).unwrap()["id"].as_str().unwrap().to_owned();

    let d = processed(&t, &token, &id).await;
    assert_eq!(d["status"], "done");
    assert_eq!(d["fields"]["kind"], "medical_invoice");
    assert_eq!(d["fields"]["total_cents"], 8712);
    assert_eq!(d["fields"]["due"], "2026-12-03");
    assert!(d["text"].as_str().unwrap().contains("Musterfrau"));
    let db = std::fs::read(t.data.join("uwudocs.sqlite3")).unwrap();
    assert!(!db.windows(10).any(|w| w == b"Musterfrau"), "text is stored sealed");

    let (_, b) = call(&t, authed("GET", "/api/search?q=musterfrau%20GOAE", &token).body(Body::empty()).unwrap()).await;
    assert_eq!(serde_json::from_slice::<Value>(&b).unwrap()["documents"][0]["id"], id.as_str());
    let (_, b) = call(&t, authed("GET", "/api/search?q=zahnarzt", &token).body(Body::empty()).unwrap()).await;
    assert_eq!(serde_json::from_slice::<Value>(&b).unwrap()["documents"].as_array().unwrap().len(), 0);
    // art:arztrechnung betrag:>80 "Gesamtbetrag: {Betrag}"
    let q = "art%3Aarztrechnung%20betrag%3A%3E80%20%22Gesamtbetrag%3A%20%7BBetrag%7D%22";
    let (_, b) = call(&t, authed("GET", &format!("/api/search?q={q}"), &token).body(Body::empty()).unwrap()).await;
    assert_eq!(serde_json::from_slice::<Value>(&b).unwrap()["documents"][0]["match"], "Gesamtbetrag: 87,12 €");

    let fix = json!({"kind": "medical_invoice", "title": "Blutbild", "total_cents": 9000});
    let req = authed("PUT", &format!("/api/documents/{id}/fields"), &token)
        .header("content-type", "application/json")
        .body(Body::from(fix.to_string()))
        .unwrap();
    assert_eq!(call(&t, req).await.0, StatusCode::OK);
    let d = processed(&t, &token, &id).await;
    assert_eq!(d["fields"]["title"], "Blutbild");
    assert_eq!(d["edited"], true);
    assert!(d["text"].as_str().unwrap().contains("Musterfrau"), "text stays");
}

#[tokio::test]
async fn unknown_binary_is_marked_unreadable() {
    let t = setup();
    post_json(&t, "/api/setup", json!({"name": "mini", "password": PW, "setup_code": t.code})).await;
    let (_, r) = post_json(&t, "/api/login", json!({"name": "mini", "password": PW})).await;
    let token = r["token"].as_str().unwrap().to_owned();
    let req = authed("POST", "/api/documents", &token)
        .header("x-filename", "x.bin")
        .body(Body::from(vec![0u8, 159, 146, 150]))
        .unwrap();
    let (_, b) = call(&t, req).await;
    let id = serde_json::from_slice::<Value>(&b).unwrap()["id"].as_str().unwrap().to_owned();
    assert_eq!(processed(&t, &token, &id).await["status"], "unreadable");
}

async fn login_from(t: &T, ip: &str, password: &str) -> u16 {
    let req = Request::post("/api/login")
        .header("content-type", "application/json")
        .body(Body::from(json!({"name": "mini", "password": password}).to_string()))
        .unwrap();
    let (wire, rk) = seal(t, req).await;
    let mut outer = Request::post("/api/sealed").body(Body::from(wire)).unwrap();
    let addr: std::net::SocketAddr = format!("{ip}:40000").parse().unwrap();
    outer.extensions_mut().insert(axum::extract::ConnectInfo(addr));
    let res = t.app.clone().oneshot(outer).await.unwrap();
    let plain = rk.open(&to_bytes(res.into_body(), 1 << 16).await.unwrap()).unwrap();
    serde_json::from_slice::<ResponseHead>(unframe(&plain).unwrap().0).unwrap().status
}

#[tokio::test]
async fn guessing_from_one_address_does_not_lock_out_the_owner() {
    let t = setup();
    post_json(&t, "/api/setup", json!({"name": "mini", "password": PW, "setup_code": t.code})).await;
    for _ in 0..5 {
        assert_eq!(login_from(&t, "198.51.100.7", "wrong password!!").await, 401);
    }
    assert_eq!(login_from(&t, "198.51.100.7", PW).await, 429, "the guessing address is locked");
    assert_eq!(login_from(&t, "203.0.113.5", PW).await, 200, "the owner elsewhere is not");
}

pub(crate) async fn put_json(t: &T, path: &str, token: &str, body: Value) -> StatusCode {
    let req = authed("PUT", path, token).header("content-type", "application/json").body(Body::from(body.to_string()));
    call(t, req.unwrap()).await.0
}

#[tokio::test]
async fn empty_files_are_refused() {
    let t = setup();
    post_json(&t, "/api/setup", json!({"name": "mini", "password": PW, "setup_code": t.code})).await;
    let (_, r) = post_json(&t, "/api/login", json!({"name": "mini", "password": PW})).await;
    let token = r["token"].as_str().unwrap().to_owned();
    let req = authed("POST", "/api/documents", &token).header("x-filename", "scan.pdf").body(Body::empty()).unwrap();
    assert_eq!(call(&t, req).await.0, StatusCode::BAD_REQUEST);
    let (_, b) = call(&t, authed("GET", "/api/documents", &token).body(Body::empty()).unwrap()).await;
    assert!(!String::from_utf8_lossy(&b).contains("scan.pdf"));
}

async fn upload_scan(t: &T, token: &str) -> String {
    let req = authed("POST", "/api/documents", token)
        .header("x-filename", "scan.pdf")
        .header("content-type", "application/pdf")
        .body(Body::from("%PDF-1.4 scanned"))
        .unwrap();
    let id = serde_json::from_slice::<Value>(&call(t, req).await.1).unwrap()["id"].as_str().unwrap().to_owned();
    processed(t, token, &id).await;
    id
}

/// Waits until the list shows `id` in exactly the areas in `area` (comma-separated; sorting runs
/// in the background).
async fn area_of(t: &T, token: &str, id: &str, area: &str) {
    let want: Vec<&str> = area.split(',').filter(|a| !a.is_empty()).collect();
    for _ in 0..3000 {
        let (_, b) = call(t, authed("GET", "/api/documents", token).body(Body::empty()).unwrap()).await;
        let v: Value = serde_json::from_slice(&b).unwrap();
        if v["documents"].as_array().unwrap().iter().any(|d| d["id"] == id && d["areas"] == json!(want)) {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("document {id} never landed in {area}");
}

#[tokio::test]
async fn documents_learn_their_area_from_hand_sorted_ones() {
    let t = setup();
    post_json(&t, "/api/setup", json!({"name": "mini", "password": PW, "setup_code": t.code})).await;
    let (_, r) = post_json(&t, "/api/login", json!({"name": "mini", "password": PW})).await;
    let token = r["token"].as_str().unwrap().to_owned();
    let areas = json!({"areas": [{"id": "privat", "name": "Privat"}, {"id": "firma", "name": "Firma", "words": []}]});
    assert_eq!(put_json(&t, "/api/areas", &token, areas).await, StatusCode::OK);
    let (_, b) = call(&t, authed("GET", "/api/areas", &token).body(Body::empty()).unwrap()).await;
    assert_eq!(serde_json::from_slice::<Value>(&b).unwrap()["areas"][1]["name"], "Firma");
    let bad = json!({"areas": [{"id": "a", "name": "A"}, {"id": "a", "name": "B"}]});
    assert_eq!(put_json(&t, "/api/areas", &token, bad).await, StatusCode::BAD_REQUEST);

    let first = upload_scan(&t, &token).await;
    let path = format!("/api/documents/{first}/area");
    assert_eq!(put_json(&t, &path, &token, json!({"areas": ["nope"]})).await, StatusCode::BAD_REQUEST);
    assert_eq!(put_json(&t, &path, &token, json!({"areas": ["firma"]})).await, StatusCode::OK);
    // Same sender and text as the hand-sorted one.
    let second = upload_scan(&t, &token).await;
    area_of(&t, &token, &second, "firma").await;
    // A correction to the fields keeps the area.
    let fix = json!({"kind": "invoice", "title": "Server"});
    assert_eq!(put_json(&t, &format!("/api/documents/{first}/fields"), &token, fix).await, StatusCode::OK);
    area_of(&t, &token, &first, "firma").await;
    // Several areas, or none, by hand; automatic sorting leaves both alone.
    assert_eq!(put_json(&t, &path, &token, json!({"areas": ["privat", "firma"]})).await, StatusCode::OK);
    area_of(&t, &token, &first, "firma,privat").await;
    assert_eq!(put_json(&t, &path, &token, json!({"areas": []})).await, StatusCode::OK);
    assert_eq!(
        put_json(&t, &format!("/api/documents/{second}/area"), &token, json!({"areas": null})).await,
        StatusCode::OK
    );
    area_of(&t, &token, &first, "").await;
}

#[tokio::test]
async fn the_same_scan_twice_is_shown_as_related() {
    let t = setup();
    post_json(&t, "/api/setup", json!({"name": "mini", "password": PW, "setup_code": t.code})).await;
    let (_, r) = post_json(&t, "/api/login", json!({"name": "mini", "password": PW})).await;
    let token = r["token"].as_str().unwrap().to_owned();
    let first = upload_scan(&t, &token).await;
    let second = upload_scan(&t, &token).await;
    let (s, b) =
        call(&t, authed("GET", &format!("/api/documents/{first}/related"), &token).body(Body::empty()).unwrap()).await;
    assert_eq!(s, StatusCode::OK);
    let v: Value = serde_json::from_slice(&b).unwrap();
    assert_eq!(v["related"][0]["id"], second.as_str());
    assert_eq!(v["related"][0]["reason"], "vermutlich doppelt abgelegt");
    assert_eq!(v["related"].as_array().unwrap().len(), 1, "not itself");
}

#[tokio::test]
async fn login_survives_a_restart_until_logout() {
    let mut t = setup();
    post_json(&t, "/api/setup", json!({"name": "mini", "password": PW, "setup_code": t.code})).await;
    let (_, r) = post_json(&t, "/api/login", json!({"name": "mini", "password": PW})).await;
    let token = r["token"].as_str().unwrap().to_owned();
    let req = authed("POST", "/api/documents", &token).header("x-filename", "a.txt").body(Body::from("hallo")).unwrap();
    call(&t, req).await;
    let db = std::fs::read(t.data.join("uwudocs.sqlite3")).unwrap();
    assert!(!db.windows(token.len()).any(|w| w == token.as_bytes()), "the token itself is not stored");

    t.app = app(AppState::open(&t.data).unwrap());
    let (s, b) = call(&t, authed("GET", "/api/documents", &token).body(Body::empty()).unwrap()).await;
    assert_eq!(s, StatusCode::OK, "still logged in after a restart");
    assert_eq!(serde_json::from_slice::<Value>(&b).unwrap()["documents"][0]["filename"], "a.txt");
    let (s, _) = call(&t, authed("GET", "/api/documents", &token[..63]).body(Body::empty()).unwrap()).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);

    let (s, _) = call(&t, authed("POST", "/api/logout", &token).body(Body::empty()).unwrap()).await;
    assert_eq!(s, StatusCode::OK);
    t.app = app(AppState::open(&t.data).unwrap());
    let (s, _) = call(&t, authed("GET", "/api/documents", &token).body(Body::empty()).unwrap()).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED, "logout ends the kept login too");
}

#[tokio::test]
async fn every_waiting_document_is_read_and_a_lost_file_is_given_up() {
    let t = setup();
    post_json(&t, "/api/setup", json!({"name": "mini", "password": PW, "setup_code": t.code})).await;
    let (_, r) = post_json(&t, "/api/login", json!({"name": "mini", "password": PW})).await;
    let token = r["token"].as_str().unwrap().to_owned();
    // More uploads than processing slots: none is left behind.
    let mut ids = Vec::new();
    for _ in 0..5 {
        let req = authed("POST", "/api/documents", &token)
            .header("x-filename", "scan.pdf")
            .body(Body::from("%PDF-1.4 scanned"))
            .unwrap();
        ids.push(serde_json::from_slice::<Value>(&call(&t, req).await.1).unwrap()["id"].as_str().unwrap().to_owned());
    }
    for id in &ids {
        assert_eq!(processed(&t, &token, id).await["status"], "done");
    }
    // Left pending (restart), one of them without its file (restore): the next login settles both.
    let db = rusqlite::Connection::open(t.data.join("uwudocs.sqlite3")).unwrap();
    db.execute("UPDATE documents SET status = 'pending', extracted = NULL WHERE id IN (?1, ?2)", [&ids[0], &ids[1]])
        .unwrap();
    std::fs::remove_file(t.data.join("blobs").join(&ids[0])).unwrap();
    let (_, r) = post_json(&t, "/api/login", json!({"name": "mini", "password": PW})).await;
    let token = r["token"].as_str().unwrap().to_owned();
    assert_eq!(processed(&t, &token, &ids[0]).await["status"], "unreadable");
    assert_eq!(processed(&t, &token, &ids[1]).await["status"], "done");
}

#[tokio::test]
async fn documents_of_a_removed_area_are_sorted_again() {
    let t = setup();
    post_json(&t, "/api/setup", json!({"name": "mini", "password": PW, "setup_code": t.code})).await;
    let (_, r) = post_json(&t, "/api/login", json!({"name": "mini", "password": PW})).await;
    let token = r["token"].as_str().unwrap().to_owned();
    let areas = json!({"areas": [{"id": "privat", "name": "Privat"}, {"id": "twitch", "name": "Twitch"}]});
    assert_eq!(put_json(&t, "/api/areas", &token, areas).await, StatusCode::OK);
    let id = upload_scan(&t, &token).await;
    assert_eq!(
        put_json(&t, &format!("/api/documents/{id}/area"), &token, json!({"areas": ["twitch"]})).await,
        StatusCode::OK
    );
    let areas = json!({"areas": [{"id": "privat", "name": "Privat", "words": ["Musterfrau"]}]});
    assert_eq!(put_json(&t, "/api/areas", &token, areas).await, StatusCode::OK);
    area_of(&t, &token, &id, "privat").await;
    let (_, b) = call(&t, authed("GET", "/api/documents", &token).body(Body::empty()).unwrap()).await;
    assert_eq!(serde_json::from_slice::<Value>(&b).unwrap()["documents"][0]["area_by_hand"], false);
}

async fn upload_file(t: &T, token: &str, name: &str, ty: &str, body: Vec<u8>) -> String {
    let req = authed("POST", "/api/documents", token)
        .header("x-filename", name)
        .header("content-type", ty)
        .body(Body::from(body))
        .unwrap();
    serde_json::from_slice::<Value>(&call(t, req).await.1).unwrap()["id"].as_str().unwrap().to_owned()
}

#[tokio::test]
async fn important_papers_and_the_page_a_search_hits() {
    let first = "Geburtsurkunde\nStandesamt Musterstadt\nName des Kindes: Erika Musterfrau\nGeburtsort: Musterstadt";
    let second = "Hinweise zur Urkunde\nDiese Abschrift wird unter der Registernummer 4711 im Register geführt.";
    let t = setup_with(&format!("{first}\x0c{second}\x0c"));
    post_json(&t, "/api/setup", json!({"name": "mini", "password": PW, "setup_code": t.code})).await;
    let (_, r) = post_json(&t, "/api/login", json!({"name": "mini", "password": PW})).await;
    let token = r["token"].as_str().unwrap().to_owned();
    let id = upload_file(&t, &token, "Urkunde.pdf", "application/pdf", pdf(&["A", "B"])).await;
    processed(&t, &token, &id).await;
    let doc = |docs: Vec<Value>| docs.into_iter().find(|d| d["id"] == id.as_str()).unwrap();
    assert_eq!(doc(list(&t, &token, "/api/documents").await)["important"], true, "found by its text");

    let found = list(&t, &token, "/api/search?q=registernummer").await;
    assert_eq!(found[0]["page"], 2);
    let found = list(&t, &token, "/api/search?q=Urkunde.pdf").await;
    assert_eq!(found[0]["id"], id.as_str());
    assert!(found[0].get("page").is_none(), "only the name matched");

    let path = format!("/api/documents/{id}/important");
    assert_eq!(put_json(&t, &path, &token, json!({"important": false})).await, StatusCode::OK);
    assert_eq!(doc(list(&t, &token, "/api/documents").await)["important"], false, "the hand wins");
    assert_eq!(put_json(&t, &path, &token, json!({"important": "ja"})).await, StatusCode::UNPROCESSABLE_ENTITY);
    let other = format!("/api/documents/{}/important", "0".repeat(64));
    assert_eq!(put_json(&t, &other, &token, json!({"important": true})).await, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn export_puts_pdfs_and_pictures_into_one_pdf() {
    let t = setup();
    post_json(&t, "/api/setup", json!({"name": "mini", "password": PW, "setup_code": t.code})).await;
    let (_, r) = post_json(&t, "/api/login", json!({"name": "mini", "password": PW})).await;
    let token = r["token"].as_str().unwrap().to_owned();
    let a = upload_file(&t, &token, "a.pdf", "application/pdf", pdf(&["A", "B"])).await;
    let b = upload_file(&t, &token, "b.pdf", "application/pdf", pdf(&["C"])).await;
    let jpeg = uwudocs_server::picture::Rgb { w: 4, h: 6, px: vec![200; 72] }.jpeg().unwrap();
    let c = upload_file(&t, &token, "c.jpg", "image/jpeg", jpeg).await;
    let note = upload_file(&t, &token, "notiz.txt", "text/plain", b"nur Text".to_vec()).await;
    let stranger = "f".repeat(64);
    let export = |ids: Value| {
        authed("POST", "/api/export", &token)
            .header("content-type", "application/json")
            .body(Body::from(json!({ "ids": ids }).to_string()))
            .unwrap()
    };

    let (wire, rk) = seal(&t, export(json!([a, note, b, stranger, c]))).await;
    let res = t.app.clone().oneshot(Request::post("/api/sealed").body(Body::from(wire)).unwrap()).await.unwrap();
    let plain = rk.open(&to_bytes(res.into_body(), 1 << 26).await.unwrap()).unwrap();
    let (head, body) = unframe(&plain).unwrap();
    let head: ResponseHead = serde_json::from_slice(head).unwrap();
    assert_eq!(head.status, 200);
    assert_eq!(head.headers["content-type"], "application/pdf");
    assert_eq!(head.headers["x-skipped"], "2", "the text file and the id that is not mine");
    assert_eq!(lopdf::Document::load_mem(body).unwrap().get_pages().len(), 4, "2 + 1 pages and the picture");

    assert_eq!(call(&t, export(json!([stranger]))).await.0, StatusCode::NOT_FOUND);
    call(&t, authed("DELETE", &format!("/api/documents/{b}"), &token).body(Body::empty()).unwrap()).await;
    assert_eq!(call(&t, export(json!([b]))).await.0, StatusCode::NOT_FOUND, "nothing from the bin");
    assert_eq!(call(&t, export(json!([]))).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(call(&t, export(json!(vec![a.clone(); 201]))).await.0, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn the_list_reads_in_batches_and_misses_none() {
    let t = setup();
    post_json(&t, "/api/setup", json!({"name": "mini", "password": PW, "setup_code": t.code})).await;
    let (_, r) = post_json(&t, "/api/login", json!({"name": "mini", "password": PW})).await;
    let token = r["token"].as_str().unwrap().to_owned();
    // More than one batch, most with the same created_at: ties must not be lost between batches.
    for i in 0..70 {
        let req = authed("POST", "/api/documents", &token)
            .header("x-filename", format!("n{i}.txt"))
            .header("x-created-at", "1700000000")
            .body(Body::from(format!("note {i}")))
            .unwrap();
        assert_eq!(call(&t, req).await.0, StatusCode::OK);
    }
    let docs = list(&t, &token, "/api/documents").await;
    let ids: std::collections::HashSet<_> = docs.iter().map(|d| d["id"].as_str().unwrap().to_owned()).collect();
    assert_eq!((docs.len(), ids.len()), (70, 70));
}

#[tokio::test]
async fn papers_of_one_purchase_count_once_and_can_be_put_together() {
    let t = setup();
    post_json(&t, "/api/setup", json!({"name": "mini", "password": PW, "setup_code": t.code})).await;
    let (_, r) = post_json(&t, "/api/login", json!({"name": "mini", "password": PW})).await;
    let token = r["token"].as_str().unwrap().to_owned();
    let bill = "Beispiel Software GmbH\nRechnung\nRechnungsnummer: AB12CD-0007\nDatum: 03.11.2026\nPro-Abo November\nGesamtbetrag 12,00 €";
    let receipt =
        "Beispiel Software GmbH\nZahlungsbeleg\nRechnungsnummer AB12CD-0007\nBezahlt am 03.11.2026\nBetrag 12,00 €";
    let next_month = "Beispiel Software GmbH\nRechnung\nRechnungsnummer: AB12CD-0008\nDatum: 03.12.2026\nPro-Abo Dezember\nGesamtbetrag 12,00 €";
    let mut ids = Vec::new();
    for (name, text) in [("Rechnung.txt", bill), ("Beleg.txt", receipt), ("Dezember.txt", next_month)] {
        let id = upload_file(&t, &token, name, "text/plain", text.as_bytes().to_vec()).await;
        processed(&t, &token, &id).await;
        ids.push(id);
    }
    let (b, r, n) = (ids[0].as_str(), ids[1].as_str(), ids[2].as_str());
    let doc = |docs: &[Value], id: &str| docs.iter().find(|d| d["id"] == id).unwrap().clone();
    // The check runs in the background: wait for it (at most 30 s).
    let mut docs = Vec::new();
    for _ in 0..3000 {
        docs = list(&t, &token, "/api/documents").await;
        if doc(&docs, r)["same_purchase"] == b {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(doc(&docs, r)["same_purchase"], b, "the receipt belongs to the bill");
    assert_eq!(doc(&docs, b)["paid"], true);
    assert_eq!(doc(&docs, b)["same_purchase"], Value::Null);
    assert_eq!(doc(&docs, n)["same_purchase"], Value::Null, "next month's bill is its own purchase");
    assert_eq!(doc(&docs, n)["paid"], false);

    // "Not of this purchase": kept, and the bill is no longer paid.
    let no = authed("POST", &format!("/api/documents/{r}/dismiss"), &token)
        .header("content-type", "application/json")
        .body(Body::from(r#"{"what":"purchase"}"#))
        .unwrap();
    assert_eq!(call(&t, no).await.0, StatusCode::OK);
    for _ in 0..3000 {
        docs = list(&t, &token, "/api/documents").await;
        if doc(&docs, b)["paid"] == false {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(doc(&docs, b)["paid"], false);
    assert_eq!(doc(&docs, r)["same_purchase"], Value::Null);

    // Putting a picture behind a PDF by hand; text files cannot be put together.
    let a = upload_file(&t, &token, "Rechnung.pdf", "application/pdf", pdf(&["A", "B"])).await;
    let jpeg = uwudocs_server::picture::Rgb { w: 4, h: 6, px: vec![200; 72] }.jpeg().unwrap();
    let c = upload_file(&t, &token, "Beleg.jpg", "image/jpeg", jpeg).await;
    processed(&t, &token, &a).await;
    processed(&t, &token, &c).await;
    let merge = |id: &str, with: &str| {
        authed("POST", &format!("/api/documents/{id}/merge"), &token)
            .header("content-type", "application/json")
            .body(Body::from(json!({ "with": with }).to_string()))
            .unwrap()
    };
    assert_eq!(call(&t, merge(&c, &c)).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(call(&t, merge(&c, b)).await.0, StatusCode::CONFLICT);
    assert_eq!(call(&t, merge(&c, &"f".repeat(64))).await.0, StatusCode::NOT_FOUND);
    let (status, body) = call(&t, merge(&c, &a)).await;
    assert_eq!(status, StatusCode::OK);
    let both = serde_json::from_slice::<Value>(&body).unwrap()["id"].as_str().unwrap().to_owned();
    let (_, file) =
        call(&t, authed("GET", &format!("/api/documents/{both}"), &token).body(Body::empty()).unwrap()).await;
    assert_eq!(lopdf::Document::load_mem(&file).unwrap().get_pages().len(), 3);
    let trash: Vec<String> =
        list(&t, &token, "/api/trash").await.iter().map(|d| d["id"].as_str().unwrap().to_owned()).collect();
    assert!(trash.contains(&a) && trash.contains(&c));
    let undo = authed("POST", &format!("/api/documents/{both}/undo"), &token).body(Body::empty()).unwrap();
    assert_eq!(call(&t, undo).await.0, StatusCode::OK);
    let docs = list(&t, &token, "/api/documents").await;
    assert!(docs.iter().any(|d| d["id"] == a.as_str()) && docs.iter().any(|d| d["id"] == c.as_str()));
    // Nothing from the bin is put together.
    let del = |id: &str| authed("DELETE", &format!("/api/documents/{id}"), &token).body(Body::empty()).unwrap();
    assert_eq!(call(&t, del(&a)).await.0, StatusCode::OK);
    assert_eq!(call(&t, merge(&c, &a)).await.0, StatusCode::NOT_FOUND);
    assert_eq!(call(&t, merge(&a, &c)).await.0, StatusCode::NOT_FOUND);

    // The bill goes to the bin: its receipt is no side paper of it any more.
    let bill2 = bill.replace("AB12CD-0007", "AB12CD-0042").replace("12,00", "18,00");
    let receipt2 = receipt.replace("AB12CD-0007", "AB12CD-0042").replace("12,00", "18,00");
    let b2 = upload_file(&t, &token, "Rechnung2.txt", "text/plain", bill2.into_bytes()).await;
    let r2 = upload_file(&t, &token, "Beleg2.txt", "text/plain", receipt2.into_bytes()).await;
    processed(&t, &token, &b2).await;
    processed(&t, &token, &r2).await;
    let wait = |want: Value| {
        let (t, token, r2) = (&t, &token, &r2);
        async move {
            for _ in 0..3000 {
                let docs = list(t, token, "/api/documents").await;
                if docs.iter().find(|d| d["id"] == r2.as_str()).unwrap()["same_purchase"] == want {
                    return true;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
            false
        }
    };
    assert!(wait(json!(b2)).await);
    assert_eq!(call(&t, del(&b2)).await.0, StatusCode::OK);
    assert!(wait(Value::Null).await, "the receipt counts again once its bill is gone");
}

/// A scanned letter at 72 dpi as pdftoppm draws it (PPM): lines of "letters", and with `streak`
/// a yellow-green line 2 pixels thick across the whole page, through a line of text.
fn scanned_letter(streak: bool) -> Vec<u8> {
    let (w, h) = (600usize, 850usize);
    let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
    for y in 0..h {
        for x in 0..w {
            let (tx, ty) = (x.wrapping_sub(100), y.wrapping_sub(140));
            let (cx, cy) = (tx % 11, ty % 30);
            let letter = tx < 400 && ty < 600 && cy < 14 && cx < 8 && (cx < 2 || cx == 7 || cy < 2 || cy == 13);
            out.extend(match () {
                _ if streak && (234..236).contains(&y) => [190, 215, 70],
                _ if letter => [30, 30, 35],
                _ => [246, 245, 242],
            });
        }
    }
    out
}

/// The document as listed, once `done` says so.
async fn wait_for(t: &T, token: &str, id: &str, done: impl Fn(&Value) -> bool) -> Value {
    processed(t, token, id).await;
    for _ in 0..3000 {
        let docs = list(t, token, "/api/documents").await;
        if let Some(d) = docs.into_iter().find(|d| d["id"] == id && done(d)) {
            return d;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("document {id} never got there");
}

#[tokio::test]
async fn scanner_streaks_are_wiped_out_and_can_be_undone() {
    let dir = tempfile::tempdir().unwrap();
    let page = dir.path().join("page.ppm");
    std::fs::write(&page, scanned_letter(true)).unwrap();
    // One scanned page: its text layer is too short.
    let t = setup_drawing("x\x0c", Some(&page));
    post_json(&t, "/api/setup", json!({"name": "mini", "password": PW, "setup_code": t.code})).await;
    let (_, r) = post_json(&t, "/api/login", json!({"name": "mini", "password": PW})).await;
    let token = r["token"].as_str().unwrap().to_owned();
    let original = pdf(&["Brief"]);
    let id = upload_file(&t, &token, "Brief.pdf", "application/pdf", original.clone()).await;
    let d = wait_for(&t, &token, &id, |_| true).await;
    assert_eq!(d["streaks"], json!([1]), "{d}");
    assert_eq!(d["enhanced"], json!([1]));
    assert_eq!(d["lightened"], json!([]), "a clean page is not made lighter");
    let get = || authed("GET", &format!("/api/documents/{id}"), &token).body(Body::empty()).unwrap();
    assert_ne!(call(&t, get()).await.1, original, "the page is the cleaned picture now");
    let bin = list(&t, &token, "/api/trash").await;
    assert_eq!(bin[0]["filename"], "Brief (Original vor dem Aufbessern).pdf");

    let undo = authed("POST", &format!("/api/documents/{id}/undo"), &token).body(Body::empty()).unwrap();
    assert_eq!(call(&t, undo).await.0, StatusCode::OK);
    let d = wait_for(&t, &token, &id, |d| d["enhanced"] == json!([])).await;
    assert_eq!(d["streaks"], json!([]));
    assert_eq!(call(&t, get()).await.1, original);
    assert!(list(&t, &token, "/api/trash").await.is_empty());
}

#[tokio::test]
async fn pages_are_cropped_by_hand_and_whole_again() {
    let t = setup_with("Zulassungsbescheinigung Teil I mit genug Text fuer eine Seite\x0c");
    post_json(&t, "/api/setup", json!({"name": "mini", "password": PW, "setup_code": t.code})).await;
    let (_, r) = post_json(&t, "/api/login", json!({"name": "mini", "password": PW})).await;
    let token = r["token"].as_str().unwrap().to_owned();
    let id = upload_file(&t, &token, "Schein.pdf", "application/pdf", pdf(&["Schein"])).await;
    let before = wait_for(&t, &token, &id, |_| true).await;
    assert_eq!(before["cropped"], json!([]));
    let crop = |body: &str| {
        authed("POST", &format!("/api/documents/{id}/crop"), &token)
            .header("content-type", "application/json")
            .body(Body::from(body.to_owned()))
            .unwrap()
    };
    for bad in [r#"{"pages":[]}"#, r#"{"pages":[{"page":1,"x":0.5,"y":0,"w":0.8,"h":1}]}"#] {
        assert_eq!(call(&t, crop(bad)).await.0, StatusCode::BAD_REQUEST);
    }
    assert_eq!(call(&t, crop(r#"{"pages":[{"page":2,"x":0,"y":0,"w":1,"h":0.5}]}"#)).await.0, StatusCode::CONFLICT);
    assert_eq!(call(&t, crop(r#"{"pages":[{"page":1,"x":0,"y":0.5,"w":1,"h":0.5}]}"#)).await.0, StatusCode::OK);
    let media = async || {
        let (_, file) =
            call(&t, authed("GET", &format!("/api/documents/{id}"), &token).body(Body::empty()).unwrap()).await;
        let doc = lopdf::Document::load_mem(&file).unwrap();
        let page = doc.get_dictionary(doc.get_pages()[&1]).unwrap();
        page.get(b"MediaBox").ok().map(|b| b.as_array().unwrap()[3].as_float().unwrap())
    };
    let whole = 842.0;
    assert_eq!(media().await, Some(whole / 2.0));
    let after = wait_for(&t, &token, &id, |d| d["cropped"] == json!([1])).await;
    assert_ne!(after["file"], before["file"]);
    // Read again in the background; until then undoing is refused.
    let mut status = StatusCode::CONFLICT;
    for _ in 0..3000 {
        let undo = authed("DELETE", &format!("/api/documents/{id}/crop"), &token).body(Body::empty()).unwrap();
        status = call(&t, undo).await.0;
        if status == StatusCode::OK {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(status, StatusCode::OK);
    assert_ne!(media().await, Some(whole / 2.0));
    assert_eq!(wait_for(&t, &token, &id, |d| d["cropped"] == json!([])).await["status"], "done");
}

/// A program that prints `page<n>` for page n and fails past the last one, and an OCR that reads
/// nothing on small pictures: small pages are empty ones.
fn setup_pages(pages: &[Vec<u8>]) -> T {
    let dir = tempfile::tempdir().unwrap();
    for (i, p) in pages.iter().enumerate() {
        std::fs::write(dir.path().join(format!("page{}", i + 1)), p).unwrap();
    }
    let t = setup_programs(
        &"x\x0c".repeat(pages.len()),
        &format!("cat >/dev/null\nwhile [ \"$1\" != -f ]; do shift; done\ncat '{}/page'$2\n", dir.path().display()),
        &format!("if [ $(wc -c) -gt 100000 ]; then printf '%s' '{SCANNED}'; fi\n"),
    );
    std::mem::forget(dir);
    t
}

#[tokio::test]
async fn empty_pages_are_left_out_and_others_by_hand() {
    let bare = [b"P6\n100 140\n255\n".to_vec(), vec![250; 100 * 140 * 3]].concat();
    let t = setup_pages(&[scanned_letter(false), bare, scanned_letter(false)]);
    post_json(&t, "/api/setup", json!({"name": "mini", "password": PW, "setup_code": t.code})).await;
    let (_, r) = post_json(&t, "/api/login", json!({"name": "mini", "password": PW})).await;
    let token = r["token"].as_str().unwrap().to_owned();
    let original = pdf(&["Eins", "Leer", "Drei"]);
    let id = upload_file(&t, &token, "Brief.pdf", "application/pdf", original.clone()).await;
    let d = wait_for(&t, &token, &id, |_| true).await;
    assert_eq!((&d["removed"], &d["pages"]), (&json!([2]), &json!(2)), "{d}");
    let file =
        async || call(&t, authed("GET", &format!("/api/documents/{id}"), &token).body(Body::empty()).unwrap()).await.1;
    let left = async || {
        let doc = lopdf::Document::load_mem(&file().await).unwrap();
        let texts =
            doc.get_pages().into_values().map(|p| String::from_utf8_lossy(&doc.get_page_content(p)).into_owned());
        texts.map(|t| t.split(['(', ')']).nth(1).unwrap().to_owned()).collect::<Vec<_>>()
    };
    assert_eq!(left().await, ["Eins", "Drei"]);
    assert_eq!(list(&t, &token, "/api/trash").await.len(), 1, "the original is kept");

    let remove = async |pages: Value| {
        let req = authed("POST", &format!("/api/documents/{id}/remove-pages"), &token)
            .header("content-type", "application/json")
            .body(Body::from(json!({ "pages": pages }).to_string()))
            .unwrap();
        call(&t, req).await.0
    };
    for bad in [json!([]), json!([1, 2]), json!([3])] {
        assert_eq!(remove(bad).await, StatusCode::BAD_REQUEST);
    }
    assert_eq!(remove(json!([1])).await, StatusCode::OK);
    assert_eq!(left().await, ["Drei"]);
    // As numbered in the original.
    wait_for(&t, &token, &id, |d| d["removed"] == json!([1, 2])).await;
    assert_eq!(list(&t, &token, "/api/trash").await.len(), 1, "still the first original");

    let undo = authed("POST", &format!("/api/documents/{id}/undo"), &token)
        .header("content-type", "application/json")
        .body(Body::from(r#"{"what":"pages"}"#))
        .unwrap();
    assert_eq!(call(&t, undo).await.0, StatusCode::OK);
    assert_eq!(wait_for(&t, &token, &id, |d| d["removed"] == json!([])).await["status"], "done");
    assert_eq!(file().await, original);
}

#[tokio::test]
async fn documents_read_before_are_looked_at_for_streaks_once() {
    let dir = tempfile::tempdir().unwrap();
    let page = dir.path().join("page.ppm");
    std::fs::write(&page, scanned_letter(false)).unwrap();
    let t = setup_drawing("x\x0c", Some(&page));
    post_json(&t, "/api/setup", json!({"name": "mini", "password": PW, "setup_code": t.code})).await;
    let login = || post_json(&t, "/api/login", json!({"name": "mini", "password": PW}));
    let token = login().await.1["token"].as_str().unwrap().to_owned();
    let id = upload_file(&t, &token, "Alt.pdf", "application/pdf", pdf(&["Alt"])).await;
    assert_eq!(wait_for(&t, &token, &id, |_| true).await["streaks"], json!([]));
    // As if read by an older UwUDocs, whose pages had streaks it did not look for.
    std::fs::write(&page, scanned_letter(true)).unwrap();
    let db = rusqlite::Connection::open(t.data.join("uwudocs.sqlite3")).unwrap();
    db.execute("UPDATE documents SET streaks = 0", []).unwrap();
    let token = login().await.1["token"].as_str().unwrap().to_owned();
    let d = wait_for(&t, &token, &id, |d| d["streaks"] == json!([1])).await;
    assert_eq!(d["status"], "done");
    assert_eq!(list(&t, &token, "/api/trash").await.len(), 1, "the original");
    let checked: i64 = db.query_row("SELECT streaks FROM documents WHERE id = ?1", [&id], |r| r.get(0)).unwrap();
    assert_eq!(checked, uwudocs_server::documents::STREAKS);
}

#[tokio::test]
async fn streaks_wiped_out_after_the_bin_was_emptied_keep_an_original() {
    let dir = tempfile::tempdir().unwrap();
    let page = dir.path().join("page.ppm");
    std::fs::write(&page, scanned_letter(true)).unwrap();
    let t = setup_drawing("x\x0c", Some(&page));
    post_json(&t, "/api/setup", json!({"name": "mini", "password": PW, "setup_code": t.code})).await;
    let login = || post_json(&t, "/api/login", json!({"name": "mini", "password": PW}));
    let token = login().await.1["token"].as_str().unwrap().to_owned();
    let id = upload_file(&t, &token, "Brief.pdf", "application/pdf", pdf(&["Brief"])).await;
    wait_for(&t, &token, &id, |_| true).await;
    // The bin emptied after 30 days, then the document read again (as the backlog does).
    let db = rusqlite::Connection::open(t.data.join("uwudocs.sqlite3")).unwrap();
    db.execute("DELETE FROM documents WHERE trashed_at IS NOT NULL", []).unwrap();
    db.execute("UPDATE documents SET prepared = 0", []).unwrap();
    let token = login().await.1["token"].as_str().unwrap().to_owned();
    for _ in 0..3000 {
        let read: i64 = db.query_row("SELECT prepared FROM documents WHERE id = ?1", [&id], |r| r.get(0)).unwrap();
        if read > 0 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(list(&t, &token, "/api/trash").await.len(), 1, "the file before this cleaning");
    let undo = authed("POST", &format!("/api/documents/{id}/undo"), &token).body(Body::empty()).unwrap();
    assert_eq!(call(&t, undo).await.0, StatusCode::OK);
}
