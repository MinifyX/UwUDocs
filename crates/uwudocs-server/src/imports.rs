//! Importer: papers among the person's photos. In Immich, CLIP smart search ("receipt", "invoice" …)
//! and file names (screenshots) find candidates, so not every photo is read; each candidate's preview
//! is read by OCR and recognised. Sure ones become documents and their photo goes to Immich's bin
//! (never deleted for good), unsure ones wait as suggestions, the rest is remembered and left alone.
//! NAS folders (UWUDOCS_IMPORT_FOLDERS) work alike; a taken file moves to `#recycle/UwUDocs/`.
//!
//! Runs only while the owner has a session (the data key exists only then): at login and every 15
//! minutes, one run per owner, reading through the documents' processing slots. What was looked at
//! is kept as keyed hashes; state and suggestions are sealed with the data key.

use std::collections::{BTreeMap, HashMap};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Json;
use axum::extract::{Path as UrlPath, State};
use axum::http::{HeaderMap, header};
use axum::response::IntoResponse;
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use uwudocs_recognize::{Fields, Kind};

use crate::documents::{MAX_UPLOAD, Meta, store};
use crate::extract::is_picture;
use crate::immich::{Client, Settings, iso};
use crate::{ApiError, AppState, Session, now, random_token};

const AAD: &[u8] = b"imports";
pub const MAX_BODY: usize = 1024;
const EVERY: Duration = Duration::from_secs(15 * 60);
/// What papers look like to CLIP; then file names that mark screenshots.
const SMART: &[&str] = &["document", "receipt", "invoice", "letter paper", "screenshot of an order", "ticket"];
const NAMES: &[&str] = &["Screenshot", "Bildschirmfoto"];
const PAGE: u32 = 50;
/// Candidates in a row that are no paper: further down the ranking are only photos.
const MISSES: u32 = 20;
/// Sure: this many words read with confidence, and something recognised.
const SURE_WORDS: u32 = 40;
const SOME_WORDS: u32 = 10;
/// A face covering this share of the picture makes it a photo of a person.
const BIG_FACE: f32 = 0.03;
const MAX_SUGGESTIONS: i64 = 500;
const MAX_PREVIEW: usize = 16 * 1024 * 1024;
/// A suggestion's picture when no smaller one can be made (e.g. a PNG from a folder).
const MAX_RAW_PICTURE: usize = 2 * 1024 * 1024;
const MAX_FILES: usize = 100_000;
const MAX_DEPTH: usize = 16;
/// `GET /api/assets/{id}/original` came with Immich 1.106.
const MIN_IMMICH: (u64, u64) = (1, 106);

/// Server-wide: the folders and the run per owner (its wake-up while it waits).
pub struct Shared {
    folders: Vec<(Option<String>, PathBuf)>,
    running: Mutex<HashMap<i64, Arc<tokio::sync::Notify>>>,
}

impl Shared {
    /// `spec`: absolute paths separated by `:`, each `account=path` or just `path` (then it belongs
    /// to the first account).
    pub fn new(spec: &str) -> Self {
        let folders = spec
            .split(':')
            .filter(|p| !p.trim().is_empty())
            .filter_map(|p| {
                let (who, path) = match p.split_once('=') {
                    Some((w, p)) => (Some(w.trim().to_owned()), p),
                    None => (None, p),
                };
                let path = PathBuf::from(path.trim());
                let ok = path.is_absolute() && !path.components().any(|c| c == Component::ParentDir);
                if !ok {
                    tracing::warn!("UWUDOCS_IMPORT_FOLDERS: ignoring {p:?} (absolute path without .. needed)");
                }
                ok.then_some((who, path))
            })
            .collect();
        Self { folders, running: Mutex::default() }
    }
}

#[derive(Serialize, Deserialize, Default, Clone)]
struct Counts {
    checked: u64,
    imported: u64,
    last_error: Option<String>,
}

/// Per owner, sealed in `users.imports`.
#[derive(Serialize, Deserialize, Default)]
struct ImportState {
    /// Key of the hashes in `import_seen`.
    salt: String,
    #[serde(default)]
    enabled: bool,
    /// Immich time from which new photos are looked at.
    #[serde(default)]
    since: Option<String>,
    /// A run through the whole library: query, page, misses in a row.
    #[serde(default)]
    library: Option<Cursor>,
    #[serde(default)]
    immich: Counts,
    #[serde(default)]
    folders: BTreeMap<String, Counts>,
    /// Hashes (hex) of pictures reading failed for, with the tries so far.
    #[serde(default)]
    failed: BTreeMap<String, u8>,
}

/// Tries before a picture that never reads counts as looked at.
const MAX_TRIES: u8 = 3;

/// Query (`SMART`, then `NAMES`), page from 1, candidates in a row that were no paper.
type Cursor = (usize, u32, u32);

/// Reads, changes and stores the owner's state in one go.
fn update<R>(st: &AppState, s: &Session, f: impl FnOnce(&mut ImportState) -> R) -> Result<R, ApiError> {
    let db = st.db.lock().expect("db lock");
    let sealed: Option<Vec<u8>> = db.query_row("SELECT imports FROM users WHERE id = ?1", [s.user_id], |r| r.get(0))?;
    let mut state = match sealed {
        Some(b) => serde_json::from_slice(&s.data_key.open(AAD, &b).map_err(anyhow::Error::from)?)?,
        None => ImportState { salt: random_token(), ..ImportState::default() },
    };
    let out = f(&mut state);
    let sealed = s.data_key.seal(AAD, &serde_json::to_vec(&state)?);
    db.execute("UPDATE users SET imports = ?1 WHERE id = ?2", rusqlite::params![sealed, s.user_id])?;
    Ok(out)
}

