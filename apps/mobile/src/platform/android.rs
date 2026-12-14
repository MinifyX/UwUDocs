//! Android: Rust calls `MainActivity` (android/app/src/main/java/app/uwudocs) through JNI, the
//! activity answers through the `UwuNative` functions at the bottom. The scanner (ML Kit) and the
//! picker come back in `onActivityResult`, so only one of them runs at a time.

use std::ffi::{CString, c_char, c_int};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use jni::objects::{JByteArray, JClass, JObject, JString, JValue};
use jni::{JNIEnv, JavaVM};
use slint::android::AndroidApp;

use super::{Done, Incoming};

/// Android's Back, set by the interface: true when it stepped back, false to let the app go to
/// the background. Runs on Slint's thread.
pub static BACK: OnceLock<Box<dyn Fn() -> bool + Send + Sync>> = OnceLock::new();

static APP: OnceLock<AndroidApp> = OnceLock::new();
/// The scan or pick waiting for `onActivityResult`.
static PENDING: Mutex<Option<Done>> = Mutex::new(None);
static DATA_DIR: OnceLock<PathBuf> = OnceLock::new();
static CACHE_DIR: OnceLock<PathBuf> = OnceLock::new();

/// Keeps the activity for the system calls above; from `android_main`, before the window.
pub fn remember_app(app: &AndroidApp) {
    let _ = APP.set(app.clone());
}

pub fn scan_available() -> bool {
    with_activity(|env, activity| env.call_method(activity, "scanAvailable", "()Z", &[])?.z()).unwrap_or_else(|err| {
        log(&format!("scanAvailable: {err}"));
        false
    })
}

pub fn scan(done: Done) {
    begin(done, "scan");
}

pub fn pick_file(done: Done) {
    begin(done, "pickFile");
}

pub fn open_file(path: &Path, content_type: &str) -> Result<(), String> {
    let error = with_activity(|env, activity| {
        let path = JObject::from(env.new_string(path.to_string_lossy())?);
        let content_type = JObject::from(env.new_string(content_type)?);
        let signature = "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;";
        let error = env
            .call_method(activity, "openFile", signature, &[JValue::from(&path), JValue::from(&content_type)])?
            .l()?;
        optional_string(env, &JString::from(error))
    })?;
    error.map_or(Ok(()), Err)
}

pub fn data_dir() -> PathBuf {
    DATA_DIR.get_or_init(|| folder("getFilesDir")).clone()
}

pub fn cache_dir() -> PathBuf {
    let dir = CACHE_DIR.get_or_init(|| folder("getCacheDir")).clone();
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub fn log(text: &str) {
    const INFO: c_int = 4;
    unsafe extern "C" {
        fn __android_log_write(priority: c_int, tag: *const c_char, text: *const c_char) -> c_int;
    }
    let text = CString::new(text.replace('\0', " ")).unwrap_or_default();
    // SAFETY: both are valid NUL-terminated strings for the duration of the call.
    unsafe { __android_log_write(INFO, c"uwudocs".as_ptr(), text.as_ptr()) };
}

/// One of the activity's folders (`Context.getFilesDir` or `getCacheDir`), created if missing.
fn folder(getter: &str) -> PathBuf {
    let dir = with_activity(|env, activity| {
        let file = env.call_method(activity, getter, "()Ljava/io/File;", &[])?.l()?;
        let path = env.call_method(&file, "getAbsolutePath", "()Ljava/lang/String;", &[])?.l()?;
        optional_string(env, &JString::from(path))
    });
    let dir = match dir {
        Ok(Some(dir)) => PathBuf::from(dir),
        other => {
            log(&format!("{getter}: {other:?}"));
            std::env::temp_dir().join("uwudocs")
        }
    };
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// Starts the scanner or the picker (`MainActivity.<method>()`), unless one is running already.
fn begin(done: Done, method: &str) {
    {
        let mut pending = PENDING.lock().unwrap_or_else(|e| e.into_inner());
        if pending.is_some() {
            drop(pending);
            return done(Err("Es läuft schon ein Scan oder eine Dateiauswahl.".into()));
        }
        *pending = Some(done);
    }
    if let Err(err) = with_activity(|env, activity| env.call_method(activity, method, "()V", &[]).map(drop)) {
        finish(Err(err));
    }
}

/// Answers the waiting scan or pick, if any.
fn finish(result: Result<Option<Incoming>, String>) {
    let done = PENDING.lock().unwrap_or_else(|e| e.into_inner()).take();
    match done {
        Some(done) => done(result),
        None => log("a result without a waiting scan or pick"),
    }
}

/// Runs `work` with the activity on this thread's JNI environment (attached for the call if
/// needed). A Java exception becomes the error.
fn with_activity<T>(work: impl FnOnce(&mut JNIEnv, &JObject) -> jni::errors::Result<T>) -> Result<T, String> {
    let app = APP.get().ok_or("Die App ist noch nicht bereit.")?;
    // SAFETY: android-activity hands out the process's JavaVM and a global reference to the
    // activity, both valid while the app runs.
    let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) }.map_err(|e| e.to_string())?;
    let mut env = vm.attach_current_thread().map_err(|e| e.to_string())?;
    let activity = unsafe { JObject::from_raw(app.activity_as_ptr().cast()) };
    let result = work(&mut env, &activity);
    if env.exception_check().unwrap_or(false) {
        let _ = env.exception_describe();
        let _ = env.exception_clear();
        return Err("Android hat die Anfrage abgelehnt.".into());
    }
    result.map_err(|e| e.to_string())
}

fn optional_string(env: &mut JNIEnv, text: &JString) -> jni::errors::Result<Option<String>> {
    if text.is_null() {
        return Ok(None);
    }
    Ok(Some(env.get_string(text)?.into()))
}

/// `UwuNative.back`: the interface steps back (`BACK`), or the app goes to the background.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_uwudocs_UwuNative_back(_env: JNIEnv, _class: JClass) {
    let _ = slint::invoke_from_event_loop(|| {
        if BACK.get().is_some_and(|back| back()) {
            return;
        }
        if let Err(err) = with_activity(|env, activity| env.call_method(activity, "toBackground", "()V", &[]).map(drop))
        {
            log(&format!("back: {err}"));
        }
    });
}

/// `UwuNative.finished`: a file, an error, or neither (cancelled), for the waiting scan or pick.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_uwudocs_UwuNative_finished(
    mut env: JNIEnv,
    _class: JClass,
    name: JString,
    content_type: JString,
    bytes: JByteArray,
    error: JString,
) {
    let mut read = || -> jni::errors::Result<Result<Option<Incoming>, String>> {
        if let Some(error) = optional_string(&mut env, &error)? {
            return Ok(Err(error));
        }
        if bytes.is_null() {
            return Ok(Ok(None));
        }
        let name = optional_string(&mut env, &name)?.unwrap_or_else(|| "Dokument".into());
        let content_type =
            optional_string(&mut env, &content_type)?.unwrap_or_else(|| "application/octet-stream".into());
        let bytes = env.convert_byte_array(&bytes)?;
        Ok(Ok(Some(Incoming::File { name, content_type, bytes })))
    };
    let result = read().unwrap_or_else(|err| Err(format!("Die Datei kam nicht an: {err}")));
    finish(result);
}
