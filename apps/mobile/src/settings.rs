//! What the app remembers between starts: the server, its pinned transport key and the last
//! name. Never the password or the session.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    /// The server's address, e.g. `https://docs.example.com`.
    #[serde(default)]
    pub server: String,
    /// The server's transport key as hex, pinned on first contact (`Client::server_key`).
    #[serde(default)]
    pub server_key: String,
    #[serde(default)]
    pub name: String,
}

impl Settings {
    pub fn file(dir: &Path) -> PathBuf {
        dir.join("settings.json")
    }

    /// Missing or unreadable settings are the empty ones: the app asks for the server again.
    pub fn load(dir: &Path) -> Self {
        std::fs::read(Self::file(dir)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    /// Written to a temporary file and moved, so a crash leaves the old or the new file.
    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
        let tmp = dir.join("settings.json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self).expect("settings serialize"))?;
        std::fs::rename(tmp, Self::file(dir))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_defaults() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(Settings::load(dir.path()), Settings::default());
        let s = Settings { server: "https://docs.example.com".into(), server_key: "ab".into(), name: "mini".into() };
        s.save(dir.path()).unwrap();
        assert_eq!(Settings::load(dir.path()), s);
        std::fs::write(Settings::file(dir.path()), b"{kaputt").unwrap();
        assert_eq!(Settings::load(dir.path()), Settings::default());
    }
}
