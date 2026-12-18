//! Frame timestamps on one clock: the platform's system-wide monotonic clock
//! ([`monotonic_now`]): `CLOCK_MONOTONIC` on Linux, `QueryPerformanceCounter`
//! on Windows (the clock Windows.Graphics.Capture stamps frames with),
//! `CLOCK_UPTIME_RAW` on macOS (`mach_absolute_time`, ScreenCaptureKit's),
//! and a process-local `Instant` elsewhere.
//!
//! Compositors report presentation times on the monotonic clock, as the
//! protocols say, except when they don't: cosmic-comp 1.9.0 sends
//! `CLOCK_REALTIME` on ext-image-copy-capture frames that carry no damage
//! (`src/wayland/handlers/image_copy_capture/render.rs:132-140`, found in the
//! Phase 0 capture spike). [`normalise`] recognises the clock by its value and
//! converts, so callers can always subtract timestamps.

use std::time::Duration;

/// `CLOCK_MONOTONIC` now. Comparable with compositor presentation times and
/// with other processes' monotonic readings (unlike `std::time::Instant`).
#[cfg(target_os = "linux")]
pub fn monotonic_now() -> Duration {
    let t = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic);
    Duration::new(
        t.tv_sec.max(0) as u64,
        t.tv_nsec.clamp(0, 999_999_999) as u32,
    )
}

/// Windows: `QueryPerformanceCounter`, the clock Windows.Graphics.Capture stamps
/// frames with (system-wide, so comparable with them).
#[cfg(windows)]
pub fn monotonic_now() -> Duration {
    Duration::from_nanos(qpc_nanos())
}

/// A raw `QueryPerformanceCounter` reading (DXGI's `LastPresentTime`) as a
/// duration on [`monotonic_now`]'s clock; `None` for 0 (no present yet).
#[cfg(windows)]
pub(crate) fn qpc_ticks(count: i64) -> Option<Duration> {
    use windows_sys::Win32::System::Performance::QueryPerformanceFrequency;
    let mut freq = 0i64;
    // SAFETY: a valid out-pointer; cannot fail on Windows XP and later.
    unsafe { QueryPerformanceFrequency(&mut freq) };
    (count > 0).then(|| Duration::from_nanos(qpc_to_nanos(count, freq)))
}

/// `QueryPerformanceCounter` in nanoseconds.
#[cfg(windows)]
fn qpc_nanos() -> u64 {
    use windows_sys::Win32::System::Performance::{
        QueryPerformanceCounter, QueryPerformanceFrequency,
    };
    let (mut count, mut freq) = (0i64, 0i64);
    // SAFETY: valid out-pointers; both calls cannot fail on Windows XP and later.
    unsafe {
        QueryPerformanceCounter(&mut count);
        QueryPerformanceFrequency(&mut freq);
    }
    qpc_to_nanos(count, freq)
}

/// A counter reading in nanoseconds, without overflowing for any real uptime.
#[cfg_attr(not(windows), allow(dead_code))]
fn qpc_to_nanos(count: i64, freq: i64) -> u64 {
    if count <= 0 || freq <= 0 {
        return 0;
    }
    let ns = u128::from(count.unsigned_abs()) * 1_000_000_000 / u128::from(freq.unsigned_abs());
    u64::try_from(ns).unwrap_or(u64::MAX)
}

/// macOS: `CLOCK_UPTIME_RAW`, which is `mach_absolute_time` in nanoseconds:
/// the host time clock ScreenCaptureKit stamps frames with (system-wide, and
/// like Linux's monotonic clock it stops while the Mac sleeps).
#[cfg(target_os = "macos")]
pub fn monotonic_now() -> Duration {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: a valid out-pointer and a clock id macOS 10.12 and later know.
    if unsafe { libc::clock_gettime(libc::CLOCK_UPTIME_RAW, &mut ts) } != 0 {
        return Duration::ZERO;
    }
    Duration::new(
        ts.tv_sec.max(0) as u64,
        ts.tv_nsec.clamp(0, 999_999_999) as u32,
    )
}

/// Other platforms: time since the first call (monotonic, process-local).
#[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
pub fn monotonic_now() -> Duration {
    use std::sync::OnceLock;
    use std::time::Instant;
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed()
}

