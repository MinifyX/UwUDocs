//! Upload, list, download and delete documents. Files and their names are stored encrypted with
//! the owner's data key; the document id is bound into the ciphertext so files cannot be swapped.

use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, header};
use axum::response::IntoResponse;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use std::sync::Arc;

use uwudocs_recognize::Fields;

use rusqlite::OptionalExtension;

use crate::{ApiError, AppState, Session, random_token};

pub const MAX_UPLOAD: usize = 100 * 1024 * 1024;

/// Text and fields, sealed together in `documents.extracted`.
#[derive(Serialize, Deserialize, Default)]
pub(crate) struct Extracted {
    pub(crate) text: String,
    pub(crate) fields: Fields,
    /// The person changed the fields by hand.
    #[serde(default)]
    pub(crate) edited: bool,
    /// `uwudocs_recognize::VERSION` that found the fields; older ones are sorted again at login.
    #[serde(default)]
    version: u32,
    /// Ids of the areas (see `areas`) it sits in; none, one or several.
    #[serde(default)]
    areas: Vec<String>,
    /// Before several areas: the one area. Read once into `areas`.
    #[serde(default, skip_serializing)]
    area: Option<String>,
    /// The person chose `areas` (maybe none) by hand.
    #[serde(default)]
    area_by_hand: bool,
    /// Pages read; a PDF with more is cut off at `extract::MAX_PAGES`.
    #[serde(default)]
    pages: u32,
    /// What makes the scan hard to read (see `extract::quality`); `quality_ok`: the person said
    /// it is fine.
    #[serde(default)]
    pub(crate) quality: Vec<String>,
    #[serde(default)]
    quality_ok: bool,
    /// A picture lying turned: the viewer turns it this far clockwise.
    #[serde(default)]
    turned: i64,
    /// Of the stored file, for finding the same file twice.
    #[serde(default)]
    pub(crate) sha256: String,
    /// Another copy of the same document (this one is the worse or later one), and the documents
    /// the person said are no copy of it.
    #[serde(default)]
    pub(crate) duplicate_of: Option<String>,
    #[serde(default)]
    pub(crate) not_duplicate: Vec<String>,
    /// The document this one likely goes on from (its pages belong after that one's), and the
    /// documents the person said it does not belong to.
    #[serde(default)]
    pub(crate) merge_with: Option<String>,
    #[serde(default)]
    pub(crate) not_together: Vec<String>,
    /// A scan of photos on their way to Immich (see `immich`); `not_photo`: the person said no.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) photos: Option<crate::immich::Photos>,
    #[serde(default)]
    pub(crate) not_photo: bool,
    /// Pages made readable (see `picture::enhance`) and pages with scanner streaks wiped out (see
    /// `picture::find_streaks`); the original lies in the bin as this document.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) enhanced_from: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) enhanced_pages: Vec<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) streak_pages: Vec<u32>,
    /// Pages (from 1) the person cropped (see `pdf::crop`): the file is as they want it, no longer
    /// split, enhanced or taken for photos on its own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) cropped: Vec<u32>,
    /// Pages turned by a few degrees so that their lines lie level.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) straightened: Vec<u32>,
    /// Pages of the original that are left out: empty ones, and those the person took out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) removed: Vec<u32>,
    /// The person took pages out themselves: like `cropped`, nothing more happens on its own.
    #[serde(default)]
    pub(crate) by_hand: bool,
    /// The person undid the enhancing: never again.
    #[serde(default)]
    pub(crate) no_enhance: bool,
    /// Pages (from 1) where another document may begin: a question to the person (sure ones are
    /// split right away); `not_split`: the person said it is one document.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) split_at: Vec<u32>,
    #[serde(default)]
    pub(crate) not_split: bool,
    /// Why another document may begin at the pages of `split_at`, in words for the person.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) split_why: Vec<SplitWhy>,
    /// The main paper of the purchase this one belongs to (see `uwudocs_recognize::purchase`):
    /// only that one counts in sums. `not_purchase`: the person said it does not belong there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) same_purchase: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) not_purchase: Vec<String>,
    /// Paid: it says so, or a payment receipt of its purchase does.
    #[serde(default)]
    pub(crate) paid: bool,
    /// A paper to keep safe (see `uwudocs_recognize::important`); the person's choice wins.
    #[serde(default)]
    important: bool,
    /// A medical data file: "dicom", "cda" or "fhir" (see `health`). It names its own fields.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    health: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    important_by_hand: Option<bool>,
}

#[derive(Serialize, Deserialize, Clone, Default)]
pub(crate) struct SplitWhy {
    /// Page, from 1.
    at: u32,
    reasons: Vec<String>,
}

impl Extracted {
    /// The person changed the pages: they are as they want them.
    fn pages_by_hand(&self) -> bool {
        self.by_hand || !self.cropped.is_empty()
    }

    /// Leaves out these pages (as numbered now): the notes on the others move up.
    fn without(&mut self, gone: &[u32]) {
        // As numbered in the original.
        let mut left = (1..).filter(|n| !self.removed.contains(n));
        let last = gone.iter().max().copied().unwrap_or(0);
        let original: Vec<u32> = left.by_ref().take(last as usize).collect();
        self.removed.extend(gone.iter().filter_map(|&n| original.get(n as usize - 1).copied()));
        self.removed.sort_unstable();
        for list in [&mut self.enhanced_pages, &mut self.streak_pages, &mut self.straightened, &mut self.cropped] {
            list.retain(|n| !gone.contains(n));
            for n in list.iter_mut() {
                *n -= gone.iter().filter(|g| **g < *n).count() as u32;
            }
        }
    }
}

/// The pages where another document may begin, and why.
fn split_questions(pages: &[&str]) -> (Vec<u32>, Vec<SplitWhy>) {
    uwudocs_recognize::pages::cuts_why(pages)
        .into_iter()
        .filter_map(|(i, _, reasons)| u32::try_from(i + 1).ok().map(|at| (at, SplitWhy { at, reasons })))
        .unzip()
}

pub(crate) fn extracted_aad(id: &str) -> Vec<u8> {
    [id.as_bytes(), b":extracted"].concat()
}

/// Text kept per document, and how much of it the recognition reads.
const MAX_TEXT: usize = 1024 * 1024;
const RECOGNIZE_CHARS: usize = 64 * 1024;
/// Total time for reading one document.
const PROCESS_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(600);
/// Raised when scan preparation (turning, splitting, quality) changes: documents prepared by an
/// older one go through it again after login.
pub const PREPARED: i64 = 1;
/// Raised when the search for scanner streaks, tilted and empty pages changes: documents looked at by an older one are
/// looked at again after login (see `check_streaks`).
pub const STREAKS: i64 = 2;
/// Days a document stays in the bin.
const KEEP_TRASHED_DAYS: i64 = 30;

fn truncate(mut s: String, max: usize) -> String {
    if s.len() > max {
        let mut end = max;
        while !s.is_char_boundary(end) {
            end -= 1;
        }
        s.truncate(end);
    }
    s
}

/// A live session of the owner, else the owner's key held by the server: background work runs
/// without anybody logged in.
pub(crate) fn session_of(st: &AppState, user_id: i64) -> Option<Arc<Session>> {
    let live = st.sessions.lock().expect("sessions lock").values().find(|x| x.user_id == user_id).cloned();
    live.or_else(|| crate::accounts::held(st, user_id))
}

