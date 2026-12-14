//! On a computer: no camera. The picker takes the file named in `UWUDOCS_PICK`, which is enough
//! to try the upload; documents open in the system's default app.

use std::path::{Path, PathBuf};

use super::{Done, Incoming};

pub fn scan_available() -> bool {
    false
}

pub fn scan(done: Done) {
    done(Err("Scannen geht nur auf dem Handy.".into()));
}

pub fn pick_file(done: Done) {
    let Some(path) = std::env::var_os("UWUDOCS_PICK").map(PathBuf::from) else {
        return done(Err("Auf dem Computer nennt UWUDOCS_PICK die Datei.".into()));
    };
    let result = std::fs::read(&path).map_err(|e| e.to_string()).map(|bytes| {
        let name = path.file_name().map_or_else(|| "Dokument".into(), |n| n.to_string_lossy().into_owned());
        let content_type = crate::files::content_type(&name).to_owned();
        Some(Incoming::File { name, content_type, bytes })
    });
    done(result);
}

pub fn open_file(path: &Path, _content_type: &str) -> Result<(), String> {
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(windows) {
        "explorer"
    } else {
        "xdg-open"
    };
    std::process::Command::new(opener).arg(path).spawn().map(drop).map_err(|e| e.to_string())
}

pub fn data_dir() -> PathBuf {
    let dir = std::env::var_os("UWUDOCS_DATA").map(PathBuf::from).unwrap_or_else(|| {
        let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).unwrap_or_default();
        PathBuf::from(home).join(".uwudocs-mobile")
    });
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub fn cache_dir() -> PathBuf {
    let dir = data_dir().join("cache");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub fn log(text: &str) {
    eprintln!("uwudocs: {text}");
}