fn hash(salt: &str, what: &str) -> Vec<u8> {
    Sha256::digest(format!("{salt}\n{what}").as_bytes()).to_vec()
}

fn seen(st: &AppState, user_id: i64, h: &[u8]) -> Result<bool, ApiError> {
    Ok(st.db.lock().expect("db lock").query_row(
        "SELECT EXISTS(SELECT 1 FROM import_seen WHERE owner = ?1 AND hash = ?2)",
        rusqlite::params![user_id, h],
        |r| r.get(0),
    )?)
}

/// Reading the picture failed: tried again in later runs, at most `MAX_TRIES` times.
fn failed(st: &AppState, s: &Session, h: &[u8]) -> Result<(), ApiError> {
    let key: String = h.iter().map(|b| format!("{b:02x}")).collect();
    let give_up = update(st, s, |x| {
        let n = x.failed.entry(key.clone()).or_default();
        *n += 1;
        (*n >= MAX_TRIES).then(|| x.failed.remove(&key)).is_some()
    })?;
    if give_up { mark(st, s.user_id, h) } else { Ok(()) }
}

fn mark(st: &AppState, user_id: i64, h: &[u8]) -> Result<(), ApiError> {
    st.db
        .lock()
        .expect("db lock")
        .execute("INSERT OR IGNORE INTO import_seen (owner, hash) VALUES (?1, ?2)", rusqlite::params![user_id, h])?;
    Ok(())
}

