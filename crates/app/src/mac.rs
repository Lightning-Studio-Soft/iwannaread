//! What a Mac app needs around `run`: starting from Finder, its log file,
//! the two privacy permissions, and the events Finder and macOS send a
//! running app (opened again, quit).
//!
//! **A start from Finder.** LaunchServices starts `X.app/Contents/MacOS/iwannaread`
//! with no arguments (an old macOS adds `-psn_…`), the working directory `/`,
//! no `DYLD_*` and stderr on `/dev/null`. So, in a bundle only:
//! - no arguments means `run` ([`arguments`]);
//! - the log goes to `~/Library/Logs/iwannaread/iwannaread.log`
//!   ([`log_to_file`]), where Console shows it;
//! - ONNX Runtime is `Contents/Frameworks/libonnxruntime.1.dylib`, found
//!   through the rpath build.rs adds; models, settings and the socket are
//!   found from the home folder and `$TMPDIR`, never the working directory;
//! - the Noto Sans CJK files may be in `Contents/Resources` ([`bundled_font`]);
//!   without them the system's Japanese fonts draw the text.
//!
//! LaunchServices never starts a second copy of a running app: it sends the
//! first one a "reopen" event, which opens Settings here ([`app_events`]), as
//! a second `iwannaread run` does from a terminal (`main.rs`, `hand_over`).
// `cfg(test)` builds the platform-free part on every system.
#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

use std::path::{Path, PathBuf};

/// The `.app` folder that holds `exe` (`X.app/Contents/MacOS/<exe>`).
pub fn bundle_of(exe: &Path) -> Option<PathBuf> {
    let macos = exe.parent()?;
    let contents = macos.parent()?;
    let app = contents.parent()?;
    (macos.ends_with("MacOS")
        && contents.ends_with("Contents")
        && app.extension().is_some_and(|e| e == "app"))
    .then(|| app.to_path_buf())
}

/// The arguments to act on: a bundle started with none (or only Finder's
/// `-psn_…`) means `run`.
pub fn arguments(args: Vec<String>, in_bundle: bool) -> Vec<String> {
    if in_bundle && args.iter().all(|a| a.starts_with("-psn_")) {
        vec!["run".to_owned()]
    } else {
        args
    }
}

/// A font the app looks for in `var` (`IWR_FONT_REGULAR`, `IWR_FONT_BOLD`),
/// from the bundle's `Contents/Resources`, where an installer puts them.
pub fn bundled_font(bundle: &Path, var: &str) -> Option<PathBuf> {
    let file = match var {
        "IWR_FONT_REGULAR" => "NotoSansCJK-Regular.ttc",
        "IWR_FONT_BOLD" => "NotoSansCJK-Bold.ttc",
        _ => return None,
    };
    Some(bundle.join("Contents/Resources").join(file)).filter(|p| p.is_file())
}

/// The log of earlier starts is kept up to here, then moved to `.old`.
const LOG_LIMIT: u64 = 4 * 1024 * 1024;

#[cfg(target_os = "macos")]
pub use here::*;

#[cfg(target_os = "macos")]
mod here {
    use std::fs::File;
    use std::os::fd::AsRawFd as _;
    use std::os::unix::fs::MetadataExt as _;
    use std::path::PathBuf;
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc;

    use block2::RcBlock;
    use dispatch2::DispatchQueue;
    use iwr_bus::Command;
    use objc2::rc::Retained;
    use objc2::runtime::NSObject;
    use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
    use objc2_app_kit::{NSApplication, NSModalResponse, NSModalResponseOK, NSOpenPanel};
    use objc2_foundation::{
        NSAppleEventDescriptor, NSAppleEventManager, NSArray, NSString, NSURL, ns_string,
    };

    use crate::overlay::OverlayInput;

    /// This program's `.app`, when it runs from one.
    pub fn bundle() -> Option<PathBuf> {
        super::bundle_of(&std::env::current_exe().ok()?)
    }

    /// `~/Library/Logs/iwannaread/iwannaread.log`.
    fn log_file() -> Option<PathBuf> {
        Some(dirs::home_dir()?.join("Library/Logs/iwannaread/iwannaread.log"))
    }

