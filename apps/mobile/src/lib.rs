//! UwUDocs on the phone: a Slint interface over `uwudocs-core`. Documents come in through the
//! system's document camera (VisionKit, ML Kit) or the file picker, go to the server sealed like
//! every request, and open in the system's viewer. What only the system can do is in `platform`.
//!
//! The window and the app's state live on the UI thread (`APP`); every server call runs on a
//! thread of its own and hands its result back through Slint's event loop.
//!
//! On a computer, for trying it out: `UWUDOCS_DATA` names the settings folder, `UWUDOCS_PICK` the
//! file "Datei hochladen" takes.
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
pub mod pdf;
pub mod platform;
pub mod settings;

use std::cell::RefCell;
use std::error::Error;
use std::path::PathBuf;

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use uwudocs_core::{Client, Document};
use zeroize::Zeroizing;

use platform::Incoming;
use settings::Settings;

slint::include_modules!();

/// The server takes up to 100 MiB per document.
const MAX_UPLOAD: usize = 100 * 1024 * 1024;

/// A file waiting for its name before the upload.
struct Pending {
    bytes: Vec<u8>,
    content_type: String,
    extension: String,
    fallback: String,
}

struct App {
    ui: slint::Weak<AppWindow>,
    dir: PathBuf,
    settings: Settings,
    client: Option<Client>,
    documents: Vec<Document>,
    /// The documents the list shows (after the filter), as indexes into `documents`.
    shown: Vec<usize>,
    filter: String,
    pending: Option<Pending>,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Works on the app's state; does nothing once the window is gone.
fn with_app<R>(work: impl FnOnce(&mut App, &AppWindow) -> R) -> Option<R> {
    APP.with(|cell| {
        let mut app = cell.borrow_mut();
        let app = app.as_mut()?;
        let ui = app.ui.upgrade()?;
        Some(work(app, &ui))
    })
}

/// Runs `work` on a thread of its own and `done` with its result on the UI thread.
fn background<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
    done: impl FnOnce(&mut App, &AppWindow, T) + Send + 'static,
) {
    std::thread::spawn(move || {
        let result = work();
        let _ = slint::invoke_from_event_loop(move || {
            with_app(|app, ui| done(app, ui, result));
        });
    });
}

/// Starts the app and runs it until its window closes (on a phone: for as long as the app lives).
pub fn run() -> Result<(), Box<dyn Error>> {
    let ui = AppWindow::new()?;
    let dir = platform::data_dir();
    let settings = Settings::load(&dir);
    // Documents opened last time are not needed any more.
    clear_cache();

    ui.set_scan_available(platform::scan_available());
    ui.set_server(settings.server.clone().into());
    ui.set_name(settings.name.clone().into());
    if !settings.server.is_empty() {
        ui.set_page(Page::Login);
    }
    APP.with(|cell| {
        *cell.borrow_mut() = Some(App {
            ui: ui.as_weak(),
            dir,
            settings,
            client: None,
            documents: Vec::new(),
            shown: Vec::new(),
            filter: String::new(),
            pending: None,
        });
    });
    wire(&ui);
    // Android's Back steps back inside the app first (`step-back` in app.slint).
    #[cfg(target_os = "android")]
    let _ = platform::BACK.set(Box::new(|| with_app(|_, ui| ui.invoke_step_back()).unwrap_or(false)));
    ui.run()?;
    APP.with(|cell| cell.borrow_mut().take());
    Ok(())
}

