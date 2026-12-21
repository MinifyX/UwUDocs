//! What the web viewer needs beyond the stored file: any document as PDF (see `anyview`; cached
//! encrypted beside the blob) and mails taken apart (headers, bodies, inline pictures, attachments).

use std::collections::HashSet;
use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, header};
use axum::response::IntoResponse;
use base64::Engine;
use mail_parser::MimeHeaders;
use serde_json::{Value, json};

use crate::documents::{blob_path, is_mail_meta, meta_of, plaintext};
use crate::{ApiError, AppState, Session};

/// Inline pictures of a mail larger than this are left out of its HTML.
const MAX_INLINE_PICTURE: usize = 5 * 1024 * 1024;
/// All inlined pictures of one mail together: the HTML may name the same picture any number of times.
const MAX_INLINE_TOTAL: usize = 25 * 1024 * 1024;

/// Where the PDF made for viewing is cached, encrypted like the blob next to it.
pub(crate) fn pdf_cache(st: &AppState, id: &str) -> std::path::PathBuf {
    blob_path(st, &format!("{id}.pdf"))
}

/// Where the series of a CT or MRI study are cached, encrypted too: `list` and one file each.
fn ct_cache(st: &AppState, id: &str) -> std::path::PathBuf {
    blob_path(st, &format!("{id}.ct"))
}

/// Drops everything made of a document for viewing: it changed or is gone.
pub(crate) async fn forget(st: &AppState, id: &str) {
    let _ = tokio::fs::remove_file(pdf_cache(st, id)).await;
    let _ = tokio::fs::remove_dir_all(ct_cache(st, id)).await;
}

/// One conversion at a time, checked against the cache once its turn comes: the viewer and a
/// thumbnail asking at once convert once.
static CONVERTING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
/// Requests waiting for their turn; past this many the next is refused.
static WAITING: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
const MAX_WAITING: usize = 64;

async fn cached_pdf(s: &Arc<Session>, path: &std::path::Path, aad: &str) -> Option<Vec<u8>> {
    let sealed = tokio::fs::read(path).await.ok()?;
    let (k, a) = (s.clone(), aad.to_owned());
    let pdf =
        tokio::task::spawn_blocking(move || k.data_key.decrypt_chunked(a.as_bytes(), &sealed)).await.ok()?.ok()?;
    Some(pdf.to_vec())
}

/// Any document as a PDF to look at (see `anyview`): from the cache, else converted now and
/// cached. `dicom`: just found to be CT, MRI or X-ray pictures, not yet noted with the document.
pub(crate) async fn shown_pdf(st: &AppState, s: &Arc<Session>, id: &str, dicom: bool) -> Result<Vec<u8>, ApiError> {
    use std::sync::atomic::Ordering;
    // Its own associated data: the cached PDF can never pass for the document itself.
    let aad = format!("{id}.pdf");
    let path = pdf_cache(st, id);
    if let Some(pdf) = cached_pdf(s, &path, &aad).await {
        return Ok(pdf);
    }
    if WAITING.fetch_add(1, Ordering::SeqCst) >= MAX_WAITING {
        WAITING.fetch_sub(1, Ordering::SeqCst);
        return Err(ApiError::Unprocessable("Gerade werden viele Dateien umgewandelt. Bitte gleich noch einmal."));
    }
    let turn = CONVERTING.lock().await;
    WAITING.fetch_sub(1, Ordering::SeqCst);
    if let Some(pdf) = cached_pdf(s, &path, &aad).await {
        return Ok(pdf);
    }
    let plain = plaintext(st, s, id).await?;
    let m = meta_of(st, s, id).ok_or(ApiError::NotFound)?;
    let read = crate::documents::read_so_far(st, s, id);
    let health = if dicom { Some("dicom") } else { read.health.as_deref() };
    let pictures = if health == Some("dicom") {
        let made = st.extractor.dicom_pdf(&plain).await;
        made.inspect_err(|e| tracing::warn!("document {id}: DICOM pictures not converted: {e}")).ok()
    } else {
        None
    };
    let (pdf, keep) = match (pictures, health) {
        (Some(pdf), _) => (pdf, true),
        // Doctor's letters and records: the readable text, not the XML or JSON around it.
        (None, Some("cda" | "fhir")) => {
            crate::anyview::pdf(&st.extractor, read.text.as_bytes(), "", "text/plain", "").await
        }
        (None, _) => {
            let (pdf, keep) =
                crate::anyview::pdf(&st.extractor, &plain, &m.filename, &m.content_type, &read.text).await;
            // Not read yet, it may still turn out to be something better.
            (pdf, keep && read.done && health.is_none())
        }
    };
    drop(plain);
    if !keep {
        return Ok(pdf);
    }
    let (k, p) = (s.clone(), pdf.clone());
    let sealed = tokio::task::spawn_blocking(move || k.data_key.encrypt_chunked(aad.as_bytes(), &p)).await?;
    let tmp = blob_path(st, &format!("{id}.pdf.tmp"));
    tokio::fs::write(&tmp, &sealed).await?;
    tokio::fs::rename(&tmp, &path).await?;
    drop(turn);
    // Deleted for good while converting: no cache may outlive the document.
    if meta_of(st, s, id).is_none() {
        let _ = tokio::fs::remove_file(&path).await;
    }
    Ok(pdf)
}

