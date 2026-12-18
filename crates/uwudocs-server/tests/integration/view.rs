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
    assert_eq!(get(&t, &token, &format!("/api/documents/{id}/pdf")).await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn office_files_are_converted_once_cached_encrypted_and_erased_with_the_document() {
    let (t, calls) = setup(None);
    let token = login(&t).await;
    let id = upload(&t, &token, "Brief.docx", "application/octet-stream", b"PK fake docx").await;
    let runs = || std::fs::read_to_string(&calls).unwrap_or_default().lines().count();

    for _ in 0..2 {
        let (s, b) = get(&t, &token, &format!("/api/documents/{id}/pdf")).await;
        assert_eq!(s, StatusCode::OK);
        assert_eq!(b, b"%PDF-1.4 fake");
    }
    assert_eq!(runs(), 1, "the second time comes from the cache");
    let cache = t.data.join("blobs").join(format!("{id}.pdf"));
    assert!(!std::fs::read(&cache).unwrap().windows(4).any(|w| w == b"%PDF"), "cache is encrypted");

    // By type alone, too; PDFs themselves are not converted.
    let ods = upload(&t, &token, "tabelle", "application/vnd.oasis.opendocument.spreadsheet", b"PK fake").await;
    assert_eq!(get(&t, &token, &format!("/api/documents/{ods}/pdf")).await.0, StatusCode::OK);
    let pdf = upload(&t, &token, "scan.pdf", "application/pdf", b"%PDF-1.4 x").await;
    assert_eq!(get(&t, &token, &format!("/api/documents/{pdf}/pdf")).await.0, StatusCode::NOT_FOUND);

    let del = |path: String| call(&t, authed("DELETE", &path, &token).body(Body::empty()).unwrap());
    assert_eq!(del(format!("/api/documents/{id}")).await.0, StatusCode::OK);
    assert!(cache.exists(), "the bin keeps it");
    assert_eq!(del(format!("/api/trash/{id}")).await.0, StatusCode::OK);
    assert!(!cache.exists(), "deleted for good with the document");
}

#[tokio::test]
async fn without_libreoffice_office_files_say_so() {
    let (t, _) = setup(Some("/nonexistent/soffice"));
    let token = login(&t).await;
    let id = upload(&t, &token, "Brief.odt", "application/vnd.oasis.opendocument.text", b"PK fake").await;
    let (s, b) = get(&t, &token, &format!("/api/documents/{id}/pdf")).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(serde_json::from_slice::<Value>(&b).unwrap()["error"], "Umwandlung nicht verfügbar");
}
