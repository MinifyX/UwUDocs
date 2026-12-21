//! Importer against a stand-in Immich (local HTTP server) and a folder in a tempdir.

use std::io::{BufRead, BufReader, Read, Write};
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::http::StatusCode;
use serde_json::{Value, json};
use uwudocs_crypto::KdfParams;
use uwudocs_server::{AppState, app};

use crate::documents::{PW, T, authed, call, post_json, put_json};

/// Stand-in tesseract: no orientation; TSV by what the "picture" holds (SURE, SOME, else nothing).
fn tesseract(bin: &std::path::Path) -> String {
    let tsv = |words: &[&str]| {
        let mut out = "level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext\n"
            .to_owned();
        for (i, line) in words.iter().enumerate() {
            for (j, w) in line.split_whitespace().enumerate() {
                out += &format!("5\t1\t1\t1\t{}\t{}\t0\t0\t10\t10\t96\t{w}\n", i + 1, j + 1);
            }
        }
        out
    };
    let filler = "Vielen Dank für Ihren Einkauf bei uns ".repeat(8);
    let sure = ["Beispielhandel GmbH", "Rechnungsdatum: 03.11.2026", "Gesamtbetrag: 87,12 €", filler.as_str()];
    std::fs::write(bin.join("sure.tsv"), tsv(&sure)).unwrap();
    std::fs::write(
        bin.join("some.tsv"),
        tsv(&["Hallo Welt hier steht etwas Text ohne Bedeutung und noch mehr Worte dazu"]),
    )
    .unwrap();
    std::fs::write(bin.join("none.tsv"), tsv(&[])).unwrap();
    let path = bin.join("tesseract");
    let d = bin.display();
    std::fs::write(
        &path,
        format!(
            "#!/bin/sh\nin=$(tr -d '\\000')\ncase \"$*\" in *osd*) exit 0;; esac\n\
             case \"$in\" in *SURE*) cat {d}/sure.tsv;; *SOME*) cat {d}/some.tsv;; *) cat {d}/none.tsv;; esac\n"
        ),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path.to_str().unwrap().to_owned()
}

pub(crate) fn setup(folders: &str) -> T {
    let dir = tempfile::tempdir().unwrap();
    let mut st = AppState::open(&dir.path().join("data")).unwrap();
    st.kdf = KdfParams::INSECURE_FAST;
    let bin = dir.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let mut ex = uwudocs_server::extract::Extractor::with_programs(
        &tesseract(&bin),
        &crate::documents::fake_program(&bin, "pdftotext", ""),
        &crate::documents::fake_program(&bin, "pdftoppm", "PNG"),
    );
    ex.pdftool = env!("CARGO_BIN_EXE_uwudocs-server").into();
    st.extractor = Arc::new(ex);
    st.imports = Arc::new(uwudocs_server::imports::Shared::new(folders));
    T { code: st.setup_code.clone(), app: app(st), data: dir.path().join("data"), _dir: dir }
}

pub(crate) async fn login(t: &T) -> String {
    post_json(t, "/api/setup", json!({"name": "mini", "password": PW, "setup_code": t.code})).await;
    let (_, r) = post_json(t, "/api/login", json!({"name": "mini", "password": PW})).await;
    r["token"].as_str().unwrap().to_owned()
}

async fn get(t: &T, token: &str, path: &str) -> (StatusCode, Vec<u8>) {
    call(t, authed("GET", path, token).body(Body::empty()).unwrap()).await
}

async fn post(t: &T, token: &str, path: &str) -> (StatusCode, Value) {
    let (s, b) = call(t, authed("POST", path, token).body(Body::empty()).unwrap()).await;
    (s, serde_json::from_slice(&b).unwrap_or(Value::Null))
}

/// GET /api/imports until `done` holds (at most 30 s).
async fn until(t: &T, token: &str, done: impl Fn(&Value) -> bool) -> Value {
    for _ in 0..1500 {
        let v: Value = serde_json::from_slice(&get(t, token, "/api/imports").await.1).unwrap();
        if done(&v) {
            return v;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("import never got there");
}

type Log = Arc<Mutex<Vec<String>>>;

/// A stand-in Immich: `assets` (id, file name, picture); originals of `broken` fail. Logs
/// "METHOD path body".
fn immich(assets: Vec<(&'static str, &'static str, Vec<u8>)>, broken: &'static [&'static str]) -> (String, Log) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let log: Log = Arc::default();
    let seen = log.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut r = BufReader::new(stream.try_clone().unwrap());
            let mut first = String::new();
            r.read_line(&mut first).unwrap();
            let (mut len, mut line) = (0, String::new());
            while r.read_line(&mut line).unwrap() > 2 {
                if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap();
                }
                line.clear();
            }
            let mut body = vec![0; len];
            r.read_exact(&mut body).unwrap();
            let body = String::from_utf8_lossy(&body).into_owned();
            let mut parts = first.split_whitespace();
            let (method, path) = (parts.next().unwrap().to_owned(), parts.next().unwrap().to_owned());
            seen.lock().unwrap().push(format!("{method} {path} {body}"));
            let item = |(id, name, _): &(&str, &str, Vec<u8>)| json!({ "id": id, "originalFileName": name, "fileCreatedAt": "2026-11-03T10:00:00.000Z" });
            let found = |items: Vec<Value>| {
                let page = serde_json::from_str::<Value>(&body).unwrap()["page"].as_u64().unwrap();
                let items = if page == 1 { items } else { Vec::new() };
                (200, json!({ "assets": { "items": items, "nextPage": null } }).to_string().into_bytes())
            };
            let picture = |id: &str| assets.iter().find(|a| a.0 == id).map(|a| a.2.clone());
            let asset = path.strip_prefix("/api/assets/").and_then(|p| p.split_once('/'));
            let (status, out) = match (method.as_str(), path.as_str(), asset) {
                ("GET", "/api/server/version", _) => (200, br#"{"major":1,"minor":130,"patch":0}"#.to_vec()),
                ("GET", "/api/albums", _) => (200, b"[]".to_vec()),
                ("POST", "/api/albums", _) => (200, br#"{"id":"album"}"#.to_vec()),
                ("POST", "/api/assets", _) => (201, br#"{"id":"new"}"#.to_vec()),
                ("PUT", _, _) => (200, b"[]".to_vec()),
                ("POST", "/api/search/smart", _) => found(assets.iter().map(item).collect()),
                ("POST", "/api/search/metadata", _) => {
                    let q = serde_json::from_str::<Value>(&body).unwrap()["originalFileName"]
                        .as_str()
                        .unwrap()
                        .to_lowercase();
                    found(assets.iter().filter(|a| a.1.to_lowercase().contains(&q)).map(item).collect())
                }
                ("DELETE", "/api/assets", _) if body.contains("nobin") => (403, Vec::new()),
                ("DELETE", "/api/assets", _) => (204, Vec::new()),
                ("GET", _, Some((id, "original"))) if broken.contains(&id) => (500, Vec::new()),
                ("GET", _, Some((id, "original" | "thumbnail?size=preview"))) => {
                    picture(id).map_or((404, Vec::new()), |p| (200, p))
                }
                _ => (404, Vec::new()),
            };
            let head = format!("HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", out.len());
            let _ = stream.write_all(&[head.as_bytes(), &out].concat());
        }
    });
    (url, log)
}

