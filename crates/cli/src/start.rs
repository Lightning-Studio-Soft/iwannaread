//! `iwannaread-start.exe`: what the Start menu entry, the desktop shortcut and
//! a double-click in the portable folder start.
//!
//! `iwannaread.exe` with no arguments only prints its usage, which nobody sees
//! without a console, and it takes its font from the environment. So this
//! program does what `packaging/linux/iwannaread` does on Linux: it names the
//! fonts in the folder and starts `iwannaread.exe run` (or the arguments it was
//! given), then ends.
//!
//! It is built without Microsoft's Visual C++ runtime, so it can also say what
//! is missing when ONNX Runtime cannot load: the app itself would only show
//! Windows' "VCRUNTIME140.dll was not found".
#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

#[cfg_attr(not(windows), allow(dead_code))]
mod fonts;

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    use std::process::{Command, ExitCode};

    let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(std::path::Path::to_path_buf))
    else {
        return ExitCode::FAILURE;
    };
    let app = dir.join("iwannaread.exe");
    let onnx = dir.join("onnxruntime.dll");
    for file in [&app, &onnx] {
        if !file.is_file() {
            win::say(&format!(
                "{} is missing. Unpack or install iwannaread again, and keep its files together in one folder.",
                file.display()
            ));
            return ExitCode::FAILURE;
        }
    }
    if !win::loads(&onnx) {
        win::offer_runtime();
        return ExitCode::FAILURE;
    }
    let mut args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.is_empty() {
        args.push("run".into());
    }
    match Command::new(&app)
        .args(args)
        .envs(fonts::env_for(&dir, |v| std::env::var_os(v)))
        .spawn()
    {
        Ok(_) => ExitCode::SUCCESS,
        Err(e) => {
            win::say(&format!("iwannaread could not start: {e}"));
            ExitCode::FAILURE
        }
    }
}

#[cfg(windows)]
mod win {
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use std::ptr::null_mut;

    use windows_sys::Win32::System::LibraryLoader::{
        LOAD_WITH_ALTERED_SEARCH_PATH, LoadLibraryExW,
    };
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        IDYES, MB_ICONWARNING, MB_OK, MB_YESNO, MessageBoxW, SW_SHOWNORMAL,
    };

    /// Microsoft's permanent address of the newest x64 runtime.
    const RUNTIME: &str = "https://aka.ms/vc14/vc_redist.x64.exe";

    fn wide(s: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
        s.as_ref().encode_wide().chain([0]).collect()
    }

    fn ask(text: &str, buttons: u32) -> i32 {
        let (text, title) = (wide(text), wide("iwannaread"));
        // SAFETY: both strings end in a zero and outlive the call.
        unsafe {
            MessageBoxW(
                null_mut(),
                text.as_ptr(),
                title.as_ptr(),
                buttons | MB_ICONWARNING,
            )
        }
    }

    pub fn say(text: &str) {
        ask(text, MB_OK);
    }

    /// Whether Windows can load `dll` and everything it needs. Stays loaded:
    /// this process ends right after.
    pub fn loads(dll: &Path) -> bool {
        let dll = wide(dll);
        // SAFETY: a zero-terminated full path to a DLL of this package.
        unsafe {
            !LoadLibraryExW(dll.as_ptr(), null_mut(), LOAD_WITH_ALTERED_SEARCH_PATH).is_null()
        }
    }

    pub fn offer_runtime() {
        let text = "iwannaread needs Microsoft's Visual C++ runtime, and this PC has none or an old one.\n\n\
                    Open Microsoft's download now? Run it, then start iwannaread again.";
        if ask(text, MB_YESNO) == IDYES {
            let (open, url) = (wide("open"), wide(RUNTIME));
            // SAFETY: zero-terminated strings; the other pointers may be null.
            unsafe {
                ShellExecuteW(
                    null_mut(),
                    open.as_ptr(),
                    url.as_ptr(),
                    null_mut(),
                    null_mut(),
                    SW_SHOWNORMAL,
                );
            }
        }
    }
}

#[cfg(not(windows))]
fn main() -> std::process::ExitCode {
    eprintln!("iwannaread-start is a Windows program; here, start iwannaread itself");
    std::process::ExitCode::from(2)
}
