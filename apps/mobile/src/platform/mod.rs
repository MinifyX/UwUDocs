//! What only the phone's system can do: the document camera, the file picker, opening a file in
//! the system's viewer, and the app's folders. One module per system; `desktop` stands in on a
//! computer so the app can be run and tested there.
//!
//! The callbacks may run on any thread. They are called exactly once; `Ok(None)` means the person
//! cancelled.

use std::path::{Path, PathBuf};

#[cfg(target_os = "android")]
mod android;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod desktop;
#[cfg(target_os = "ios")]
mod ios;

#[cfg(target_os = "android")]
pub use android::*;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub use desktop::*;
#[cfg(target_os = "ios")]
pub use ios::*;

/// What the document camera or the file picker brought.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Incoming {
    /// Scanned pages as JPEG, in order (VisionKit). The app makes one PDF of them (`pdf::from_jpegs`).
    Pages(Vec<Vec<u8>>),
    /// A finished file: the scan as PDF (ML Kit) or a file the person picked.
    File { name: String, content_type: String, bytes: Vec<u8> },
}

pub type Done = Box<dyn FnOnce(Result<Option<Incoming>, String>) + Send + 'static>;

/// The functions each system module provides:
///
/// - `scan_available() -> bool`: whether `scan` can work here (the camera and the scanner exist).
/// - `scan(done: Done)`: shows the system's document camera (VisionKit's
///   `VNDocumentCameraViewController`, ML Kit's `GmsDocumentScanner`).
/// - `pick_file(done: Done)`: the system's file picker for PDFs and pictures.
/// - `open_file(path: &Path, content_type: &str) -> Result<(), String>`: shows a downloaded file
///   in the system's viewer (Quick Look, an app for `ACTION_VIEW`).
/// - `data_dir() -> PathBuf`: where the app keeps its settings (created if missing).
/// - `cache_dir() -> PathBuf`: where opened documents go for the viewer; emptied by the app.
/// - `log(text: &str)`: the system log.
#[allow(dead_code)]
fn _contract() {
    let _: fn() -> bool = scan_available;
    let _: fn(Done) = scan;
    let _: fn(Done) = pick_file;
    let _: fn(&Path, &str) -> Result<(), String> = open_file;
    let _: fn() -> PathBuf = data_dir;
    let _: fn() -> PathBuf = cache_dir;
    let _: fn(&str) = log;
}