fn wire(ui: &AppWindow) {
    ui.on_connect(|server, trust_new| connect(server.to_string(), trust_new));
    ui.on_login(|name, password| {
        let password = Zeroizing::new(password.to_string());
        signed_in(name.to_string(), move |client, name| client.login(name, &password).map(|()| None));
    });
    ui.on_setup(|name, password, code| {
        let password = Zeroizing::new(password.to_string());
        let code = code.to_string();
        signed_in(name.to_string(), move |client, name| {
            let key = client.setup(name, &password, code.trim())?;
            client.login(name, &password)?;
            Ok(Some(key))
        });
    });
    ui.on_recovery_saved(|| {
        with_app(|_, ui| {
            ui.set_recovery_key(SharedString::new());
            ui.set_page(Page::Documents);
        });
    });
    ui.on_recover(|name, key, password| {
        let password = Zeroizing::new(password.to_string());
        let key = Zeroizing::new(key.to_string());
        signed_in(name.to_string(), move |client, name| client.recover(name, key.trim(), &password).map(|()| None));
    });
    ui.on_change_server(|| {
        with_app(|app, ui| {
            if let Some(client) = app.client.take() {
                std::thread::spawn(move || drop(client.logout()));
            }
            set_documents(app, ui, Vec::new());
            clear_cache();
            ui.set_error(SharedString::new());
            ui.set_page(Page::Connect);
        });
    });
    ui.on_logout(|| {
        with_app(|app, ui| {
            if let Some(client) = app.client.clone() {
                std::thread::spawn(move || drop(client.logout()));
            }
            set_documents(app, ui, Vec::new());
            // Opened documents lie decrypted in the cache.
            clear_cache();
            ui.set_page(Page::Login);
        });
    });
    ui.on_refresh(refresh);
    ui.on_filter(|text| {
        with_app(|app, ui| {
            app.filter = text.to_lowercase();
            show_documents(app, ui);
        });
    });
    ui.on_open_document(open_document);
    ui.on_delete_document(delete_document);
    ui.on_scan(|| platform::scan(Box::new(incoming)));
    ui.on_pick(|| platform::pick_file(Box::new(incoming)));
    ui.on_upload(|name| upload(name.to_string()));
    ui.on_upload_cancelled(|| {
        with_app(|app, _| app.pending = None);
    });
}

/// The first contact: fetches and pins the server's key. The same address as before keeps the
/// pinned key, so a changed key is refused, unless the person chose to trust the new one.
fn connect(server: String, trust_new: bool) {
    let pinned = with_app(|app, ui| {
        ui.set_busy(true);
        ui.set_error(SharedString::new());
        let same = !trust_new && normalized(&app.settings.server) == normalized(&server);
        (same && !app.settings.server_key.is_empty()).then(|| app.settings.server_key.clone())
    })
    .flatten();
    background(
        move || Client::connect(&server, pinned.as_deref()),
        |app, ui, result| {
            ui.set_busy(false);
            match result {
                Ok(client) => {
                    app.settings.server = client.base_url().to_owned();
                    app.settings.server_key = client.server_key();
                    save(app);
                    ui.set_server(app.settings.server.clone().into());
                    app.client = Some(client);
                    ui.set_key_changed(false);
                    ui.set_page(Page::Login);
                }
                Err(err) => {
                    ui.set_key_changed(err == uwudocs_core::Error::KeyChanged);
                    ui.set_error(err.to_string().into());
                }
            }
        },
    );
}

fn normalized(server: &str) -> String {
    server.trim().trim_end_matches('/').to_lowercase()
}

/// Login, setup and recovery: connects if needed, runs `step`, and opens the documents (or first
/// the recovery key, which only setup returns).
fn signed_in(
    name: String,
    step: impl FnOnce(&Client, &str) -> Result<Option<Zeroizing<String>>, uwudocs_core::Error> + Send + 'static,
) {
    let Some((client, server, pinned)) = with_app(|app, ui| {
        ui.set_busy(true);
        ui.set_error(SharedString::new());
        (app.client.clone(), app.settings.server.clone(), app.settings.server_key.clone())
    }) else {
        return;
    };
    background(
        move || {
            let client = match client {
                Some(client) => client,
                None => Client::connect(&server, (!pinned.is_empty()).then_some(pinned.as_str()))?,
            };
            let key = step(&client, name.trim())?;
            Ok((client, name, key))
        },
        |app, ui, result: Result<_, uwudocs_core::Error>| {
            ui.set_busy(false);
            match result {
                Ok((client, name, key)) => {
                    app.client = Some(client);
                    app.settings.name = name.trim().to_owned();
                    save(app);
                    match key {
                        Some(key) => {
                            ui.set_recovery_key(key.as_str().into());
                            ui.set_page(Page::RecoveryKey);
                        }
                        None => ui.set_page(Page::Documents),
                    }
                    refresh_later();
                }
                // Only the connect page can trust a new key.
                Err(uwudocs_core::Error::KeyChanged) => {
                    ui.set_key_changed(true);
                    ui.set_error(uwudocs_core::Error::KeyChanged.to_string().into());
                    ui.set_page(Page::Connect);
                }
                Err(err) => ui.set_error(err.to_string().into()),
            }
        },
    );
}

fn save(app: &App) {
    if let Err(err) = app.settings.save(&app.dir) {
        platform::log(&format!("settings: {err}"));
    }
}

