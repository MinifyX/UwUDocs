//! The viewer's Office PDFs and taken-apart mails.

use std::sync::Arc;

use axum::body::Body;
use axum::http::StatusCode;
use serde_json::{Value, json};
use uwudocs_crypto::KdfParams;
use uwudocs_server::{AppState, app};

use crate::documents::{PW, T, authed, call, fake_program, post_json};

/// `soffice`: None for a stand-in that writes a fake PDF and counts its runs in `<bin>/soffice.calls`.
fn setup(soffice: Option<&str>) -> (T, std::path::PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let mut st = AppState::open(&dir.path().join("data")).unwrap();
    st.kdf = KdfParams::INSECURE_FAST;
    let bin = dir.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let mut ex = uwudocs_server::extract::Extractor::with_programs(
        &fake_program(&bin, "tesseract", ""),
        &fake_program(&bin, "pdftotext", ""),
        &fake_program(&bin, "pdftoppm", "PNG"),
    );
    let fake = bin.join("soffice");
    std::fs::write(
        &fake,
        "#!/bin/sh\necho run >> \"$0.calls\"\nwhile [ $# -gt 0 ]; do [ \"$1\" = --outdir ] && out=$2; shift; done\n\
         printf '%%PDF-1.4 fake' > \"$out/in.pdf\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    ex.soffice = soffice.map_or_else(|| fake.to_str().unwrap().to_owned(), str::to_owned);
    st.extractor = Arc::new(ex);
    let t = T { code: st.setup_code.clone(), app: app(st), data: dir.path().join("data"), _dir: dir };
    (t, fake.with_extension("calls"))
}

async fn login(t: &T) -> String {
    post_json(t, "/api/setup", json!({"name": "mini", "password": PW, "setup_code": t.code})).await;
    let (_, r) = post_json(t, "/api/login", json!({"name": "mini", "password": PW})).await;
    r["token"].as_str().unwrap().to_owned()
}

async fn upload(t: &T, token: &str, name: &str, ty: &str, body: &[u8]) -> String {
    let req = authed("POST", "/api/documents", token)
        .header("x-filename", name)
        .header("content-type", ty)
        .body(Body::from(body.to_vec()))
        .unwrap();
    serde_json::from_slice::<Value>(&call(t, req).await.1).unwrap()["id"].as_str().unwrap().to_owned()
}

async fn get(t: &T, token: &str, path: &str) -> (StatusCode, Vec<u8>) {
    call(t, authed("GET", path, token).body(Body::empty()).unwrap()).await
}

const MAIL: &str = "From: Shop <shop@example.com>\r\nTo: Mini <mini@example.com>\r\nCc: info@example.com\r\n\
Subject: Ihre Rechnung\r\nDate: Thu, 17 Dec 2026 10:00:00 +0100\r\nMIME-Version: 1.0\r\n\
Content-Type: multipart/mixed; boundary=\"m\"\r\n\r\n\
--m\r\nContent-Type: multipart/related; boundary=\"r\"\r\n\r\n\
--r\r\nContent-Type: text/html; charset=utf-8\r\n\r\n\
<p>Danke!</p><img src=\"cid:logo@example.com\"><img src=\"cid:fehlt@example.com\">\r\n\
--r\r\nContent-Type: image/png\r\nContent-ID: <logo@example.com>\r\nContent-Transfer-Encoding: base64\r\n\r\niVBORw0KGgo=\r\n\
--r--\r\n\
--m\r\nContent-Type: text/plain; name=\"rechnung.txt\"\r\nContent-Disposition: attachment; filename=\"rechnung.txt\"\r\n\r\n\
Betrag: 12,00 EUR\r\n--m--\r\n";

#[tokio::test]
async fn a_mail_comes_apart_with_inline_pictures_and_attachments() {
    let (t, _) = setup(None);
    let token = login(&t).await;
    let id = upload(&t, &token, "rechnung.eml", "message/rfc822", MAIL.as_bytes()).await;

    let (s, b) = get(&t, &token, &format!("/api/documents/{id}/mail")).await;
    assert_eq!(s, StatusCode::OK);
    let v: Value = serde_json::from_slice(&b).unwrap();
    assert_eq!(v["subject"], "Ihre Rechnung");
    assert_eq!(v["from"], "Shop <shop@example.com>");
    assert_eq!(v["to"], json!(["Mini <mini@example.com>"]));
    assert_eq!(v["cc"], json!(["info@example.com"]));
    assert!(v["date"].as_str().unwrap().starts_with("2026-12-17T10:00:00"));
    let html = v["html"].as_str().unwrap();
    assert!(html.contains("src=\"data:image/png;base64,iVBORw0KGgo=\""), "{html}");
    assert!(!html.contains("cid:"), "unknown cid: left out");
    // The inline logo is no attachment of its own.
    let att = v["attachments"].as_array().unwrap();
    assert_eq!(att.len(), 1, "{att:?}");
    assert_eq!(att[0]["name"], "rechnung.txt");
    assert_eq!(att[0]["content_type"], "text/plain");
    let index = att[0]["index"].as_u64().unwrap();

    let (s, b) = get(&t, &token, &format!("/api/documents/{id}/mail/{index}")).await;
    assert_eq!(s, StatusCode::OK);
    assert!(String::from_utf8(b).unwrap().contains("Betrag: 12,00 EUR"));
    assert_eq!(get(&t, &token, &format!("/api/documents/{id}/mail/9")).await.0, StatusCode::NOT_FOUND);

    // Not for other documents, nor someone else's guess.
    let pdf = upload(&t, &token, "scan.pdf", "application/pdf", b"%PDF-1.4 x").await;
    assert_eq!(get(&t, &token, &format!("/api/documents/{pdf}/mail")).await.0, StatusCode::NOT_FOUND);
    assert_eq!(get(&t, &token, &format!("/api/documents/{pdf}/mail/0")).await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn office_files_are_converted_once_cached_encrypted_and_erased_with_the_document() {
    let (t, calls) = setup(None);
    let token = login(&t).await;
    let id = upload(&t, &token, "Brief.docx", "application/octet-stream", b"PK\x03\x04 fake docx").await;
    read(&t, &token, &id).await;
    let runs = || std::fs::read_to_string(&calls).unwrap_or_default().lines().count();
    let reading = runs();

    for _ in 0..2 {
        let (s, b) = get(&t, &token, &format!("/api/documents/{id}/pdf")).await;
        assert_eq!(s, StatusCode::OK);
        assert_eq!(b, b"%PDF-1.4 fake");
    }
    assert_eq!(runs(), reading + 1, "the second time comes from the cache");
    let cache = t.data.join("blobs").join(format!("{id}.pdf"));
    assert!(!std::fs::read(&cache).unwrap().windows(4).any(|w| w == b"%PDF"), "cache is encrypted");

    let del = |path: String| call(&t, authed("DELETE", &path, &token).body(Body::empty()).unwrap());
    assert_eq!(del(format!("/api/documents/{id}")).await.0, StatusCode::OK);
    assert!(cache.exists(), "the bin keeps it");
    assert_eq!(del(format!("/api/trash/{id}")).await.0, StatusCode::OK);
    assert!(!cache.exists(), "deleted for good with the document");
}

/// How many pages the PDF made of a document has.
async fn pages(t: &T, token: &str, id: &str) -> usize {
    let (s, b) = get(t, token, &format!("/api/documents/{id}/pdf")).await;
    assert_eq!(s, StatusCode::OK, "{}", String::from_utf8_lossy(&b));
    lopdf::Document::load_mem(&b).expect("a PDF").get_pages().len()
}

/// Waits until the server has read the document.
async fn read(t: &T, token: &str, id: &str) {
    for _ in 0..200 {
        let (_, b) = get(t, token, &format!("/api/documents/{id}/details")).await;
        if serde_json::from_slice::<Value>(&b).unwrap()["status"] != "pending" {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    panic!("still pending");
}

/// The promise of the viewer: whatever was filed, there is something to look at, even with every
/// helper program missing.
#[tokio::test]
async fn every_document_can_be_shown_even_without_any_program() {
    let (t, _) = setup(Some("/nonexistent/soffice"));
    let token = login(&t).await;
    for (name, ty, body) in [
        ("Brief.odt", "application/vnd.oasis.opendocument.text", &b"PK\x03\x04 kaputt"[..]),
        ("scan.pdf", "application/pdf", b"%PDF-1.4 abgeschnitten"),
        ("scan.pdf", "application/pdf", b"\xFF\xD8\xFF\xE0 ein Foto, keine PDF"),
        ("leer.pdf", "application/pdf", b" "),
        ("foto.heic", "image/heic", b"\0\0\0\x18ftypheic kaputt"),
        ("tabelle.csv", "text/csv", b"a;b\n1;2\n"),
        ("mail.eml", "message/rfc822", MAIL.as_bytes()),
        ("unbekannt", "application/octet-stream", b"\x7fELF\0\0\0\x01\x02\x03\x04\x05"),
        ("notiz.txt", "text/plain", b"Gr\xfc\xdfe"),
    ] {
        let id = upload(&t, &token, name, ty, body).await;
        assert!(pages(&t, &token, &id).await >= 1, "{name}");
        read(&t, &token, &id).await;
        assert!(pages(&t, &token, &id).await >= 1, "{name}, after reading");
        let (s, b) = get(&t, &token, &format!("/api/documents/{id}/quality")).await;
        assert_eq!(s, StatusCode::OK);
        assert_eq!(serde_json::from_slice::<Value>(&b).unwrap()["size"], body.len(), "{name}");
    }
    assert_eq!(get(&t, &token, "/api/documents/gibtsnicht/pdf").await.0, StatusCode::NOT_FOUND);
}

/// A page made without LibreOffice is only for now: with it back, the real one comes.
#[tokio::test]
async fn office_files_and_old_texts_are_read_too() {
    let (t, _) = setup(None);
    let token = login(&t).await;
    // What pdftotext finds in the PDF the stand-in for LibreOffice makes.
    let bin = t.data.parent().unwrap().join("bin");
    fake_program(&bin, "pdftotext", "Rechnung Nr. 4711 vom 01.12.2026\nGesamtbetrag 42,00 EUR");
    let docx = upload(&t, &token, "Brief.docx", "application/octet-stream", b"PK\x03\x04 fake").await;
    read(&t, &token, &docx).await;
    let old = upload(&t, &token, "alt.txt", "text/plain", b"Gr\xfc\xdfe aus K\xf6ln").await;
    read(&t, &token, &old).await;
    for (id, want) in [(docx, "4711"), (old, "Grüße aus Köln")] {
        let r: Value =
            serde_json::from_slice(&get(&t, &token, &format!("/api/documents/{id}/details")).await.1).unwrap();
        assert_eq!(r["status"], "done", "{r}");
        assert!(r["text"].as_str().unwrap().contains(want), "{r}");
    }
}

#[tokio::test]
async fn a_stopgap_is_not_kept() {
    let (t, _) = setup(Some("/nonexistent/soffice"));
    let token = login(&t).await;
    let id = upload(&t, &token, "Brief.docx", "application/octet-stream", b"PK\x03\x04 fake").await;
    read(&t, &token, &id).await;
    pages(&t, &token, &id).await;
    assert!(!t.data.join("blobs").join(format!("{id}.pdf")).exists());
}