/// Any document as a PDF, for the viewer.
pub async fn pdf(
    State(st): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let s = st.session(&headers)?;
    meta_of(&st, &s, &id).ok_or(ApiError::NotFound)?;
    let pdf = shown_pdf(&st, &s, &id, false).await?;
    Ok(([(header::CONTENT_TYPE, "application/pdf"), (header::CACHE_CONTROL, "no-store")], pdf))
}

/// A part of a CT or MRI study (`name`), from the cache or made now by `dicom <args>`.
async fn ct_part(st: &AppState, s: &Arc<Session>, id: &str, name: &str, args: &[&str]) -> Result<Vec<u8>, ApiError> {
    // One at a time, so two views asking at once make it once.
    static MAKING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    const FAILED: ApiError = ApiError::Unprocessable("Die Schichten lassen sich nicht lesen");
    let aad = format!("{id}.ct.{name}");
    let dir = ct_cache(st, id);
    let path = dir.join(name);
    if let Some(made) = cached_pdf(s, &path, &aad).await {
        return Ok(made);
    }
    let _turn = MAKING.lock().await;
    if let Some(made) = cached_pdf(s, &path, &aad).await {
        return Ok(made);
    }
    let plain = plaintext(st, s, id).await?;
    let made = st.extractor.dicom_ct(args, &plain).await.ok_or(FAILED)?;
    drop(plain);
    let (k, p) = (s.clone(), made.clone());
    let sealed = tokio::task::spawn_blocking(move || k.data_key.encrypt_chunked(aad.as_bytes(), &p)).await?;
    tokio::fs::create_dir_all(&dir).await?;
    let tmp = dir.join(format!("{name}.tmp"));
    tokio::fs::write(&tmp, &sealed).await?;
    tokio::fs::rename(&tmp, &path).await?;
    if meta_of(st, s, id).is_none() {
        forget(st, id).await;
    }
    Ok(made)
}

/// The series of a study (see `ct::Series`); an empty list for other documents.
async fn ct_series(st: &AppState, s: &Arc<Session>, id: &str) -> Result<Vec<crate::ct::Series>, ApiError> {
    meta_of(st, s, id).ok_or(ApiError::NotFound)?;
    if crate::documents::read_so_far(st, s, id).health.as_deref() != Some("dicom") {
        return Ok(Vec::new());
    }
    let list = ct_part(st, s, id, "list", &["series"]).await?;
    serde_json::from_slice(&list).map_err(|_| ApiError::Unprocessable("Die Schichten lassen sich nicht lesen"))
}

/// The gray series of a CT, MRI or X-ray study.
pub async fn ct(
    State(st): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let s = st.session(&headers)?;
    let series: Vec<Value> = ct_series(&st, &s, &id)
        .await?
        .iter()
        .map(|s| {
            json!({
                "name": s.name,
                "modality": s.modality,
                "volume": s.volume,
                "count": s.slices.len(),
                // The axis (0 x, 1 y, 2 z) the slices were taken along.
                "along": s.axes.iter().position(|a| *a == 2),
                "window": s.window,
                "invert": s.invert,
            })
        })
        .collect();
    Ok(Json(json!({ "series": series })))
}

