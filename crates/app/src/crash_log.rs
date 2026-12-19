//! Windows, test runs only: with `IWR_CRASH_LOG=FILE`, a vectored exception
//! handler writes each fatal-looking exception (access violation, illegal
//! instruction, heap corruption, ...) to FILE: its code, the faulting address
//! as module+offset, the thread, the raw return addresses as module+offset and
//! a symbolised `Backtrace` (with a PDB next to the exe's build). It returns
//! EXCEPTION_CONTINUE_SEARCH, so nothing changes in how the exception is
//! handled: a first-chance exception a driver handles itself is logged too,
//! and the last one before the process dies is the crash. Needs no debugger,
//! no registry key and nothing installed (agent-notes/machines.md "Crash
//! stacks without a debugger").

use std::fs::File;
use std::io::Write as _;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use windows_sys::Win32::Foundation::HMODULE;
use windows_sys::Win32::System::Diagnostics::Debug::{
    AddVectoredExceptionHandler, EXCEPTION_POINTERS, RtlCaptureStackBackTrace,
};
use windows_sys::Win32::System::LibraryLoader::{
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
    GetModuleFileNameW, GetModuleHandleExW,
};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;

static LOG: OnceLock<File> = OnceLock::new();
static BUSY: AtomicBool = AtomicBool::new(false);
static WRITTEN: AtomicU32 = AtomicU32::new(0);
/// Enough to see the crash after a few handled first-chance exceptions.
const MAX_RECORDS: u32 = 32;

/// The exception codes worth a record: the ones that end a process when
/// nobody handles them. Breakpoints, C++ throws, debugger messages and the
/// like are left out.
fn fatal_looking(code: u32) -> Option<&'static str> {
    Some(match code {
        0xC000_0005 => "access violation",
        0xC000_001D => "illegal instruction",
        0xC000_0096 => "privileged instruction",
        0xC000_0094 => "integer divide by zero",
        0xC000_00FD => "stack overflow",
        0xC000_0374 => "heap corruption",
        0xC000_0409 => "stack buffer overrun",
        0xC000_0006 => "in-page error",
        0xC000_008C => "array bounds exceeded",
        0xC000_0025 => "non-continuable exception",
        0xC000_0026 => "invalid disposition",
        _ => return None,
    })
}

/// Installs the handler when `IWR_CRASH_LOG` names a file. Call once, early.
pub fn install() {
    let Some(path) = std::env::var_os("IWR_CRASH_LOG") else {
        return;
    };
    let Ok(file) = File::options().create(true).append(true).open(&path) else {
        return;
    };
    // One write per line: every iwannaread process of a run (ctl ones too)
    // appends to the same file, and separate writes interleave.
    let line = format!(
        "== pid {} started {:?}\n",
        std::process::id(),
        std::env::args().collect::<Vec<_>>()
    );
    let mut f = &file;
    let _ = f.write_all(line.as_bytes());
    if LOG.set(file).is_err() {
        return;
    }
    // SAFETY: `handler` matches PVECTORED_EXCEPTION_HANDLER and lives for the
    // whole process; the handle it returns is never removed.
    unsafe { AddVectoredExceptionHandler(1, Some(handler)) };
}

/// The module holding `addr` and the offset in it, as "name+0x1234".
fn module_offset(addr: usize) -> String {
    let mut module: HMODULE = std::ptr::null_mut();
    // SAFETY: FROM_ADDRESS reads `addr` as an address, not a string; the
    // module's reference count is left unchanged.
    let ok = unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            addr as *const u16,
            &mut module,
        )
    };
    if ok == 0 || module.is_null() {
        return format!("{addr:#x} (no module)");
    }
    let mut buf = [0u16; 520];
    // SAFETY: the buffer's length is passed with it.
    let n = unsafe { GetModuleFileNameW(module, buf.as_mut_ptr(), buf.len() as u32) } as usize;
    let full = String::from_utf16_lossy(&buf[..n.min(buf.len())]);
    let name = full.rsplit(['\\', '/']).next().unwrap_or(&full).to_owned();
    format!("{name}+{:#x}", addr - module as usize)
}

unsafe extern "system" fn handler(info: *mut EXCEPTION_POINTERS) -> i32 {
    const CONTINUE_SEARCH: i32 = 0;
    // SAFETY: Windows passes valid exception pointers to a vectored handler.
    let Some(rec) = (unsafe { info.as_ref() }).and_then(|i| unsafe { i.ExceptionRecord.as_ref() })
    else {
        return CONTINUE_SEARCH;
    };
    let code = rec.ExceptionCode as u32;
    let Some(what) = fatal_looking(code) else {
        return CONTINUE_SEARCH;
    };
    let Some(mut f) = LOG.get() else {
        return CONTINUE_SEARCH;
    };
    // One record at a time; an exception inside this handler is not logged.
    if BUSY.swap(true, Ordering::Acquire) {
        return CONTINUE_SEARCH;
    }
    if WRITTEN.fetch_add(1, Ordering::Relaxed) < MAX_RECORDS {
        let addr = rec.ExceptionAddress as usize;
        let access = if code == 0xC000_0005 && rec.NumberParameters >= 2 {
            let kind = match rec.ExceptionInformation[0] {
                0 => "read",
                1 => "write",
                8 => "execute",
                _ => "access",
            };
            format!(" ({kind} of {:#x})", rec.ExceptionInformation[1])
        } else {
            String::new()
        };
        // SAFETY: no arguments.
        let tid = unsafe { GetCurrentThreadId() };
        let thread = std::thread::current();
        let head = format!(
            "== exception {code:#010x} {what}{access} at {} (flags {:#x}) on thread {tid} {:?}\n",
            module_offset(addr),
            rec.ExceptionFlags,
            thread.name().unwrap_or("(unnamed)"),
        );
        let _ = f.write_all(head.as_bytes());
        let _ = f.flush();
        let mut frames = [std::ptr::null_mut::<core::ffi::c_void>(); 62];
        // SAFETY: the buffer's length is passed with it.
        let n = unsafe {
            RtlCaptureStackBackTrace(
                0,
                frames.len() as u32,
                frames.as_mut_ptr(),
                std::ptr::null_mut(),
            )
        } as usize;
        let mut raw = String::new();
        for (i, ip) in frames[..n.min(frames.len())].iter().enumerate() {
            raw += &format!("  raw {i:2}: {}\n", module_offset(*ip as usize));
        }
        let _ = f.write_all(raw.as_bytes());
        let _ = f.flush();
        let bt = format!("{}\n", std::backtrace::Backtrace::force_capture());
        let _ = f.write_all(bt.as_bytes());
        let _ = f.flush();
    }
    BUSY.store(false, Ordering::Release);
    CONTINUE_SEARCH
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    #[test]
    fn fatal_codes_are_named_and_others_are_not() {
        assert_eq!(super::fatal_looking(0xC000_0005), Some("access violation"));
        assert_eq!(super::fatal_looking(0x8000_0003), None); // breakpoint
        assert_eq!(super::fatal_looking(0xE06D_7363), None); // a C++ throw
    }

    #[test]
    fn an_address_in_this_exe_maps_to_its_module() {
        let here = super::module_offset as *const () as usize;
        let s = super::module_offset(here);
        assert!(s.contains(".exe+0x"), "{s}");
    }
}
