//! Medical files (DICOM, CDA) from upload to viewer.

use std::io::{Cursor, Write};

use axum::body::Body;
use axum::http::StatusCode;
use serde_json::Value;

use crate::documents::{authed, call};
use crate::imports::{login, setup};

/// A CT slice of 2 × 2 pixels, explicit VR little endian, written by hand.
fn slice(number: u8) -> Vec<u8> {
    let element = |group: u16, el: u16, vr: &str, v: &[u8]| {
        let mut out = [group.to_le_bytes(), el.to_le_bytes()].concat();
        out.extend(vr.bytes());
        let mut v = v.to_vec();
        if v.len() % 2 == 1 {
            v.push(if vr == "UI" { 0 } else { b' ' });
        }
        if matches!(vr, "OB" | "OW") {
            out.extend([0, 0]);
            out.extend((v.len() as u32).to_le_bytes());
        } else {
            out.extend((v.len() as u16).to_le_bytes());
        }
        out.extend(v);
        out
    };
    let uid = format!("1.2.3.{number}");
    let meta = [
        element(2, 1, "OB", &[0, 1]),
        element(2, 2, "UI", b"1.2.840.10008.5.1.4.1.1.2"),
        element(2, 3, "UI", uid.as_bytes()),
        element(2, 0x10, "UI", b"1.2.840.10008.1.2.1"),
        element(2, 0x12, "UI", b"1.2.3"),
    ]
    .concat();
    let mut out = vec![0; 128];
    out.extend(b"DICM");
    out.extend(element(2, 0, "UL", &(meta.len() as u32).to_le_bytes()));
    out.extend(meta);
    for (g, e, vr, v) in [
        (8, 0x16, "UI", &b"1.2.840.10008.5.1.4.1.1.2"[..]),
        (8, 0x18, "UI", uid.as_bytes()),
        (8, 0x20, "DA", b"20261103"),
        (8, 0x60, "CS", b"CT"),
        (8, 0x80, "LO", b"Radiologie Beispielstadt"),
        (8, 0x1030, "LO", b"KOPF"),
        (0x20, 0xe, "UI", b"1.2.3"),
        (0x20, 0x11, "IS", b"1"),
        (0x20, 0x13, "IS", number.to_string().as_bytes()),
        (0x28, 2, "US", &[1, 0]),
        (0x28, 4, "CS", b"MONOCHROME2"),
        (0x28, 0x10, "US", &[2, 0]),
        (0x28, 0x11, "US", &[2, 0]),
        (0x28, 0x100, "US", &[16, 0]),
        (0x28, 0x101, "US", &[12, 0]),
        (0x28, 0x102, "US", &[11, 0]),
        (0x28, 0x103, "US", &[0, 0]),
        (0x7fe0, 0x10, "OW", &[0, 0, 0, 4, 0, 8, 0, 12]),
    ] {
        out.extend(element(g, e, vr, v));
    }
    out
}