/// One series as a volume (see `ct::volume`).
pub async fn ct_volume(
    State(st): State<AppState>,
    headers: HeaderMap,
    Path((id, n)): Path<(String, usize)>,
) -> Result<impl IntoResponse, ApiError> {
    let s = st.session(&headers)?;
    let list = ct_series(&st, &s, &id).await?;
    let series = serde_json::to_string(list.get(n).ok_or(ApiError::NotFound)?).map_err(anyhow::Error::from)?;
    let volume = ct_part(&st, &s, &id, &n.to_string(), &["volume", &series]).await?;
    Ok(([(header::CONTENT_TYPE, "application/octet-stream"), (header::CACHE_CONTROL, "no-store")], volume))
}

/// One slice in full (see `ct::single`). Not cached: asked for when a person stops at it.
pub async fn ct_slice(
    State(st): State<AppState>,
    headers: HeaderMap,
    Path((id, n, slice)): Path<(String, usize, usize)>,
) -> Result<impl IntoResponse, ApiError> {
    let s = st.session(&headers)?;
    let list = ct_series(&st, &s, &id).await?;
    let mut series = list.into_iter().nth(n).filter(|l| slice < l.slices.len()).ok_or(ApiError::NotFound)?;
    // Only this slice goes along, however many there are.
    let along = series.axes.iter().position(|a| *a == 2).unwrap_or(2);
    let stored = if series.flip[along] { series.slices.len() - 1 - slice } else { slice };
    series.slices = vec![series.slices[stored]];
    let series = serde_json::to_string(&series).map_err(anyhow::Error::from)?;
    let plain = plaintext(&st, &s, &id).await?;
    let out = st.extractor.dicom_ct(&["slice", &series, "0"], &plain).await;
    let out = out.ok_or(ApiError::Unprocessable("Die Schicht lässt sich nicht lesen"))?;
    Ok(([(header::CONTENT_TYPE, "application/octet-stream"), (header::CACHE_CONTROL, "no-store")], out))
}

/// How good a file is, to compare two of them: its size and hash, the pixels and dots per inch of a
/// scan or photo, and whether a PDF has text.
pub async fn quality(
    State(st): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let s = st.session(&headers)?;
    meta_of(&st, &s, &id).ok_or(ApiError::NotFound)?;
    let plain = plaintext(&st, &s, &id).await?;
    let (scan, words) = if crate::extract::is_pdf(&plain) {
        tokio::join!(st.extractor.scan_size(&plain), st.extractor.has_words(&plain))
    } else {
        let size = imagesize::blob_size(&plain).ok();
        (size.and_then(|s| Some((u32::try_from(s.width).ok()?, u32::try_from(s.height).ok()?, 0))), false)
    };
    Ok(Json(json!({
        "size": plain.len(),
        "sha256": crate::documents::sha256_hex(&plain),
        "width": scan.map(|p| p.0),
        "height": scan.map(|p| p.1),
        "dpi": scan.map(|p| p.2).filter(|d| *d > 0),
        "text": words,
    })))
}

/// The plaintext of a filed mail; 404 for other documents.
async fn mail_bytes(st: &AppState, headers: &HeaderMap, id: &str) -> Result<Vec<u8>, ApiError> {
    let s = st.session(headers)?;
    let m = meta_of(st, &s, id).ok_or(ApiError::NotFound)?;
    if !is_mail_meta(&m) {
        return Err(ApiError::NotFound);
    }
    plaintext(st, &s, id).await
}

/// A filed mail taken apart: headers, HTML (inline pictures as data: URLs) and text, attachments.
pub async fn mail(
    State(st): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let raw = mail_bytes(&st, &headers, &id).await?;
    // Off the runtime: a large mail must not stall other requests.
    let v = tokio::task::spawn_blocking(move || mail_json(&raw)).await?;
    Ok(Json(v.ok_or(ApiError::Unprocessable("Mail nicht lesbar"))?))
}