    /// With stderr on `/dev/null` (a start from Finder), send stdout and
    /// stderr to the log file, for this process and the ones it starts.
    /// Returns whether it did; a redirection someone chose is left alone.
    pub fn log_to_file() -> bool {
        let null = |m: std::io::Result<std::fs::Metadata>| m.ok().map(|m| m.rdev());
        let stderr = File::open("/dev/fd/2").and_then(|f| f.metadata());
        if null(stderr) != null(std::fs::metadata("/dev/null")) {
            return false;
        }
        let Some(path) = log_file() else { return false };
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if std::fs::metadata(&path).is_ok_and(|m| m.len() > super::LOG_LIMIT) {
            let _ = std::fs::rename(&path, path.with_extension("log.old"));
        }
        let Ok(f) = File::options().create(true).append(true).open(&path) else {
            return false;
        };
        // SAFETY: dup2 onto this process's own stdout and stderr, from a file
        // that is open here; called before any thread writes to them.
        unsafe { libc::dup2(f.as_raw_fd(), 1) != -1 && libc::dup2(f.as_raw_fd(), 2) != -1 }
    }

    /// Open a pane of System Settings, Privacy & Security.
    fn open_privacy(pane: &str) {
        crate::hf::open_url(&format!(
            "x-apple.systempreferences:com.apple.preference.security?{pane}"
        ));
    }

    /// Ask for Screen Recording. macOS shows its prompt once per app, so a
    /// second press opens the place in System Settings instead.
    pub fn ask_screen_recording() {
        static ASKED: AtomicBool = AtomicBool::new(false);
        if iwr_capture::screen_recording_allowed() {
            return;
        }
        if ASKED.swap(true, Ordering::Relaxed) {
            open_privacy("Privacy_ScreenCapture");
        } else if iwr_capture::request_screen_recording() {
            tracing::info!("Screen Recording is allowed now");
        }
    }

    /// Ask for Input Monitoring, once a run: the user just turned read on
    /// press on. Nothing happens where it is allowed already.
    pub fn ask_input_monitoring() {
        static ASKED: AtomicBool = AtomicBool::new(false);
        if !iwr_bus::macpress::input_monitoring_allowed() && !ASKED.swap(true, Ordering::Relaxed) {
            let allowed = iwr_bus::macpress::request_input_monitoring();
            tracing::info!(allowed, "asked for Input Monitoring");
        }
    }

    /// `kCoreEventClass`, `kAEReopenApplication` and `kAEQuitApplication`.
    const CORE: u32 = u32::from_be_bytes(*b"aevt");
    const REOPEN: u32 = u32::from_be_bytes(*b"rapp");
    const QUIT: u32 = u32::from_be_bytes(*b"quit");

    struct Ivars {
        tx: mpsc::Sender<OverlayInput>,
    }

    define_class!(
        // SAFETY: NSObject has no subclassing requirements, and there is no Drop.
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "IwrAppEvents"]
        #[ivars = Ivars]
        struct AppEvents;

        impl AppEvents {
            #[unsafe(method(reopen:reply:))]
            fn reopen(&self, _: &NSAppleEventDescriptor, _: &NSAppleEventDescriptor) {
                tracing::info!("opened again: showing Settings");
                let _ = self.ivars().tx.send(OverlayInput::Command(Command::OpenSettings));
            }