fn jpeg(marker: &str) -> Vec<u8> {
    [&[0xFF, 0xD8, 0xFF, 0xE0][..], marker.as_bytes(), &[0xFF, 0xD9]].concat()
}

fn deletes(log: &Log) -> Vec<String> {
    log.lock().unwrap().iter().filter(|l| l.starts_with("DELETE")).cloned().collect()
}

pub(crate) async fn documents(t: &T, token: &str) -> Vec<Value> {
    serde_json::from_slice::<Value>(&get(t, token, "/api/documents").await.1).unwrap()["documents"]
        .as_array()
        .unwrap()
        .clone()
}

#[tokio::test]
async fn immich_papers_are_taken_suggested_or_left() {
    let t = setup("");
    let token = login(&t).await;
    let assets = vec![
        ("a-sure", "IMG_0001.jpg", jpeg("SURE")),
        ("b-some", "IMG_0002.jpg", jpeg("SOME")),
        ("c-cat", "IMG_0003.jpg", jpeg("cat")),
        // A photo UwUDocs cut out of a scan itself: left alone.
        ("e-own", "scan-1234abcd-1.jpg", jpeg("SURE")),
    ];
    let (url, log) = immich(assets, &[]);
    assert_eq!(put_json(&t, "/api/imports/immich", &token, json!({"enabled": true})).await, StatusCode::CONFLICT);
    assert_eq!(put_json(&t, "/api/immich", &token, json!({"url": url, "key": "k"})).await, StatusCode::OK);
    assert_eq!(put_json(&t, "/api/imports/immich", &token, json!({"enabled": true})).await, StatusCode::OK);
    let v = until(&t, &token, |v| v["immich"]["checked"] == 3).await;
    assert_eq!((v["immich"]["enabled"].as_bool(), v["immich"]["imported"].as_u64()), (Some(true), Some(1)), "{v}");
    assert!(v["immich"]["last_error"].is_null(), "{v}");

    // The sure one: a document from the original, its photo in Immich's bin (not deleted for good).
    let docs = documents(&t, &token).await;
    assert_eq!(docs.len(), 1);
    assert_eq!(
        (docs[0]["source"].as_str(), docs[0]["content_type"].as_str()),
        (Some("immich:a-sure"), Some("image/jpeg"))
    );
    assert_eq!(docs[0]["created_at"], 1_793_700_000);
    let gone = deletes(&log);
    assert_eq!(gone.len(), 1, "{gone:?}");
    let body: Value = serde_json::from_str(gone[0].split_once(' ').unwrap().1.split_once(' ').unwrap().1).unwrap();
    assert_eq!(body, json!({"ids": ["a-sure"], "force": false}));
    assert!(log.lock().unwrap().iter().any(|l| l.starts_with("GET /api/assets/a-sure/original")));

    // The unsure one waits as a suggestion with its preview.
    let (_, b) = get(&t, &token, "/api/imports/suggestions").await;
    let list: Vec<Value> = serde_json::from_slice(&b).unwrap();
    assert_eq!(list.len(), 1, "{list:?}");
    assert_eq!((list[0]["source"].as_str(), list[0]["thumb"].as_bool()), (Some("immich"), Some(true)));
    assert_eq!(list[0]["taken_at"], "2026-11-03T10:00:00.000Z");
    let sug = list[0]["id"].as_str().unwrap().to_owned();
    assert_eq!(get(&t, &token, &format!("/api/imports/suggestions/{sug}/picture")).await.1, jpeg("SOME"));

    // A run through the library: nothing seen twice, nothing taken twice.
    assert_eq!(post(&t, &token, "/api/imports/immich/library").await.0, StatusCode::OK);
    until(&t, &token, |v| v["immich"]["scanning"] == false).await;
    assert_eq!(documents(&t, &token).await.len(), 1);
    assert_eq!(deletes(&log).len(), 1);

    // Accepted: a document, the photo into the bin; the suggestion is gone.
    let accept = format!("/api/imports/suggestions/{sug}/accept");
    // Clicked twice at once: one document.
    let ((s, r), (s2, _)) = tokio::join!(post(&t, &token, &accept), post(&t, &token, &accept));
    let (s, r) = if s == StatusCode::OK { (s, r) } else { (s2, r) };
    assert_eq!(s, StatusCode::OK, "{r}");
    assert_eq!(r["id"].as_str().unwrap().len(), 64);
    assert_eq!(deletes(&log).len(), 2);
    assert!(deletes(&log)[1].contains("b-some") && deletes(&log)[1].contains("\"force\":false"));
    assert_eq!(post(&t, &token, &format!("/api/imports/suggestions/{sug}/accept")).await.0, StatusCode::NOT_FOUND);
    assert_eq!(documents(&t, &token).await.len(), 2);

    // Switched off.
    assert_eq!(put_json(&t, "/api/imports/immich", &token, json!({"enabled": false})).await, StatusCode::OK);
    let v = until(&t, &token, |_| true).await;
    assert_eq!(v["immich"]["enabled"], false);
}