/// Attachment `index` (as listed by `mail`), for download.
pub async fn attachment(
    State(st): State<AppState>,
    headers: HeaderMap,
    Path((id, index)): Path<(String, u32)>,
) -> Result<impl IntoResponse, ApiError> {
    let raw = mail_bytes(&st, &headers, &id).await?;
    let part = tokio::task::spawn_blocking(move || {
        let m = mail_parser::MessageParser::default().parse(&raw)?;
        let p = m.attachment(index)?;
        Some((mime(p), p.contents().to_vec()))
    })
    .await?
    .ok_or(ApiError::NotFound)?;
    let ct = if header::HeaderValue::from_str(&part.0).is_ok() { part.0 } else { "application/octet-stream".into() };
    Ok((
        [
            (header::CONTENT_TYPE, ct),
            (header::CONTENT_DISPOSITION, "attachment".to_owned()),
            (header::CACHE_CONTROL, "no-store".to_owned()),
        ],
        part.1,
    ))
}

fn mime(p: &mail_parser::MessagePart) -> String {
    p.content_type().map_or_else(
        || "application/octet-stream".to_owned(),
        |c| format!("{}/{}", c.ctype(), c.subtype().unwrap_or("octet-stream")).to_ascii_lowercase(),
    )
}

fn mail_json(raw: &[u8]) -> Option<Value> {
    let m = mail_parser::MessageParser::default().parse(raw)?;
    let html = m.html_part(0).filter(|p| p.is_text_html()).and_then(|p| p.text_contents());
    let text = m.text_part(0).filter(|p| !p.is_text_html()).and_then(|p| p.text_contents());
    let cid = regex::Regex::new(r#"(?i)cid:([^"'\s)>]+)"#).expect("valid regex");
    let mut used = HashSet::new();
    let mut total = 0;
    let html = html.map(|h| {
        cid.replace_all(h, |c: &regex::Captures| {
            let want = &c[1];
            let found = m
                .attachments()
                .enumerate()
                .find(|(_, p)| p.content_id().is_some_and(|id| id.trim_matches(['<', '>']).eq_ignore_ascii_case(want)));
            match found {
                Some((i, p))
                    if matches!(mime(p).as_str(), "image/png" | "image/jpeg" | "image/gif" | "image/webp")
                        && p.len() <= MAX_INLINE_PICTURE
                        && total + p.len() <= MAX_INLINE_TOTAL =>
                {
                    total += p.len();
                    used.insert(i);
                    let b64 = base64::engine::general_purpose::STANDARD.encode(p.contents());
                    format!("data:{};base64,{b64}", mime(p))
                }
                // Unknown, too large or no picture: left out, never fetched from elsewhere.
                _ => String::new(),
            }
        })
        .into_owned()
    });
    let attachments: Vec<Value> = m
        .attachments()
        .enumerate()
        .filter(|(i, _)| !used.contains(i))
        .map(|(i, p)| json!({ "index": i, "name": p.attachment_name(), "content_type": mime(p), "size": p.len() }))
        .collect();
    Some(json!({
        "subject": m.subject(),
        "from": crate::extract::people(m.from()).into_iter().next(),
        "to": crate::extract::people(m.to()),
        "cc": crate::extract::people(m.cc()),
        "date": m.date().map(mail_parser::DateTime::to_rfc3339),
        "html": html,
        "text": text,
        "attachments": attachments,
    }))
}

#[cfg(test)]
mod tests {
    #[test]
    fn inline_pictures_are_capped_in_total() {
        let pic = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, vec![0u8; 1024 * 1024]);
        let refs = "<img src=\"cid:p\">".repeat(40);
        let raw = format!(
            "From: a@example.com\r\nSubject: s\r\nMIME-Version: 1.0\r\nContent-Type: multipart/related; boundary=b\r\n\r\n\
             --b\r\nContent-Type: text/html\r\n\r\n{refs}\r\n\
             --b\r\nContent-Type: image/png\r\nContent-ID: <p>\r\nContent-Transfer-Encoding: base64\r\n\r\n{pic}\r\n--b--\r\n"
        );
        let v = super::mail_json(raw.as_bytes()).expect("parses");
        assert_eq!(v["html"].as_str().expect("html").matches("data:image/png").count(), 25);
    }
}
