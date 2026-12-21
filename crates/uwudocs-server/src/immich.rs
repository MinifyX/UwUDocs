//! Photos found on scans go to the person's Immich: cut out and upright (see `picture`), into the
//! album "Gescannte Fotos", with what their back said. The scan then goes to the bin. By themselves
//! only sure everyday photos go: medical pictures (CT, X-ray …) and all in doubt wait for the
//! person's word (`Photos::cleared`). The Immich address and API key are sealed with the person's data key, like everything else of theirs.

use std::sync::{Arc, LazyLock};
use std::time::Duration;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::extract::{MAX_PHOTO_WORDS, Page};
use crate::{ApiError, AppState, Session};

const AAD: &[u8] = b"immich";
pub const ALBUM: &str = "Gescannte Fotos";
pub const MAX_BODY: usize = 8 * 1024;
/// Words a written back of a photo may have; more is a document.
const MAX_BACK_WORDS: u32 = 40;
/// What photo paper prints on its back: not a note.
const PAPER_BRANDS: &[&str] = &["kodak", "fuji", "agfa", "konica", "ilford", "cewe", "archive", "lustre", "glossy"];
/// Words on a scan, its backs or in its file name that make its pictures medical.
static MEDICAL: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(
        r"(?i)(^|[^\p{L}])(ct|mrt?|mri|pet|eeg|ekg|dicom|opg)([^\p{L}]|$)|r(ö|oe|o\u{308})ntgen|x-?ray|tomogra|ultras|sonogra|szintigra|mammogra|endoskop|endoscop|gastroskop|koloskop|radiolog|befund|patient|diagnos|klinik|krankenh|hospital|praxis|thorax|abdomen",
    )
    .expect("regex")
});

/// The photos of a scan that is nothing but photos.
#[derive(Serialize, Deserialize, Clone, Default, Debug, PartialEq)]
pub struct Photos {
    /// Pages (from 1) that hold them.
    pub pages: Vec<u32>,
    pub count: u32,
    /// What the backs say, e.g. "Sommer 2009, Gardasee".
    pub note: Option<String>,
    /// The year ("2009") or month ("2009-07") the backs name.
    pub date: Option<String>,
    /// May go to Immich: surely everyday photos, or the person said so. Missing in scans from before
    /// 0.6.1, which then wait too.
    #[serde(default)]
    pub cleared: bool,
    /// In Immich (the scan is in the bin then).
    pub done: bool,
    /// Why the last upload failed, for the person.
    pub error: Option<String>,
}

/// `Some` when the read scan is only photos: pages with photos, blank pages, and written backs
/// right after a photo page. `cleared` only when nothing hints at a medical picture.
pub fn photo_document(pages: &[Page], filename: &str) -> Option<Photos> {
    let (mut found, mut backs, mut after_photo) = (Photos::default(), Vec::new(), false);
    for (i, p) in pages.iter().enumerate() {
        if !p.photos.is_empty() {
            found.pages.push(u32::try_from(i + 1).ok()?);
            found.count += u32::try_from(p.photos.len()).ok()?;
            after_photo = true;
        } else if uwudocs_recognize::pages::blank(&p.text) || p.words <= MAX_PHOTO_WORDS && !after_photo {
            // A blank back, or noise.
        } else if after_photo && p.words <= MAX_BACK_WORDS {
            backs.push(p.text.as_str());
            after_photo = false;
        } else {
            return None;
        }
    }
    if found.count == 0 {
        return None;
    }
    (found.note, found.date) = note_of(&backs);
    found.cleared = pages.iter().all(|p| p.photos.iter().all(|f| f.everyday) && !MEDICAL.is_match(&p.text))
        && !MEDICAL.is_match(filename);
    Some(found)
}