#[tokio::test]
async fn nothing_goes_to_the_bin_when_taking_fails() {
    let t = setup("");
    let token = login(&t).await;
    let (url, log) = immich(vec![("d-broken", "Screenshot_1.png", jpeg("SURE"))], &["d-broken"]);
    put_json(&t, "/api/immich", &token, json!({"url": url, "key": "k"})).await;
    put_json(&t, "/api/imports/immich", &token, json!({"enabled": true})).await;
    let v = until(&t, &token, |v| !v["immich"]["last_error"].is_null()).await;
    assert!(v["immich"]["last_error"].as_str().unwrap().contains("500"), "{v}");
    assert!(deletes(&log).is_empty());
    assert!(documents(&t, &token).await.is_empty());
    let (_, b) = get(&t, &token, "/api/imports/suggestions").await;
    assert_eq!(b, b"[]");
}

#[tokio::test]
async fn a_failing_bin_does_not_stop_the_run() {
    let t = setup("");
    let token = login(&t).await;
    let (url, _log) = immich(vec![("nobin-1", "IMG_1.jpg", jpeg("SURE")), ("nobin-2", "IMG_2.jpg", jpeg("SURE"))], &[]);
    put_json(&t, "/api/immich", &token, json!({"url": url, "key": "k"})).await;
    put_json(&t, "/api/imports/immich", &token, json!({"enabled": true})).await;
    let v = until(&t, &token, |v| v["immich"]["imported"] == 2).await;
    assert!(v["immich"]["last_error"].as_str().unwrap().contains("Papierkorb"), "{v}");
    assert_eq!(documents(&t, &token).await.len(), 2);
}