/// The owner's folders: named for them, or unnamed when they are the first account.
fn folders_of(st: &AppState, user_id: i64) -> Result<Vec<PathBuf>, ApiError> {
    if st.imports.folders.is_empty() {
        return Ok(Vec::new());
    }
    let (name, first): (String, i64) = st.db.lock().expect("db lock").query_row(
        "SELECT name, (SELECT MIN(id) FROM users) FROM users WHERE id = ?1",
        [user_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    Ok(st
        .imports
        .folders
        .iter()
        .filter(|(who, _)| who.as_ref().map_or(user_id == first, |w| *w == name))
        .map(|(_, p)| p.clone())
        .collect())
}

/// A live session of the owner, if any.
fn alive(st: &AppState, user_id: i64) -> Option<Arc<Session>> {
    let limit = now() - crate::SESSION_IDLE_SECS;
    st.sessions
        .lock()
        .expect("sessions lock")
        .values()
        .find(|x| x.user_id == user_id && x.last_used.load(std::sync::atomic::Ordering::Relaxed) >= limit)
        .cloned()
}

#[derive(Debug, PartialEq)]
enum Verdict {
    Take,
    Suggest(&'static str),
    Skip,
}

fn verdict(words: u32, f: &Fields, face: bool, screenshot: bool) -> Verdict {
    let found =
        f.kind.is_some_and(|k| k != Kind::Other) || f.total_cents.is_some() || f.date.is_some() || f.sender.is_some();
    match (words >= SURE_WORDS, found, face) {
        (true, true, false) => Verdict::Take,
        (true, true, true) => Verdict::Suggest("Viel Text, aber auch ein Gesicht im Bild"),
        (_, _, true) => Verdict::Skip,
        (true, false, _) => Verdict::Suggest("Viel Text, aber keine Rechnung o. Ä. erkannt"),
        _ if words >= SOME_WORDS => Verdict::Suggest("Etwas Text erkannt"),
        _ if screenshot && words >= 3 => Verdict::Suggest("Bildschirmfoto mit wenig Text"),
        _ => Verdict::Skip,
    }
}

/// Reads a picture and judges it, through the processing slots. `None`: reading failed, try later.
async fn judge(st: &AppState, picture: &[u8], screenshot: bool) -> Option<Verdict> {
    if !is_picture(picture) {
        return Some(Verdict::Skip);
    }
    let (words, fields) = {
        let _slot = st.processing.acquire().await.ok()?;
        let read = st.extractor.read(picture).await?;
        let words = read.pages.iter().map(|p| p.words).sum();
        let text: String = read.text().chars().take(64 * 1024).collect();
        (words, tokio::task::spawn_blocking(move || uwudocs_recognize::recognize(&text)).await.ok()?)
    };
    let v = verdict(words, &fields, false, screenshot);
    if v == Verdict::Skip {
        return Some(v);
    }
    let _slot = st.processing.acquire().await.ok()?;
    let face = st.extractor.face_share(picture).await.is_some_and(|f| f >= BIG_FACE);
    Some(if face { verdict(words, &fields, true, screenshot) } else { v })
}

fn is_screenshot(name: &str) -> bool {
    let n = name.to_lowercase();
    n.starts_with("screenshot") || n.starts_with("bildschirmfoto")
}

fn picture_type(b: &[u8]) -> &'static str {
    if b.starts_with(&[0xFF, 0xD8, 0xFF]) {
        "image/jpeg"
    } else if b.starts_with(&[0x89, b'P', b'N', b'G']) {
        "image/png"
    } else if b.len() > 12 && &b[..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        "image/webp"
    } else {
        "application/octet-stream"
    }
}

/// "YYYY-MM-DDTHH:MM:SS…" as Unix seconds (the offset is not read: hours off at most).
fn unix(iso: &str) -> Option<i64> {
    let n = |a: usize, b: usize| iso.get(a..b)?.parse::<i64>().ok();
    let (y, m, d) = (n(0, 4)?, n(5, 7)?, n(8, 10)?);
    let (hh, mm, ss) = (n(11, 13)?, n(14, 16)?, n(17, 19)?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || hh > 23 || mm > 59 || ss > 60 {
        return None;
    }
    // Howard Hinnant's days_from_civil.
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some((era * 146_097 + doe - 719_468) * 86_400 + hh * 3600 + mm * 60 + ss)
}

/// Stores a picture as a document of the owner, dated when it was taken.
async fn store_picture(
    st: &AppState,
    s: &Arc<Session>,
    name: &str,
    file: Vec<u8>,
    source: String,
    taken: Option<i64>,
) -> Result<String, ApiError> {
    let mut filename: String = name.chars().filter(|c| !c.is_control()).collect();
    while filename.len() > 255 {
        filename.pop();
    }
    if filename.is_empty() {
        filename = "Foto.jpg".into();
    }
    let meta = Meta { filename, content_type: picture_type(&file).into(), source: Some(source), ..Meta::default() };
    let created_at = taken.filter(|t| (1..=now()).contains(t)).unwrap_or_else(now);
    store(st, s, meta, created_at, file.into()).await
}

/// A suggestion, sealed in `import_suggestions`.
#[derive(Serialize, Deserialize)]
struct Suggestion {
    /// "immich" or "folder".
    source: String,
    /// The asset id, or the file's path.
    at: String,
    name: String,
    reason: String,
    taken_at: Option<i64>,
}

fn sealed_aad(id: &str, what: &str) -> Vec<u8> {
    [id.as_bytes(), b":", what.as_bytes()].concat()
}

/// False when the owner has too many waiting already.
fn suggest(st: &AppState, s: &Session, sug: &Suggestion, picture: &[u8]) -> Result<bool, ApiError> {
    let id = random_token();
    let sealed = s.data_key.seal(&sealed_aad(&id, "suggestion"), &serde_json::to_vec(sug)?);
    let picture = s.data_key.seal(&sealed_aad(&id, "picture"), picture);
    let db = st.db.lock().expect("db lock");
    let waiting: i64 =
        db.query_row("SELECT COUNT(*) FROM import_suggestions WHERE owner = ?1", [s.user_id], |r| r.get(0))?;
    if waiting >= MAX_SUGGESTIONS {
        return Ok(false);
    }
    db.execute(
        "INSERT INTO import_suggestions (id, owner, sealed, picture, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
        rusqlite::params![id, s.user_id, sealed, picture, now()],
    )?;
    Ok(true)
}

fn suggestion(st: &AppState, s: &Session, id: &str) -> Result<(Suggestion, Vec<u8>), ApiError> {
    let row: Option<(Vec<u8>, Vec<u8>)> = st
        .db
        .lock()
        .expect("db lock")
        .query_row(
            "SELECT sealed, picture FROM import_suggestions WHERE id = ?1 AND owner = ?2",
            rusqlite::params![id, s.user_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let (sealed, picture) = row.ok_or(ApiError::NotFound)?;
    open_suggestion(s, id, &sealed, &picture)
}

fn open_suggestion(s: &Session, id: &str, sealed: &[u8], picture: &[u8]) -> Result<(Suggestion, Vec<u8>), ApiError> {
    let open = |what, b: &[u8]| s.data_key.open(&sealed_aad(id, what), b).map_err(anyhow::Error::from);
    Ok((serde_json::from_slice(&open("suggestion", sealed)?)?, open("picture", picture)?.to_vec()))
}

/// Starts the owner's runs (at login), or wakes them for a run now.
pub fn start(st: &AppState, s: &Arc<Session>) {
    let wake = {
        let mut running = st.imports.running.lock().expect("imports lock");
        if let Some(w) = running.get(&s.user_id) {
            w.notify_one();
            return;
        }
        let w = Arc::new(tokio::sync::Notify::new());
        running.insert(s.user_id, w.clone());
        w
    };
    let (st, mut s) = (st.clone(), s.clone());
    tokio::spawn(async move {
        loop {
            if let Err(e) = run(&st, &s).await {
                tracing::error!("importing: {e:?}");
            }
            tokio::select! {
                () = wake.notified() => {}
                () = tokio::time::sleep(EVERY) => {}
            }
            let mut running = st.imports.running.lock().expect("imports lock");
            match alive(&st, s.user_id) {
                Some(now) => s = now,
                None => {
                    running.remove(&s.user_id);
                    break;
                }
            }
        }
    });
}

async fn run(st: &AppState, s: &Arc<Session>) -> Result<(), ApiError> {
    let salt = update(st, s, |x| x.salt.clone())?;
    for root in folders_of(st, s.user_id)? {
        let result = folder_run(st, s, &salt, &root).await;
        if let Err(why) = &result {
            tracing::warn!("importing from a folder: {why}");
        }
        update(st, s, |x| x.folders.entry(root.display().to_string()).or_default().last_error = result.err())?;
    }
    if let Some(cfg) = crate::immich::load(st, s)? {
        let result = immich_run(st, s, &salt, &cfg).await;
        if let Err(why) = &result {
            tracing::warn!("importing from Immich: {why}");
        }
        update(st, s, |x| x.immich.last_error = result.err())?;
    }
    Ok(())
}

// --- Immich ---

#[derive(Deserialize)]
struct Asset {
    id: String,
    #[serde(default, rename = "originalFileName")]
    name: String,
    #[serde(default, rename = "fileCreatedAt")]
    taken: Option<String>,
}

async fn blocking<T: Send + 'static>(
    c: &Arc<Client>,
    f: impl FnOnce(&Client) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let c = c.clone();
    tokio::task::spawn_blocking(move || f(&c)).await.map_err(|e| e.to_string())?
}

/// One page of query `i`: its assets, and whether more follow.
fn search(c: &Client, i: usize, page: u32, since: Option<&str>) -> Result<Option<(Vec<Asset>, bool)>, String> {
    let mut body = json!({ "page": page, "size": PAGE, "type": "IMAGE" });
    if let Some(t) = since {
        body["updatedAfter"] = json!(t);
    }
    let path = if let Some(q) = SMART.get(i) {
        body["query"] = json!(q);
        "/api/search/smart"
    } else if let Some(n) = NAMES.get(i - SMART.len()) {
        body["originalFileName"] = json!(n);
        "/api/search/metadata"
    } else {
        return Ok(None);
    };
    let res = c.json("POST", path, &body)?;
    let items = serde_json::from_value(res["assets"]["items"].clone())
        .map_err(|_| "Die Immich-Suche liefert etwas Unerwartetes.".to_owned())?;
    Ok(Some((items, !res["assets"]["nextPage"].is_null())))
}

async fn immich_run(st: &AppState, s: &Arc<Session>, salt: &str, cfg: &Settings) -> Result<(), String> {
    let client = Arc::new(Client::new(cfg));
    let v = blocking(&client, |c| c.call("GET", "/api/server/version", "", &[])).await?;
    let version = (v["major"].as_u64().unwrap_or(0), v["minor"].as_u64().unwrap_or(0));
    if version < MIN_IMMICH && version.0 < 2 {
        return Err(format!("Immich {}.{} ist zu alt für den Import (ab 1.106).", version.0, version.1));
    }
    let db = |e: ApiError| format!("{e:?}");
    let (enabled, since) = update(st, s, |x| (x.enabled, x.since.clone())).map_err(db)?;
    if enabled {
        // A minute back: the clocks of the two servers may differ a little.
        let started = iso(now() - 60);
        let mut at = Some((0, 1, 0));
        while let Some(cursor) = at {
            // Switched off meanwhile: stop, and look again from the same time when on again.
            if alive(st, s.user_id).is_none() || !update(st, s, |x| x.enabled).map_err(db)? {
                return Ok(());
            }
            at = step(st, s, &client, salt, cursor, since.as_deref()).await?;
        }
        update(st, s, |x| x.since = Some(started)).map_err(db)?;
    }
    while let Some(cursor) = update(st, s, |x| x.library).map_err(db)? {
        if alive(st, s.user_id).is_none() {
            return Ok(());
        }
        let next = step(st, s, &client, salt, cursor, None).await?;
        // Stopped meanwhile: stays stopped.
        update(st, s, |x| {
            if x.library.is_some() {
                x.library = next;
            }
        })
        .map_err(db)?;
    }
    Ok(())
}

/// Looks at one page of results; the next cursor, `None` after the last query.
async fn step(
    st: &AppState,
    s: &Arc<Session>,
    client: &Arc<Client>,
    salt: &str,
    (i, page, mut misses): Cursor,
    since: Option<&str>,
) -> Result<Option<Cursor>, String> {
    let since = since.map(str::to_owned);
    let Some((items, more)) = blocking(client, move |c| search(c, i, page, since.as_deref())).await? else {
        return Ok(None);
    };
    let mut taken = false;
    for a in items {
        if alive(st, s.user_id).is_none() {
            return Ok(Some((i, page, misses)));
        }
        match look_at(st, s, client, salt, &a, i >= SMART.len()).await? {
            Some(Seen::Taken) => (taken, misses) = (true, 0),
            Some(Seen::Suggested) => misses = 0,
            Some(Seen::Nothing) => misses += 1,
            None => {}
        }
        if misses >= MISSES {
            break;
        }
    }
    Ok(Some(if !more || misses >= MISSES {
        (i + 1, 1, 0)
    } else if taken {
        // Taken photos left the results: the same page holds new ones now.
        (i, page, misses)
    } else {
        (i, page + 1, misses)
    }))
}

enum Seen {
    Taken,
    Suggested,
    Nothing,
}

/// `None`: looked at before, or to be tried again later.
async fn look_at(
    st: &AppState,
    s: &Arc<Session>,
    client: &Arc<Client>,
    salt: &str,
    a: &Asset,
    named: bool,
) -> Result<Option<Seen>, String> {
    let db = |e: ApiError| format!("{e:?}");
    // Ids go into URLs: UUIDs only.
    if a.id.is_empty() || a.id.len() > 64 || !a.id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        return Ok(None);
    }
    // Photos UwUDocs cut out of a scan itself (`immich::upload_photos`): no paper, they stay.
    let name = a.name.to_ascii_lowercase();
    if name.starts_with("scan-") && name.ends_with(".jpg") {
        return Ok(None);
    }
    let h = hash(salt, &format!("immich:{}", a.id));
    if seen(st, s.user_id, &h).map_err(db)? {
        return Ok(None);
    }
    let id = a.id.clone();
    let preview =
        blocking(client, move |c| c.bytes(&format!("/api/assets/{id}/thumbnail?size=preview"), MAX_PREVIEW)).await?;
    let Some(v) = judge(st, &preview, named || is_screenshot(&a.name)).await else {
        failed(st, s, &h).map_err(db)?;
        return Ok(None);
    };
    update(st, s, |x| x.immich.checked += 1).map_err(db)?;
    let taken_at = a.taken.as_deref().and_then(unix);
    match v {
        Verdict::Skip => {
            mark(st, s.user_id, &h).map_err(db)?;
            Ok(Some(Seen::Nothing))
        }
        Verdict::Suggest(reason) => {
            let sug = Suggestion {
                source: "immich".into(),
                at: a.id.clone(),
                name: a.name.clone(),
                reason: reason.into(),
                taken_at,
            };
            if !suggest(st, s, &sug, &preview).map_err(db)? {
                return Ok(None);
            }
            mark(st, s.user_id, &h).map_err(db)?;
            Ok(Some(Seen::Suggested))
        }
        Verdict::Take => {
            // Taken; only the bin failed (e.g. a key without asset.delete): shown, the run goes on.
            if let Err(why) = take_immich(st, s, client, &a.id, &a.name, taken_at, preview, Some(&h)).await?.1 {
                update(st, s, |x| x.immich.last_error = Some(why)).map_err(db)?;
            }
            Ok(Some(Seen::Taken))
        }
    }
}

/// The photo as a document (the original when it is a picture we read, e.g. not HEIC; else the
/// preview), then into Immich's bin. Nothing goes to the bin when storing failed. The document,
/// and whether the bin worked.
#[allow(clippy::too_many_arguments)]
async fn take_immich(
    st: &AppState,
    s: &Arc<Session>,
    client: &Arc<Client>,
    id: &str,
    name: &str,
    taken_at: Option<i64>,
    preview: Vec<u8>,
    h: Option<&[u8]>,
) -> Result<(String, Result<(), String>), String> {
    let db = |e: ApiError| format!("{e:?}");
    let path = format!("/api/assets/{id}/original");
    let original = blocking(client, move |c| c.bytes(&path, MAX_UPLOAD)).await?;
    let (file, name) = if is_picture(&original) {
        (original, name.to_owned())
    } else {
        let stem = name.rsplit_once('.').map_or(name, |(s, _)| s);
        (preview, format!("{stem}.jpg"))
    };
    let doc = store_picture(st, s, &name, file, format!("immich:{id}"), taken_at).await.map_err(db)?;
    if let Some(h) = h {
        mark(st, s.user_id, h).map_err(db)?;
    }
    update(st, s, |x| x.immich.imported += 1).map_err(db)?;
    let ids = json!({ "ids": [id], "force": false });
    let binned = blocking(client, move |c| c.json("DELETE", "/api/assets", &ids))
        .await
        .map(drop)
        .map_err(|why| format!("Übernommen, aber nicht in den Immich-Papierkorb gelegt: {why}"));
    Ok((doc, binned))
}

// --- Folders ---

struct File {
    path: PathBuf,
    size: u64,
    modified: i64,
    id: (u64, u64),
}

#[cfg(unix)]
fn identity(m: &std::fs::Metadata) -> (u64, u64) {
    use std::os::unix::fs::MetadataExt;
    (m.dev(), m.ino())
}

#[cfg(not(unix))]
fn identity(_: &std::fs::Metadata) -> (u64, u64) {
    (0, 0)
}

/// Pictures under `root`: no links followed, no hidden, Synology (`@eaDir`, `#recycle`) or dot folders.
fn walk(root: &Path) -> Vec<File> {
    let (mut out, mut dirs) = (Vec::new(), vec![(root.to_path_buf(), 0)]);
    while let Some((dir, depth)) = dirs.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for e in entries.flatten() {
            if out.len() >= MAX_FILES {
                return out;
            }
            let name = e.file_name().to_string_lossy().to_lowercase();
            if name.starts_with(['.', '@', '#']) {
                continue;
            }
            // Neither follows a link.
            let (Ok(ty), Ok(m)) = (e.file_type(), e.metadata()) else { continue };
            if ty.is_dir() && depth < MAX_DEPTH {
                dirs.push((e.path(), depth + 1));
            } else if ty.is_file()
                && [".jpg", ".jpeg", ".png"].iter().any(|x| name.ends_with(x))
                && m.len() <= MAX_UPLOAD as u64
            {
                let modified = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
                let modified = modified.map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0));
                out.push(File { path: e.path(), size: m.len(), modified, id: identity(&m) });
            }
        }
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

/// The file, if it is still the one found (no link put there since).
fn read_same(f: &File) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let file = std::fs::File::open(&f.path)?;
    let m = file.metadata()?;
    if !m.is_file() || identity(&m) != f.id || m.len() > MAX_UPLOAD as u64 {
        return Err(std::io::Error::other("file changed"));
    }
    let mut out = Vec::new();
    file.take(MAX_UPLOAD as u64 + 1).read_to_end(&mut out)?;
    Ok(out)
}

/// Moves a taken file into Synology's bin of its folder, `#recycle/UwUDocs/`, never over another.
fn recycle(root: &Path, path: &Path) -> std::io::Result<()> {
    let rel = path.strip_prefix(root).map_err(std::io::Error::other)?;
    let base = root.join("#recycle").join("UwUDocs").join(rel);
    // Folders on the way that are links would move the file out of the share.
    for dir in base.ancestors().skip(1).take_while(|d| *d != root) {
        if dir.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink()) {
            return Err(std::io::Error::other("a link in the bin's path"));
        }
    }
    std::fs::create_dir_all(base.parent().unwrap_or(root))?;
    let mut to = base.clone();
    for n in 2.. {
        if to.symlink_metadata().is_err() {
            break;
        }
        let stem = base.file_stem().unwrap_or_default().to_string_lossy();
        let ext = base.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
        to = base.with_file_name(format!("{stem} ({n}){ext}"));
    }
    std::fs::rename(path, to)
}

