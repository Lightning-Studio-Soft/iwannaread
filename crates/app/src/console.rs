//! Windows: the exe is a GUI program (`windows_subsystem = "windows"` in
//! main.rs), so a start from Explorer, the Start menu or the tray opens no
//! console window. Started from cmd or PowerShell, it writes to that console:
//! `attach_parent` joins the parent's console and points stdout and stderr at
//! it, unless they already go to a pipe or a file (`probe > out.json`).

use windows_sys::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows_sys::Win32::System::Console::{
    ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE, STD_HANDLE,
    STD_OUTPUT_HANDLE, SetStdHandle,
};

fn usable(h: HANDLE) -> bool {
    !h.is_null() && h != INVALID_HANDLE_VALUE
}

/// Join the console of the process that started this one, if it has one
/// (cmd, PowerShell, Windows Terminal). From Explorer there is none, and
/// nothing changes: output goes nowhere, as for any GUI program.
pub fn attach_parent() {
    let ids: [STD_HANDLE; 2] = [STD_OUTPUT_HANDLE, STD_ERROR_HANDLE];
    // SAFETY: GetStdHandle and SetStdHandle take no pointers; the handles
    // are this process's own.
    let before = ids.map(|id| unsafe { GetStdHandle(id) });
    // SAFETY: no pointers; fails harmlessly when the parent has no console.
    if unsafe { AttachConsole(ATTACH_PARENT_PROCESS) } == 0 {
        return;
    }
    let mut console: Option<HANDLE> = None;
    for (id, old) in ids.into_iter().zip(before) {
        if usable(old) {
            // Redirected to a pipe or a file: keep it there.
            // SAFETY: as above.
            unsafe { SetStdHandle(id, old) };
            continue;
        }
        // SAFETY: as above.
        if usable(unsafe { GetStdHandle(id) }) {
            continue;
        }
        let h = *console.get_or_insert_with(open_conout);
        if usable(h) {
            // SAFETY: as above; the handle stays open for the process's life.
            unsafe { SetStdHandle(id, h) };
        }
    }
}

/// The attached console's screen buffer.
fn open_conout() -> HANDLE {
    let name: Vec<u16> = "CONOUT$\0".encode_utf16().collect();
    // SAFETY: `name` is a NUL-terminated UTF-16 string that outlives the
    // call; the other pointers are null, which CreateFileW allows.
    unsafe {
        CreateFileW(
            name.as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            std::ptr::null_mut(),
        )
    }
}
