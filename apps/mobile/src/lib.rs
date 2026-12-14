//! UwUDocs on the phone: a Slint interface over `uwudocs-core`. Documents come in through the
//! system's document camera (VisionKit, ML Kit) or the file picker, go to the server sealed like
//! every request, and open in the system's viewer. What only the system can do is in `platform`.
//!
//! Desktop and iOS start through `main.rs`; Android loads the library and calls `android_main`.

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
fn android_main(app: slint::android::AndroidApp) {
    platform::remember_app(&app);
    if let Err(err) = slint::android::init(app) {
        platform::log(&format!("no Slint backend: {err}"));
        return;
    }
    if let Err(err) = run() {
        platform::log(&format!("stopped: {err}"));
    }
}

pub mod files;
pub mod platform;

use std::error::Error;

use slint::ComponentHandle;

slint::include_modules!();

/// Starts the app and runs it until its window closes (on a phone: for as long as the app lives).
pub fn run() -> Result<(), Box<dyn Error>> {
    let ui = AppWindow::new()?;
    ui.set_scan_available(platform::scan_available());
    let weak = ui.as_weak();
    ui.on_scan(move || {
        let weak = weak.clone();
        platform::scan(Box::new(move |result| {
            let text = match result {
                Ok(Some(platform::Incoming::Pages(pages))) => format!("{} Seiten", pages.len()),
                Ok(Some(platform::Incoming::File { name, bytes, .. })) => format!("{name}: {} Bytes", bytes.len()),
                Ok(None) => "abgebrochen".into(),
                Err(e) => e,
            };
            let _ = weak.upgrade_in_event_loop(move |ui| ui.set_status(text.into()));
        }));
    });
    ui.run()?;
    Ok(())
}