/// A smaller picture for a suggestion: JPEGs drawn small, others as they are when small enough.
async fn small_picture(st: &AppState, bytes: &[u8]) -> Vec<u8> {
    if let Some(pdf) = st.extractor.jpeg_pdf(bytes).await
        && let Some(jpeg) = st.extractor.thumbnail(&pdf, 1, true).await
    {
        return jpeg;
    }
    if bytes.len() <= MAX_RAW_PICTURE { bytes.to_vec() } else { Vec::new() }
}

async fn folder_run(st: &AppState, s: &Arc<Session>, salt: &str, root: &Path) -> Result<(), String> {
    let db = |e: ApiError| format!("{e:?}");
    let key = root.display().to_string();
    let dir = root.to_path_buf();
    let files = tokio::task::spawn_blocking(move || walk(&dir)).await.map_err(|e| e.to_string())?;
    for f in files {
        if alive(st, s.user_id).is_none() {
            return Ok(());
        }
        let h = hash(salt, &format!("folder:{}:{}:{}", f.path.display(), f.size, f.modified));
        if seen(st, s.user_id, &h).map_err(db)? {
            continue;
        }
        let Ok(bytes) = read_same(&f) else { continue };
        // Still being written: a later run takes it. After a day it is broken, not unfinished.
        if uwudocs_core::whole(&bytes) == Some(false) && now() - f.modified < 24 * 3600 {
            continue;
        }
        let name = f.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let Some(v) = judge(st, &bytes, is_screenshot(&name)).await else {
            failed(st, s, &h).map_err(db)?;
            continue;
        };
        update(st, s, |x| x.folders.entry(key.clone()).or_default().checked += 1).map_err(db)?;
        match v {
            Verdict::Skip => mark(st, s.user_id, &h).map_err(db)?,
            Verdict::Suggest(reason) => {
                let sug = Suggestion {
                    source: "folder".into(),
                    at: f.path.to_string_lossy().into_owned(),
                    name,
                    reason: reason.into(),
                    taken_at: Some(f.modified),
                };
                if suggest(st, s, &sug, &small_picture(st, &bytes).await).map_err(db)? {
                    mark(st, s.user_id, &h).map_err(db)?;
                }
            }
            Verdict::Take => {
                let (_, moved) = take_file(st, s, root, &key, &f, &name, bytes).await?;
                // Seen, also when it stayed: never taken twice.
                mark(st, s.user_id, &h).map_err(db)?;
                // E.g. a folder the server may not write to: shown, the run goes on.
                if let Err(why) = moved {
                    update(st, s, |x| x.folders.entry(key.clone()).or_default().last_error = Some(why)).map_err(db)?;
                }
            }
        }
    }
    Ok(())
}