/// The note on the backs (paper brands and noise left out) and the date it names.
fn note_of(backs: &[&str]) -> (Option<String>, Option<String>) {
    let lines: Vec<&str> = backs
        .iter()
        .flat_map(|b| b.lines())
        .map(str::trim)
        .filter(|l| l.chars().filter(|c| c.is_alphanumeric()).count() >= 3)
        .filter(|l| {
            let low = l.to_lowercase();
            !PAPER_BRANDS.iter().any(|b| low.contains(b))
        })
        .collect();
    let note: String = lines.join(" · ").chars().take(300).collect();
    let year_now = 1970 + crate::now() / 31_556_952;
    let month = regex::Regex::new(r"\b(0?[1-9]|1[0-2])[./](19\d\d|20\d\d)\b").expect("regex");
    let year = regex::Regex::new(r"\b(19\d\d|20\d\d)\b").expect("regex");
    let date = month
        .captures(&note)
        .and_then(|c| {
            let (y, m): (i64, u32) = (c[2].parse().ok()?, c[1].parse().ok()?);
            (y <= year_now).then(|| format!("{y}-{m:02}"))
        })
        .or_else(|| {
            year.captures_iter(&note).find_map(|c| {
                let y: i64 = c[1].parse().ok()?;
                (y <= year_now).then(|| y.to_string())
            })
        });
    ((!note.is_empty()).then_some(note), date)
}

/// "2009" → mid-year, "2009-07" → mid-month; Immich wants a full time.
fn date_time(date: &str) -> String {
    match date.split_once('-') {
        Some((y, m)) => format!("{y}-{m}-15T12:00:00.000Z"),
        None => format!("{date}-07-01T12:00:00.000Z"),
    }
}

/// Unix seconds as an ISO time (UTC).
pub(crate) fn iso(secs: i64) -> String {
    let (days, rest) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.000Z", rest / 3600, rest % 3600 / 60, rest % 60)
}

#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct Settings {
    url: String,
    key: String,
    /// The album's id, once found or made.
    #[serde(default)]
    album: Option<String>,
}

pub(crate) fn load(st: &AppState, s: &Session) -> Result<Option<Settings>, ApiError> {
    let sealed: Option<Vec<u8>> =
        st.db
            .lock()
            .expect("db lock")
            .query_row("SELECT immich FROM users WHERE id = ?1", [s.user_id], |r| r.get(0))?;
    match sealed {
        Some(b) => Ok(Some(serde_json::from_slice(&s.data_key.open(AAD, &b).map_err(anyhow::Error::from)?)?)),
        None => Ok(None),
    }
}

fn save(st: &AppState, s: &Session, cfg: Option<&Settings>) -> Result<(), ApiError> {
    let sealed = cfg.map(|c| serde_json::to_vec(c).map(|j| s.data_key.seal(AAD, &j))).transpose()?;
    st.db
        .lock()
        .expect("db lock")
        .execute("UPDATE users SET immich = ?1 WHERE id = ?2", rusqlite::params![sealed, s.user_id])?;
    Ok(())
}

/// The Immich API, blocking (run it off the runtime).
pub(crate) struct Client {
    agent: ureq::Agent,
    url: String,
    key: String,
}

