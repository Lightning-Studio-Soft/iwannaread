//! The Windows build and whether it is Wine, for what the Win32 backend can
//! promise before it opens a window ([`crate::Win32`]'s capture exclusion).

use std::sync::OnceLock;

use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::SystemInformation::OSVERSIONINFOW;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Version {
    pub major: u32,
    pub build: u32,
    /// ntdll exports `wine_get_version`.
    pub wine: bool,
}

/// This system's version, read once. `None` if ntdll cannot be asked.
pub fn current() -> Option<Version> {
    static VERSION: OnceLock<Option<Version>> = OnceLock::new();
    *VERSION.get_or_init(read)
}

fn read() -> Option<Version> {
    let name: Vec<u16> = "ntdll.dll\0".encode_utf16().collect();
    // SAFETY: ntdll is loaded in every process; the name is NUL-terminated.
    let ntdll = unsafe { GetModuleHandleW(name.as_ptr()) };
    if ntdll.is_null() {
        return None;
    }
    // SAFETY: NUL-terminated names of ntdll exports.
    let (rtl, wine) = unsafe {
        (
            GetProcAddress(ntdll, c"RtlGetVersion".as_ptr().cast())?,
            GetProcAddress(ntdll, c"wine_get_version".as_ptr().cast()).is_some(),
        )
    };
    // SAFETY: RtlGetVersion's documented signature; unlike GetVersionExW it
    // reports the real version without a compatibility manifest.
    let rtl: unsafe extern "system" fn(*mut OSVERSIONINFOW) -> i32 =
        unsafe { std::mem::transmute(rtl) };
    // SAFETY: plain old data.
    let mut info: OSVERSIONINFOW = unsafe { std::mem::zeroed() };
    info.dwOSVersionInfoSize = std::mem::size_of::<OSVERSIONINFOW>() as u32;
    // SAFETY: a sized struct RtlGetVersion fills in.
    if unsafe { rtl(&mut info) } != 0 {
        return None;
    }
    Some(Version {
        major: info.dwMajorVersion,
        build: info.dwBuildNumber,
        wine,
    })
}