#[tokio::test]
async fn accepting_follows_no_folder_turned_into_a_link() {
    let dir = tempfile::tempdir().unwrap();
    let (root, outside) = (dir.path().join("scans"), dir.path().join("outside"));
    std::fs::create_dir_all(root.join("sub")).unwrap();
    std::fs::write(root.join("sub/zettel.jpg"), jpeg("SOME")).unwrap();
    let t = setup(root.to_str().unwrap());
    let token = login(&t).await;
    until(&t, &token, |v| v["folders"][0]["checked"] == 1).await;
    let (_, b) = get(&t, &token, "/api/imports/suggestions").await;
    let id = serde_json::from_slice::<Value>(&b).unwrap()[0]["id"].as_str().unwrap().to_owned();
    // The folder is moved out of the share and a link put in its place.
    std::fs::rename(root.join("sub"), &outside).unwrap();
    std::os::unix::fs::symlink(&outside, root.join("sub")).unwrap();
    assert_eq!(post(&t, &token, &format!("/api/imports/suggestions/{id}/accept")).await.0, StatusCode::CONFLICT);
    assert!(outside.join("zettel.jpg").exists() && !root.join("#recycle").exists());
    assert!(documents(&t, &token).await.is_empty());
    // Not taken: still suggested.
    let (_, b) = get(&t, &token, "/api/imports/suggestions").await;
    assert_eq!(serde_json::from_slice::<Value>(&b).unwrap().as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn folder_pictures_are_taken_into_recycle_or_suggested() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("scans");
    std::fs::create_dir_all(root.join("2026")).unwrap();
    std::fs::create_dir_all(root.join("@eaDir")).unwrap();
    std::fs::write(root.join("2026/rechnung.jpg"), jpeg("SURE")).unwrap();
    std::fs::write(root.join("Screenshot_1.png"), [&[0x89, b'P', b'N', b'G'][..], b"SOME IEND"].concat()).unwrap();
    std::fs::write(root.join("katze.jpg"), jpeg("cat")).unwrap();
    std::fs::write(root.join("zettel.jpg"), jpeg("SOME")).unwrap();
    // Still being written (no end yet) or just created.
    std::fs::write(root.join("halb.jpg"), &jpeg("SURE")[..8]).unwrap();
    std::fs::write(root.join("leer.jpg"), b"").unwrap();
    std::fs::write(root.join("@eaDir/rechnung.jpg"), jpeg("SURE")).unwrap();
    let t = setup(root.to_str().unwrap());
    let token = login(&t).await;
    let v = until(&t, &token, |v| v["folders"][0]["checked"] == 4).await;
    assert_eq!(v["folders"][0]["path"], root.to_str().unwrap());
    assert_eq!(v["folders"][0]["imported"], 1, "{v}");
    assert!(v["folders"][0]["last_error"].is_null(), "{v}");

    let docs = documents(&t, &token).await;
    assert_eq!(docs.len(), 1);
    assert_eq!(docs[0]["source"], format!("folder:{}", root.join("2026/rechnung.jpg").display()));
    assert!(!root.join("2026/rechnung.jpg").exists());
    assert_eq!(std::fs::read(root.join("#recycle/UwUDocs/2026/rechnung.jpg")).unwrap(), jpeg("SURE"));
    assert!(root.join("halb.jpg").exists() && root.join("leer.jpg").exists());
    assert!(root.join("katze.jpg").exists() && root.join("@eaDir/rechnung.jpg").exists());

    let (_, b) = get(&t, &token, "/api/imports/suggestions").await;
    let list: Vec<Value> = serde_json::from_slice(&b).unwrap();
    assert_eq!(list.len(), 2);
    for sug in &list {
        assert_eq!(sug["source"], "folder");
        let id = sug["id"].as_str().unwrap();
        let picture = get(&t, &token, &format!("/api/imports/suggestions/{id}/picture")).await.1;
        let what = if picture.starts_with(&[0x89]) { "reject" } else { "accept" };
        let (s, r) = post(&t, &token, &format!("/api/imports/suggestions/{id}/{what}")).await;
        assert_eq!(s, StatusCode::OK, "{r}");
    }
    assert!(root.join("Screenshot_1.png").exists(), "rejected files stay");
    assert!(!root.join("zettel.jpg").exists() && root.join("#recycle/UwUDocs/zettel.jpg").exists());
    assert_eq!(documents(&t, &token).await.len(), 2);
    let (_, b) = get(&t, &token, "/api/imports/suggestions").await;
    assert_eq!(b, b"[]");
}

/// A scan that is only a CT slice: it stays, also with Immich connected, until the person sends it.
#[tokio::test]
async fn medical_pictures_go_to_immich_only_on_request() {
    let t = setup("");
    let bin = t._dir.path().join("bin");
    // One white page with a gray picture on it; no second page.
    let mut ppm = b"P6\n600 840\n255\n".to_vec();
    for i in 0..600 * 840 {
        let (x, y) = (i % 600, i / 600);
        let gray = if (400..700).contains(&y) && (150..450).contains(&x) { 40 + (x * y % 90) as u8 } else { 250 };
        ppm.extend([gray; 3]);
    }
    std::fs::write(bin.join("page.ppm"), ppm).unwrap();
    let script = format!(
        "#!/bin/sh\ncat >/dev/null\ncase \"$*\" in *'-f 1 '*) cat {}/page.ppm;; *) exit 1;; esac\n",
        bin.display()
    );
    std::fs::write(bin.join("pdftoppm"), script).unwrap();
    let token = login(&t).await;
    let (url, log) = immich(Vec::new(), &[]);
    assert_eq!(put_json(&t, "/api/immich", &token, json!({"url": url, "key": "k"})).await, StatusCode::OK);
    let req = authed("POST", "/api/documents", &token)
        .header("content-type", "application/pdf")
        .header("x-filename", "scan.pdf")
        .body(Body::from("%PDF-1.4 scan"))
        .unwrap();
    assert!(call(&t, req).await.0.is_success());
    let mut docs = Vec::new();
    for _ in 0..1500 {
        docs = documents(&t, &token).await;
        if docs.iter().all(|d| d["status"] != "pending") {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(
        (docs[0]["photos"]["count"].as_u64(), docs[0]["photos"]["ask"].as_bool()),
        (Some(1), Some(true)),
        "{docs:?}"
    );
    let uploads = || log.lock().unwrap().iter().filter(|l| l.starts_with("POST /api/assets")).count();
    // "Try again" does not send it either.
    assert_eq!(post(&t, &token, "/api/immich/retry").await.0, StatusCode::OK);
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    assert_eq!(uploads(), 0);
    let id = docs[0]["id"].as_str().unwrap();
    assert_eq!(post(&t, &token, &format!("/api/documents/{id}/immich")).await.0, StatusCode::OK);
    for _ in 0..1500 {
        if documents(&t, &token).await.is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(uploads(), 1);
    assert!(documents(&t, &token).await.is_empty(), "the scan is in the bin");
}