impl Client {
    pub(crate) fn new(cfg: &Settings) -> Client {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(10))
            .timeout(Duration::from_secs(120))
            .build();
        Client { agent, url: cfg.url.trim_end_matches('/').to_owned(), key: cfg.key.clone() }
    }

    pub(crate) fn call(&self, method: &str, path: &str, kind: &str, body: &[u8]) -> Result<Value, String> {
        let req = self
            .agent
            .request(method, &format!("{}{path}", self.url))
            .set("x-api-key", &self.key)
            .set("accept", "application/json");
        let res = if body.is_empty() && method == "GET" {
            req.call()
        } else {
            req.set("content-type", kind).send_bytes(body)
        };
        let text = res.map_err(why)?.into_string().map_err(|e| format!("Antwort von Immich unlesbar: {e}"))?;
        Ok(serde_json::from_str(&text).unwrap_or(Value::Null))
    }

    /// A picture (thumbnail, original), at most `max` bytes.
    pub(crate) fn bytes(&self, path: &str, max: usize) -> Result<Vec<u8>, String> {
        let res = self.agent.get(&format!("{}{path}", self.url)).set("x-api-key", &self.key).call().map_err(why)?;
        let mut out = Vec::new();
        std::io::Read::read_to_end(&mut std::io::Read::take(res.into_reader(), max as u64 + 1), &mut out)
            .map_err(|e| format!("Bild von Immich unvollständig: {e}"))?;
        if out.len() > max {
            return Err("Bild in Immich zu groß.".into());
        }
        Ok(out)
    }

    pub(crate) fn json(&self, method: &str, path: &str, body: &Value) -> Result<Value, String> {
        self.call(method, path, "application/json", body.to_string().as_bytes())
    }

    /// The album's id: the remembered one, else the one with the name, else a new one.
    fn album(&self, known: Option<&str>) -> Result<String, String> {
        let albums = self.call("GET", "/api/albums", "", &[])?;
        let list = albums.as_array().cloned().unwrap_or_default();
        let id_of = |a: &Value| a["id"].as_str().map(str::to_owned);
        if let Some(k) = known
            && list.iter().any(|a| a["id"] == k)
        {
            return Ok(k.to_owned());
        }
        if let Some(id) = list.iter().find(|a| a["albumName"] == ALBUM).and_then(id_of) {
            return Ok(id);
        }
        id_of(&self.json("POST", "/api/albums", &json!({ "albumName": ALBUM }))?)
            .ok_or_else(|| "Immich legt kein Album an.".into())
    }

    /// Uploads one JPEG; its asset id (also when Immich has it already).
    fn upload(&self, name: &str, jpeg: &[u8], taken: &str) -> Result<String, String> {
        let boundary = format!("uwudocs{}", crate::random_token());
        let mut body = Vec::with_capacity(jpeg.len() + 1024);
        for (k, v) in [("fileCreatedAt", taken), ("fileModifiedAt", taken), ("filename", name)] {
            body.extend(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n").bytes());
        }
        body.extend(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"assetData\"; filename=\"{name}\"\r\nContent-Type: image/jpeg\r\n\r\n"
            )
            .bytes(),
        );
        body.extend_from_slice(jpeg);
        body.extend(format!("\r\n--{boundary}--\r\n").bytes());
        let res = self.call("POST", "/api/assets", &format!("multipart/form-data; boundary={boundary}"), &body)?;
        res["id"].as_str().map(str::to_owned).ok_or_else(|| "Immich nimmt das Foto nicht an.".into())
    }
}

fn why(e: ureq::Error) -> String {
    match e {
        ureq::Error::Status(401 | 403, _) => "Immich lehnt den API-Schlüssel ab (Rechte: asset.upload, asset.update, album.read, \
             album.create, albumAsset.create; für den Import zusätzlich asset.read, asset.view, asset.download, asset.delete)."
            .into(),
        ureq::Error::Status(code, _) => format!("Immich antwortet mit Fehler {code}."),
        e => format!("Immich nicht erreichbar: {}", e.kind()),
    }
}

/// Settings as the web app sees them: never the key.
pub async fn get(State(st): State<AppState>, headers: HeaderMap) -> Result<Json<Value>, ApiError> {
    let s = st.session(&headers)?;
    let cfg = load(&st, &s)?;
    Ok(Json(json!({ "url": cfg.as_ref().map(|c| &c.url), "connected": cfg.is_some(), "album": ALBUM })))
}

#[derive(Deserialize)]
pub struct SetImmich {
    url: String,
    /// Empty: keep the stored key.
    #[serde(default)]
    key: String,
}