/// Marks the owner's job as running; when it already runs, asks it to run once more and says false.
pub(crate) fn start_job(st: &AppState, key: (&'static str, i64)) -> bool {
    let mut jobs = st.jobs.lock().expect("jobs lock");
    if let Some(again) = jobs.get_mut(&key) {
        *again = true;
        return false;
    }
    jobs.insert(key, false);
    true
}

/// After a run: true when the job was asked for again meanwhile; otherwise it ends.
pub(crate) fn job_again(st: &AppState, key: (&'static str, i64)) -> bool {
    let mut jobs = st.jobs.lock().expect("jobs lock");
    if jobs.get(&key) == Some(&true) {
        jobs.insert(key, false);
        return true;
    }
    jobs.remove(&key);
    false
}

/// Missing or broken file: nothing can ever read it.
fn give_up(st: &AppState, id: &str) {
    tracing::warn!("document {id} cannot be decrypted, marking it unreadable");
    let res = st.db.lock().expect("db lock").execute(
        "UPDATE documents SET status = 'unreadable', prepared = ?2, streaks = ?3 WHERE id = ?1",
        rusqlite::params![id, PREPARED, STREAKS],
    );
    if let Err(e) = res {
        tracing::error!("marking document unreadable: {e}");
    }
}

/// Reads one document and recognises fields while the owner's key is unlocked; only the sealed
/// result is stored. New documents (`pending`) and older ones prepared by an older `PREPARED`:
/// pages lying turned are put upright in the stored PDF, a pile of documents scanned as one is
/// split into its documents (the pile goes to the bin), the scan's quality is checked. What the
/// person set (fields, areas, dismissed notes) stays. Holds one of the processing slots throughout.
async fn process(st: &AppState, s: &Arc<Session>, id: &str) {
    let Ok(_turn) = st.processing.clone().acquire_owned().await else { return };
    let Some((status, old_sealed)) = st
        .db
        .lock()
        .expect("db lock")
        .query_row("SELECT status, extracted FROM documents WHERE id = ?1", [id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Option<Vec<u8>>>(1)?))
        })
        .optional()
        .ok()
        .flatten()
    else {
        return;
    };
    let fresh = status == "pending";
    let old = open_extracted(s, id, old_sealed.as_deref()).ok().flatten();
    let blob = match tokio::fs::read(blob_path(st, id)).await {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return give_up(st, id),
        Err(e) => return tracing::error!("reading document {id}: {e}"),
    };
    let (key, aad) = (s.clone(), id.to_owned());
    let Ok(Ok(plain)) = tokio::task::spawn_blocking(move || key.data_key.decrypt_chunked(aad.as_bytes(), &blob)).await
    else {
        return give_up(st, id);
    };
    let Some(meta) = meta_of(st, s, id) else { return give_up(st, id) };
    let mail = is_mail_meta(&meta);
    let health = if crate::dicom::maybe(&plain) {
        st.extractor.dicom_info(&plain).await
    } else {
        let plain = plain.clone();
        tokio::task::spawn_blocking(move || crate::health::read(&plain)).await.ok().flatten()
    };
    if let Some(h) = health {
        let old = old.unwrap_or_default();
        let sha256 = sha256_hex(&plain);
        drop(plain);
        // What an earlier version made of it to look at, without knowing what it is.
        if old.health.as_deref() != Some(h.format.as_str()) {
            let _ = tokio::fs::remove_file(crate::view::pdf_cache(st, id)).await;
        }
        // Now, not at the first look: a large CT takes a while. Failing here, the viewer tries again.
        if h.format == "dicom"
            && let Err(e) = crate::view::shown_pdf(st, s, id, true).await
        {
            tracing::warn!("document {id}: DICOM pictures not converted: {e:?}");
        }
        let fields = Fields {
            kind: Some(uwudocs_recognize::Kind::MedicalReport),
            title: Some(h.title),
            sender: h.sender,
            date: h.date,
            ..Fields::default()
        };
        let ex = Extracted {
            text: truncate(h.text, MAX_TEXT),
            fields: if old.edited { old.fields.clone() } else { fields },
            version: uwudocs_recognize::VERSION,
            pages: h.pages,
            sha256,
            health: Some(h.format),
            ..old
        };
        return save_processed(st, s, id, "done", &ex, fresh, old_sealed.as_deref());
    }
    // No waiting inside the deadline (as many slots as extractor programs), so too slow stays too
    // slow: unreadable, instead of holding back the owner's newer documents in every later run.
    let read = if mail {
        // Off the runtime: a large mail must not stall other requests, a hostile one not the worker.
        let plain = plain.clone();
        tokio::task::spawn_blocking(move || crate::extract::mail_text(&plain)).await.ok().flatten().map(|text| {
            crate::extract::Read { pages: vec![crate::extract::Page { text, ..Default::default() }], upright: None }
        })
    } else {
        let own = crate::extract::is_pdf(&plain) || crate::extract::is_picture(&plain);
        let read = || {
            tokio::time::timeout(PROCESS_TIMEOUT, async {
                if !own
                    && let Some(text) =
                        crate::anyview::text(&st.extractor, &plain, &meta.filename, &meta.content_type).await
                {
                    let pages = vec![crate::extract::Page { text, ..Default::default() }];
                    return Some(crate::extract::Read { pages, upright: None });
                }
                st.extractor.read(&plain).await
            })
        };
        // A second try: under load a program can fail once on a page that reads fine.
        match read().await.ok().flatten() {
            Some(r) => Some(r),
            None => read().await.ok().flatten(),
        }
    };
    // No key any more (account gone): leave it.
    if session_of(st, s.user_id).is_none() {
        return;
    }
    let mut file: Vec<u8> = plain.to_vec();
    drop(plain);
    if let Some(upright) = read.as_ref().and_then(|r| r.upright.clone()) {
        match replace_file(st, s, id, &upright).await {
            Ok(()) => file = upright,
            Err(e) => tracing::error!("storing turned pages of {id}: {e:?}"),
        }
    }
    let Some(mut read) = read else {
        tracing::warn!("document {id}: no text found, marking it unreadable");
        let ex =
            Extracted { sha256: sha256_hex(&file), version: uwudocs_recognize::VERSION, ..old.unwrap_or_default() };
        return save_processed(st, s, id, "unreadable", &ex, fresh, old_sealed.as_deref());
    };
    let old = old.unwrap_or_default();
    let pdf = crate::extract::is_pdf(&file);
    // Photos on the scanner: they go to Immich (in doubt only once the person says so), the scan to the bin.
    if pdf
        && !old.edited
        && !old.not_photo
        && !old.pages_by_hand()
        && old.photos.is_none()
        && let Some(photos) = crate::immich::photo_document(&read.pages, &meta.filename)
    {
        let title = if photos.count == 1 { "Foto".to_owned() } else { format!("{} Fotos", photos.count) };
        let ex = Extracted {
            text: truncate(read.text(), MAX_TEXT),
            fields: Fields { title: Some(title), ..Fields::default() },
            version: uwudocs_recognize::VERSION,
            pages: u32::try_from(read.pages.len()).unwrap_or(u32::MAX),
            sha256: sha256_hex(&file),
            photos: Some(photos),
            ..old
        };
        save_processed(st, s, id, "done", &ex, fresh, old_sealed.as_deref());
        crate::immich::start(st, s);
        return;
    }
    // Tilted pages turned level, faint or grey scans made readable, scanner streaks wiped out, empty
    // pages left out: the original (the first one) is kept in the bin.
    let mut old = old;
    if pdf && !old.no_enhance && !old.pages_by_hand() && meta.original_of.is_none() && !signed(&file) {
        let mut better = None;
        if old.enhanced_from.as_deref().is_some_and(|o| owned_meta(st, s.user_id, o).is_err()) {
            // That original is gone: the pages of now are what a new one starts from.
            old.removed.clear();
        }
        let looks = look_at(st, &file, &read.pages).await;
        let tilted: Vec<(u32, f32)> =
            looks.iter().filter(|(_, l)| l.tilt != 0.0).map(|&(n, ref l)| (n, l.tilt)).collect();
        if let Some((pdf, pages)) = straighten(st, &file, &read.pages, &tilted).await {
            tracing::info!("document {id}: {} tilted pages turned level", tilted.len());
            read.pages = pages;
            old.straightened.extend(tilted.iter().map(|t| t.0));
            better = Some(pdf);
        }
        // Undoing a split or a merge brings back papers that went through this on their own.
        if !old.edited
            && meta.split_from.is_none()
            && meta.merged_from.is_empty()
            && let now = better.as_deref().unwrap_or(&file)
            && let Some((pdf, lightened, streaks)) =
                enhance(st, now, &mut read.pages, old.enhanced_from.is_none()).await
        {
            if !streaks.is_empty() {
                tracing::info!("document {id}: scanner streaks wiped out on pages {streaks:?}");
            }
            old.enhanced_pages.extend(lightened);
            old.streak_pages.extend(streaks);
            better = Some(pdf);
        }
        for list in [&mut old.straightened, &mut old.enhanced_pages, &mut old.streak_pages] {
            list.sort_unstable();
            list.dedup();
        }
        let empty: Vec<u32> = looks.iter().filter(|(_, l)| l.empty).map(|l| l.0).collect();
        if !empty.is_empty()
            && empty.len() < read.pages.len()
            && let Some(pdf) = leave_out(st, better.as_deref().unwrap_or(&file), read.pages.len(), &empty).await
        {
            tracing::info!("document {id}: empty pages {empty:?} left out");
            old.without(&empty);
            let mut n = 0;
            read.pages.retain(|_| {
                n += 1;
                !empty.contains(&n)
            });
            better = Some(pdf);
        }
        if let Some(better) = better {
            // What the notes say must be true of the file: without the change, the notes as they were.
            match keep_original(st, s, id, &meta, old.enhanced_from.as_deref(), &file).await {
                Ok(orig) => match replace_file(st, s, id, &better).await {
                    Ok(()) => {
                        file = better;
                        old.enhanced_from = Some(orig);
                    }
                    Err(e) => return tracing::error!("storing the enhanced pages of {id}: {e:?}"),
                },
                Err(e) => return tracing::error!("keeping the original of {id}: {e:?}"),
            }
        }
    }
    // A pile scanned as one: its documents become documents of their own, the pile goes to the bin.
    // Where a document only may begin, the person is asked.
    let (mut split_at, mut split_why) = (Vec::new(), Vec::new());
    if !old.edited && crate::extract::is_pdf(&file) && read.pages.len() > 1 {
        let texts: Vec<&str> = read.pages.iter().map(|p| p.text.as_str()).collect();
        let cuts = uwudocs_recognize::pages::cuts(&texts);
        let sure: Vec<usize> = cuts.iter().filter(|c| c.1).map(|c| c.0).collect();
        let blank: Vec<bool> = texts.iter().map(|t| uwudocs_recognize::pages::blank(t)).collect();
        if meta.split_from.is_none()
            && meta.merged_from.is_empty()
            && !old.pages_by_hand()
            && !sure.is_empty()
            && split(st, s, id, &meta, &file, &blank, &sure).await.is_some()
        {
            let ex = Extracted { text: read.text(), version: uwudocs_recognize::VERSION, ..old };
            save_processed(st, s, id, "done", &ex, fresh, old_sealed.as_deref());
            let _ = st
                .db
                .lock()
                .expect("db lock")
                .execute("UPDATE documents SET trashed_at = ?1 WHERE id = ?2", rusqlite::params![crate::now(), id]);
            return;
        }
        if !old.not_split && meta.merged_from.is_empty() {
            (split_at, split_why) = split_questions(&texts);
        }
    }
    let text = truncate(read.text(), MAX_TEXT);
    let fields = if old.edited {
        old.fields.clone()
    } else {
        let head = truncate(text.clone(), RECOGNIZE_CHARS);
        tokio::task::spawn_blocking(move || uwudocs_recognize::recognize(&head)).await.unwrap_or_default()
    };
    let turned = if crate::extract::is_pdf(&file) { 0 } else { read.pages.first().map_or(0, |p| p.turned) };
    let ex = Extracted {
        important: uwudocs_recognize::important(&text),
        text,
        fields,
        version: uwudocs_recognize::VERSION,
        pages: u32::try_from(read.pages.len()).unwrap_or(u32::MAX),
        quality: crate::extract::quality(&read.pages),
        turned,
        sha256: sha256_hex(&file),
        split_at,
        split_why,
        ..old
    };
    save_processed(st, s, id, "done", &ex, fresh, old_sealed.as_deref());
}

/// A signature covers every byte: changing anything would break it.
fn signed(pdf: &[u8]) -> bool {
    pdf.windows(10).any(|w| w == b"/ByteRange")
}

/// How the scanned pages look: which are tilted, which are empty (nothing read and nothing seen).
/// Nothing for a PDF that is no scan: its pages are as its author made them.
async fn look_at(st: &AppState, pdf: &[u8], pages: &[crate::extract::Page]) -> Vec<(u32, crate::extract::Look)> {
    if !pages.iter().any(|p| p.ocr) || (!pages.iter().all(|p| p.ocr) && st.extractor.scan_size(pdf).await.is_none()) {
        return Vec::new();
    }
    let mut looks = Vec::new();
    for (n, p) in (1u32..).zip(pages) {
        if !p.ocr {
            continue;
        }
        let Some(mut look) = st.extractor.look(pdf, n).await else { continue };
        let blank = uwudocs_recognize::pages::blank(&p.text);
        look.empty &= blank && p.photos.is_empty();
        // Without text there is no line to go by, only what lies on the page.
        look.tilt = if blank { 0.0 } else { look.tilt };
        looks.push((n, look));
    }
    looks
}

/// These pages turned level and the document read again from them; `None` when there are none or
/// OCR reads it worse than before.
async fn straighten(
    st: &AppState,
    pdf: &[u8],
    pages: &[crate::extract::Page],
    tilted: &[(u32, f32)],
) -> Option<(Vec<u8>, Vec<crate::extract::Page>)> {
    if tilted.is_empty() {
        return None;
    }
    let spec: Vec<String> = tilted.iter().map(|(n, deg)| format!("{n}:{deg:.2}")).collect();
    let mut level = st.extractor.pdf(&["straighten", &spec.join(",")], pdf).await?;
    let read = tokio::time::timeout(PROCESS_TIMEOUT, st.extractor.read(&level)).await.ok()??;
    let sure = |pages: &[crate::extract::Page]| {
        let all: Vec<f32> = tilted.iter().filter_map(|&(n, _)| pages.get(n as usize - 1)?.confidence).collect();
        all.iter().sum::<f32>() / all.len().max(1) as f32
    };
    if read.pages.len() != pages.len() || sure(&read.pages) + 3.0 < sure(pages) {
        return None;
    }
    if let Some(upright) = read.upright {
        level = upright;
    }
    Some((level, read.pages))
}

/// The PDF of `count` pages without these.
async fn leave_out(st: &AppState, pdf: &[u8], count: usize, gone: &[u32]) -> Option<Vec<u8>> {
    let keep: Vec<String> =
        (1..=u32::try_from(count).ok()?).filter(|n| !gone.contains(n)).map(|n| n.to_string()).collect();
    st.extractor.pdf(&["keep", &keep.join(",")], pdf).await
}

