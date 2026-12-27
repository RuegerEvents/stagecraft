//! What the desktop apps tell AppKit and hear from it, beyond the menus (craft-menu) and the
//! window frame (craft-window):
//!
//! - [`install_delegate`]: `application:openURLs:` for the application delegate, which takes
//!   the files macOS hands the app (Finder double-click, Open With, a file dropped on the Dock
//!   icon, a recent document picked in the Dock menu). The delegate is winit's, which panics
//!   when another one is set, so the method is added to its class at run time; that has to
//!   happen before the event loop runs, or the file that launched the app is lost. The paths
//!   wait in a queue that [`take_opened`] empties each frame.
//! - [`note_recent`] / [`clear_recent`]: `NSDocumentController`'s recent documents, which the
//!   Dock menu and Apple menu > Recent Items list. AppKit keeps only files of a type the
//!   bundle's Info.plist declares (`scripts/macos-dmg.sh`), so a `cargo run` build lists none.
//! - [`set_document`]: the window's edited dot (in the close button) and represented file.
//!
//! Off macOS every function does nothing.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Paths macOS asked the app to open, waiting for the next frame.
static OPENED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
/// Wakes the egui loop when a file arrives while the app idles.
static WAKE: Mutex<Option<egui::Context>> = Mutex::new(None);

/// Hand the egui context to the delegate, so a file that arrives repaints the window.
pub fn set_wake(ctx: &egui::Context) {
    if let Ok(mut w) = WAKE.lock() {
        *w = Some(ctx.clone());
    }
}

/// The files macOS asked to open since the last call.
pub fn take_opened() -> Vec<PathBuf> {
    OPENED.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default()
}

/// Queue paths as if macOS had sent them (the delegate, and tests).
pub fn push_opened(paths: impl IntoIterator<Item = PathBuf>) {
    if let Ok(mut q) = OPENED.lock() {
        q.extend(paths);
    }
    if let Ok(w) = WAKE.lock()
        && let Some(ctx) = &*w
    {
        ctx.request_repaint();
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use std::path::{Path, PathBuf};

    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
    use objc2::{MainThreadMarker, sel};
    use objc2_app_kit::{NSApplication, NSDocumentController};
    use objc2_foundation::{NSArray, NSString, NSURL};

    /// `-[delegate application:openURLs:]`, added to winit's delegate class.
    extern "C-unwind" fn open_urls(_this: &AnyObject, _sel: Sel, _app: &NSApplication, urls: &NSArray<NSURL>) {
        let paths: Vec<PathBuf> = urls
            .iter()
            .filter(|u| u.isFileURL())
            .filter_map(|u| u.path())
            .map(|p| PathBuf::from(p.to_string()))
            .collect();
        super::push_opened(paths);
    }

    pub fn install_delegate() {
        let Some(mtm) = MainThreadMarker::new() else { return };
        // winit's delegate must stay the application's (it checks), so the method goes onto its
        // class. AppKit asks the delegate whether it responds when the open event arrives, which
        // is after this, during launch.
        let Some(delegate) = NSApplication::sharedApplication(mtm).delegate() else {
            eprintln!("craft-desktop: no application delegate; files from the Finder will not open");
            return;
        };
        let class: &AnyClass = AsRef::<AnyObject>::as_ref(&*delegate).class();
        let selector = sel!(application:openURLs:);
        if class.instance_method(selector).is_some() {
            return;
        }
        let f: extern "C-unwind" fn(&AnyObject, Sel, &NSApplication, &NSArray<NSURL>) = open_urls;
        // SAFETY: the function has the method's C signature (self, _cmd, two objects, void
        // return), which the type encoding states; the class lives as long as the process.
        let added = unsafe {
            let imp: Imp =
                std::mem::transmute::<extern "C-unwind" fn(&AnyObject, Sel, &NSApplication, &NSArray<NSURL>), Imp>(f);
            objc2::ffi::class_addMethod(class as *const AnyClass as *mut AnyClass, selector, imp, c"v@:@@".as_ptr())
        };
        if !added.as_bool() {
            eprintln!("craft-desktop: could not take files from the Finder");
        }
    }

    fn url(path: &Path) -> Retained<NSURL> {
        NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()))
    }

    pub fn note_recent(path: &Path) {
        let Some(mtm) = MainThreadMarker::new() else { return };
        NSDocumentController::sharedDocumentController(mtm).noteNewRecentDocumentURL(&url(path));
    }

    pub fn clear_recent() {
        let Some(mtm) = MainThreadMarker::new() else { return };
        // SAFETY: `sender` may be nil.
        unsafe { NSDocumentController::sharedDocumentController(mtm).clearRecentDocuments(None) };
    }

    pub fn set_document(title: &str, path: Option<&Path>, edited: bool) {
        let Some(mtm) = MainThreadMarker::new() else { return };
        let title = NSString::from_str(title);
        let url = path.map(url);
        for window in NSApplication::sharedApplication(mtm).windows().iter() {
            if window.title().isEqualToString(&title) {
                window.setDocumentEdited(edited);
                window.setRepresentedURL(url.as_deref());
            }
        }
    }
}

