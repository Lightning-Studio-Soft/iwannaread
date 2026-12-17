//! Picking a capture format from what a device offers. Pure, so the rules
//! are tested against the format lists of real card families.
//!
//! The rules, in order:
//! 1. **Size:** the preferred size (1920×1080) when offered; else the
//!    largest size not bigger than it; else the smallest bigger one.
//! 2. **Rate:** per format, the fastest frame rate up to `max_fps`.
//! 3. **Format:** raw YCbCr (NV12, YUYV, UYVY: no decoding, no compression
//!    artefacts for OCR) when its best rate reaches `min_raw_fps`; else
//!    MJPEG at its best rate; else raw at whatever rate it has. USB 2 cards
//!    (MS2109 class) offer raw 1080p only at 5–10 fps, so they get MJPEG;
//!    USB 3 cards (MS2130, Cam Link) get raw.

use super::device::Interval;
use super::sys::{
    PIX_FMT_JPEG, PIX_FMT_MJPEG, PIX_FMT_NV12, PIX_FMT_UYVY, PIX_FMT_YUYV, fourcc_str,
};

/// One format at one size, with its frame intervals.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct FormatOffer {
    pub fourcc: u32,
    pub width: u32,
    pub height: u32,
    /// Empty when the driver does not enumerate intervals.
    pub intervals: Vec<Interval>,
}

/// The choice, and why.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct FormatChoice {
    #[serde(serialize_with = "ser_fourcc")]
    pub fourcc: u32,
    pub width: u32,
    pub height: u32,
    pub interval: Option<Interval>,
    pub reason: String,
}

fn ser_fourcc<S: serde::Serializer>(f: &u32, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&fourcc_str(*f))
}

/// What to ask for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preferences {
    pub size: (u32, u32),
    pub max_fps: u32,
    pub min_raw_fps: u32,
    /// Only this fourcc.
    pub format: Option<u32>,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            size: (1920, 1080),
            max_fps: 60,
            min_raw_fps: 25,
            format: None,
        }
    }
}

/// Raw formats this backend converts, best first at equal rates (NV12
/// moves the fewest bytes).
pub const RAW: [u32; 3] = [PIX_FMT_NV12, PIX_FMT_YUYV, PIX_FMT_UYVY];
pub const COMPRESSED: [u32; 2] = [PIX_FMT_MJPEG, PIX_FMT_JPEG];

pub fn supported(fourcc: u32) -> bool {
    RAW.contains(&fourcc) || COMPRESSED.contains(&fourcc)
}

/// The fastest interval at most `max_fps` (60 accepts 59.94), else the
/// slowest one offered.
fn best_interval(intervals: &[Interval], max_fps: u32) -> Option<Interval> {
    let cap = f64::from(max_fps.max(1)) + 0.5;
    let ok = intervals
        .iter()
        .copied()
        .filter(|i| i.num > 0 && i.den > 0)
        .collect::<Vec<_>>();
    ok.iter()
        .copied()
        .filter(|i| i.fps() <= cap)
        .max_by(|a, b| a.fps().total_cmp(&b.fps()))
        .or_else(|| {
            ok.iter()
                .copied()
                .min_by(|a, b| a.fps().total_cmp(&b.fps()))
        })
}