/// Puts the file as it was into the bin before its pages change, and returns its id there. The
/// earlier original only while it is still there (the bin empties after 30 days): its days in the
/// bin start again. Otherwise the file as it is now becomes the original.
async fn keep_original(
    st: &AppState,
    s: &Arc<Session>,
    id: &str,
    meta: &Meta,
    earlier: Option<&str>,
    file: &[u8],
) -> Result<String, ApiError> {
    if let Some(orig) = earlier.filter(|o| owned_meta(st, s.user_id, o).is_ok()) {
        st.db.lock().expect("db lock").execute(
            "UPDATE documents SET trashed_at = ?1 WHERE id = ?2 AND trashed_at IS NOT NULL",
            rusqlite::params![crate::now(), orig],
        )?;
        return Ok(orig.to_owned());
    }
    let created_at: i64 = st
        .db
        .lock()
        .expect("db lock")
        .query_row("SELECT created_at FROM documents WHERE id = ?1", [id], |r| r.get(0))
        .unwrap_or_else(|_| crate::now());
    let stem =
        meta.filename.strip_suffix(".pdf").or_else(|| meta.filename.strip_suffix(".PDF")).unwrap_or(&meta.filename);
    let original = Meta {
        filename: format!("{stem} (Original vor dem Aufbessern).pdf"),
        content_type: meta.content_type.clone(),
        source: meta.source.clone(),
        original_of: Some(id.to_owned()),
        ..Meta::default()
    };
    let orig = store(st, s, original, created_at, file.to_vec().into()).await?;
    trash(st, &[orig.as_str()])?;
    Ok(orig)
}

/// Scanned pages with scanner streaks wiped out and, when `lighten`, those with `extract::issues`
/// made readable, then read again; kept only where OCR reads them at least as surely. The new PDF,
/// the pages made lighter and the pages without their streaks now, or `None` when nothing got better.
async fn enhance(
    st: &AppState,
    pdf: &[u8],
    pages: &mut [crate::extract::Page],
    lighten: bool,
) -> Option<(Vec<u8>, Vec<u32>, Vec<u32>)> {
    let mut better = Vec::new();
    for (i, p) in pages.iter().enumerate() {
        if !p.ocr || uwudocs_recognize::pages::blank(&p.text) {
            continue;
        }
        let n = u32::try_from(i + 1).ok()?;
        let lighten = lighten && !crate::extract::issues(p).is_empty();
        if let Some((jpeg, w, h, page, streaks)) = st.extractor.enhance_page(pdf, n, lighten).await
            && page.confidence.unwrap_or(0.0) + 1.0 >= p.confidence.unwrap_or(0.0)
            && !page.text.trim().is_empty()
        {
            better.push((n, jpeg, w, h, page, lighten, streaks > 0));
        }
    }
    if better.is_empty() {
        return None;
    }
    let spec: Vec<String> = better.iter().map(|(n, _, w, h, ..)| format!("{n}:{w}:{h}")).collect();
    let mut input = Vec::new();
    for part in std::iter::once(pdf).chain(better.iter().map(|b| b.1.as_slice())) {
        input.extend_from_slice(&u32::try_from(part.len()).ok()?.to_le_bytes());
        input.extend_from_slice(part);
    }
    let out = st.extractor.pdf(&["images", &spec.join(",")], &input).await?;
    let lightened = better.iter().filter(|b| b.5).map(|b| b.0).collect();
    let streaks = better.iter().filter(|b| b.6).map(|b| b.0).collect();
    for (n, _, _, _, page, _, _) in better {
        pages[n as usize - 1] = page;
    }
    Some((out, lightened, streaks))
}

pub(crate) fn sha256_hex(b: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect()
}

/// Stores the result, only if nobody changed the document meanwhile: a correction made now wins.
fn save_processed(st: &AppState, s: &Session, id: &str, status: &str, ex: &Extracted, fresh: bool, old: Option<&[u8]>) {
    let Ok(json) = serde_json::to_vec(ex) else { return };
    let sealed = s.data_key.seal(&extracted_aad(id), &json);
    let db = st.db.lock().expect("db lock");
    let res = if fresh {
        db.execute(
            "UPDATE documents SET status = ?1, extracted = ?2, prepared = ?3, streaks = ?5 WHERE id = ?4 AND status = 'pending'",
            rusqlite::params![status, sealed, PREPARED, id, STREAKS],
        )
    } else {
        db.execute(
            "UPDATE documents SET status = ?1, extracted = ?2, prepared = ?3, streaks = ?6 WHERE id = ?4 AND extracted IS ?5",
            rusqlite::params![status, sealed, PREPARED, id, old, STREAKS],
        )
    };
    if let Err(e) = res {
        tracing::error!("saving recognised fields: {e}");
    }
}

/// Replaces the stored file of a document (same id, so the same key binding).
async fn replace_file(st: &AppState, s: &Arc<Session>, id: &str, plain: &[u8]) -> Result<(), ApiError> {
    let (k, aad, plain) = (s.clone(), id.to_owned(), plain.to_vec());
    let blob = tokio::task::spawn_blocking(move || k.data_key.encrypt_chunked(aad.as_bytes(), &plain)).await?;
    let tmp = blob_path(st, &format!("{id}.tmp"));
    tokio::fs::write(&tmp, &blob).await?;
    tokio::fs::rename(&tmp, blob_path(st, id)).await?;
    // An Office file's PDF (view.rs) was made from the old file.
    let _ = tokio::fs::remove_file(crate::view::pdf_cache(st, id)).await;
    st.db
        .lock()
        .expect("db lock")
        .execute("UPDATE documents SET size = ?1 WHERE id = ?2", rusqlite::params![i64::try_from(blob.len())?, id])?;
    Ok(())
}

/// Splits the PDF at `cuts` (page indexes where a document begins) into new documents, leaving out
/// the pages marked `blank` (one entry per page). The new ids; `None`, with nothing stored, when a
/// part cannot be made.
async fn split(
    st: &AppState,
    s: &Arc<Session>,
    id: &str,
    meta: &Meta,
    pdf: &[u8],
    blank: &[bool],
    cuts: &[usize],
) -> Option<Vec<String>> {
    let mut bounds = vec![0];
    bounds.extend_from_slice(cuts);
    bounds.push(blank.len());
    let mut parts = Vec::new();
    for w in bounds.windows(2) {
        let pages: Vec<String> = (w[0]..w[1]).filter(|&i| !blank[i]).map(|i| (i + 1).to_string()).collect();
        if pages.is_empty() {
            continue;
        }
        parts.push(st.extractor.pdf(&["keep", &pages.join(",")], pdf).await?);
    }
    if parts.len() < 2 {
        return None;
    }
    let created_at: i64 = st
        .db
        .lock()
        .expect("db lock")
        .query_row("SELECT created_at FROM documents WHERE id = ?1", [id], |r| r.get(0))
        .unwrap_or_else(|_| crate::now());
    let stem =
        meta.filename.strip_suffix(".pdf").or_else(|| meta.filename.strip_suffix(".PDF")).unwrap_or(&meta.filename);
    let n = parts.len();
    let mut ids = Vec::new();
    for (k, part) in parts.into_iter().enumerate() {
        let m = Meta {
            filename: format!("{stem} (Teil {} von {n}).pdf", k + 1),
            content_type: "application/pdf".into(),
            source: meta.source.clone(),
            split_from: Some(id.to_owned()),
            ..Meta::default()
        };
        match store(st, s, m, created_at, part.into()).await {
            Ok(new) => ids.push(new),
            Err(e) => tracing::error!("storing a part of {id}: {e:?}"),
        }
    }
    Some(ids)
}

/// After login: recognises again, from the stored text, every document read by older rules and
/// not corrected by hand. Text only, no OCR, one document at a time.
pub fn refresh_fields(st: &AppState, s: &Arc<Session>) {
    let (st, s) = (st.clone(), s.clone());
    tokio::task::spawn_blocking(move || {
        let ids: Vec<String> = {
            let db = st.db.lock().expect("db lock");
            let Ok(mut q) = db
                .prepare("SELECT id FROM documents WHERE owner = ?1 AND extracted IS NOT NULL AND trashed_at IS NULL")
            else {
                return;
            };
            q.query_map([s.user_id], |r| r.get(0)).map(|r| r.filter_map(Result::ok).collect()).unwrap_or_default()
        };
        let mut refreshed = false;
        for id in ids {
            let old: Option<Vec<u8>> = st
                .db
                .lock()
                .expect("db lock")
                .query_row(
                    "SELECT extracted FROM documents WHERE id = ?1 AND owner = ?2",
                    rusqlite::params![id, s.user_id],
                    |r| r.get(0),
                )
                .ok()
                .flatten();
            let Some(old) = old else { continue };
            let Ok(Some(ex)) = open_extracted(&s, &id, Some(&old)) else { continue };
            if ex.version >= uwudocs_recognize::VERSION {
                continue;
            }
            // Fields corrected by hand stay; whether it is an important paper is read anyway.
            let important = uwudocs_recognize::important(&ex.text);
            let fields = if ex.edited || ex.health.is_some() {
                ex.fields.clone()
            } else {
                uwudocs_recognize::recognize(&truncate(ex.text.clone(), RECOGNIZE_CHARS))
            };
            // Older piles get the question too (only new scans are split without asking).
            let pages: Vec<&str> = ex.text.split(crate::extract::PAGE_BREAK).collect();
            let (split_at, split_why) = if ex.edited || ex.health.is_some() {
                (ex.split_at.clone(), ex.split_why.clone())
            } else if ex.not_split || pages.len() < 2 || meta_of(&st, &s, &id).is_none_or(|m| !m.merged_from.is_empty())
            {
                (Vec::new(), Vec::new())
            } else {
                split_questions(&pages)
            };
            let new = Extracted { fields, split_at, split_why, important, version: uwudocs_recognize::VERSION, ..ex };
            let Ok(json) = serde_json::to_vec(&new) else { continue };
            let sealed = s.data_key.seal(&extracted_aad(&id), &json);
            // Only if nobody changed it meanwhile: a correction made now wins.
            let res = st.db.lock().expect("db lock").execute(
                "UPDATE documents SET extracted = ?1 WHERE id = ?2 AND extracted = ?3",
                rusqlite::params![sealed, id, old],
            );
            if let Err(e) = res {
                tracing::error!("sorting documents again: {e}");
                return;
            }
            refreshed = true;
        }
        sort_into_areas(&st, &s);
        // Purchases and copies by the new rules.
        if refreshed {
            crate::review::start(&st, &s);
        }
    });
}

/// Sorts the documents not sorted by hand into areas, in the background. One run per owner at a
/// time; asked again meanwhile, it runs once more afterwards.
pub fn sort_into_areas(st: &AppState, s: &Arc<Session>) {
    let key = ("sort", s.user_id);
    if !start_job(st, key) {
        return;
    }
    let (st, s) = (st.clone(), s.clone());
    tokio::task::spawn_blocking(move || {
        sort_blocking(&st, &s);
        while job_again(&st, key) {
            sort_blocking(&st, &s);
        }
    });
}

pub(crate) fn sealed_extracted(st: &AppState, s: &Session, id: &str) -> Option<(Vec<u8>, Extracted)> {
    let old: Vec<u8> = st
        .db
        .lock()
        .expect("db lock")
        .query_row(
            "SELECT extracted FROM documents WHERE id = ?1 AND owner = ?2",
            rusqlite::params![id, s.user_id],
            |r| r.get(0),
        )
        .ok()
        .flatten()?;
    let ex = open_extracted(s, id, Some(&old)).ok().flatten()?;
    Some((old, ex))
}

