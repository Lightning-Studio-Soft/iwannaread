//! The one clock every latency measurement uses.
//!
//! [`monotonic_ns`] reads `CLOCK_MONOTONIC` through `clock_gettime(2)` and returns
//! nanoseconds. Debug events ([`crate::debug_events`]) and hooked-text arrival
//! times ([`crate::hooked`]) are stamped with it, so the L3 end-to-end test can
//! subtract timestamps taken in different processes:
//!
//! - **Linux:** `CLOCK_MONOTONIC` is system-wide, so the stimulus app, the
//!   translator and the test harness all read the same clock. It starts at an
//!   unspecified point (boot), never jumps when the wall clock is set, is slewed
//!   (not stepped) by NTP, and does not advance while the machine is suspended.
//!   Any process can produce comparable timestamps: C `clock_gettime(CLOCK_MONOTONIC)`,
//!   Python `time.monotonic_ns()`, Rust [`monotonic_ns`]. `std::time::Instant` uses
//!   the same clock on Linux but cannot be serialised, which is why this exists.
//! - **macOS:** `CLOCK_UPTIME_RAW` (`mach_absolute_time` in nanoseconds), also
//!   system-wide: the host time clock ScreenCaptureKit stamps frames with and
//!   Python's `time.monotonic_ns()` reads there; like Linux's, it stops while
//!   the machine sleeps.
//! - **Windows:** `QueryPerformanceCounter`, also system-wide (every process
//!   reads the same counter; Windows.Graphics.Capture stamps frames on it),
//!   converted to nanoseconds.

/// Name of the clock behind [`monotonic_ns`] on this platform, recorded next to
/// measurements so nobody compares timestamps from different clocks.
#[cfg(all(unix, not(target_os = "macos")))]
pub const CLOCK_NAME: &str = "CLOCK_MONOTONIC";
/// Name of the clock behind [`monotonic_ns`] on this platform, recorded next to
/// measurements so nobody compares timestamps from different clocks.
#[cfg(target_os = "macos")]
pub const CLOCK_NAME: &str = "CLOCK_UPTIME_RAW";
/// Name of the clock behind [`monotonic_ns`] on this platform, recorded next to
/// measurements so nobody compares timestamps from different clocks.
#[cfg(windows)]
pub const CLOCK_NAME: &str = "QueryPerformanceCounter";
/// Name of the clock behind [`monotonic_ns`] on this platform, recorded next to
/// measurements so nobody compares timestamps from different clocks.
#[cfg(not(any(unix, windows)))]
pub const CLOCK_NAME: &str = "process-relative";

/// Nanoseconds on [`CLOCK_NAME`]. Monotonic: never decreases within a boot.
#[cfg(all(unix, not(target_os = "macos")))]
pub fn monotonic_ns() -> u64 {
    let ts = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic);
    // Both fields are non-negative for CLOCK_MONOTONIC; u64 nanoseconds last 584 years.
    (ts.tv_sec as u64)
        .saturating_mul(1_000_000_000)
        .saturating_add(ts.tv_nsec as u64)
}

/// Nanoseconds on [`CLOCK_NAME`]. Monotonic: never decreases within a boot.
#[cfg(target_os = "macos")]
pub fn monotonic_ns() -> u64 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: a valid out-pointer and a clock id macOS 10.12 and later know.
    if unsafe { libc::clock_gettime(libc::CLOCK_UPTIME_RAW, &mut ts) } != 0 {
        return 0;
    }
    (ts.tv_sec.max(0) as u64)
        .saturating_mul(1_000_000_000)
        .saturating_add(ts.tv_nsec.max(0) as u64)
}

/// Nanoseconds on [`CLOCK_NAME`]. Monotonic: never decreases within a boot.
#[cfg(windows)]
pub fn monotonic_ns() -> u64 {
    use windows_sys::Win32::System::Performance::{
        QueryPerformanceCounter, QueryPerformanceFrequency,
    };
    let (mut count, mut freq) = (0i64, 0i64);
    // SAFETY: valid out-pointers; both calls cannot fail on Windows XP and later.
    unsafe {
        QueryPerformanceCounter(&mut count);
        QueryPerformanceFrequency(&mut freq);
    }
    if count <= 0 || freq <= 0 {
        return 0;
    }
    let ns = u128::from(count.unsigned_abs()) * 1_000_000_000 / u128::from(freq.unsigned_abs());
    u64::try_from(ns).unwrap_or(u64::MAX)
}

/// Nanoseconds on [`CLOCK_NAME`]. Monotonic: never decreases within a process.
#[cfg(not(any(unix, windows)))]
pub fn monotonic_ns() -> u64 {
    use std::sync::OnceLock;
    use std::time::Instant;
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    let epoch = *EPOCH.get_or_init(Instant::now);
    u64::try_from(epoch.elapsed().as_nanos()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn never_goes_backwards() {
        let mut last = monotonic_ns();
        for _ in 0..10_000 {
            let now = monotonic_ns();
            assert!(now >= last);
            last = now;
        }
    }

    #[test]
    fn advances_with_real_time() {
        let a = monotonic_ns();
        std::thread::sleep(std::time::Duration::from_millis(20));
        let b = monotonic_ns();
        assert!(b - a >= 19_000_000, "only {} ns passed", b - a);
        assert!(b - a < 2_000_000_000, "{} ns passed", b - a);
    }
}
