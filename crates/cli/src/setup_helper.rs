//! What the Windows setup program and its uninstaller need and NSIS does badly
//! (packaging/windows/iwannaread.nsi runs it; it is never installed):
//!
//! ```text
//! running DIR           exit 1 when a program of the folder DIR runs, 0 when none does
//! close DIR [--force]   ask them to quit, wait, with --force end them; exit 1 when one still runs
//! path-add DIR          add DIR to the user's PATH
//! path-remove DIR       take it out again
//! vc-runtime            exit 1 when Microsoft's Visual C++ runtime is missing or too old
//! remove-data           the user's settings, history, models, engine and saved keys
//! ```
//!
//! Exit 2 is a failure or a wrong command, with a sentence on standard error.
//! PATH is edited here because an NSIS string ends at 1,024 characters: a long
//! PATH read there and written back would be cut.

/// The user's PATH with `dir` at its end, or `None` when it is there already.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
fn path_with(path: &str, dir: &str) -> Option<String> {
    if path.split(';').any(|e| same_dir(e, dir)) {
        return None;
    }
    Some(if path.is_empty() {
        dir.to_owned()
    } else {
        // Always with a `;`, also after a trailing one: taking the entry out
        // again then gives back exactly what was there.
        format!("{path};{dir}")
    })
}

/// The user's PATH without `dir`, or `None` when it is not there.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
fn path_without(path: &str, dir: &str) -> Option<String> {
    let kept: Vec<&str> = path.split(';').filter(|e| !same_dir(e, dir)).collect();
    (kept.len() != path.split(';').count()).then(|| kept.join(";"))
}

fn same_dir(entry: &str, dir: &str) -> bool {
    let plain = |s: &str| {
        s.trim()
            .trim_matches('"')
            .trim_end_matches(['\\', '/'])
            .to_lowercase()
    };
    !entry.trim().is_empty() && plain(entry) == plain(dir)
}

/// `14.44.35211.0` from the two halves of a file version, for comparing.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
fn at_least(high: u32, wanted: (u32, u32)) -> bool {
    (high >> 16, high & 0xffff) >= wanted
}

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let done = match args.as_slice() {
        ["running", dir] => win::running(dir).map(|p| p.is_empty()),
        ["close", dir] => win::close(dir, false),
        ["close", dir, "--force"] => win::close(dir, true),
        ["path-add", dir] => win::edit_path(|p| path_with(p, dir)).map(|()| true),
        ["path-remove", dir] => win::edit_path(|p| path_without(p, dir)).map(|()| true),
        ["vc-runtime"] => Ok(win::vc_runtime()),
        ["remove-data"] => win::remove_data().map(|()| true),
        _ => Err(
            "usage: running|close DIR [--force], path-add|path-remove DIR, vc-runtime, remove-data"
                .into(),
        ),
    };
    match done {
        Ok(true) => std::process::ExitCode::SUCCESS,
        Ok(false) => std::process::ExitCode::from(1),
        Err(e) => {
            eprintln!("{e}");
            std::process::ExitCode::from(2)
        }
    }
}