/// Connects Immich after trying the address and key; then sends what waits.
pub async fn set(
    State(st): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<SetImmich>,
) -> Result<Json<Value>, ApiError> {
    let s = st.session(&headers)?;
    let url = body.url.trim().trim_end_matches('/').to_owned();
    if url.len() > 200 || !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err(ApiError::BadRequest("url: http(s)://…, up to 200 characters"));
    }
    let old = load(&st, &s)?;
    let key = match (body.key.trim(), &old) {
        ("", Some(o)) => o.key.clone(),
        ("", None) => return Err(ApiError::BadRequest("key missing")),
        (k, _) if k.len() > 200 => return Err(ApiError::BadRequest("key: up to 200 characters")),
        (k, _) => k.to_owned(),
    };
    let cfg = Settings { url, key, album: None };
    let probe = cfg.clone();
    let tried = tokio::task::spawn_blocking(move || Client::new(&probe).album(None)).await?;
    match tried {
        Ok(album) => {
            save(&st, &s, Some(&Settings { album: Some(album), ..cfg }))?;
            start(&st, &s);
            Ok(Json(json!({ "ok": true })))
        }
        Err(why) => Ok(Json(json!({ "ok": false, "error": why }))),
    }
}

pub async fn remove(State(st): State<AppState>, headers: HeaderMap) -> Result<Json<Value>, ApiError> {
    let s = st.session(&headers)?;
    save(&st, &s, None)?;
    Ok(Json(json!({})))
}

/// Tries again what failed.
pub async fn retry(State(st): State<AppState>, headers: HeaderMap) -> Result<Json<Value>, ApiError> {
    let s = st.session(&headers)?;
    start(&st, &s);
    Ok(Json(json!({})))
}

/// The person sends a scan that waits for their word.
pub async fn send_anyway(
    State(st): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let s = st.session(&headers)?;
    crate::documents::clear_photos(&st, &s, &id)?;
    start(&st, &s);
    Ok(Json(json!({})))
}

/// Sends every cleared photo scan of the owner to Immich, one after the other, in the background.
pub fn start(st: &AppState, s: &Arc<Session>) {
    let key = ("immich", s.user_id);
    if !crate::documents::start_job(st, key) {
        return;
    }
    let (st, s) = (st.clone(), s.clone());
    tokio::spawn(async move {
        loop {
            if let Err(e) = send_waiting(&st, &s).await {
                tracing::error!("sending photos to Immich: {e:?}");
            }
            if !crate::documents::job_again(&st, key) {
                break;
            }
        }
    });
}

async fn send_waiting(st: &AppState, s: &Arc<Session>) -> Result<(), ApiError> {
    let Some(mut cfg) = load(st, s)? else { return Ok(()) };
    for (id, created_at, mut photos) in crate::documents::waiting_photos(st, s)? {
        let result = send(st, s, &id, created_at, &photos, &mut cfg).await;
        photos.error = result.as_ref().err().cloned();
        photos.done = result.is_ok();
        if let Err(why) = &result {
            tracing::warn!("document {id}: photos not sent to Immich: {why}");
        }
        crate::documents::photos_sent(st, s, &id, photos)?;
        // The album id may be new.
        save(st, s, Some(&cfg))?;
        if result.is_err() {
            // Address or key wrong, Immich down: the next ones would fail alike.
            break;
        }
    }
    Ok(())
}