/// The file as a document, then into `#recycle`: the document, and whether moving worked.
async fn take_file(
    st: &AppState,
    s: &Arc<Session>,
    root: &Path,
    key: &str,
    f: &File,
    name: &str,
    bytes: Vec<u8>,
) -> Result<(String, Result<(), String>), String> {
    let db = |e: ApiError| format!("{e:?}");
    let source = format!("folder:{}", f.path.display());
    let doc = store_picture(st, s, name, bytes, source, Some(f.modified)).await.map_err(db)?;
    update(st, s, |x| x.folders.entry(key.to_owned()).or_default().imported += 1).map_err(db)?;
    let (root, path) = (root.to_path_buf(), f.path.clone());
    let moved = tokio::task::spawn_blocking(move || recycle(&root, &path))
        .await
        .map_err(|e| e.to_string())
        .and_then(|r| r.map_err(|e| e.to_string()))
        .map_err(|e| format!("Übernommen, aber nicht in #recycle verschoben: {e}"));
    Ok((doc, moved))
}

// --- API ---

pub async fn status(State(st): State<AppState>, headers: HeaderMap) -> Result<Json<Value>, ApiError> {
    let s = st.session(&headers)?;
    let connected = crate::immich::load(&st, &s)?.is_some();
    let folders = folders_of(&st, s.user_id)?;
    let (enabled, scanning, immich, counts) =
        update(&st, &s, |x| (x.enabled, x.library.is_some(), x.immich.clone(), x.folders.clone()))?;
    let folders: Vec<Value> = folders
        .iter()
        .map(|p| {
            let path = p.display().to_string();
            let c = counts.get(&path).cloned().unwrap_or_default();
            json!({ "path": path, "checked": c.checked, "imported": c.imported, "last_error": c.last_error })
        })
        .collect();
    Ok(Json(json!({
        "immich": {
            "enabled": enabled && connected,
            "scanning": scanning && connected,
            "checked": immich.checked,
            "total": null,
            "imported": immich.imported,
            "last_error": immich.last_error,
        },
        "folders": folders,
    })))
}