// shortcut: decrypts every document twice per run, like search; fine for thousands of documents.
fn sort_blocking(st: &AppState, s: &Session) {
    let Ok(areas) = crate::areas::load(st, s) else { return };
    // Put by hand only into areas removed since: sorted automatically again.
    let by_hand = |ex: &Extracted| {
        ex.area_by_hand && (ex.areas.is_empty() || ex.areas.iter().any(|a| areas.iter().any(|x| &x.id == a)))
    };
    let ids: Vec<String> = {
        let db = st.db.lock().expect("db lock");
        let Ok(mut q) =
            db.prepare("SELECT id FROM documents WHERE owner = ?1 AND extracted IS NOT NULL AND trashed_at IS NULL")
        else {
            return;
        };
        q.query_map([s.user_id], |r| r.get(0)).map(|r| r.filter_map(Result::ok).collect()).unwrap_or_default()
    };
    // First the hand-sorted documents, one at a time, as examples; then the others.
    let mut examples = Vec::new();
    let mut targets = Vec::new();
    for id in ids {
        let Some((_, ex)) = sealed_extracted(st, s, &id) else { continue };
        if !by_hand(&ex) {
            targets.push(id);
        } else {
            let sender = ex.fields.sender.as_deref().map(crate::areas::fold);
            let words = crate::areas::words(&ex.text);
            for area in ex.areas {
                examples.push(crate::areas::Example { area, sender: sender.clone(), words: words.clone() });
            }
        }
    }
    for id in targets {
        let Some((old, ex)) = sealed_extracted(st, s, &id) else { continue };
        if by_hand(&ex) {
            continue;
        }
        // shortcut: automatic sorting picks at most one area; several only by hand.
        let guessed: Vec<String> =
            crate::areas::guess(&areas, &examples, ex.fields.sender.as_deref(), &ex.text).into_iter().collect();
        if guessed == ex.areas && !ex.area_by_hand {
            continue;
        }
        let Ok(json) = serde_json::to_vec(&Extracted { areas: guessed, area_by_hand: false, ..ex }) else { continue };
        let sealed = s.data_key.seal(&extracted_aad(&id), &json);
        // Only if nobody changed it meanwhile.
        let res = st.db.lock().expect("db lock").execute(
            "UPDATE documents SET extracted = ?1 WHERE id = ?2 AND extracted = ?3",
            rusqlite::params![sealed, id, old],
        );
        match res {
            // Changed meanwhile (e.g. by the review run): sort once more on the fresh value.
            Ok(0) => _ = start_job(st, ("sort", s.user_id)),
            Ok(_) => {}
            Err(e) => return tracing::error!("sorting into areas: {e}"),
        }
    }
}

/// The owner's oldest pending document not tried in this run; else the oldest prepared by an older
/// `PREPARED`.
fn next_pending(st: &AppState, user_id: i64, tried: &std::collections::HashSet<String>) -> Option<String> {
    let db = st.db.lock().expect("db lock");
    let mut q = db
        .prepare(
            "SELECT id FROM documents WHERE owner = ?1 AND trashed_at IS NULL AND (status = 'pending' OR prepared < ?2)
             ORDER BY status != 'pending', rowid",
        )
        .ok()?;
    q.query_map(rusqlite::params![user_id, PREPARED], |r| r.get::<_, String>(0))
        .ok()?
        .filter_map(Result::ok)
        .find(|id| !tried.contains(id))
}

/// Reads the owner's pending documents one at a time, oldest first (after upload, intake, login,
/// server restart). One run per owner; it carries on with any live session of the owner.
pub fn resume_pending(st: &AppState, s: &Arc<Session>) {
    let key = ("read", s.user_id);
    if !start_job(st, key) {
        return;
    }
    let st = st.clone();
    tokio::spawn(async move {
        let mut tried = std::collections::HashSet::new();
        loop {
            while let Some(s) = session_of(&st, key.1)
                && let Some(id) = next_pending(&st, key.1, &tried)
            {
                process(&st, &s, &id).await;
                tried.insert(id);
            }
            if !job_again(&st, key) {
                break;
            }
        }
        if !tried.is_empty()
            && let Some(s) = session_of(&st, key.1)
        {
            sort_into_areas(&st, &s);
            crate::review::start(&st, &s);
        }
    });
}

/// After login, once per `STREAKS`: looks for scanner streaks, tilted and empty pages on the scanned pages of documents
/// read before (new ones are looked at while being read). One document at a time, holding a
/// processing slot; one with streaks is read again (`prepared = 0`), which wipes them out the way
/// enhancing does. Only the drawing and the search run here, no OCR.
pub fn check_streaks(st: &AppState, s: &Arc<Session>) {
    let key = ("streaks", s.user_id);
    if !start_job(st, key) {
        return;
    }
    let st = st.clone();
    tokio::spawn(async move {
        let (mut tried, mut found) = (std::collections::HashSet::new(), 0);
        loop {
            while let Some(s) = session_of(&st, key.1)
                && let Some(id) = next_unchecked(&st, key.1, &tried)
            {
                let streaked = {
                    let Ok(_turn) = st.processing.clone().acquire_owned().await else { return };
                    needs_care(&st, &s, &id).await
                };
                tried.insert(id.clone());
                // Logged out meanwhile: not looked at, the next login does it.
                let Some(streaked) = streaked.filter(|_| session_of(&st, key.1).is_some()) else { continue };
                let res = st.db.lock().expect("db lock").execute(
                    "UPDATE documents SET streaks = ?1, prepared = CASE WHEN ?2 THEN 0 ELSE prepared END WHERE id = ?3",
                    rusqlite::params![STREAKS, streaked, id],
                );
                if let Err(e) = res {
                    tracing::error!("looking for scanner streaks: {e}");
                } else if streaked {
                    tracing::info!("document {id}: tilted or empty pages or scanner streaks found, reading it again");
                    found += 1;
                    resume_pending(&st, &s);
                }
            }
            if !job_again(&st, key) {
                break;
            }
        }
        if !tried.is_empty() {
            tracing::info!("pages: {} documents looked at, {found} to work on", tried.len());
        }
    });
}

/// The owner's oldest read document not looked at for streaks by this `STREAKS`, nor in this run.
fn next_unchecked(st: &AppState, user_id: i64, tried: &std::collections::HashSet<String>) -> Option<String> {
    let db = st.db.lock().expect("db lock");
    let mut q = db
        .prepare("SELECT id FROM documents WHERE owner = ?1 AND trashed_at IS NULL AND status = 'done' AND streaks < ?2 ORDER BY rowid")
        .ok()?;
    q.query_map(rusqlite::params![user_id, STREAKS], |r| r.get::<_, String>(0))
        .ok()?
        .filter_map(Result::ok)
        .find(|id| !tried.contains(id))
}

/// Whether a scanned page of the document is tilted, empty or has streaks to wipe out; false for documents enhancing
/// leaves alone (see `process`), `None` when it cannot be told now.
async fn needs_care(st: &AppState, s: &Arc<Session>, id: &str) -> Option<bool> {
    let meta = meta_of(st, s, id)?;
    let (_, ex) = sealed_extracted(st, s, id)?;
    if ex.no_enhance || ex.pages_by_hand() || ex.photos.is_some() || meta.original_of.is_some() {
        return Some(false);
    }
    let Ok(file) = plaintext(st, s, id).await else { return Some(false) };
    if !crate::extract::is_pdf(&file) || signed(&file) {
        return Some(false);
    }
    // Read before pages were counted: as many as the text has.
    let pages =
        if ex.pages > 0 { ex.pages } else { u32::try_from(ex.text.split(crate::extract::PAGE_BREAK).count()).ok()? };
    let scanned = st.extractor.scanned_pages(&file, pages).await;
    let as_read: Vec<crate::extract::Page> = (1..=pages)
        .zip(ex.text.split(crate::extract::PAGE_BREAK).chain(std::iter::repeat("")))
        .map(|(n, text)| crate::extract::Page {
            text: text.to_owned(),
            ocr: scanned.contains(&n),
            ..Default::default()
        })
        .collect();
    let looks = look_at(st, &file, &as_read).await;
    let streaks = !ex.edited && meta.split_from.is_none() && meta.merged_from.is_empty();
    let empty = looks.iter().filter(|(_, l)| l.empty).count();
    Some((empty > 0 && empty < as_read.len()) || looks.iter().any(|(_, l)| l.tilt != 0.0 || (streaks && l.streaks)))
}

fn open_extracted(s: &Session, id: &str, sealed: Option<&[u8]>) -> Result<Option<Extracted>, ApiError> {
    let Some(sealed) = sealed else { return Ok(None) };
    let plain = s.data_key.open(&extracted_aad(id), sealed).map_err(anyhow::Error::from)?;
    let mut ex: Extracted = serde_json::from_slice(&plain)?;
    ex.areas.extend(ex.area.take());
    Ok(Some(ex))
}

#[derive(Serialize, Deserialize, Default)]
pub(crate) struct Meta {
    pub filename: String,
    pub content_type: String,
    /// Where the intake agent took it from, e.g. `uwumail:<emailId>`; see `IntakeHead::source`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// Cut out of this pile (see `split`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub split_from: Option<String>,
    /// Put together from these documents (see `merge`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub merged_from: Vec<String>,
    /// The original of this document before its pages were made readable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_of: Option<String>,
}

pub(crate) fn meta_of(st: &AppState, s: &Session, id: &str) -> Option<Meta> {
    let m = owned_meta(st, s.user_id, id).ok()?;
    serde_json::from_slice(&s.data_key.open(id.as_bytes(), &m).ok()?).ok()
}

/// Filed mails (`message/rfc822`, `.eml`) are read as mails, not as their raw source text.
pub(crate) fn is_mail_meta(m: &Meta) -> bool {
    m.content_type.eq_ignore_ascii_case("message/rfc822") || m.filename.to_ascii_lowercase().ends_with(".eml")
}

pub(crate) fn blob_path(st: &AppState, id: &str) -> std::path::PathBuf {
    st.data_dir.join("blobs").join(id)
}