            #[unsafe(method(quit:reply:))]
            fn quit(&self, _: &NSAppleEventDescriptor, _: &NSAppleEventDescriptor) {
                tracing::info!("macOS asked the app to quit");
                let _ = self.ivars().tx.send(OverlayInput::Command(Command::Quit));
            }
        }
    );

    /// Answer "reopen" (the app opened again from Finder) with Settings, and
    /// "quit" (a log-out, System Settings' "Quit & Reopen") by ending as the
    /// menu's Quit does: AppKit's own answer is `exit()`, which would leave
    /// llama-server running. Set from the main queue, so after AppKit has put
    /// its own handlers there at launch.
    pub fn app_events(tx: mpsc::Sender<OverlayInput>) {
        DispatchQueue::main().exec_async(move || {
            let Some(mtm) = MainThreadMarker::new() else {
                return;
            };
            let this = AppEvents::alloc(mtm).set_ivars(Ivars { tx });
            // SAFETY: NSObject's init on a fresh allocation.
            let handler: Retained<AppEvents> = unsafe { msg_send![super(this), init] };
            let manager = NSAppleEventManager::sharedAppleEventManager();
            for (selector, id) in [(sel!(reopen:reply:), REOPEN), (sel!(quit:reply:), QUIT)] {
                // SAFETY: the handler has both methods with the two descriptor
                // arguments macOS passes, and lives as long as the app (below).
                // (The typed call needs a binding crate for two integers.)
                let () = unsafe {
                    msg_send![
                        &*manager,
                        setEventHandler: &*handler,
                        andSelector: selector,
                        forEventClass: CORE,
                        andEventID: id,
                    ]
                };
            }
            // The manager does not keep it.
            std::mem::forget(handler);
        });
    }

    /// "Choose a model file…": the system's Open panel, opened on the main
    /// thread and waited for here. It is not modal, so the overlay's loop goes
    /// on drawing. `None` when the user cancels.
    pub fn choose_model_file() -> Option<String> {
        static OPEN: OnceLock<std::sync::Mutex<()>> = OnceLock::new();
        // One panel at a time; a second press while it is open does nothing.
        let _one = OPEN.get_or_init(Default::default).try_lock().ok()?;
        let (tx, rx) = mpsc::channel();
        DispatchQueue::main().exec_async(move || {
            let Some(mtm) = MainThreadMarker::new() else {
                return;
            };
            let panel = NSOpenPanel::openPanel(mtm);
            panel.setCanChooseFiles(true);
            panel.setCanChooseDirectories(false);
            panel.setAllowsMultipleSelection(false);
            panel.setMessage(Some(ns_string!("Choose a model file (.gguf)")));
            panel.setPrompt(Some(ns_string!("Use this model")));
            // The content types' replacement needs another framework, and a
            // .gguf has no declared type.
            #[allow(deprecated)]
            panel.setAllowedFileTypes(Some(&NSArray::from_slice(&[ns_string!("gguf")])));
            // Where the recommended models are downloaded to, when it exists.
            if let Some(dir) = iwr_models::default_models_dir().filter(|d| d.is_dir())
                && let Some(dir) = dir.to_str()
            {
                let url = NSURL::fileURLWithPath(&NSString::from_str(dir));
                panel.setDirectoryURL(Some(&url));
            }
            // Over the settings sheet, which is above every app's windows.
            panel.setLevel(SHEET_LEVEL + 1);
            let shown = panel.clone();
            let done = RcBlock::new(move |answer: NSModalResponse| {
                let path = (answer == NSModalResponseOK)
                    .then(|| shown.URL()?.path())
                    .flatten()
                    .map(|p| p.to_string());
                let _ = tx.send(path);
            });
            NSApplication::sharedApplication(mtm).activate();
            panel.beginWithCompletionHandler(&done);
        });
        rx.recv().ok().flatten()
    }

    /// The AppKit backend's level for a sheet (`iced_layershell`'s appkit/mod.rs).
    const SHEET_LEVEL: isize = 1002;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bundle_is_found_from_its_program_only() {
        assert_eq!(
            bundle_of(Path::new(
                "/Applications/iwannaread.app/Contents/MacOS/iwannaread"
            )),
            Some(PathBuf::from("/Applications/iwannaread.app"))
        );
        for p in [
            "/usr/local/bin/iwannaread",
            "/a/iwannaread.app/iwannaread",
            "/a/folder/Contents/MacOS/iwannaread",
            "iwannaread",
        ] {
            assert_eq!(bundle_of(Path::new(p)), None, "{p}");
        }
    }

    #[test]
    fn a_bundles_fonts_are_in_its_resources() {
        let app = std::env::temp_dir().join(format!("iwr-fonts-{}.app", std::process::id()));
        let res = app.join("Contents/Resources");
        std::fs::create_dir_all(&res).unwrap();
        assert_eq!(bundled_font(&app, "IWR_FONT_REGULAR"), None, "none there");
        let font = res.join("NotoSansCJK-Regular.ttc");
        std::fs::write(&font, "x").unwrap();
        assert_eq!(bundled_font(&app, "IWR_FONT_REGULAR"), Some(font));
        assert_eq!(bundled_font(&app, "IWR_FONT_BOLD"), None);
        let _ = std::fs::remove_dir_all(&app);
    }

    #[test]
    fn only_a_bundle_started_with_nothing_runs() {
        let a = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(arguments(a(&[]), true), a(&["run"]));
        assert_eq!(arguments(a(&["-psn_0_12345"]), true), a(&["run"]));
        // The app starts itself with verbs (download-models, overlay).
        assert_eq!(arguments(a(&["overlay"]), true), a(&["overlay"]));
        // In a terminal nothing means the usage, as elsewhere.
        assert_eq!(arguments(a(&[]), false), a(&[]));
    }
}
