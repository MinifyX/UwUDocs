//! What the app remembers between starts: the server, its pinned transport key and the last
//! name. No password, no session, no document.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Default, Serialize, Deserialize)]
pub struct Config {
    pub server_url: String,
    /// Hex, pinned on first contact (see `uwudocs_core::Client::connect`).
    pub server_key: String,
    pub name: String,
}

fn dir() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("uwudocs"))
}

impl Config {
    pub fn load() -> Self {
        dir()
            .and_then(|d| std::fs::read(d.join("config.json")).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let Some(dir) = dir() else { return };
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(dir.join("config.json"), serde_json::to_vec_pretty(self).expect("serializable"));
    }
}

/// Where opened documents are written for the system viewer. Emptied at start and logout, so
/// decrypted files do not pile up.
pub fn open_dir() -> Option<PathBuf> {
    Some(dirs::cache_dir()?.join("uwudocs").join("open"))
}

pub fn clear_open_dir() {
    if let Some(d) = open_dir() {
        let _ = std::fs::remove_dir_all(d);
    }
}

/// The type the server stores with an upload, from the file name.
pub fn content_type(filename: &str) -> &'static str {
    let ext = filename.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "pdf" => "application/pdf",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "heic" => "image/heic",
        "tif" | "tiff" => "image/tiff",
        "txt" => "text/plain",
        "eml" => "message/rfc822",
        "xml" => "application/xml",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "odt" => "application/vnd.oasis.opendocument.text",
        _ => "application/octet-stream",
    }
}

/// `14.12.2026` from Unix seconds (UTC), without a date crate.
pub fn date(unix: i64) -> String {
    // Howard Hinnant's days_from_civil, inverted.
    let z = unix.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{d:02}.{m:02}.{y}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        assert_eq!(date(0), "01.01.1970");
        assert_eq!(date(951_782_400), "29.02.2000");
        assert_eq!(date(1_797_206_400), "14.12.2026");
    }

    #[test]
    fn types() {
        assert_eq!(content_type("Rechnung.PDF"), "application/pdf");
        assert_eq!(content_type("scan.jpeg"), "image/jpeg");
        assert_eq!(content_type("ohne-endung"), "application/octet-stream");
    }
}