/// Uploads a file and waits until the server is through with it.
async fn upload(t: &crate::documents::T, token: &str, name: &str, kind: &str, body: Vec<u8>) -> Value {
    let req = authed("POST", "/api/documents", token)
        .header("content-type", kind)
        .header("x-filename", name)
        .body(Body::from(body))
        .unwrap();
    assert!(call(t, req).await.0.is_success());
    for _ in 0..1500 {
        let doc = crate::imports::documents(t, token).await.into_iter().find(|d| d["filename"] == name).unwrap();
        if doc["status"] != "pending" {
            return doc;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("never read");
}

async fn get(t: &crate::documents::T, token: &str, path: String) -> (StatusCode, Vec<u8>) {
    call(t, authed("GET", &path, token).body(Body::empty()).unwrap()).await
}

#[tokio::test]
async fn a_ct_zip_opens_as_pdf_and_stays_what_it_is() {
    let t = setup("");
    let token = login(&t).await;
    // Draws a page of 3 × 3 pixels.
    std::fs::write(
        t._dir.path().join("bin/pdftoppm"),
        "#!/bin/sh\ncat >/dev/null\nprintf 'P6\\n3 3\\n255\\n123456789123456789123456789'\n",
    )
    .unwrap();
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in [("viewer.exe", vec![b'M'; 300]), ("0/1", slice(2)), ("0/2", slice(1))] {
        z.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(&bytes).unwrap();
    }
    let zip = z.finish().unwrap().into_inner();
    let doc = upload(&t, &token, "ct.zip", "application/zip", zip.clone()).await;
    assert_eq!((doc["status"].as_str(), doc["dicom"].as_bool()), (Some("done"), Some(true)), "{doc}");
    assert_eq!((doc["fields"]["title"].as_str(), doc["pages"].as_u64()), (Some("CT: KOPF"), Some(2)), "{doc}");
    assert_eq!(doc["photos"], Value::Null, "nothing for Immich: {doc}");
    let id = doc["id"].as_str().unwrap();
    let (s, pdf) = get(&t, &token, format!("/api/documents/{id}/pdf")).await;
    assert!(s == StatusCode::OK && pdf.starts_with(b"%PDF"));
    let (s, page) = get(&t, &token, format!("/api/documents/{id}/pages/1")).await;
    assert!(s == StatusCode::OK && !page.is_empty());
    let (_, ct) = get(&t, &token, format!("/api/documents/{id}/ct")).await;
    let ct: Value = serde_json::from_slice(&ct).unwrap();
    assert_eq!((&ct["series"][0]["count"], &ct["series"][0]["volume"]), (&2.into(), &false.into()), "{ct}");
    for _ in 0..2 {
        // Made, then from the cache.
        let (s, volume) = get(&t, &token, format!("/api/documents/{id}/ct/0")).await;
        let parts = uwudocs_server::picture::frames(&volume).unwrap();
        assert!(s == StatusCode::OK && parts[0].starts_with(b"{\"size\":[2,2,2]"));
    }
    let (s, one) = get(&t, &token, format!("/api/documents/{id}/ct/0/1")).await;
    assert_eq!(
        (s, uwudocs_server::picture::frames(&one).unwrap()[1]),
        (StatusCode::OK, &[0, 0, 0, 4, 0, 8, 0, 12][..])
    );
    assert_eq!(get(&t, &token, format!("/api/documents/{id}/ct/0/2")).await.0, StatusCode::NOT_FOUND);
    assert_eq!(get(&t, &token, format!("/api/documents/{id}/ct/1")).await.0, StatusCode::NOT_FOUND);
    assert!(get(&t, &token, format!("/api/documents/{id}")).await.1 == zip, "the original is untouched");
}

#[tokio::test]
async fn a_cda_letter_is_read_and_another_zip_is_no_ct() {
    let t = setup("");
    let token = login(&t).await;
    let xml = r#"<ClinicalDocument xmlns="urn:hl7-org:v3"><title>Arztbrief</title><effectiveTime value="20261103"/>
<component><structuredBody><component><section><title>Diagnosen</title><text>Husten</text></section></component></structuredBody></component></ClinicalDocument>"#;
    let doc = upload(&t, &token, "brief.xml", "text/xml", xml.into()).await;
    assert_eq!((doc["status"].as_str(), doc["fields"]["title"].as_str()), (Some("done"), Some("Arztbrief")), "{doc}");
    assert_eq!((doc["fields"]["date"].as_str(), doc["dicom"].as_bool()), (Some("2026-11-03"), Some(false)), "{doc}");
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    z.start_file("a.txt", zip::write::SimpleFileOptions::default()).unwrap();
    z.write_all(b"hallo").unwrap();
    let doc = upload(&t, &token, "a.zip", "application/zip", z.finish().unwrap().into_inner()).await;
    assert_eq!(doc["dicom"].as_bool(), Some(false), "{doc}");
}
