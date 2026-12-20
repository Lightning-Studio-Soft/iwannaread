//! `iwannaread.com`: the console companion of the Windows app.
//!
//! `iwannaread.exe` is a GUI program (`windows_subsystem = "windows"`), so a
//! start from Explorer, a shortcut or the tray opens no console. But an
//! interactive cmd or PowerShell does not wait for a GUI program and sets no
//! exit code for it. This console program is built as `iwannaread-cli.exe`
//! and shipped as `iwannaread.com` beside `iwannaread.exe`: when someone types
//! `iwannaread` at a prompt, cmd and PowerShell pick `.com` before `.exe`
//! (PATHEXT). It starts `iwannaread.exe` from its own folder with the same
//! arguments and the same standard handles, waits for it, and exits with its
//! exit code. The same pattern as Visual Studio's `devenv.com`. It also names the
//! fonts the Windows packages carry (fonts.rs), so a start from a prompt draws
//! with the same font as one from the Start menu.
//!
//! Ctrl+C and Ctrl+Break reach every program attached to the console, the
//! app too (it attaches to its parent's console, crates/app/src/console.rs):
//! the app reacts to them as it would alone, and this one goes on waiting so
//! the prompt comes back only when the app has ended, with its exit code.

#[cfg_attr(not(windows), allow(dead_code))]
mod fonts;

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// The GUI program this one starts.
const APP: &str = "iwannaread.exe";

/// Exit code when the app could not be started at all.
#[cfg(windows)]
const CANNOT_START: i32 = 1;

/// `iwannaread.exe` in the folder of `own` (this program's path). Refuses
/// when that is this program itself (someone renamed the launcher to
/// `iwannaread.exe`), which would start itself over and over.
fn target_beside(own: &Path) -> Result<PathBuf, String> {
    let dir = own
        .parent()
        .ok_or_else(|| format!("{} has no folder", own.display()))?;
    let own_name = own.file_name().and_then(OsStr::to_str).unwrap_or_default();
    if own_name.eq_ignore_ascii_case(APP) {
        return Err(format!(
            "{} is the console launcher; it should be named iwannaread.com, beside the app's {APP}",
            own.display()
        ));
    }
    Ok(dir.join(APP))
}

#[cfg(windows)]
fn main() {
    use std::process::{Command, exit};

    let own = match std::env::current_exe() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("iwannaread: cannot find this program's own path: {e}");
            exit(CANNOT_START);
        }
    };
    let app = match target_beside(&own) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("iwannaread: {e}");
            exit(CANNOT_START);
        }
    };
    // SAFETY: `wait_for_the_app` is a plain function with the signature
    // Windows expects, and it lives for the whole process.
    unsafe {
        windows_sys::Win32::System::Console::SetConsoleCtrlHandler(Some(wait_for_the_app), 1);
    }
    // Standard input, output and error are inherited (Command's default for
    // `status`), so a redirect or a pipe at the prompt reaches the app.
    match Command::new(&app)
        .args(std::env::args_os().skip(1))
        .envs(fonts::env_for(app.parent().unwrap_or(Path::new("")), |v| {
            std::env::var_os(v)
        }))
        .status()
    {
        // On Windows every exit has a code, a crash's NTSTATUS included.
        Ok(status) => exit(status.code().unwrap_or(CANNOT_START)),
        Err(e) => {
            eprintln!("iwannaread: cannot start {}: {e}", app.display());
            exit(CANNOT_START);
        }
    }
}

/// Ctrl+C and Ctrl+Break: handled (so this process does not end), because the
/// app got the same event and decides; closing the console or logging off
/// goes on to the default handler.
#[cfg(windows)]
unsafe extern "system" fn wait_for_the_app(ctrl: u32) -> windows_sys::core::BOOL {
    use windows_sys::Win32::System::Console::{CTRL_BREAK_EVENT, CTRL_C_EVENT};
    i32::from(ctrl == CTRL_C_EVENT || ctrl == CTRL_BREAK_EVENT)
}

#[cfg(not(windows))]
fn main() -> std::process::ExitCode {
    eprintln!(
        "iwannaread-cli is the Windows console launcher for the app ({APP}); elsewhere run iwannaread itself"
    );
    // Still name what it would start, so the logic is exercised everywhere.
    let _ = std::env::current_exe().map(|p| target_beside(&p));
    std::process::ExitCode::from(2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_app_is_the_exe_beside_the_launcher() {
        let own = Path::new("install").join("iwannaread.com");
        assert_eq!(
            target_beside(&own),
            Ok(Path::new("install").join("iwannaread.exe"))
        );
        // As built, before it is renamed.
        let built = Path::new("target").join("iwannaread-cli.exe");
        assert_eq!(
            target_beside(&built),
            Ok(Path::new("target").join("iwannaread.exe"))
        );
    }

    #[test]
    fn a_launcher_named_like_the_app_refuses_to_start_itself() {
        for name in ["iwannaread.exe", "IWANNAREAD.EXE"] {
            let own = Path::new("install").join(name);
            assert!(target_beside(&own).is_err(), "{name}");
        }
    }
}