/// `refresh` from inside `with_app` (a callback's result), once the state is free again.
fn refresh_later() {
    let _ = slint::invoke_from_event_loop(refresh);
}

fn refresh() {
    let Some(client) = with_app(|app, _| app.client.clone()).flatten() else { return };
    background(
        move || client.documents(),
        |app, ui, result| match result {
            Ok(documents) => set_documents(app, ui, documents),
            Err(err) => failed(ui, &err),
        },
    );
}

/// A failed call on the documents page: back to the login when the session is gone.
fn failed(ui: &AppWindow, err: &uwudocs_core::Error) {
    if *err == uwudocs_core::Error::Unauthorized {
        ui.set_error("Die Sitzung ist abgelaufen. Bitte melde dich neu an.".into());
        ui.set_page(Page::Login);
    } else {
        toast(ui, &err.to_string(), true);
    }
}

fn toast(ui: &AppWindow, text: &str, error: bool) {
    ui.set_toast_tone(if error { ToastTone::Error } else { ToastTone::Success });
    ui.set_toast(text.into());
    // Gone after a while, unless another one came meanwhile.
    let weak = ui.as_weak();
    let text = SharedString::from(text);
    slint::Timer::single_shot(std::time::Duration::from_secs(if error { 8 } else { 4 }), move || {
        if let Some(ui) = weak.upgrade().filter(|ui| ui.get_toast() == text) {
            ui.set_toast(SharedString::new());
        }
    });
}

fn set_documents(app: &mut App, ui: &AppWindow, documents: Vec<Document>) {
    app.documents = documents;
    ui.set_loaded(app.client.is_some());
    show_documents(app, ui);
}

fn show_documents(app: &mut App, ui: &AppWindow) {
    app.shown = (0..app.documents.len())
        .filter(|&i| app.filter.is_empty() || app.documents[i].filename.to_lowercase().contains(&app.filter))
        .collect();
    let rows: Vec<DocRow> = app.shown.iter().map(|&i| row(&app.documents[i])).collect();
    ui.set_documents(ModelRc::new(VecModel::from(rows)));
}

fn row(doc: &Document) -> DocRow {
    let picture = doc.content_type.starts_with("image/");
    let kind = match doc.content_type.as_str() {
        "application/pdf" => "PDF",
        _ if picture => "Bild",
        _ => "Datei",
    };
    DocRow {
        id: doc.id.clone().into(),
        title: doc.filename.clone().into(),
        date: files::date(doc.created_at).into(),
        kind: kind.into(),
        picture,
    }
}

/// The document behind the list's row `index`.
fn chosen(app: &App, index: i32) -> Option<(Client, Document)> {
    let i = *app.shown.get(usize::try_from(index).ok()?)?;
    Some((app.client.clone()?, app.documents.get(i)?.clone()))
}

fn open_document(index: i32) {
    let Some((client, doc)) = with_app(|app, ui| {
        let found = chosen(app, index)?;
        ui.set_working(format!("„{}“ wird geladen …", found.1.filename).into());
        Some(found)
    })
    .flatten() else {
        return;
    };
    background(
        move || -> Result<(PathBuf, String), String> {
            let bytes = client.download(&doc.id).map_err(|e| e.to_string())?;
            let folder = platform::cache_dir().join(files::upload_name(&doc.id, "x", ""));
            std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
            let path = folder.join(files::upload_name(&doc.filename, "Dokument", ""));
            std::fs::write(&path, &*bytes).map_err(|e| e.to_string())?;
            Ok((path, doc.content_type))
        },
        |_, ui, result| {
            ui.set_working(SharedString::new());
            match result.and_then(|(path, content_type)| platform::open_file(&path, &content_type)) {
                Ok(()) => {}
                Err(err) => toast(ui, &format!("Öffnen ging nicht: {err}"), true),
            }
        },
    );
}

fn delete_document(index: i32) {
    let Some((client, doc)) = with_app(|app, _| chosen(app, index)).flatten() else { return };
    background(
        move || {
            client.delete(&doc.id).map(|()| {
                // Drop the decrypted copy from opening it.
                let _ = std::fs::remove_dir_all(platform::cache_dir().join(files::upload_name(&doc.id, "x", "")));
                doc.filename
            })
        },
        |_, ui, result| match result {
            Ok(name) => {
                toast(ui, &format!("„{name}“ gelöscht"), false);
                refresh_later();
            }
            Err(err) => failed(ui, &err),
        },
    );
}