async fn send(
    st: &AppState,
    s: &Arc<Session>,
    id: &str,
    created_at: i64,
    photos: &Photos,
    cfg: &mut Settings,
) -> Result<(), String> {
    let pdf = crate::documents::plaintext(st, s, id).await.map_err(|_| "Scan nicht lesbar.".to_owned())?;
    let mut found = Vec::new();
    for &n in &photos.pages {
        found.extend(st.extractor.photos_of(&pdf, n).await);
    }
    if found.is_empty() {
        return Err("Auf dem Scan sind keine Fotos mehr zu finden.".into());
    }
    let taken = photos.date.as_deref().map_or_else(|| iso(created_at), date_time);
    let (note, dated) = (photos.note.clone(), photos.date.is_some());
    let (client, known, stem) = (Client::new(cfg), cfg.album.clone(), format!("scan-{}", &id[..8.min(id.len())]));
    let album = tokio::task::spawn_blocking(move || -> Result<String, String> {
        let mut ids = Vec::new();
        for (k, photo) in found.iter().enumerate() {
            let asset = client.upload(&format!("{stem}-{}.jpg", k + 1), &photo.jpeg, &taken)?;
            if note.is_some() || dated {
                let mut change = json!({ "dateTimeOriginal": taken });
                if let Some(n) = &note {
                    change["description"] = json!(n);
                }
                client.json("PUT", &format!("/api/assets/{asset}"), &change)?;
            }
            ids.push(asset);
        }
        let album = client.album(known.as_deref())?;
        client.json("PUT", &format!("/api/albums/{album}/assets"), &json!({ "ids": ids }))?;
        Ok(album)
    })
    .await
    .map_err(|e| e.to_string())??;
    cfg.album = Some(album);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extract::Photo;

    fn page(text: &str, words: u32, photos: usize) -> Page {
        Page {
            text: text.into(),
            ocr: true,
            words,
            photos: vec![Photo { jpeg: vec![1], everyday: true }; photos],
            ..Page::default()
        }
    }

    #[test]
    fn only_photos_with_their_backs() {
        let pages = [
            page("", 0, 2),
            page("Sommer 07/2009\nGardasee\nKODAK ROYAL PAPER", 4, 0),
            page("", 0, 0),
            page("~", 1, 1),
        ];
        let p = photo_document(&pages, "scan.pdf").unwrap();
        assert!(p.cleared);
        assert_eq!((p.pages, p.count), (vec![1, 4], 3));
        assert_eq!(p.note.as_deref(), Some("Sommer 07/2009 · Gardasee"));
        assert_eq!(p.date.as_deref(), Some("2009-07"));
        // A letter after the photos, or a flyer with a picture: a document.
        let letter = "Sehr geehrte Damen und Herren ".repeat(20);
        assert!(photo_document(&[page("", 0, 1), page("x", 0, 0), page(&letter, 120, 0)], "").is_none());
        assert!(photo_document(&[page("", 0, 0)], "").is_none());
        assert_eq!(note_of(&["Opa, 1987"]).1.as_deref(), Some("1987"));
        assert_eq!(note_of(&["Fujicolor"]), (None, None));
    }

    #[test]
    fn medical_pictures_wait_for_the_person() {
        let cleared = |pages: &[Page], name: &str| photo_document(pages, name).unwrap().cleared;
        let family = page("", 0, 2);
        assert!(cleared(std::slice::from_ref(&family), "Urlaub 2009.pdf"));
        // One picture in doubt holds back the whole scan.
        let mut ct = page("", 0, 1);
        ct.photos[0].everyday = false;
        assert!(!cleared(&[family.clone(), ct], "scan.pdf"));
        for name in ["CT_Kopf.pdf", "mrt-knie.pdf", "Röntgen Hand.pdf", "Ro\u{308}ntgen.pdf", "Ultraschall.pdf"] {
            assert!(!cleared(std::slice::from_ref(&family), name), "{name}");
        }
        assert!(cleared(std::slice::from_ref(&family), "Architektur Octavia.pdf"));
        assert!(!cleared(&[family, page("Klinik Beispiel, Thorax", 3, 0)], "scan.pdf"));
        // Waiting since before this rule: not cleared.
        let old = r#"{"pages":[1],"count":1,"note":null,"date":null,"done":false,"error":null}"#;
        assert!(!serde_json::from_str::<Photos>(old).unwrap().cleared);
    }

    #[test]
    fn dates() {
        assert_eq!(iso(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(iso(1_797_510_007), "2026-12-17T12:20:07.000Z");
        assert_eq!(date_time("2009"), "2009-07-01T12:00:00.000Z");
        assert_eq!(date_time("2009-07"), "2009-07-15T12:00:00.000Z");
    }
}