fn valid_id(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

/// Body = the file. Its name comes in `X-Filename` (percent-encoded UTF-8 allowed), its type in
/// `Content-Type`. `X-Created-At` (Unix seconds, optional) keeps the date of an import.
pub async fn upload(State(st): State<AppState>, headers: HeaderMap, body: Bytes) -> Result<Json<Value>, ApiError> {
    let s = st.session(&headers)?;
    if body.is_empty() {
        return Err(ApiError::BadRequest("empty file"));
    }
    let filename = headers
        .get("x-filename")
        .and_then(|v| v.to_str().ok())
        .map(percent_decode)
        .filter(|n| !n.is_empty() && n.len() <= 255)
        .ok_or(ApiError::BadRequest("X-Filename header missing or too long"))?;
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("application/octet-stream")
        .to_owned();
    let created_at = match headers.get("x-created-at") {
        None => crate::now(),
        Some(v) => v
            .to_str()
            .ok()
            .and_then(|v| v.parse::<i64>().ok())
            .filter(|t| (1..=crate::now()).contains(t))
            .ok_or(ApiError::BadRequest("X-Created-At must be Unix seconds in the past"))?,
    };
    let id = store(&st, &s, Meta { filename, content_type, ..Meta::default() }, created_at, body).await?;
    Ok(Json(json!({ "id": id, "status": "pending" })))
}

/// Stores a document encrypted for the session's owner and starts reading it.
pub(crate) async fn store(
    st: &AppState,
    s: &Arc<Session>,
    meta: Meta,
    created_at: i64,
    body: Bytes,
) -> Result<String, ApiError> {
    let id = random_token();
    let meta = s.data_key.seal(id.as_bytes(), &serde_json::to_vec(&meta)?);
    let (key_session, id2, plain) = (s.clone(), id.clone(), body);
    let blob =
        tokio::task::spawn_blocking(move || key_session.data_key.encrypt_chunked(id2.as_bytes(), &plain)).await?;
    let size = blob.len();
    // Write to a temporary name first, so a crash never leaves a half-written file under the real one.
    let tmp = blob_path(st, &format!("{id}.tmp"));
    tokio::fs::write(&tmp, &blob).await?;
    tokio::fs::rename(&tmp, blob_path(st, &id)).await?;
    st.db.lock().expect("db lock").execute(
        "INSERT INTO documents (id, owner, size, meta, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
        rusqlite::params![id, s.user_id, i64::try_from(size)?, meta, created_at],
    )?;
    resume_pending(st, s);
    Ok(id)
}

type Row = (String, Vec<u8>, i64, String, Option<Vec<u8>>, Option<i64>);

fn row(st: &AppState, user_id: i64, id: &str) -> Result<Option<Row>, ApiError> {
    Ok(st
        .db
        .lock()
        .expect("db lock")
        .query_row(
            "SELECT id, meta, created_at, status, extracted, trashed_at FROM documents WHERE id = ?1 AND owner = ?2",
            rusqlite::params![id, user_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
        )
        .optional()?)
}

/// Rows of the user, live or in the bin, newest first by `created_at` or `trashed_at`. Read in
/// batches: a few sealed texts in memory at a time, the db lock held only per batch. Blocking.
fn each_row(
    st: &AppState,
    user_id: i64,
    trashed: bool,
    mut f: impl FnMut(Row) -> Result<(), ApiError>,
) -> Result<(), ApiError> {
    const BATCH: i64 = 64;
    let sql = if trashed {
        "SELECT id, meta, created_at, status, extracted, trashed_at FROM documents WHERE owner = ?1 \
         AND trashed_at IS NOT NULL AND (trashed_at, id) < (?2, ?3) ORDER BY trashed_at DESC, id DESC LIMIT ?4"
    } else {
        "SELECT id, meta, created_at, status, extracted, trashed_at FROM documents WHERE owner = ?1 \
         AND trashed_at IS NULL AND (created_at, id) < (?2, ?3) ORDER BY created_at DESC, id DESC LIMIT ?4"
    };
    // Starts above every real key: any id sorts below a lone U+FFFF.
    let mut after = (i64::MAX, "\u{ffff}".to_owned());
    loop {
        let rows: Vec<Row> = {
            let db = st.db.lock().expect("db lock");
            let mut q = db.prepare_cached(sql)?;
            q.query_map(rusqlite::params![user_id, after.0, after.1, BATCH], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?))
            })?
            .collect::<Result<_, _>>()?
        };
        let Some(last) = rows.last() else { return Ok(()) };
        after = (if trashed { last.5.unwrap_or(0) } else { last.2 }, last.0.clone());
        let full = rows.len() as i64 == BATCH;
        for r in rows {
            f(r)?;
        }
        if !full {
            return Ok(());
        }
    }
}

/// Every document of the user, newest first. Blocking.
fn each_document(st: &AppState, s: &Session, mut f: impl FnMut(Value, Option<Extracted>)) -> Result<(), ApiError> {
    each_row(st, s.user_id, false, |r| {
        let (v, ex) = summary(s, &r)?;
        f(v, ex);
        Ok(())
    })
}

fn summary(
    s: &Session,
    (id, meta, created_at, status, extracted, trashed_at): &Row,
) -> Result<(Value, Option<Extracted>), ApiError> {
    let m: Meta = serde_json::from_slice(&s.data_key.open(id.as_bytes(), meta).map_err(anyhow::Error::from)?)?;
    let ex = open_extracted(s, id, extracted.as_deref())?;
    let e = ex.as_ref();
    let v = json!({
        "id": id,
        "filename": m.filename,
        "content_type": m.content_type,
        "created_at": created_at,
        "status": status,
        "fields": e.map(|e| &e.fields),
        "areas": e.map_or(&[][..], |e| &e.areas[..]),
        "area_by_hand": e.is_some_and(|e| e.area_by_hand),
        "source": m.source,
        "pages": e.map_or(0, |e| e.pages),
        "quality": e.filter(|e| !e.quality_ok).map_or(&[][..], |e| &e.quality[..]),
        "turned": e.map_or(0, |e| e.turned),
        "duplicate_of": e.and_then(|e| e.duplicate_of.as_deref()),
        "merge_with": e.and_then(|e| e.merge_with.as_deref()),
        "split_at": e.map_or(&[][..], |e| &e.split_at[..]),
        "split_why": e.map_or(&[][..], |e| &e.split_why[..]),
        "same_purchase": e.and_then(|e| e.same_purchase.as_deref()),
        "paid": e.is_some_and(|e| e.paid),
        "split_from": m.split_from,
        "merged": !m.merged_from.is_empty(),
        "photos": e.and_then(|e| e.photos.as_ref()).map(|p| json!({
            "count": p.count, "note": p.note, "date": p.date, "done": p.done, "error": p.error,
            "ask": !p.cleared && !p.done,
        })),
        // Every page changed; of them the ones made lighter and the ones without streaks now.
        "enhanced": e.filter(|e| e.enhanced_from.is_some()).map_or_else(Vec::new, |e| {
            let mut all = [&e.enhanced_pages[..], &e.streak_pages[..], &e.straightened[..]].concat();
            all.sort_unstable();
            all.dedup();
            all
        }),
        "lightened": e.filter(|e| e.enhanced_from.is_some()).map_or(&[][..], |e| &e.enhanced_pages[..]),
        "streaks": e.filter(|e| e.enhanced_from.is_some()).map_or(&[][..], |e| &e.streak_pages[..]),
        "straightened": e.filter(|e| e.enhanced_from.is_some()).map_or(&[][..], |e| &e.straightened[..]),
        // As numbered in the original.
        "removed": e.filter(|e| e.enhanced_from.is_some()).map_or(&[][..], |e| &e.removed[..]),
        "cropped": e.map_or(&[][..], |e| &e.cropped[..]),
        // Changes with the stored file.
        "file": e.map_or("", |e| e.sha256.get(..12).unwrap_or_default()),
        "trashed_at": trashed_at,
        "dicom": e.is_some_and(|e| e.health.as_deref() == Some("dicom")),
        "important": e.is_some_and(|e| e.important_by_hand.unwrap_or(e.important)),
    });
    Ok((v, ex))
}

pub async fn list(State(st): State<AppState>, headers: HeaderMap) -> Result<Json<Value>, ApiError> {
    let s = st.session(&headers)?;
    let out = tokio::task::spawn_blocking(move || -> Result<Vec<Value>, ApiError> {
        let mut out = Vec::new();
        each_document(&st, &s, |v, _| out.push(v))?;
        Ok(out)
    })
    .await??;
    Ok(Json(json!({ "documents": out })))
}

#[derive(Deserialize)]
pub struct Search {
    q: String,
}

/// Finds documents for the search field's text (see `search`).
// shortcut: decrypts all of the user's texts per search; fine for thousands of documents, add an
// encrypted index (tantivy) when that gets slow.
pub async fn search(
    State(st): State<AppState>,
    headers: HeaderMap,
    axum::extract::Query(q): axum::extract::Query<Search>,
) -> Result<Json<Value>, ApiError> {
    let s = st.session(&headers)?;
    if q.q.len() > 1024 {
        return Err(ApiError::BadRequest("search needs at most 1024 characters"));
    }
    let query = crate::search::parse(&q.q);
    let areas: std::collections::HashMap<String, String> =
        crate::areas::load(&st, &s)?.into_iter().map(|a| (a.id, a.name)).collect();
    let found = tokio::task::spawn_blocking(move || -> Result<Vec<Value>, ApiError> {
        let mut out = Vec::new();
        each_document(&st, &s, |mut v, ex| {
            let ex = ex.unwrap_or_default();
            let found = query.test(&crate::search::Candidate {
                filename: v["filename"].as_str().unwrap_or(""),
                text: &ex.text,
                fields: &ex.fields,
                areas: &ex.areas.iter().filter_map(|a| areas.get(a)).map(String::as_str).collect::<Vec<_>>(),
                created_at: v["created_at"].as_i64().unwrap_or(0),
            });
            if let Some(shown) = found {
                v["match"] = json!(shown);
                if let Some(page) = query.page(ex.text.split(crate::extract::PAGE_BREAK)) {
                    v["page"] = json!(page);
                }
                out.push(v);
            }
        })?;
        Ok(out)
    })
    .await??;
    Ok(Json(json!({ "documents": found })))
}

fn owned_meta(st: &AppState, user_id: i64, id: &str) -> Result<Vec<u8>, ApiError> {
    if !valid_id(id) {
        return Err(ApiError::NotFound);
    }
    st.db
        .lock()
        .expect("db lock")
        .query_row("SELECT meta FROM documents WHERE id = ?1 AND owner = ?2", rusqlite::params![id, user_id], |r| {
            r.get(0)
        })
        .optional()?
        .ok_or(ApiError::NotFound)
}

pub async fn download(
    State(st): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let s = st.session(&headers)?;
    let meta = owned_meta(&st, s.user_id, &id)?;
    let m: Meta = serde_json::from_slice(&s.data_key.open(id.as_bytes(), &meta).map_err(anyhow::Error::from)?)?;
    let blob = tokio::fs::read(blob_path(&st, &id)).await?;
    let mut plain = tokio::task::spawn_blocking(move || s.data_key.decrypt_chunked(id.as_bytes(), &blob))
        .await?
        .map_err(anyhow::Error::from)?;
    // A type that is no valid header (older intake files) would turn the whole reply into an error.
    let content_type = if header::HeaderValue::from_str(&m.content_type).is_ok() {
        m.content_type
    } else {
        "application/octet-stream".to_owned()
    };
    // shortcut: the plaintext leaves its zeroizing buffer (moved, not copied) for the response body.
    Ok((
        [
            (header::CONTENT_TYPE, content_type),
            (header::CONTENT_DISPOSITION, format!("attachment; filename*=UTF-8''{}", percent_encode(&m.filename))),
            (header::CACHE_CONTROL, "no-store".to_owned()),
        ],
        std::mem::take(&mut *plain),
    ))
}

/// What was read from a document until now, for showing it.
#[derive(Default)]
pub(crate) struct ReadSoFar {
    /// Which medical format it is in (see `health`).
    pub(crate) health: Option<String>,
    pub(crate) text: String,
    pub(crate) done: bool,
}

pub(crate) fn read_so_far(st: &AppState, s: &Session, id: &str) -> ReadSoFar {
    let Ok((status, ex)) = owned_extracted(st, s, id) else { return ReadSoFar::default() };
    let ex = ex.unwrap_or_default();
    ReadSoFar { health: ex.health, text: ex.text, done: status != "pending" }
}