#[derive(Deserialize)]
pub struct SetImmich {
    enabled: bool,
}

/// Looking at new photos on or off; off also stops a run through the library.
pub async fn set_immich(
    State(st): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<SetImmich>,
) -> Result<Json<Value>, ApiError> {
    let s = st.session(&headers)?;
    if body.enabled && crate::immich::load(&st, &s)?.is_none() {
        return Err(ApiError::Conflict("connect Immich first"));
    }
    update(&st, &s, |x| {
        x.enabled = body.enabled;
        if !body.enabled {
            x.library = None;
        } else if x.since.is_none() {
            // From now on; older photos come with a run through the library.
            x.since = Some(iso(now() - 60));
        }
    })?;
    start(&st, &s);
    Ok(Json(json!({})))
}

/// Looks through the whole library once.
pub async fn library(State(st): State<AppState>, headers: HeaderMap) -> Result<Json<Value>, ApiError> {
    let s = st.session(&headers)?;
    if crate::immich::load(&st, &s)?.is_none() {
        return Err(ApiError::Conflict("connect Immich first"));
    }
    update(&st, &s, |x| x.library = x.library.or(Some((0, 1, 0))))?;
    start(&st, &s);
    Ok(Json(json!({})))
}

pub async fn suggestions(State(st): State<AppState>, headers: HeaderMap) -> Result<Json<Value>, ApiError> {
    let s = st.session(&headers)?;
    let rows: Vec<(String, Vec<u8>, bool)> = {
        let db = st.db.lock().expect("db lock");
        let mut q = db.prepare(
            "SELECT id, sealed, length(picture) > 40 FROM import_suggestions WHERE owner = ?1 \
             ORDER BY created_at DESC, id",
        )?;
        q.query_map([s.user_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<Result<_, _>>()?
    };
    let mut out = Vec::new();
    for (id, sealed, thumb) in rows {
        let plain = s.data_key.open(&sealed_aad(&id, "suggestion"), &sealed).map_err(anyhow::Error::from)?;
        let sug: Suggestion = serde_json::from_slice(&plain)?;
        out.push(json!({
            "id": id,
            "source": sug.source,
            "thumb": thumb,
            "reason": sug.reason,
            "taken_at": sug.taken_at.map(iso),
        }));
    }
    Ok(Json(Value::Array(out)))
}

pub async fn picture(
    State(st): State<AppState>,
    headers: HeaderMap,
    UrlPath(id): UrlPath<String>,
) -> Result<impl IntoResponse, ApiError> {
    let s = st.session(&headers)?;
    let (_, picture) = suggestion(&st, &s, &id)?;
    if picture.is_empty() {
        return Err(ApiError::NotFound);
    }
    Ok(([(header::CONTENT_TYPE, picture_type(&picture))], picture))
}

pub async fn accept(
    State(st): State<AppState>,
    headers: HeaderMap,
    UrlPath(id): UrlPath<String>,
) -> Result<Json<Value>, ApiError> {
    let s = st.session(&headers)?;
    // Taken out first: a second click (or tab) finds nothing and takes nothing twice.
    let row: (Vec<u8>, Vec<u8>, i64) = st
        .db
        .lock()
        .expect("db lock")
        .query_row(
            "DELETE FROM import_suggestions WHERE id = ?1 AND owner = ?2 RETURNING sealed, picture, created_at",
            rusqlite::params![id, s.user_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?
        .ok_or(ApiError::NotFound)?;
    let taken = take_suggestion(&st, &s, &id, &row.0, &row.1).await;
    if taken.is_err() {
        // Not taken: the suggestion stays.
        st.db.lock().expect("db lock").execute(
            "INSERT OR IGNORE INTO import_suggestions (id, owner, sealed, picture, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            rusqlite::params![id, s.user_id, row.0, row.1, row.2],
        )?;
    }
    Ok(Json(json!({ "id": taken? })))
}

async fn take_suggestion(
    st: &AppState,
    s: &Arc<Session>,
    id: &str,
    sealed: &[u8],
    picture: &[u8],
) -> Result<String, ApiError> {
    let (sug, picture) = open_suggestion(s, id, sealed, picture)?;
    let doc = match sug.source.as_str() {
        "immich" => {
            let cfg = crate::immich::load(st, s)?.ok_or(ApiError::Conflict("connect Immich first"))?;
            let client = Arc::new(Client::new(&cfg));
            let (doc, binned) =
                take_immich(st, s, &client, &sug.at, &sug.name, sug.taken_at, picture, None).await.map_err(|why| {
                    tracing::warn!("accepting an Immich suggestion: {why}");
                    ApiError::Conflict("Immich did not hand out the photo")
                })?;
            // Taken, only the bin failed: the person sees it in the status.
            if let Err(why) = binned {
                update(st, s, |x| x.immich.last_error = Some(why))?;
            }
            doc
        }
        _ => {
            // Only paths under a folder from the environment, also once links are resolved (a
            // folder on the way may have become one since), the file itself no link.
            let path = PathBuf::from(&sug.at);
            let gone = || ApiError::Conflict("the file is gone");
            let root = folders_of(st, s.user_id)?
                .into_iter()
                .find(|r| path.starts_with(r) && !path.components().any(|c| c == Component::ParentDir))
                .ok_or(ApiError::Conflict("the folder is no longer imported from"))?;
            let real_root = std::fs::canonicalize(&root).map_err(|_| gone())?;
            let dir = std::fs::canonicalize(path.parent().ok_or_else(gone)?).map_err(|_| gone())?;
            if !dir.starts_with(&real_root) {
                return Err(gone());
            }
            let path = dir.join(path.file_name().ok_or_else(gone)?);
            let m = std::fs::symlink_metadata(&path).map_err(|_| gone())?;
            if !m.is_file() {
                return Err(gone());
            }
            let f = File { path, size: m.len(), modified: sug.taken_at.unwrap_or(0), id: identity(&m) };
            let bytes = read_same(&f).map_err(|_| gone())?;
            let key = root.display().to_string();
            let (doc, moved) = take_file(st, s, &real_root, &key, &f, &sug.name, bytes).await.map_err(|why| {
                tracing::warn!("accepting a folder suggestion: {why}");
                ApiError::Conflict("the file could not be taken")
            })?;
            if let Err(why) = moved {
                update(st, s, |x| x.folders.entry(key).or_default().last_error = Some(why))?;
            }
            doc
        }
    };
    Ok(doc)
}

/// No document; the photo or file is never suggested again.
pub async fn reject(
    State(st): State<AppState>,
    headers: HeaderMap,
    UrlPath(id): UrlPath<String>,
) -> Result<Json<Value>, ApiError> {
    let s = st.session(&headers)?;
    let gone = st
        .db
        .lock()
        .expect("db lock")
        .execute("DELETE FROM import_suggestions WHERE id = ?1 AND owner = ?2", rusqlite::params![id, s.user_id])?;
    if gone == 0 {
        return Err(ApiError::NotFound);
    }
    Ok(Json(json!({})))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sure_unsure_and_no_paper() {
        let invoice = Fields { kind: Some(Kind::Invoice), total_cents: Some(4990), ..Fields::default() };
        let nothing = Fields::default();
        assert_eq!(verdict(120, &invoice, false, false), Verdict::Take);
        assert!(matches!(verdict(120, &invoice, true, false), Verdict::Suggest(_)));
        assert_eq!(verdict(5, &invoice, true, true), Verdict::Skip, "a person, little text");
        assert!(matches!(verdict(80, &nothing, false, false), Verdict::Suggest(_)));
        assert!(matches!(verdict(12, &nothing, false, false), Verdict::Suggest(_)));
        assert!(matches!(verdict(4, &nothing, false, true), Verdict::Suggest(_)));
        assert_eq!(verdict(4, &nothing, false, false), Verdict::Skip);
        assert_eq!(verdict(0, &nothing, false, false), Verdict::Skip);
    }

    #[test]
    fn times_and_names() {
        for t in [0, 951_782_400, 1_797_510_007] {
            assert_eq!(unix(&iso(t)), Some(t));
        }
        assert_eq!(unix("2024-02-29T10:00:00+02:00"), Some(1_709_200_800));
        for bad in ["", "2024-13-01T00:00:00Z", "2024-01-01", "ääää-01-01T00:00:00Z"] {
            assert_eq!(unix(bad), None, "{bad}");
        }
        assert!(is_screenshot("Screenshot_20261201.png") && is_screenshot("Bildschirmfoto 2026-12-01.png"));
        assert!(!is_screenshot("IMG_0001.jpg"));
        let f = Shared::new("/import/a:mini=/import/b::relative:/x/../y");
        let got: Vec<_> = f.folders.iter().map(|(w, p)| (w.as_deref(), p.to_str().unwrap())).collect();
        assert_eq!(got, [(None, "/import/a"), (Some("mini"), "/import/b")]);
    }

    #[test]
    fn walks_pictures_only_and_recycles() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for p in ["a.jpg", "sub/b.PNG", "sub/c.heic", "notes.txt", "@eaDir/x.jpg", "#recycle/y.jpg", ".hidden/z.jpg"] {
            std::fs::create_dir_all(root.join(p).parent().unwrap()).unwrap();
            std::fs::write(root.join(p), b"x").unwrap();
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(root.join("a.jpg"), root.join("link.jpg")).unwrap();
            std::os::unix::fs::symlink(root.join("sub"), root.join("linkdir")).unwrap();
        }
        let found: Vec<_> = walk(root).into_iter().map(|f| f.path.strip_prefix(root).unwrap().to_owned()).collect();
        assert_eq!(found, [PathBuf::from("a.jpg"), PathBuf::from("sub/b.PNG")]);
        recycle(root, &root.join("sub/b.PNG")).unwrap();
        std::fs::write(root.join("sub/b.PNG"), b"y").unwrap();
        recycle(root, &root.join("sub/b.PNG")).unwrap();
        assert!(
            root.join("#recycle/UwUDocs/sub/b.PNG").exists() && root.join("#recycle/UwUDocs/sub/b (2).PNG").exists()
        );
        assert!(!root.join("sub/b.PNG").exists());
        // A bin that is a link elsewhere: nothing moves.
        #[cfg(unix)]
        {
            let other = tempfile::tempdir().unwrap();
            let root2 = other.path().join("share");
            std::fs::create_dir(&root2).unwrap();
            std::fs::write(root2.join("c.jpg"), b"x").unwrap();
            std::os::unix::fs::symlink(other.path(), root2.join("#recycle")).unwrap();
            assert!(recycle(&root2, &root2.join("c.jpg")).is_err());
            assert!(root2.join("c.jpg").exists() && !other.path().join("UwUDocs").exists());
        }
    }
}