/// The camera's or the picker's result, from any thread: asks for the name on the UI thread.
fn incoming(result: Result<Option<Incoming>, String>) {
    let _ = slint::invoke_from_event_loop(move || {
        with_app(|app, ui| {
            let pending = match result {
                Ok(None) => return,
                Ok(Some(found)) => prepare(found, now()),
                Err(err) => Err(err),
            };
            match pending {
                Ok(pending) => {
                    ui.set_upload_name(pending.fallback.clone().into());
                    ui.set_upload_detail(detail(&pending).into());
                    app.pending = Some(pending);
                    ui.invoke_ask_upload_name();
                }
                Err(err) => toast(ui, &err, true),
            }
        });
    });
}

/// Turns what came in into a file to upload: scanned pages become one PDF.
fn prepare(found: Incoming, now: i64) -> Result<Pending, String> {
    let pending = match found {
        Incoming::Pages(pages) => Pending {
            bytes: pdf::from_jpegs(&pages)?,
            content_type: "application/pdf".into(),
            extension: "pdf".into(),
            fallback: files::scan_name(now),
        },
        Incoming::File { name, content_type, bytes } => {
            let (stem, extension) = match name.rsplit_once('.') {
                Some((stem, ext)) if !stem.is_empty() => (stem.to_owned(), ext.to_owned()),
                _ => (name.clone(), String::new()),
            };
            let content_type =
                if content_type.is_empty() { files::content_type(&name).to_owned() } else { content_type };
            Pending {
                bytes,
                content_type,
                extension,
                fallback: if stem.is_empty() { files::scan_name(now) } else { stem },
            }
        }
    };
    if pending.bytes.is_empty() {
        return Err("Die Datei ist leer.".into());
    }
    if pending.bytes.len() > MAX_UPLOAD {
        return Err("Die Datei ist größer als 100 MB.".into());
    }
    Ok(pending)
}

fn detail(pending: &Pending) -> String {
    let kind = if pending.content_type == "application/pdf" { "PDF" } else { "Datei" };
    format!("{kind}, {}", size(pending.bytes.len()))
}

/// `1,2 MB`, `340 KB`.
fn size(bytes: usize) -> String {
    let kb = bytes.div_ceil(1024);
    if kb < 1024 {
        return format!("{kb} KB");
    }
    let tenths = (bytes * 10).div_ceil(1024 * 1024);
    format!("{},{} MB", tenths / 10, tenths % 10)
}

fn upload(typed: String) {
    let Some((client, pending)) = with_app(|app, ui| {
        let pending = app.pending.take()?;
        let client = app.client.clone()?;
        ui.set_working("Wird verschlüsselt hochgeladen …".into());
        Some((client, pending))
    })
    .flatten() else {
        return;
    };
    let name = files::upload_name(&typed, &pending.fallback, &pending.extension);
    background(
        move || client.upload(&name, &pending.content_type, &pending.bytes).map(|_| name),
        |_, ui, result| {
            ui.set_working(SharedString::new());
            match result {
                Ok(name) => {
                    toast(ui, &format!("„{name}“ hochgeladen"), false);
                    refresh_later();
                }
                Err(err) => failed(ui, &err),
            }
        },
    );
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0))
}

fn clear_cache() {
    let dir = platform::cache_dir();
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            let _ = if path.is_dir() { std::fs::remove_dir_all(&path) } else { std::fs::remove_file(&path) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes() {
        assert_eq!(size(1), "1 KB");
        assert_eq!(size(340 * 1024), "340 KB");
        assert_eq!(size(1_258_291), "1,2 MB");
    }

    #[test]
    fn prepares_files_and_scans() {
        let file = Incoming::File { name: "Rechnung.pdf".into(), content_type: String::new(), bytes: vec![1] };
        let p = prepare(file, 0).unwrap();
        assert_eq!(
            (p.fallback.as_str(), p.extension.as_str(), p.content_type.as_str()),
            ("Rechnung", "pdf", "application/pdf")
        );

        let empty = Incoming::File { name: "a.pdf".into(), content_type: "application/pdf".into(), bytes: vec![] };
        assert_eq!(prepare(empty, 0).err().unwrap(), "Die Datei ist leer.");

        assert!(prepare(Incoming::Pages(vec![b"kein jpeg".to_vec()]), 0).is_err());
    }
}
