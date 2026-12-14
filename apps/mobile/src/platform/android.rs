//! Placeholder until the system glue is in.

use std::path::{Path, PathBuf};

use super::Done;

pub fn scan_available() -> bool {
    false
}

pub fn scan(done: Done) {
    done(Err("Scannen kommt noch.".into()));
}

pub fn pick_file(done: Done) {
    done(Err("Dateiauswahl kommt noch.".into()));
}

pub fn open_file(_path: &Path, _content_type: &str) -> Result<(), String> {
    Err("Öffnen kommt noch.".into())
}

pub fn data_dir() -> PathBuf {
    let dir = PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join("Documents");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub fn cache_dir() -> PathBuf {
    let dir = std::env::temp_dir().join("uwudocs");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub fn log(text: &str) {
    eprintln!("uwudocs: {text}");
}

/// Keeps the activity for the system calls above; from `android_main`, before the window.
pub fn remember_app(_app: &slint::android::AndroidApp) {}
