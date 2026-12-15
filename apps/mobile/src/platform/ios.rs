//! iOS: VisionKit's document camera, the document picker and Quick Look, each presented over the
//! topmost view controller of the app's window (winit's). UIKit only works on the main thread,
//! where Slint's event loop runs; calls from elsewhere are sent there.
//!
//! objc2 has no VisionKit crate and objc2-quick-look leaves out QLPreviewController, so those go
//! through `msg_send!`; the delegates are classes of our own (`define_class!`).

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, AnyProtocol, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{ClassType, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_foundation::{NSArray, NSError, NSString, NSURL};
use objc2_ui_kit::{
    UIApplication, UIDocumentPickerDelegate, UIDocumentPickerViewController, UIImage, UIViewController, UIWindowScene,
};
use objc2_uniform_type_identifiers::{UTType, UTTypeImage, UTTypePDF};

use super::{Done, Incoming};

#[link(name = "VisionKit", kind = "framework")]
unsafe extern "C" {}
#[link(name = "QuickLook", kind = "framework")]
unsafe extern "C" {}

unsafe extern "C" {
    fn NSLog(format: &NSString, ...);
}

/// JPEG quality of scanned pages: small enough to upload, sharp enough to read.
const JPEG_QUALITY: f64 = 0.8;

thread_local! {
    /// The delegate of what is on screen now; UIKit holds delegates weakly (main thread only).
    static SHOWN: RefCell<Option<Retained<NSObject>>> = const { RefCell::new(None) };
}

pub fn scan_available() -> bool {
    let Some(class) = AnyClass::get(c"VNDocumentCameraViewController") else { return false };
    unsafe { msg_send![class, isSupported] }
}

pub fn scan(done: Done) {
    on_main(move |mtm| {
        let Some(class) = AnyClass::get(c"VNDocumentCameraViewController") else {
            return done(Err("Der Dokumentscanner fehlt auf diesem Gerät.".into()));
        };
        if !scan_available() {
            return done(Err("Dieses Gerät kann keine Dokumente scannen.".into()));
        }
        let Some(top) = top_controller(mtm) else { return done(Err("Kein Fenster, um den Scanner zu zeigen.".into())) };
        let delegate = ScanDelegate::new(mtm, done);
        let camera: Retained<UIViewController> = unsafe { msg_send![class, new] };
        unsafe { msg_send![&*camera, setDelegate: &*delegate] }
        keep(delegate.into_super());
        top.presentViewController_animated_completion(&camera, true, None);
    });
}

pub fn pick_file(done: Done) {
    on_main(move |mtm| {
        let Some(top) = top_controller(mtm) else { return done(Err("Kein Fenster für die Dateiauswahl.".into())) };
        let types: Retained<NSArray<UTType>> = unsafe { NSArray::from_slice(&[UTTypePDF, UTTypeImage]) };
        let picker = UIDocumentPickerViewController::initForOpeningContentTypes_asCopy(
            UIDocumentPickerViewController::alloc(mtm),
            &types,
            true,
        );
        let delegate = PickDelegate::new(mtm, done);
        picker.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        keep(delegate.into_super());
        top.presentViewController_animated_completion(&picker, true, None);
    });
}

pub fn open_file(path: &Path, _content_type: &str) -> Result<(), String> {
    if !path.is_file() {
        return Err("Die Datei ist nicht da.".into());
    }
    let Some(class) = AnyClass::get(c"QLPreviewController") else { return Err("Quick Look fehlt.".into()) };
    let path = path.to_string_lossy().into_owned();
    let show = move |mtm: MainThreadMarker| -> Result<(), String> {
        let top = top_controller(mtm).ok_or("Kein Fenster, um die Datei zu zeigen.")?;
        let url = NSURL::fileURLWithPath(&NSString::from_str(&path));
        let source = PreviewSource::new(mtm, url);
        let preview: Retained<UIViewController> = unsafe { msg_send![class, new] };
        unsafe { msg_send![&*preview, setDataSource: &*source] }
        keep(source.into_super());
        top.presentViewController_animated_completion(&preview, true, None);
        Ok(())
    };
    match MainThreadMarker::new() {
        Some(mtm) => show(mtm),
        None => {
            on_main(move |mtm| {
                if let Err(err) = show(mtm) {
                    log(&err);
                }
            });
            Ok(())
        }
    }
}

pub fn data_dir() -> PathBuf {
    in_home(&["Library", "Application Support"])
}

pub fn cache_dir() -> PathBuf {
    in_home(&["Library", "Caches", "uwudocs"])
}

pub fn log(text: &str) {
    unsafe { NSLog(objc2_foundation::ns_string!("uwudocs: %@"), &*NSString::from_str(text)) }
}

/// A folder in the app's container (its HOME), created if missing.
fn in_home(parts: &[&str]) -> PathBuf {
    let mut dir = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    dir.extend(parts);
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// Runs `f` on the main thread: now if this is it, otherwise next on the main queue.
fn on_main(f: impl FnOnce(MainThreadMarker) + Send + 'static) {
    match MainThreadMarker::new() {
        Some(mtm) => f(mtm),
        None => dispatch2::DispatchQueue::main().exec_async(move || {
            // SAFETY: the main queue runs on the main thread.
            f(unsafe { MainThreadMarker::new_unchecked() })
        }),
    }
}

/// The view controller on top: the window's root, then whatever it presents.
fn top_controller(mtm: MainThreadMarker) -> Option<Retained<UIViewController>> {
    let app = UIApplication::sharedApplication(mtm);
    let window = app
        .connectedScenes()
        .iter()
        .filter_map(|scene| scene.downcast::<UIWindowScene>().ok())
        .find_map(|scene| scene.keyWindow().or_else(|| scene.windows().firstObject()))?;
    let mut top = window.rootViewController()?;
    while let Some(next) = top.presentedViewController() {
        if next.isBeingDismissed() {
            break;
        }
        top = next;
    }
    Some(top)
}

fn keep(delegate: Retained<NSObject>) {
    SHOWN.with(|shown| *shown.borrow_mut() = Some(delegate));
}

/// Lets go of `delegate` once its method has returned (it may be the last thing holding it).
fn release(delegate: &NSObject) {
    let ptr = delegate as *const NSObject as usize;
    dispatch2::DispatchQueue::main().exec_async(move || {
        SHOWN.with(|shown| {
            let mut shown = shown.borrow_mut();
            if shown.as_deref().is_some_and(|d| d as *const NSObject as usize == ptr) {
                *shown = None;
            }
        })
    });
}

/// Declares that `class` follows `protocol`, for frameworks that check rather than ask
/// `respondsToSelector:`.
fn conform(class: &AnyClass, protocol: &std::ffi::CStr) {
    if let Some(protocol) = AnyProtocol::get(protocol) {
        unsafe { objc2::ffi::class_addProtocol(class as *const AnyClass as *mut AnyClass, protocol) };
    }
}

/// The callback of a delegate, taken out the first time it answers.
type Once = RefCell<Option<Done>>;

fn finish(once: &Once, result: Result<Option<Incoming>, String>) {
    if let Some(done) = once.borrow_mut().take() {
        done(result);
    }
}

define_class!(
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[name = "UwUDocsScanDelegate"]
    #[ivars = Once]
    struct ScanDelegate;

    unsafe impl NSObjectProtocol for ScanDelegate {}

    // VNDocumentCameraViewControllerDelegate.
    impl ScanDelegate {
        #[unsafe(method(documentCameraViewController:didFinishWithScan:))]
        fn did_finish(&self, camera: &UIViewController, scan: &AnyObject) {
            let count: usize = unsafe { msg_send![scan, pageCount] };
            let mut pages = Vec::with_capacity(count);
            for index in 0..count {
                let image: Retained<UIImage> = unsafe { msg_send![scan, imageOfPageAtIndex: index] };
                match image.jpeg_representation(JPEG_QUALITY) {
                    Some(jpeg) => pages.push(jpeg.to_vec()),
                    None => {
                        self.close(camera, Err(format!("Seite {} ließ sich nicht speichern.", index + 1)));
                        return;
                    }
                }
            }
            self.close(camera, Ok((!pages.is_empty()).then_some(Incoming::Pages(pages))));
        }

        #[unsafe(method(documentCameraViewControllerDidCancel:))]
        fn did_cancel(&self, camera: &UIViewController) {
            self.close(camera, Ok(None));
        }

        #[unsafe(method(documentCameraViewController:didFailWithError:))]
        fn did_fail(&self, camera: &UIViewController, error: &NSError) {
            self.close(camera, Err(format!("Scannen fehlgeschlagen: {}", error.localizedDescription())));
        }
    }
);

impl ScanDelegate {
    fn new(mtm: MainThreadMarker, done: Done) -> Retained<Self> {
        conform(Self::class(), c"VNDocumentCameraViewControllerDelegate");
        let this = Self::alloc(mtm).set_ivars(RefCell::new(Some(done)));
        unsafe { msg_send![super(this), init] }
    }

    fn close(&self, camera: &UIViewController, result: Result<Option<Incoming>, String>) {
        camera.dismissViewControllerAnimated_completion(true, None);
        finish(self.ivars(), result);
        release(self.as_super());
    }
}

define_class!(
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[name = "UwUDocsPickDelegate"]
    #[ivars = Once]
    struct PickDelegate;

    unsafe impl NSObjectProtocol for PickDelegate {}

    unsafe impl UIDocumentPickerDelegate for PickDelegate {
        #[unsafe(method(documentPicker:didPickDocumentsAtURLs:))]
        fn did_pick(&self, _picker: &UIDocumentPickerViewController, urls: &NSArray<NSURL>) {
            let result = match urls.firstObject() {
                Some(url) => read_picked(&url).map(Some),
                None => Ok(None),
            };
            finish(self.ivars(), result);
            release(self.as_super());
        }

        #[unsafe(method(documentPickerWasCancelled:))]
        fn was_cancelled(&self, _picker: &UIDocumentPickerViewController) {
            finish(self.ivars(), Ok(None));
            release(self.as_super());
        }
    }
);

impl PickDelegate {
    fn new(mtm: MainThreadMarker, done: Done) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(RefCell::new(Some(done)));
        unsafe { msg_send![super(this), init] }
    }
}

/// Reads the picker's copy of the file (in the app's tmp folder) and removes it.
fn read_picked(url: &NSURL) -> Result<Incoming, String> {
    let path = url.path().map(|p| PathBuf::from(p.to_string())).ok_or("Die Datei hat keinen Pfad.")?;
    // Check before reading: a file of several GB would get the app killed.
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > crate::MAX_UPLOAD as u64) {
        let _ = std::fs::remove_file(&path);
        return Err("Die Datei ist größer als 100 MB.".into());
    }
    let bytes = std::fs::read(&path).map_err(|e| format!("Die Datei ließ sich nicht lesen: {e}"))?;
    let _ = std::fs::remove_file(&path);
    let name = url.lastPathComponent().map_or_else(|| "Dokument".into(), |n| n.to_string());
    let content_type = match crate::files::content_type(&name) {
        "application/octet-stream" => url
            .pathExtension()
            .and_then(|ext| UTType::typeWithFilenameExtension(&ext))
            .and_then(|kind| kind.preferredMIMEType())
            .map_or_else(|| "application/octet-stream".into(), |mime| mime.to_string()),
        known => known.into(),
    };
    Ok(Incoming::File { name, content_type, bytes })
}

define_class!(
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[name = "UwUDocsPreviewSource"]
    #[ivars = Retained<NSURL>]
    struct PreviewSource;

    unsafe impl NSObjectProtocol for PreviewSource {}

    // QLPreviewControllerDataSource: one file, the URL itself is the preview item.
    impl PreviewSource {
        #[unsafe(method(numberOfPreviewItemsInPreviewController:))]
        fn count(&self, _preview: &AnyObject) -> isize {
            1
        }

        #[unsafe(method_id(previewController:previewItemAtIndex:))]
        fn item(&self, _preview: &AnyObject, _index: isize) -> Retained<NSURL> {
            self.ivars().clone()
        }
    }
);

impl PreviewSource {
    fn new(mtm: MainThreadMarker, url: Retained<NSURL>) -> Retained<Self> {
        conform(Self::class(), c"QLPreviewControllerDataSource");
        let this = Self::alloc(mtm).set_ivars(url);
        unsafe { msg_send![super(this), init] }
    }
}