/// Pick a format (see the module docs). `None`: nothing supported.
pub fn choose_format(offers: &[FormatOffer], prefs: &Preferences) -> Option<FormatChoice> {
    let usable: Vec<&FormatOffer> = offers
        .iter()
        .filter(|o| supported(o.fourcc) && prefs.format.is_none_or(|f| f == o.fourcc))
        .filter(|o| o.width > 0 && o.height > 0)
        .collect();
    let (pw, ph) = prefs.size;
    let area = |o: &FormatOffer| u64::from(o.width) * u64::from(o.height);
    let pref_area = u64::from(pw) * u64::from(ph);
    let size = if usable.iter().any(|o| (o.width, o.height) == (pw, ph)) {
        (pw, ph)
    } else if let Some(o) = usable
        .iter()
        .filter(|o| area(o) <= pref_area)
        .max_by_key(|o| area(o))
    {
        (o.width, o.height)
    } else {
        let o = usable.iter().min_by_key(|o| area(o))?;
        (o.width, o.height)
    };
    let at_size: Vec<(u32, Option<Interval>)> = usable
        .iter()
        .filter(|o| (o.width, o.height) == size)
        .map(|o| (o.fourcc, best_interval(&o.intervals, prefs.max_fps)))
        .collect();
    let fps = |i: Option<Interval>| i.map_or(0.0, Interval::fps);
    let best_of = |set: &[u32]| {
        set.iter()
            .filter_map(|f| at_size.iter().find(|(c, _)| c == f).copied())
            // max_by keeps the last of equal elements: iterate in reverse
            // preference so the preferred format wins ties.
            .rev()
            .max_by(|a, b| fps(a.1).total_cmp(&fps(b.1)))
    };
    let raw = best_of(&RAW);
    let mjpeg = best_of(&COMPRESSED);
    let raw_unknown_rate = raw.is_some_and(|r| r.1.is_none());
    let (pick, reason) = match (raw, mjpeg) {
        (Some(r), _) if fps(r.1) >= f64::from(prefs.min_raw_fps) => (
            r,
            format!("raw {} reaches {:.1} fps", fourcc_str(r.0), fps(r.1)),
        ),
        (Some(r), None) => (r, format!("only raw formats ({})", fourcc_str(r.0))),
        (Some(r), Some(_)) if raw_unknown_rate => {
            (r, "raw, the driver lists no frame rates".to_owned())
        }
        (_, Some(m)) => (
            m,
            match raw {
                Some(r) => format!(
                    "raw {} tops out at {:.1} fps (< {}), {} reaches {:.1}",
                    fourcc_str(r.0),
                    fps(r.1),
                    prefs.min_raw_fps,
                    fourcc_str(m.0),
                    fps(m.1)
                ),
                None => format!("only compressed formats ({})", fourcc_str(m.0)),
            },
        ),
        (None, None) => return None,
    };
    Some(FormatChoice {
        fourcc: pick.0,
        width: size.0,
        height: size.1,
        interval: pick.1,
        reason,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn iv(fps: &[u32]) -> Vec<Interval> {
        fps.iter().map(|&f| Interval { num: 1, den: f }).collect()
    }
    fn offer(f: u32, w: u32, h: u32, fps: &[u32]) -> FormatOffer {
        FormatOffer {
            fourcc: f,
            width: w,
            height: h,
            intervals: iv(fps),
        }
    }

    /// MS2109-class (USB 2): YUYV 1080p only at 5 fps, MJPEG 1080p at 30.
    #[test]
    fn usb2_card_gets_mjpeg() {
        let offers = [
            offer(PIX_FMT_MJPEG, 1920, 1080, &[30, 25, 20, 10, 5]),
            offer(PIX_FMT_MJPEG, 1280, 720, &[60, 30]),
            offer(PIX_FMT_YUYV, 1920, 1080, &[5]),
            offer(PIX_FMT_YUYV, 1280, 720, &[10]),
        ];
        let c = choose_format(&offers, &Preferences::default()).unwrap();
        assert_eq!((c.fourcc, c.width, c.height), (PIX_FMT_MJPEG, 1920, 1080));
        assert_eq!(c.interval, Some(Interval { num: 1, den: 30 }));
        assert!(c.reason.contains("tops out at 5.0"), "{}", c.reason);
    }

    /// MS2130-class (USB 3): YUYV and NV12 1080p60, MJPEG too.
    #[test]
    fn usb3_card_gets_raw_1080p60() {
        let offers = [
            offer(PIX_FMT_MJPEG, 1920, 1080, &[60, 30]),
            offer(PIX_FMT_YUYV, 1920, 1080, &[60, 30]),
            offer(PIX_FMT_NV12, 1920, 1080, &[60, 30]),
            offer(PIX_FMT_YUYV, 3840, 2160, &[30]),
        ];
        let c = choose_format(&offers, &Preferences::default()).unwrap();
        assert_eq!((c.fourcc, c.width, c.height), (PIX_FMT_NV12, 1920, 1080));
        assert_eq!(c.interval, Some(Interval { num: 1, den: 60 }));
        // A frame-rate cap picks the fastest rate under it.
        let c = choose_format(
            &offers,
            &Preferences {
                max_fps: 30,
                ..Preferences::default()
            },
        )
        .unwrap();
        assert_eq!(c.interval, Some(Interval { num: 1, den: 30 }));
        // A forced format wins.
        let c = choose_format(
            &offers,
            &Preferences {
                format: Some(PIX_FMT_MJPEG),
                ..Preferences::default()
            },
        )
        .unwrap();
        assert_eq!(c.fourcc, PIX_FMT_MJPEG);
    }

    #[test]
    fn ntsc_rates_and_sizes() {
        // 59.94 counts as 60; no 1080p: the largest size below it.
        let offers = [
            FormatOffer {
                fourcc: PIX_FMT_YUYV,
                width: 1280,
                height: 720,
                intervals: vec![Interval {
                    num: 1001,
                    den: 60000,
                }],
            },
            offer(PIX_FMT_YUYV, 640, 480, &[60]),
            offer(PIX_FMT_YUYV, 3840, 2160, &[30]),
        ];
        let c = choose_format(&offers, &Preferences::default()).unwrap();
        assert_eq!((c.width, c.height), (1280, 720));
        assert_eq!(
            c.interval,
            Some(Interval {
                num: 1001,
                den: 60000
            })
        );
        // Only bigger sizes: the smallest of them.
        let c = choose_format(&offers[2..], &Preferences::default()).unwrap();
        assert_eq!((c.width, c.height), (3840, 2160));
    }

    #[test]
    fn unsupported_and_unknown_rates() {
        let rgb = super::super::sys::fourcc(b"RGB3");
        assert_eq!(
            choose_format(&[offer(rgb, 1920, 1080, &[60])], &Preferences::default()),
            None
        );
        // No intervals listed: raw is still taken over MJPEG.
        let offers = [
            offer(PIX_FMT_YUYV, 1920, 1080, &[]),
            offer(PIX_FMT_MJPEG, 1920, 1080, &[]),
        ];
        let c = choose_format(&offers, &Preferences::default()).unwrap();
        assert_eq!(c.fourcc, PIX_FMT_YUYV);
        assert_eq!(c.interval, None);
        // All rates above the cap: the slowest.
        let c = choose_format(
            &[offer(PIX_FMT_YUYV, 1920, 1080, &[120, 240])],
            &Preferences::default(),
        )
        .unwrap();
        assert_eq!(c.interval, Some(Interval { num: 1, den: 120 }));
    }
}