/// `CLOCK_REALTIME` now (wall clock, Unix epoch).
pub fn realtime_now() -> Duration {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
}

/// Which clock a raw timestamp turned out to be on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ClockSource {
    /// Already `CLOCK_MONOTONIC`.
    Monotonic,
    /// `CLOCK_REALTIME`, converted to monotonic.
    Realtime,
    /// Neither (or no timestamp): replaced by the arrival time.
    Arrival,
}

/// How far in the past a presentation time may lie and still be believed.
const PAST_SLACK: Duration = Duration::from_secs(600);
/// How far in the future (clock skew between reading `now` and the event).
const FUTURE_SLACK: Duration = Duration::from_secs(1);

fn plausible(raw: Duration, now: Duration) -> bool {
    raw <= now + FUTURE_SLACK && raw + PAST_SLACK >= now
}

/// Map a raw presentation time to `CLOCK_MONOTONIC`, given readings of both
/// clocks taken when the frame arrived. Monotonic and realtime values are
/// decades apart on any real system (boot time versus 1970), so the value
/// alone tells them apart.
pub fn normalise(
    raw: Option<Duration>,
    mono_now: Duration,
    real_now: Duration,
) -> (Duration, ClockSource) {
    let Some(raw) = raw else {
        return (mono_now, ClockSource::Arrival);
    };
    if plausible(raw, mono_now) {
        return (raw.min(mono_now), ClockSource::Monotonic);
    }
    if plausible(raw, real_now) {
        // monotonic = realtime - (realtime_now - monotonic_now)
        let offset = real_now.saturating_sub(mono_now);
        return (
            raw.saturating_sub(offset).min(mono_now),
            ClockSource::Realtime,
        );
    }
    (mono_now, ClockSource::Arrival)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Values from the spike's COSMIC log: damaged frames about 95 431 s
    // (monotonic, uptime), undamaged frames about 1 791 499 432 s (realtime).
    const MONO_NOW: Duration = Duration::from_millis(95_431_500);
    const REAL_NOW: Duration = Duration::from_millis(1_791_499_432_500);

    #[test]
    fn monotonic_passes_through() {
        let raw = Duration::from_millis(95_431_480);
        assert_eq!(
            normalise(Some(raw), MONO_NOW, REAL_NOW),
            (raw, ClockSource::Monotonic)
        );
    }

    #[test]
    fn cosmic_realtime_is_converted() {
        // Presented 30 ms before arrival, but stamped with the wall clock.
        let raw = REAL_NOW - Duration::from_millis(30);
        let (t, src) = normalise(Some(raw), MONO_NOW, REAL_NOW);
        assert_eq!(src, ClockSource::Realtime);
        assert_eq!(t, MONO_NOW - Duration::from_millis(30));
    }

    #[test]
    fn garbage_and_missing_become_arrival() {
        assert_eq!(
            normalise(Some(Duration::from_secs(5)), MONO_NOW, REAL_NOW),
            (MONO_NOW, ClockSource::Arrival)
        );
        assert_eq!(
            normalise(None, MONO_NOW, REAL_NOW),
            (MONO_NOW, ClockSource::Arrival)
        );
    }

    #[test]
    fn never_in_the_future() {
        let raw = MONO_NOW + Duration::from_millis(400);
        assert_eq!(normalise(Some(raw), MONO_NOW, REAL_NOW).0, MONO_NOW);
    }

    #[test]
    fn qpc_ticks_convert_to_nanoseconds() {
        // A 10 MHz counter (the usual Windows rate): 1 s is 10 000 000 ticks.
        assert_eq!(qpc_to_nanos(10_000_000, 10_000_000), 1_000_000_000);
        // 30 days of uptime at 10 MHz must not overflow the intermediate product.
        let ticks = 30 * 86_400 * 10_000_000_i64;
        assert_eq!(qpc_to_nanos(ticks, 10_000_000), 30 * 86_400 * 1_000_000_000);
        assert_eq!(qpc_to_nanos(5, 0), 0);
        assert_eq!(qpc_to_nanos(-1, 10_000_000), 0);
    }

    #[test]
    fn live_clocks_are_far_apart() {
        // The heuristic needs monotonic (uptime) and realtime (epoch) to be
        // more than PAST_SLACK apart, which holds on every real system.
        assert!(realtime_now() > monotonic_now() + PAST_SLACK);
    }
}