#[cfg(windows)]
mod win {
    use std::io::ErrorKind;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::os::windows::process::CommandExt;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};
    use std::ptr::{null, null_mut};
    use std::time::{Duration, Instant};

    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, HANDLE, INVALID_HANDLE_VALUE,
        WAIT_OBJECT_0,
    };
    use windows_sys::Win32::Security::Credentials::{
        CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredEnumerateW, CredFree,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileVersionInfoSizeW, GetFileVersionInfoW, VS_FIXEDFILEINFO, VerQueryValueW,
    };
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_EXPAND_SZ, REG_SZ,
        RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    };
    use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
        QueryFullProcessImageNameW, TerminateProcess, WaitForSingleObject,
    };

    /// The programs of an iwannaread folder.
    const PROGRAMS: [&str; 3] = ["iwannaread.exe", "iwannaread.com", "iwannaread-start.exe"];

    /// What Microsoft's ONNX Runtime build needs: the runtime of the tools it
    /// was linked with (its PE header says 14.44) or a newer one.
    const RUNTIME: (u32, u32) = (14, 44);
    const RUNTIME_DLLS: [&str; 4] = [
        "vcruntime140.dll",
        "vcruntime140_1.dll",
        "msvcp140.dll",
        "msvcp140_1.dll",
    ];

    fn wide(s: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
        s.as_ref().encode_wide().chain([0]).collect()
    }

    /// A process handle that closes itself.
    pub struct Process(HANDLE);

    impl Drop for Process {
        fn drop(&mut self) {
            // SAFETY: the handle came from OpenProcess and is closed once.
            unsafe { CloseHandle(self.0) };
        }
    }

    impl Process {
        fn ended_within(&self, time: Duration) -> bool {
            let ms = u32::try_from(time.as_millis()).unwrap_or(u32::MAX - 1);
            // SAFETY: a live handle with the synchronize right.
            unsafe { WaitForSingleObject(self.0, ms) == WAIT_OBJECT_0 }
        }
    }

    /// The running programs whose file is in `dir` (this user's: another
    /// user's processes do not open).
    pub fn running(dir: &str) -> Result<Vec<Process>, String> {
        let Ok(dir) = std::fs::canonicalize(dir) else {
            return Ok(Vec::new()); // no such folder, so nothing runs from it
        };
        let mut found = Vec::new();
        // SAFETY: plain Win32 calls; the entry's size is set as documented and
        // every handle is closed (the snapshot here, processes by `Process`).
        unsafe {
            let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snapshot == INVALID_HANDLE_VALUE {
                return Err(format!(
                    "cannot list the running programs: {}",
                    last_error()
                ));
            }
            let mut e: PROCESSENTRY32W = std::mem::zeroed();
            e.dwSize = size_of::<PROCESSENTRY32W>() as u32;
            let mut more = Process32FirstW(snapshot, &mut e);
            while more != 0 {
                let len = e.szExeFile.iter().position(|c| *c == 0).unwrap_or(0);
                let name = String::from_utf16_lossy(&e.szExeFile[..len]);
                if PROGRAMS.iter().any(|p| p.eq_ignore_ascii_case(&name)) {
                    let h = OpenProcess(
                        PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE | PROCESS_TERMINATE,
                        0,
                        e.th32ProcessID,
                    );
                    if !h.is_null() {
                        let p = Process(h);
                        if image(&p)
                            .and_then(|i| i.parent().map(Path::to_path_buf))
                            .as_ref()
                            == Some(&dir)
                        {
                            found.push(p);
                        }
                    }
                }
                more = Process32NextW(snapshot, &mut e);
            }
            CloseHandle(snapshot);
        }
        Ok(found)
    }

    fn image(p: &Process) -> Option<PathBuf> {
        let mut buf = vec![0u16; 32_768];
        let mut len = buf.len() as u32;
        // SAFETY: the buffer is as long as `len` says.
        if unsafe { QueryFullProcessImageNameW(p.0, 0, buf.as_mut_ptr(), &mut len) } == 0 {
            return None;
        }
        std::fs::canonicalize(std::ffi::OsString::from_wide(&buf[..len as usize])).ok()
    }

    /// Asks the app in `dir` to quit, as its own Quit button does, and waits.
    /// `force` ends what is left (a hung app, a first-run download).
    pub fn close(dir: &str, force: bool) -> Result<bool, String> {
        if running(dir)?.is_empty() {
            return Ok(true);
        }
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        if let Ok(mut ctl) = Command::new(Path::new(dir).join("iwannaread.exe"))
            .args(["ctl", "quit"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
        {
            let until = Instant::now() + Duration::from_secs(5);
            while Instant::now() < until && matches!(ctl.try_wait(), Ok(None)) {
                std::thread::sleep(Duration::from_millis(50));
            }
            let _ = ctl.kill();
            let _ = ctl.wait();
        }
        let until = Instant::now() + Duration::from_secs(10);
        for p in running(dir)? {
            p.ended_within(until.saturating_duration_since(Instant::now()));
        }
        let left = running(dir)?;
        if force {
            for p in &left {
                // SAFETY: a live handle with the terminate right.
                unsafe { TerminateProcess(p.0, 1) };
                p.ended_within(Duration::from_secs(5));
            }
            return Ok(running(dir)?.is_empty());
        }
        Ok(left.is_empty())
    }

    struct Key(HKEY);

    impl Drop for Key {
        fn drop(&mut self) {
            // SAFETY: opened by RegOpenKeyExW and closed once.
            unsafe { RegCloseKey(self.0) };
        }
    }

    /// Changes the user's PATH (`HKCU\Environment`), keeping the value's type
    /// and every other entry as they are. `None` from `change` leaves it. An
    /// unreadable value is an error and is never written over.
    pub fn edit_path(change: impl Fn(&str) -> Option<String>) -> Result<(), String> {
        let failed = |what: &str, code: u32| {
            format!(
                "cannot {what} your PATH: {}",
                std::io::Error::from_raw_os_error(code as i32)
            )
        };
        let name = wide("Path");
        // SAFETY: zero-terminated names, buffers as long as their sizes say,
        // and a key that `Key` closes.
        unsafe {
            let mut key: HKEY = null_mut();
            let rc = RegOpenKeyExW(
                HKEY_CURRENT_USER,
                wide("Environment").as_ptr(),
                0,
                KEY_QUERY_VALUE | KEY_SET_VALUE,
                &mut key,
            );
            if rc != ERROR_SUCCESS {
                return Err(failed("open", rc));
            }
            let key = Key(key);
            let (mut kind, mut bytes) = (REG_EXPAND_SZ, 0u32);
            let rc = RegQueryValueExW(
                key.0,
                name.as_ptr(),
                null(),
                &mut kind,
                null_mut(),
                &mut bytes,
            );
            let old = if rc == ERROR_FILE_NOT_FOUND {
                kind = REG_EXPAND_SZ;
                String::new()
            } else if rc != ERROR_SUCCESS {
                return Err(failed("read", rc));
            } else {
                if kind != REG_SZ && kind != REG_EXPAND_SZ {
                    return Err("your PATH is not stored as text, so it was left alone".into());
                }
                let mut buf = vec![0u16; (bytes as usize).div_ceil(2)];
                let rc = RegQueryValueExW(
                    key.0,
                    name.as_ptr(),
                    null(),
                    &mut kind,
                    buf.as_mut_ptr().cast(),
                    &mut bytes,
                );
                if rc != ERROR_SUCCESS {
                    return Err(failed("read", rc));
                }
                let len = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
                String::from_utf16(&buf[..len])
                    .map_err(|_| "your PATH is not valid text, so it was left alone".to_string())?
            };
            let Some(new) = change(&old) else {
                return Ok(());
            };
            let rc = if new.is_empty() {
                RegDeleteValueW(key.0, name.as_ptr())
            } else {
                let data = wide(&new);
                RegSetValueExW(
                    key.0,
                    name.as_ptr(),
                    0,
                    kind,
                    data.as_ptr().cast(),
                    (data.len() * 2) as u32,
                )
            };
            if rc == ERROR_SUCCESS {
                Ok(())
            } else {
                Err(failed("change", rc))
            }
        }
    }

    /// Whether Windows' own folder has the runtime, new enough.
    pub fn vc_runtime() -> bool {
        let mut buf = [0u16; 260];
        // SAFETY: the buffer is as long as the size given.
        let len = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
        let system = PathBuf::from(std::ffi::OsString::from_wide(&buf[..len.min(buf.len())]));
        RUNTIME_DLLS.iter().all(|dll| {
            file_version(&system.join(dll)).is_some_and(|high| super::at_least(high, RUNTIME))
        })
    }

    /// The high half (major, minor) of a file's version.
    fn file_version(file: &Path) -> Option<u32> {
        let file = wide(file);
        // SAFETY: the buffer is as long as Windows asked for, and the block it
        // points into is read while the buffer lives.
        unsafe {
            let size = GetFileVersionInfoSizeW(file.as_ptr(), null_mut());
            if size == 0 {
                return None;
            }
            let mut data = vec![0u8; size as usize];
            let (mut block, mut len) = (null_mut(), 0u32);
            if GetFileVersionInfoW(file.as_ptr(), 0, size, data.as_mut_ptr().cast()) == 0
                || VerQueryValueW(
                    data.as_ptr().cast(),
                    wide("\\").as_ptr(),
                    &mut block,
                    &mut len,
                ) == 0
                || (len as usize) < size_of::<VS_FIXEDFILEINFO>()
            {
                return None;
            }
            Some(
                block
                    .cast::<VS_FIXEDFILEINFO>()
                    .read_unaligned()
                    .dwFileVersionMS,
            )
        }
    }

    /// The folders `iwr_store::paths` and `iwr_models` name, and the keys
    /// `iwr_store::secrets` saved. A link to another disk is removed, not followed.
    pub fn remove_data() -> Result<(), String> {
        let mut failed = Vec::new();
        for var in ["APPDATA", "LOCALAPPDATA"] {
            let Some(base) = std::env::var_os(var).filter(|v| !v.is_empty()) else {
                continue;
            };
            let dir = PathBuf::from(base).join("iwannaread");
            if let Err(e) = std::fs::remove_dir_all(&dir)
                && e.kind() != ErrorKind::NotFound
            {
                failed.push(format!("{}: {e}", dir.display()));
            }
        }
        remove_keys();
        if failed.is_empty() {
            Ok(())
        } else {
            Err(failed.join("\n"))
        }
    }

    /// Credential Manager's generic entries named `<provider>.iwannaread`, the
    /// name the app's keyring store gives them.
    fn remove_keys() {
        // SAFETY: the list is `count` pointers Windows allocated; names are
        // zero-terminated and are read before CredFree.
        unsafe {
            let (mut count, mut list) = (0u32, null_mut::<*mut CREDENTIALW>());
            if CredEnumerateW(null(), 0, &mut count, &mut list) == 0 {
                return; // none, or no vault in this session
            }
            for i in 0..count as usize {
                let c = &**list.add(i);
                if c.Type == CRED_TYPE_GENERIC
                    && text(c.TargetName) == format!("{}.iwannaread", text(c.UserName))
                {
                    CredDeleteW(c.TargetName, CRED_TYPE_GENERIC, 0);
                }
            }
            CredFree(list.cast());
        }
    }

    /// # Safety
    /// `p` is null or a zero-terminated string.
    unsafe fn text(p: *const u16) -> String {
        if p.is_null() {
            return String::new();
        }
        // SAFETY: the caller's promise; the slice ends before the zero.
        unsafe {
            let len = (0..).take_while(|i| *p.add(*i) != 0).count();
            String::from_utf16_lossy(std::slice::from_raw_parts(p, len))
        }
    }

    fn last_error() -> std::io::Error {
        std::io::Error::last_os_error()
    }
}

#[cfg(not(windows))]
fn main() -> std::process::ExitCode {
    eprintln!("iwannaread-setup-helper is part of the Windows setup program");
    std::process::ExitCode::from(2)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIR: &str = r"C:\Users\x\AppData\Local\Programs\iwannaread";

    #[test]
    fn adding_and_removing_gives_back_the_path_that_was_there() {
        for before in [r"C:\a;%USERPROFILE%\bin", r"C:\a;", r";;C:\a b", "x"] {
            let with = path_with(before, DIR).unwrap_or_default();
            assert!(with.ends_with(DIR), "{with}");
            assert_eq!(path_without(&with, DIR).as_deref(), Some(before));
        }
        assert_eq!(path_with("", DIR).as_deref(), Some(DIR));
        assert_eq!(path_without(DIR, DIR).as_deref(), Some(""));
    }

    #[test]
    fn a_long_path_is_not_cut() {
        let before = vec![r"C:\some\folder"; 1000].join(";");
        let with = path_with(&before, DIR).unwrap_or_default();
        assert_eq!(with.len(), before.len() + 1 + DIR.len());
        assert_eq!(path_without(&with, DIR), Some(before));
    }

    #[test]
    fn the_same_folder_written_another_way_is_recognised() {
        let other = format!(r#"C:\a;"{}\";C:\b"#, DIR.to_uppercase());
        assert_eq!(path_with(&other, DIR), None);
        assert_eq!(path_without(&other, DIR).as_deref(), Some(r"C:\a;C:\b"));
        // A folder that only starts the same is another folder.
        assert_eq!(path_without(&format!(r"{DIR}\x;{DIR}2"), DIR), None);
    }

    #[test]
    fn runtime_versions_compare_by_major_then_minor() {
        let v = |a: u32, b: u32| a << 16 | b;
        assert!(at_least(v(14, 44), (14, 44)));
        assert!(at_least(v(14, 52), (14, 44)));
        assert!(!at_least(v(14, 38), (14, 44)));
        assert!(!at_least(v(12, 99), (14, 44)));
    }
}