/// Take files from the Finder and the Dock (macOS: call after the event loop exists, before it runs).
pub fn install_delegate() {
    #[cfg(target_os = "macos")]
    imp::install_delegate();
}

/// Add a file to the system's recent documents (Dock menu, Apple menu > Recent Items).
pub fn note_recent(path: &Path) {
    #[cfg(target_os = "macos")]
    imp::note_recent(path);
    #[cfg(not(target_os = "macos"))]
    let _ = path;
}

/// Empty the system's recent documents.
pub fn clear_recent() {
    #[cfg(target_os = "macos")]
    imp::clear_recent();
}

/// Mark the window titled `title`: unsaved changes (the dot in the close button) and the file it shows.
pub fn set_document(title: &str, path: Option<&Path>, edited: bool) {
    #[cfg(target_os = "macos")]
    imp::set_document(title, path, edited);
    #[cfg(not(target_os = "macos"))]
    let _ = (title, path, edited);
}

/// Install the Finder callback before AppKit delivers the launch document. Quitting (Cmd-Q,
/// the Dock, an Apple event) asks the window to close, so unsaved edits are not lost.
pub fn run_native(
    name: &str,
    options: eframe::NativeOptions,
    creator: eframe::AppCreator<'static>,
) -> Result<(), String> {
    let mut events = winit::event_loop::EventLoop::<eframe::UserEvent>::with_user_event();
    #[cfg(target_os = "macos")]
    winit::platform::macos::EventLoopBuilderExtMacOS::with_close_requested_on_terminate(&mut events, true);
    let events = events.build().map_err(|e| e.to_string())?;
    install_delegate();
    let mut app = eframe::create_native(name, options, creator, &events);
    events.run_app(&mut app).map_err(|e| e.to_string())
}

/// Call in `App::logic` with whether there are unsaved edits: keeps a window that was asked to
/// close open and brings it to the front, and returns true if the app has to ask about them.
/// `App::ui` is too late: it does not run while the window is covered or minimized, and the
/// window would close without a question.
pub fn hold_close(ctx: &egui::Context, unsaved: bool) -> bool {
    let hold = unsaved && ctx.input(|i| i.viewport().close_requested());
    if hold {
        for command in
            [egui::ViewportCommand::CancelClose, egui::ViewportCommand::Minimized(false), egui::ViewportCommand::Focus]
        {
            ctx.send_viewport_cmd(command);
        }
    }
    hold
}

/// Single-document editors use the same open and discard flow for Finder and drops.
pub fn open_request(ui: &egui::Ui) -> Option<PathBuf> {
    take_opened()
        .into_iter()
        .next()
        .or_else(|| ui.input(|i| i.raw.dropped_files.first().map(|f| f.path().to_path_buf())))
}