fn owned_extracted(st: &AppState, s: &Session, id: &str) -> Result<(String, Option<Extracted>), ApiError> {
    if !valid_id(id) {
        return Err(ApiError::NotFound);
    }
    let (status, sealed): (String, Option<Vec<u8>>) = st
        .db
        .lock()
        .expect("db lock")
        .query_row(
            "SELECT status, extracted FROM documents WHERE id = ?1 AND owner = ?2",
            rusqlite::params![id, s.user_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .ok_or(ApiError::NotFound)?;
    Ok((status, open_extracted(s, id, sealed.as_deref())?))
}

/// Recognised fields and the full text.
pub async fn details(
    State(st): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let s = st.session(&headers)?;
    let (status, ex) = owned_extracted(&st, &s, &id)?;
    let ex = ex.unwrap_or_default();
    let meta = owned_meta(&st, s.user_id, &id)?;
    let m: Meta = serde_json::from_slice(&s.data_key.open(id.as_bytes(), &meta).map_err(anyhow::Error::from)?)?;
    Ok(Json(json!({ "status": status, "fields": ex.fields, "text": ex.text, "edited": ex.edited, "source": m.source })))
}

/// Most related documents shown for one document.
const MAX_RELATED: usize = 8;

/// Documents that belong with this one, strongest link first, each with the reason.
// shortcut: decrypts all of the user's documents per call, like search; fine for thousands.
pub async fn related(
    State(st): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let s = st.session(&headers)?;
    let (_, target) = owned_extracted(&st, &s, &id)?;
    let Some(target) = target else { return Ok(Json(json!({ "related": [] }))) };
    let found = tokio::task::spawn_blocking(move || -> Result<Vec<Value>, ApiError> {
        use crate::related::{features, link, names};
        let mine = features(&target.text, &target.fields);
        let my_text = target.text.to_uppercase();
        drop(target);
        let ids: Vec<(String, i64)> = {
            let db = st.db.lock().expect("db lock");
            let mut q = db.prepare(
                "SELECT id, created_at FROM documents WHERE owner = ?1 AND extracted IS NOT NULL AND trashed_at IS NULL",
            )?;
            q.query_map([s.user_id], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?
        };
        let my_time = ids.iter().find(|(x, _)| *x == id).map_or(0, |(_, t)| *t);
        // One document's text in memory at a time; only its small features are kept.
        let mut others = Vec::new();
        let mut counts = std::collections::HashMap::<String, usize>::new();
        for (other, time) in ids {
            let Some((_, ex)) = sealed_extracted(&st, &s, &other) else { continue };
            let f = features(&ex.text, &ex.fields);
            for (_, n) in &f.refs {
                *counts.entry(n.clone()).or_default() += 1;
            }
            if other == id {
                continue;
            }
            let names_me = mine.invoice_number.as_ref().is_some_and(|n| names(&ex.text.to_uppercase(), n));
            let named = f.invoice_number.as_ref().is_some_and(|n| names(&my_text, n));
            others.push((other, time, f, named, names_me));
        }
        let mut links: Vec<(u8, i64, String, String)> = others
            .iter()
            .filter_map(|(other, time, f, named, names_me)| {
                let (strength, why) = link(&mine, f, *named, *names_me, &counts)?;
                Some((strength, (time - my_time).abs(), other.clone(), why))
            })
            .collect();
        links.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        let mut out = Vec::new();
        for (_, _, other, why) in links.into_iter().take(MAX_RELATED) {
            if let Some(r) = row(&st, s.user_id, &other)? {
                let (mut v, _) = summary(&s, &r)?;
                v["reason"] = json!(why);
                out.push(v);
            }
        }
        Ok(out)
    })
    .await??;
    Ok(Json(json!({ "related": found })))
}

pub const MAX_FIELDS_BODY: usize = 16 * 1024;

fn check_fields(f: &Fields) -> Result<(), ApiError> {
    let texts = [&f.title, &f.sender, &f.doctor, &f.iban, &f.invoice_number, &f.plate, &f.vin];
    if texts.iter().any(|t| t.as_ref().is_some_and(|t| t.chars().count() > 200)) {
        return Err(ApiError::BadRequest("fields are limited to 200 characters"));
    }
    let date_ok = |d: &Option<String>| d.as_deref().is_none_or(uwudocs_recognize::valid_iso_date);
    if !date_ok(&f.date) || !date_ok(&f.due) || !date_ok(&f.cancel_by) {
        return Err(ApiError::BadRequest("dates must be YYYY-MM-DD"));
    }
    Ok(())
}

/// The person corrects the fields; the text stays.
pub async fn set_fields(
    State(st): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(fields): Json<Fields>,
) -> Result<Json<Value>, ApiError> {
    let s = st.session(&headers)?;
    check_fields(&fields)?;
    let (status, ex) = owned_extracted(&st, &s, &id)?;
    if status == "pending" {
        return Err(ApiError::Conflict("document is still being read"));
    }
    let ex = ex.unwrap_or_default();
    let sealed = s.data_key.seal(
        &extracted_aad(&id),
        &serde_json::to_vec(&Extracted { fields, edited: true, version: uwudocs_recognize::VERSION, ..ex })?,
    );
    st.db
        .lock()
        .expect("db lock")
        .execute("UPDATE documents SET extracted = ?1, status = 'done' WHERE id = ?2", rusqlite::params![sealed, id])?;
    Ok(Json(json!({})))
}

#[derive(Deserialize)]
pub struct SetArea {
    areas: Option<Vec<String>>,
}

/// Puts the document into these areas by hand (`[]`: into none); `null` hands it back to
/// automatic sorting.
pub async fn set_area(
    State(st): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<SetArea>,
) -> Result<Json<Value>, ApiError> {
    let s = st.session(&headers)?;
    if let Some(chosen) = &body.areas {
        let known = crate::areas::load(&st, &s)?;
        if chosen.len() > known.len() || chosen.iter().any(|a| !known.iter().any(|x| &x.id == a)) {
            return Err(ApiError::BadRequest("unknown area"));
        }
    }
    let (_, ex) = owned_extracted(&st, &s, &id)?;
    let Some(ex) = ex else { return Err(ApiError::Conflict("document is still being read")) };
    let mut areas = body.areas.clone().unwrap_or_default();
    areas.sort();
    areas.dedup();
    let new = Extracted { area_by_hand: body.areas.is_some(), areas, ..ex };
    let sealed = s.data_key.seal(&extracted_aad(&id), &serde_json::to_vec(&new)?);
    st.db
        .lock()
        .expect("db lock")
        .execute("UPDATE documents SET extracted = ?1 WHERE id = ?2", rusqlite::params![sealed, id])?;
    sort_into_areas(&st, &s);
    Ok(Json(json!({})))
}

/// Into the bin; it is deleted for good after `KEEP_TRASHED_DAYS` or by `purge`.
#[derive(Deserialize)]
pub struct SetImportant {
    important: bool,
}

/// Marks a paper as important or not, by hand; this wins over the automatic choice for good.
pub async fn set_important(
    State(st): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<SetImportant>,
) -> Result<Json<Value>, ApiError> {
    let s = st.session(&headers)?;
    if !valid_id(&id) {
        return Err(ApiError::NotFound);
    }
    let old: Option<Vec<u8>> = st
        .db
        .lock()
        .expect("db lock")
        .query_row(
            "SELECT extracted FROM documents WHERE id = ?1 AND owner = ?2",
            rusqlite::params![id, s.user_id],
            |r| r.get(0),
        )
        .optional()?
        .ok_or(ApiError::NotFound)?;
    let Some(ex) = open_extracted(&s, &id, old.as_deref())? else {
        return Err(ApiError::Conflict("document is still being read"));
    };
    let new = Extracted { important_by_hand: Some(body.important), ..ex };
    let sealed = s.data_key.seal(&extracted_aad(&id), &serde_json::to_vec(&new)?);
    // Only over what was read: a field correction or a new reading in between is not lost.
    let changed = st.db.lock().expect("db lock").execute(
        "UPDATE documents SET extracted = ?1 WHERE id = ?2 AND owner = ?3 AND extracted = ?4",
        rusqlite::params![sealed, id, s.user_id, old],
    )?;
    if changed == 0 {
        return Err(ApiError::Conflict("document changed meanwhile, try again"));
    }
    Ok(Json(json!({})))
}

/// Most documents in one export, and their total size (the PDF program's output limit).
const MAX_EXPORT_IDS: usize = 200;
const MAX_EXPORT_BYTES: i64 = 64 * 1024 * 1024;

#[derive(Deserialize)]
pub struct Export {
    ids: Vec<String>,
}

/// The PDFs and JPEG pictures among `ids`, in their order, as one PDF. Other files, and ids
/// that are not the person's, are left out and counted in `x-skipped`.
// shortcut: pictures other than JPEG (PNG, HEIC) are skipped; convert them once there is a decoder.
pub async fn export(
    State(st): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Export>,
) -> Result<impl IntoResponse, ApiError> {
    let s = st.session(&headers)?;
    if body.ids.is_empty() || body.ids.len() > MAX_EXPORT_IDS {
        return Err(ApiError::BadRequest("ids: 1 to 200 documents"));
    }
    let mut total = 0i64;
    let mut owned = Vec::new();
    for id in &body.ids {
        let size: Option<i64> = if valid_id(id) {
            st.db
                .lock()
                .expect("db lock")
                .query_row(
                    "SELECT size FROM documents WHERE id = ?1 AND owner = ?2 AND trashed_at IS NULL",
                    rusqlite::params![id, s.user_id],
                    |r| r.get(0),
                )
                .optional()?
        } else {
            None
        };
        if let Some(size) = size {
            total = total.saturating_add(size);
            owned.push(id.as_str());
        }
    }
    if total > MAX_EXPORT_BYTES {
        return Err(ApiError::BadRequest("export too large, choose fewer documents"));
    }
    // One export at a time before any plaintext is read, so exports cannot pile up memory; a second
    // one is refused rather than left waiting.
    let Ok(_turn) = st.exports.clone().try_acquire_owned() else { return Err(ApiError::Busy) };
    let (mut all, mut lens) = (Vec::new(), Vec::new());
    for id in owned {
        let plain = plaintext(&st, &s, id).await?;
        if crate::extract::is_pdf(&plain) || crate::pdf::jpeg_size(&plain).is_some() {
            all.extend_from_slice(&plain);
            lens.push(plain.len().to_string());
        }
    }
    let skipped = body.ids.len() - lens.len();
    if lens.pop().is_none() {
        return Err(ApiError::NotFound);
    }
    let out = st
        .extractor
        .pdf(&["append", &lens.join(",")], &all)
        .await
        .ok_or(ApiError::Conflict("the documents could not be put together"))?;
    Ok((
        [
            (header::CONTENT_TYPE, "application/pdf".to_owned()),
            (header::CONTENT_DISPOSITION, "attachment; filename=\"UwUDocs-Export.pdf\"".to_owned()),
            (header::CACHE_CONTROL, "no-store".to_owned()),
            (header::HeaderName::from_static("x-skipped"), skipped.to_string()),
        ],
        out,
    ))
}

pub async fn delete(
    State(st): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let s = st.session(&headers)?;
    owned_meta(&st, s.user_id, &id)?;
    trash(&st, &[id.as_str()])?;
    // Its side papers of a purchase need another main paper, a bill whose receipt went is open.
    crate::review::start(&st, &s);
    Ok(Json(json!({})))
}

fn trash(st: &AppState, ids: &[&str]) -> Result<(), ApiError> {
    let db = st.db.lock().expect("db lock");
    for id in ids {
        db.execute(
            "UPDATE documents SET trashed_at = ?1 WHERE id = ?2 AND trashed_at IS NULL",
            rusqlite::params![crate::now(), id],
        )?;
    }
    Ok(())
}

fn untrash(st: &AppState, ids: &[&str]) -> Result<(), ApiError> {
    let db = st.db.lock().expect("db lock");
    for id in ids {
        db.execute("UPDATE documents SET trashed_at = NULL WHERE id = ?1", [id])?;
    }
    Ok(())
}

/// Deletes for good: the row first, so a leftover file is unreadable garbage, never a broken document.
async fn erase(st: &AppState, id: &str) -> Result<(), ApiError> {
    st.db.lock().expect("db lock").execute("DELETE FROM documents WHERE id = ?1", [id])?;
    let _ = tokio::fs::remove_file(blob_path(st, id)).await;
    let _ = tokio::fs::remove_file(crate::view::pdf_cache(st, id)).await;
    Ok(())
}

/// The bin, latest first.
pub async fn list_trash(State(st): State<AppState>, headers: HeaderMap) -> Result<Json<Value>, ApiError> {
    let s = st.session(&headers)?;
    let out = tokio::task::spawn_blocking(move || -> Result<Vec<Value>, ApiError> {
        let mut out = Vec::new();
        each_row(&st, s.user_id, true, |r| {
            out.push(summary(&s, &r)?.0);
            Ok(())
        })?;
        Ok(out)
    })
    .await??;
    Ok(Json(json!({ "documents": out, "keep_days": KEEP_TRASHED_DAYS })))
}

/// The owner's documents made from `id`: parts of a split pile, or a merge of it.
fn made_from(st: &AppState, s: &Session, id: &str) -> Vec<String> {
    let ids: Vec<String> = {
        let db = st.db.lock().expect("db lock");
        let Ok(mut q) = db.prepare("SELECT id FROM documents WHERE owner = ?1") else { return Vec::new() };
        q.query_map([s.user_id], |r| r.get(0)).map(|r| r.filter_map(Result::ok).collect()).unwrap_or_default()
    };
    ids.into_iter()
        .filter(|x| {
            meta_of(st, s, x)
                .is_some_and(|m| m.split_from.as_deref() == Some(id) || m.merged_from.iter().any(|f| f == id))
        })
        .collect()
}

/// Back out of the bin. A split pile takes the place of its parts again (they go to the bin).
pub async fn restore(
    State(st): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let s = st.session(&headers)?;
    owned_meta(&st, s.user_id, &id)?;
    let parts = made_from(&st, &s, &id);
    let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
    trash(&st, &parts)?;
    untrash(&st, &[id.as_str()])?;
    crate::review::start(&st, &s);
    Ok(Json(json!({})))
}

#[derive(Deserialize)]
pub struct Undo {
    /// "pages": what was done to its pages; "made": the split or merge it was made by. Without it:
    /// the pages if anything was done to them.
    what: String,
}

/// Undoes a split (from any of its parts) or a merge: the earlier documents come back, the made
/// ones go to the bin. Or what was done to the pages: the original pages come back.
pub async fn undo(
    State(st): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Option<Json<Undo>>,
) -> Result<Json<Value>, ApiError> {
    let s = st.session(&headers)?;
    let meta = meta_of(&st, &s, &id).ok_or(ApiError::NotFound)?;
    let what = body.map_or(String::new(), |b| b.0.what);
    if what != "made"
        && let (_, Some(ex)) = owned_extracted(&st, &s, &id)?
        && let Some(orig) = ex.enhanced_from.clone()
    {
        return undo_enhance(&st, &s, &id, ex, &orig).await;
    }
    if what == "pages" {
        return Err(ApiError::Conflict("nothing to undo"));
    }
    let (back, gone) = if let Some(pile) = meta.split_from {
        let parts = made_from(&st, &s, &pile);
        (vec![pile], parts)
    } else if !meta.merged_from.is_empty() {
        (meta.merged_from, vec![id.clone()])
    } else {
        return Err(ApiError::Conflict("nothing to undo"));
    };
    for b in &back {
        owned_meta(&st, s.user_id, b)?;
    }
    trash(&st, &gone.iter().map(String::as_str).collect::<Vec<_>>())?;
    untrash(&st, &back.iter().map(String::as_str).collect::<Vec<_>>())?;
    crate::review::start(&st, &s);
    Ok(Json(json!({ "restored": back })))
}

/// The original pages again: its file back in place, read anew, never enhanced again.
async fn undo_enhance(
    st: &AppState,
    s: &Arc<Session>,
    id: &str,
    mut ex: Extracted,
    orig: &str,
) -> Result<Json<Value>, ApiError> {
    owned_meta(st, s.user_id, orig).map_err(|_| ApiError::Conflict("the original is no longer in the bin"))?;
    let plain = plaintext(st, s, orig).await?;
    replace_file(st, s, id, &plain).await?;
    ex.enhanced_from = None;
    ex.enhanced_pages.clear();
    ex.streak_pages.clear();
    ex.straightened.clear();
    ex.removed.clear();
    ex.no_enhance = true;
    // The original is not cropped.
    ex.cropped.clear();
    ex.by_hand = false;
    read_again(st, s, id, &ex)?;
    erase(st, orig).await?;
    resume_pending(st, s);
    Ok(Json(json!({ "restored": [id] })))
}

/// Notes what the person changed; `resume_pending` then reads the document again.
fn read_again(st: &AppState, s: &Session, id: &str, ex: &Extracted) -> Result<(), ApiError> {
    let sealed = s.data_key.seal(&extracted_aad(id), &serde_json::to_vec(ex)?);
    st.db
        .lock()
        .expect("db lock")
        .execute("UPDATE documents SET extracted = ?1, prepared = 0 WHERE id = ?2", rusqlite::params![sealed, id])?;
    Ok(())
}

/// The owner's photo scans that may go to Immich and are not there yet: id, when filed, and their photos.
pub(crate) fn waiting_photos(
    st: &AppState,
    s: &Session,
) -> Result<Vec<(String, i64, crate::immich::Photos)>, ApiError> {
    let ids: Vec<(String, i64)> = {
        let db = st.db.lock().expect("db lock");
        let mut q = db.prepare(
            "SELECT id, created_at FROM documents WHERE owner = ?1 AND trashed_at IS NULL AND status = 'done' ORDER BY rowid",
        )?;
        q.query_map([s.user_id], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?
    };
    let mut out = Vec::new();
    for (id, at) in ids {
        if let (_, Some(ex)) = owned_extracted(st, s, &id)?
            && let Some(p) = ex.photos
            && p.cleared
            && !p.done
        {
            out.push((id, at, p));
        }
    }
    Ok(out)
}

/// The person said that these photos may go to Immich.
pub(crate) fn clear_photos(st: &AppState, s: &Session, id: &str) -> Result<(), ApiError> {
    let (_, ex) = owned_extracted(st, s, id)?;
    let Some((mut ex, mut photos)) = ex.and_then(|mut e| e.photos.take().map(|p| (e, p))) else {
        return Err(ApiError::Conflict("no photo scan"));
    };
    photos.cleared = true;
    ex.photos = Some(photos);
    let sealed = s.data_key.seal(&extracted_aad(id), &serde_json::to_vec(&ex)?);
    st.db
        .lock()
        .expect("db lock")
        .execute("UPDATE documents SET extracted = ?1 WHERE id = ?2", rusqlite::params![sealed, id])?;
    Ok(())
}

/// Stores how sending went; once in Immich, the scan goes to the bin.
pub(crate) fn photos_sent(st: &AppState, s: &Session, id: &str, photos: crate::immich::Photos) -> Result<(), ApiError> {
    let (_, Some(mut ex)) = owned_extracted(st, s, id)? else { return Ok(()) };
    // The person said "no photo" meanwhile: leave it.
    if ex.photos.is_none() {
        return Ok(());
    }
    let done = photos.done;
    ex.photos = Some(photos);
    let sealed = s.data_key.seal(&extracted_aad(id), &serde_json::to_vec(&ex)?);
    st.db
        .lock()
        .expect("db lock")
        .execute("UPDATE documents SET extracted = ?1 WHERE id = ?2", rusqlite::params![sealed, id])?;
    if done {
        trash(st, &[id])?;
    }
    Ok(())
}

/// Deletes one document in the bin for good.
pub async fn purge(
    State(st): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let s = st.session(&headers)?;
    owned_meta(&st, s.user_id, &id)?;
    let trashed: bool = st.db.lock().expect("db lock").query_row(
        "SELECT trashed_at IS NOT NULL FROM documents WHERE id = ?1",
        [&id],
        |r| r.get(0),
    )?;
    if !trashed {
        return Err(ApiError::Conflict("only documents in the bin can be deleted for good"));
    }
    erase(&st, &id).await?;
    Ok(Json(json!({})))
}

/// Empties what has been in the owner's bin longer than `KEEP_TRASHED_DAYS`.
pub fn purge_old(st: &AppState, s: &Session) {
    let ids: Vec<String> = {
        let db = st.db.lock().expect("db lock");
        let Ok(mut q) = db.prepare("SELECT id FROM documents WHERE owner = ?1 AND trashed_at < ?2") else { return };
        q.query_map(rusqlite::params![s.user_id, crate::now() - KEEP_TRASHED_DAYS * 86_400], |r| r.get(0))
            .map(|r| r.filter_map(Result::ok).collect())
            .unwrap_or_default()
    };
    let st = st.clone();
    tokio::spawn(async move {
        for id in ids {
            if let Err(e) = erase(&st, &id).await {
                tracing::error!("emptying the bin: {e:?}");
            }
        }
    });
}

#[derive(Deserialize)]
pub struct Dismiss {
    what: String,
}

/// The person says a note is wrong: the scan is fine, it is no copy, it does not belong there.
/// Kept for good.
pub async fn dismiss(
    State(st): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<Dismiss>,
) -> Result<Json<Value>, ApiError> {
    let s = st.session(&headers)?;
    let (_, ex) = owned_extracted(&st, &s, &id)?;
    let Some(mut ex) = ex else { return Err(ApiError::Conflict("document is still being read")) };
    match body.what.as_str() {
        "quality" => ex.quality_ok = true,
        "duplicate" => {
            if let Some(d) = ex.duplicate_of.take() {
                ex.not_duplicate.push(d);
            }
        }
        "merge" => {
            if let Some(m) = ex.merge_with.take() {
                ex.not_together.push(m);
            }
        }
        "photo" => {
            ex.photos = None;
            ex.not_photo = true;
        }
        "split" => {
            ex.split_at.clear();
            ex.split_why.clear();
            ex.not_split = true;
        }
        "purchase" => {
            if let Some(p) = ex.same_purchase.take() {
                ex.not_purchase.push(p);
            }
        }
        _ => return Err(ApiError::BadRequest("what: quality, duplicate, merge, photo, split or purchase")),
    }
    let sealed = s.data_key.seal(&extracted_aad(&id), &serde_json::to_vec(&ex)?);
    st.db
        .lock()
        .expect("db lock")
        .execute("UPDATE documents SET extracted = ?1 WHERE id = ?2", rusqlite::params![sealed, id])?;
    if body.what == "purchase" {
        // The main paper may no longer be paid.
        crate::review::start(&st, &s);
    }
    Ok(Json(json!({})))
}

pub(crate) async fn plaintext(st: &AppState, s: &Arc<Session>, id: &str) -> Result<Vec<u8>, ApiError> {
    let blob = tokio::fs::read(blob_path(st, id)).await?;
    let (k, aad) = (s.clone(), id.to_owned());
    let plain = tokio::task::spawn_blocking(move || k.data_key.decrypt_chunked(aad.as_bytes(), &blob))
        .await?
        .map_err(anyhow::Error::from)?;
    Ok(plain.to_vec())
}

#[derive(Deserialize)]
pub struct MergeWith {
    with: String,
}

/// Puts this document's pages after those of the one it likely goes on from (`merge_with`), or
/// of the one given (`{"with": id}`, e.g. the bill of the same purchase), as a new document; both
/// go to the bin. PDFs and JPEG pictures.
pub async fn merge(
    State(st): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Option<Json<MergeWith>>,
) -> Result<Json<Value>, ApiError> {
    let s = st.session(&headers)?;
    let (_, ex) = owned_extracted(&st, &s, &id)?;
    let first = match body {
        Some(Json(b)) if b.with == id => return Err(ApiError::BadRequest("with: another document")),
        Some(Json(b)) => b.with,
        None => ex.and_then(|e| e.merge_with).ok_or(ApiError::Conflict("nothing to merge with"))?,
    };
    // Nothing from the bin: undoing would bring back what the person deleted.
    let live: i64 = st.db.lock().expect("db lock").query_row(
        "SELECT count(*) FROM documents WHERE id IN (?1, ?2) AND trashed_at IS NULL",
        [&first, &id],
        |r| r.get(0),
    )?;
    if live != 2 {
        return Err(ApiError::NotFound);
    }
    let meta = meta_of(&st, &s, &first).ok_or(ApiError::NotFound)?;
    let (a, b) = (plaintext(&st, &s, &first).await?, plaintext(&st, &s, &id).await?);
    let page_like = |f: &[u8]| crate::extract::is_pdf(f) || crate::pdf::jpeg_size(f).is_some();
    if !page_like(&a) || !page_like(&b) {
        return Err(ApiError::Conflict("only PDFs and JPEG pictures can be put together"));
    }
    let len = a.len().to_string();
    let both = st
        .extractor
        .pdf(&["append", &len], &[a, b].concat())
        .await
        .ok_or(ApiError::Conflict("the PDFs could not be put together"))?;
    let created_at: i64 =
        st.db
            .lock()
            .expect("db lock")
            .query_row("SELECT created_at FROM documents WHERE id = ?1", [&first], |r| r.get(0))?;
    let filename = match meta.filename.rsplit_once('.') {
        Some((stem, ext)) if !ext.eq_ignore_ascii_case("pdf") => format!("{stem}.pdf"),
        _ => meta.filename,
    };
    let m = Meta {
        filename,
        content_type: "application/pdf".into(),
        source: meta.source,
        merged_from: vec![first.clone(), id.clone()],
        ..Meta::default()
    };
    let new = store(&st, &s, m, created_at, both.into()).await?;
    trash(&st, &[first.as_str(), id.as_str()])?;
    Ok(Json(json!({ "id": new })))
}

#[derive(Deserialize, Default)]
pub struct SplitAt {
    /// Pages (from 1) where a new document begins; none: the suggested ones.
    #[serde(default)]
    at: Vec<u32>,
}

/// Splits a PDF into documents of their own, at the pages given or else at the suggested ones;
/// blank pages are left out and the PDF goes to the bin. The new ids.
pub async fn split_document(
    State(st): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Option<Json<SplitAt>>,
) -> Result<Json<Value>, ApiError> {
    let s = st.session(&headers)?;
    let (_, ex) = owned_extracted(&st, &s, &id)?;
    let ex = ex.ok_or(ApiError::Conflict("document is still being read"))?;
    let meta = meta_of(&st, &s, &id).ok_or(ApiError::NotFound)?;
    let mut at = body.map(|b| b.0.at).filter(|a| !a.is_empty()).unwrap_or_else(|| ex.split_at.clone());
    at.sort_unstable();
    at.dedup();
    if at.len() > 200 {
        return Err(ApiError::BadRequest("at: at most 200 cuts"));
    }
    let pdf = plaintext(&st, &s, &id).await?;
    if !crate::extract::is_pdf(&pdf) {
        return Err(ApiError::Conflict("only PDFs can be split"));
    }
    let count = page_count(&st, &pdf).await?;
    if at.is_empty() || at.iter().any(|&p| p < 2 || p as usize > count) {
        return Err(ApiError::BadRequest("at: pages from 2 to the page count"));
    }
    let texts: Vec<&str> = ex.text.split(crate::extract::PAGE_BREAK).collect();
    // Pages past the read text count as not blank: they are kept.
    let blank: Vec<bool> =
        (0..count).map(|i| texts.get(i).is_some_and(|t| uwudocs_recognize::pages::blank(t))).collect();
    let cuts: Vec<usize> = at.iter().map(|&p| p as usize - 1).collect();
    let ids = split(&st, &s, &id, &meta, &pdf, &blank, &cuts)
        .await
        .ok_or(ApiError::Conflict("the PDF could not be split there"))?;
    trash(&st, &[id.as_str()])?;
    Ok(Json(json!({ "ids": ids })))
}

/// The part of a page to keep, as shares (0 to 1) of the page as it is shown.
#[derive(Deserialize)]
pub struct CropPage {
    page: u32,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

#[derive(Deserialize)]
pub struct CropPages {
    pages: Vec<CropPage>,
}

/// The document's file as a PDF to change by hand, once nothing is reading it any more.
async fn to_change(st: &AppState, s: &Arc<Session>, id: &str) -> Result<(Extracted, Vec<u8>), ApiError> {
    let (_, ex) = owned_extracted(st, s, id)?;
    let ready: bool = st.db.lock().expect("db lock").query_row(
        "SELECT status != 'pending' AND prepared >= ?2 FROM documents WHERE id = ?1",
        rusqlite::params![id, PREPARED],
        |r| r.get(0),
    )?;
    let ex = ex.filter(|_| ready).ok_or(ApiError::Conflict("document is still being read"))?;
    let pdf = plaintext(st, s, id).await?;
    if !crate::extract::is_pdf(&pdf) {
        return Err(ApiError::Conflict("only the pages of PDFs can be changed"));
    }
    Ok((ex, pdf))
}

/// Shows only the given part of these pages and reads the document again.
pub async fn crop(
    State(st): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<CropPages>,
) -> Result<Json<Value>, ApiError> {
    let s = st.session(&headers)?;
    // A strip thinner than a hundredth is a slip of the hand.
    let sane = |c: &CropPage| {
        c.page > 0 && c.x >= 0.0 && c.y >= 0.0 && c.w >= 0.01 && c.h >= 0.01 && c.x + c.w <= 1.001 && c.y + c.h <= 1.001
    };
    if body.pages.is_empty() || body.pages.len() > 1000 || !body.pages.iter().all(sane) {
        return Err(ApiError::BadRequest("pages: the part to keep of each, from 0 to 1"));
    }
    let (mut ex, pdf) = to_change(&st, &s, &id).await?;
    let spec: Vec<String> = body.pages.iter().map(|c| format!("{}:{}:{}:{}:{}", c.page, c.x, c.y, c.w, c.h)).collect();
    let cut = st
        .extractor
        .pdf(&["crop", &spec.join(",")], &pdf)
        .await
        .ok_or(ApiError::Conflict("the PDF could not be cropped"))?;
    replace_file(&st, &s, &id, &cut).await?;
    ex.cropped.extend(body.pages.iter().map(|c| c.page));
    ex.cropped.sort_unstable();
    ex.cropped.dedup();
    ex.sha256 = sha256_hex(&cut);
    read_again(&st, &s, &id, &ex)?;
    resume_pending(&st, &s);
    Ok(Json(json!({ "cropped": ex.cropped })))
}

/// The whole pages again.
pub async fn uncrop(
    State(st): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let s = st.session(&headers)?;
    let (mut ex, pdf) = to_change(&st, &s, &id).await?;
    if ex.cropped.is_empty() {
        return Err(ApiError::Conflict("nothing to undo"));
    }
    let whole = st.extractor.pdf(&["uncrop"], &pdf).await.ok_or(ApiError::Conflict("the PDF could not be read"))?;
    replace_file(&st, &s, &id, &whole).await?;
    ex.cropped.clear();
    ex.sha256 = sha256_hex(&whole);
    read_again(&st, &s, &id, &ex)?;
    resume_pending(&st, &s);
    Ok(Json(json!({})))
}

#[derive(Deserialize)]
pub struct RemovePages {
    pages: Vec<u32>,
}

/// Takes these pages out of the document and reads it again; the original goes to the bin.
pub async fn remove_pages(
    State(st): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<RemovePages>,
) -> Result<Json<Value>, ApiError> {
    let s = st.session(&headers)?;
    let mut gone = body.pages;
    gone.sort_unstable();
    gone.dedup();
    let meta = meta_of(&st, &s, &id).ok_or(ApiError::NotFound)?;
    let (mut ex, pdf) = to_change(&st, &s, &id).await?;
    let count = page_count(&st, &pdf).await?;
    if gone.is_empty() || gone.len() >= count || gone.iter().any(|&n| n < 1 || n as usize > count) {
        return Err(ApiError::BadRequest("pages: some of the document's pages, not all"));
    }
    let left = leave_out(&st, &pdf, count, &gone).await.ok_or(ApiError::Conflict("the PDF could not be changed"))?;
    let earlier = ex.enhanced_from.clone();
    let orig = keep_original(&st, &s, &id, &meta, earlier.as_deref(), &pdf).await?;
    if earlier.as_deref() != Some(orig.as_str()) {
        // The original of now, whatever was left out before.
        ex.removed.clear();
    }
    replace_file(&st, &s, &id, &left).await?;
    ex.enhanced_from = Some(orig);
    ex.without(&gone);
    ex.by_hand = true;
    ex.sha256 = sha256_hex(&left);
    read_again(&st, &s, &id, &ex)?;
    resume_pending(&st, &s);
    Ok(Json(json!({ "removed": ex.removed })))
}

async fn page_count(st: &AppState, pdf: &[u8]) -> Result<usize, ApiError> {
    st.extractor
        .pdf(&["count"], pdf)
        .await
        .and_then(|c| String::from_utf8(c).ok()?.trim().parse().ok())
        .ok_or(ApiError::Conflict("the PDF could not be read"))
}

#[derive(Deserialize)]
pub struct PageSize {
    #[serde(default)]
    large: bool,
}

/// Page `n` of a PDF (or of an Office file's PDF) as a JPEG: small for choosing where to split, `?large=true` for reading.
pub async fn page_picture(
    State(st): State<AppState>,
    headers: HeaderMap,
    Path((id, n)): Path<(String, u32)>,
    axum::extract::Query(size): axum::extract::Query<PageSize>,
) -> Result<impl IntoResponse, ApiError> {
    let s = st.session(&headers)?;
    meta_of(&st, &s, &id).ok_or(ApiError::NotFound)?;
    if n == 0 {
        return Err(ApiError::NotFound);
    }
    let plain = plaintext(&st, &s, &id).await?;
    let own = if crate::extract::is_pdf(&plain) { st.extractor.thumbnail(&plain, n, size.large).await } else { None };
    drop(plain);
    let jpeg = match own {
        Some(jpeg) => jpeg,
        // Not a PDF, or one Poppler cannot draw: the page made for viewing.
        None => {
            let pdf = crate::view::shown_pdf(&st, &s, &id, false).await?;
            st.extractor.thumbnail(&pdf, n, size.large).await.ok_or(ApiError::NotFound)?
        }
    };
    Ok(([(header::CONTENT_TYPE, "image/jpeg")], jpeg))
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && let Some(v) = s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn percent_encode(s: &str) -> String {
    s.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}
