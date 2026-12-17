//! Property tests (proptest) for the pure parts of the crate: the change
//! gate, dedup, fusion, the self-OCR guard, masking and geometry.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::time::Duration;

use iwr_core::Rect;
use iwr_vision::dedup::{DedupConfig, similarity};
use iwr_vision::fusion::{FuriganaFilter, LineChange, LineHistory, reading_order};
use iwr_vision::gate::{ChangeGate, Damage, GateConfig, GateDecision, GateFrame};
use iwr_vision::mask::OverlayMask;
use iwr_vision::metrics::levenshtein;
use iwr_vision::selfocr::SelfOcrGuard;
use iwr_vision::text::comparison_key_or_raw;
use iwr_vision::{ImageView, OcrLine, OwnedImage, PixelFormat, PixelRect};
use proptest::prelude::*;

// ---------------------------------------------------------------- gate

#[derive(Debug, Clone)]
struct Frame {
    id: usize,
    img: OwnedImage,
}

impl GateFrame for Frame {
    fn image(&self) -> ImageView<'_> {
        self.img.view()
    }
}

/// Five fill levels 48 apart: any two differ in every thumbnail pixel.
const LEVELS: [u8; 5] = [16, 64, 112, 160, 208];

#[derive(Debug, Clone, Copy)]
enum Step {
    /// A frame with unchanged content, damage unknown.
    Same(u64),
    /// A frame with content `LEVELS[i]`, damage unknown.
    New(u64, usize),
    /// A frame with unchanged content whose damage misses the ROI.
    DamageElsewhere(u64),
    /// No frame; time passes.
    Tick(u64),
}

fn step() -> impl Strategy<Value = Step> {
    prop_oneof![
        (0u64..400).prop_map(Step::Same),
        (0u64..400, 0usize..5).prop_map(|(d, l)| Step::New(d, l)),
        (0u64..400).prop_map(Step::DamageElsewhere),
        (0u64..1200).prop_map(Step::Tick),
    ]
}

#[derive(Debug, PartialEq)]
enum Out {
    Skip,
    Wait,
    Settled(usize),
}

/// Run `steps` through a gate, checking per-step invariants, and return the
/// decisions.
fn run_gate(steps: &[Step]) -> Vec<Out> {
    let config = GateConfig {
        roi: Some(Rect::new(0.0, 0.0, 128.0, 24.0)),
        ..GateConfig::default()
    };
    let (settle, max_wait) = (config.settle, config.max_wait);
    let mut gate: ChangeGate<Frame> = ChangeGate::new(config);
    let elsewhere = [Rect::new(0.0, 28.0, 10.0, 4.0)];
    let (mut now, mut level, mut id) = (Duration::ZERO, 0usize, 0usize);
    let mut cycle_start: Option<Duration> = None;
    let mut last_content_change = Duration::ZERO;
    let mut latest_frame: Option<usize> = None;
    let mut outs = Vec::new();
    for s in steps {
        let waiting_before = gate.is_waiting();
        let decision = match *s {
            Step::Tick(dt) => {
                now += Duration::from_millis(dt);
                gate.tick(now)
            }
            Step::Same(dt) | Step::New(dt, _) | Step::DamageElsewhere(dt) => {
                now += Duration::from_millis(dt);
                if let Step::New(_, l) = *s
                    && l != level
                {
                    level = l;
                    last_content_change = now;
                }
                id += 1;
                latest_frame = Some(id);
                let img = OwnedImage::filled(128, 32, PixelFormat::Gray8, &[LEVELS[level]]);
                let damage = match s {
                    Step::DamageElsewhere(_) => Damage::Rects(&elsewhere),
                    _ => Damage::Unknown,
                };
                gate.observe(now, Frame { id, img }, damage)
            }
        };
        if !waiting_before && gate.is_waiting() {
            cycle_start = Some(now);
        }
        let out = match decision {
            GateDecision::Skip => Out::Skip,
            GateDecision::Wait => {
                assert!(gate.is_waiting(), "Wait while idle");
                let d = gate.next_deadline().expect("deadline while waiting");
                assert!(d >= now, "deadline {d:?} in the past at {now:?}");
                Out::Wait
            }
            GateDecision::Settled(f) => {
                // The invariants the task names: never settled before 150 ms
                // after the change began, and only after 150 ms of quiet
                // unless the cap was reached.
                let start = cycle_start.expect("settled without a change");
                assert!(
                    now - start >= settle,
                    "settled {:?} after the change",
                    now - start
                );
                assert!(
                    now - last_content_change >= settle || now - start >= max_wait,
                    "settled {:?} after the last change and {:?} after the start",
                    now - last_content_change,
                    now - start
                );
                assert_eq!(Some(f.id), latest_frame, "settled frame is the latest one");
                assert!(!gate.is_waiting());
                cycle_start = None;
                Out::Settled(f.id)
            }
        };
        outs.push(out);
    }
    // Liveness: with no new frames, ticking at the deadlines ends any wait.
    let mut rounds = 0;
    while let Some(d) = gate.next_deadline() {
        let out = gate.tick(d);
        rounds += 1;
        assert!(rounds <= 8, "still waiting after {rounds} deadlines");
        if !matches!(out, GateDecision::Wait) {
            break;
        }
    }
    assert!(!gate.is_waiting());
    outs
}

/// The harness is not vacuous: a fixed sequence settles, caps and skips.
#[test]
fn gate_harness_sees_every_outcome() {
    let outs = run_gate(&[
        Step::New(0, 1),
        Step::Tick(200), // quiet for 200 ms: settled
        Step::Same(10),  // unchanged: skipped
        Step::New(10, 2),
        Step::New(100, 3),
        Step::New(100, 2),
        Step::New(100, 3),
        Step::New(100, 2),
        Step::New(100, 3),
        Step::New(100, 2),
        Step::New(100, 3),
        Step::New(100, 2),
        Step::New(100, 3),
        Step::New(100, 2), // 1 s of flicker since the change began: capped
        Step::DamageElsewhere(10),
    ]);
    assert_eq!(outs[1], Out::Settled(1));
    assert_eq!(outs[2], Out::Skip);
    assert!(outs[3..13].iter().all(|o| *o == Out::Wait), "{outs:?}");
    assert_eq!(outs[13], Out::Settled(13), "{outs:?}");
    assert_eq!(outs[14], Out::Skip);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(400))]

    #[test]
    fn gate_invariants_hold(steps in proptest::collection::vec(step(), 1..60)) {
        run_gate(&steps);
    }

    #[test]
    fn gate_is_deterministic(steps in proptest::collection::vec(step(), 1..60)) {
        prop_assert_eq!(run_gate(&steps), run_gate(&steps));
    }

    #[test]
    fn unchanged_content_is_only_ever_skipped(
        level in 0usize..5,
        dts in proptest::collection::vec(1u64..300, 1..40),
    ) {
        let mut gate: ChangeGate<Frame> = ChangeGate::new(GateConfig::default());
        let img = OwnedImage::filled(64, 16, PixelFormat::Gray8, &[LEVELS[level]]);
        gate.observe(Duration::ZERO, Frame { id: 0, img: img.clone() }, Damage::Unknown);
        prop_assert!(gate.tick(Duration::from_millis(150)).is_settled());
        let mut now = Duration::from_millis(150);
        for (i, dt) in dts.into_iter().enumerate() {
            now += Duration::from_millis(dt);
            let d = gate.observe(now, Frame { id: i + 1, img: img.clone() }, Damage::Unknown);
            prop_assert!(matches!(d, GateDecision::Skip));
        }
    }
}

// --------------------------------------------------------------- dedup

fn text() -> impl Strategy<Value = String> {
    prop_oneof![
        "[a-zA-Z !?.,']{0,30}",
        "[ぁ-んァ-ン一-龠、。「」！？]{0,20}",
        "[가-힣 .]{0,20}",
    ]
}

proptest! {
    #[test]
    fn similarity_is_symmetric_and_bounded(a in text(), b in text()) {
        let (ab, ba) = (similarity(&a, &b), similarity(&b, &a));
        prop_assert_eq!(ab, ba);
        prop_assert!((0.0..=1.0).contains(&ab));
        let c = DedupConfig::default();
        prop_assert_eq!(c.is_similar(&a, &b), c.is_similar(&b, &a));
    }

    #[test]
    fn a_line_is_a_duplicate_of_itself(a in text()) {
        prop_assume!(!comparison_key_or_raw(&a).is_empty());
        prop_assert_eq!(similarity(&a, &a), 1.0);
        prop_assert!(DedupConfig::default().is_similar(&a, &a));
    }

    #[test]
    fn levenshtein_is_a_metric(a in text(), b in text(), c in text()) {
        let (a, b, c): (Vec<char>, Vec<char>, Vec<char>) =
            (a.chars().collect(), b.chars().collect(), c.chars().collect());
        prop_assert_eq!(levenshtein(&a, &b), levenshtein(&b, &a));
        prop_assert!(levenshtein(&a, &c) <= levenshtein(&a, &b) + levenshtein(&b, &c));
        prop_assert!(levenshtein(&a, &b) <= a.len().max(b.len()));
    }
}

// -------------------------------------------------------------- fusion

fn line_strategy() -> impl Strategy<Value = OcrLine> {
    (0u16..900, 0u16..500, 4u16..400, 4u16..80, text()).prop_map(|(x, y, w, h, t)| OcrLine {
        text: t,
        confidence: 1.0,
        bbox: Rect::new(x as f32, y as f32, w as f32, h as f32),
        vertical: false,
    })
}

proptest! {
    #[test]
    fn reading_order_is_a_permutation_independent_of_input_order(
        lines in proptest::collection::vec(line_strategy(), 0..12),
        seed in any::<u64>(),
    ) {
        let ordered = reading_order(lines.clone());
        prop_assert_eq!(ordered.len(), lines.len());
        for l in &lines {
            prop_assert!(ordered.contains(l));
        }
        // Boxes with distinct x and y (no exact ties to break by input
        // order): shuffling the input does not change the result.
        let distinct = |f: fn(&OcrLine) -> u32| {
            let mut v: Vec<u32> = lines.iter().map(f).collect();
            v.sort_unstable();
            v.dedup();
            v.len() == lines.len()
        };
        prop_assume!(distinct(|l| l.bbox.x as u32) && distinct(|l| l.bbox.y as u32));
        let mut shuffled = lines.clone();
        let n = shuffled.len().max(1);
        for i in 0..shuffled.len() {
            shuffled.swap(i, (seed.rotate_left(i as u32) as usize) % n);
        }
        prop_assert_eq!(reading_order(shuffled), ordered);
    }

    #[test]
    fn furigana_split_partitions_and_never_drops_kanji(
        lines in proptest::collection::vec(line_strategy(), 0..12),
    ) {
        for f in [FuriganaFilter::default(), FuriganaFilter::S2] {
            let (kept, dropped) = f.split(lines.clone());
            prop_assert_eq!(kept.len() + dropped.len(), lines.len());
            let mut merged: Vec<&OcrLine> = kept.iter().chain(&dropped).collect();
            let mut orig: Vec<&OcrLine> = lines.iter().collect();
            let key = |l: &&OcrLine| (l.text.clone(), l.bbox.x.to_bits(), l.bbox.y.to_bits(), l.bbox.width.to_bits(), l.bbox.height.to_bits());
            merged.sort_by_key(key);
            orig.sort_by_key(key);
            prop_assert_eq!(merged, orig);
        }
        let (_, dropped) = FuriganaFilter::default().split(lines);
        for l in dropped {
            prop_assert!(!l.text.chars().any(|c| ('一'..='龠').contains(&c)), "{:?}", l.text);
        }
    }

    #[test]
    fn a_frame_diffed_against_itself_is_unchanged(
        lines in proptest::collection::vec(line_strategy(), 0..12),
    ) {
        let mut h = LineHistory::new(2);
        h.push(&lines);
        for c in h.classify(&lines) {
            prop_assert_eq!(c, LineChange::Unchanged);
        }
    }
}

// ------------------------------------------------- self-OCR and masking

proptest! {
    #[test]
    fn rendered_text_is_always_recognised_as_self(rendered in text(), others in proptest::collection::vec(text(), 0..8)) {
        let mut g = SelfOcrGuard::new(16);
        for o in &others {
            g.record(o);
        }
        g.record(&rendered);
        if !comparison_key_or_raw(&rendered).is_empty() {
            prop_assert!(g.is_self(&rendered));
        }
    }

    #[test]
    fn masking_restores_the_clean_frame(
        w in 8u32..64,
        h in 8u32..48,
        seed in any::<u32>(),
        rects in proptest::collection::vec((0u32..64, 0u32..48, 1u32..40, 1u32..30), 0..4),
    ) {
        let clean = OwnedImage {
            width: w,
            height: h,
            format: PixelFormat::Rgba8,
            data: (0..w * h * 4).map(|i| (i.wrapping_mul(2_654_435_761).wrapping_add(seed) >> 24) as u8).collect(),
        };
        let overlay: Vec<Rect> = rects.iter().map(|&(x, y, rw, rh)| Rect::new(x as f32, y as f32, rw as f32, rh as f32)).collect();
        let mut mask = OverlayMask::new();
        let mut first = clean.clone();
        mask.apply(&mut first.view_mut(), &[]).unwrap();
        // The overlay paints white over its rectangles.
        let mut covered = clean.clone();
        for r in &overlay {
            if let Some(p) = PixelRect::from_rect(r, w, h) {
                for y in p.y..p.bottom() {
                    for x in p.x..p.right() {
                        let i = ((y * w + x) * 4) as usize;
                        covered.data[i..i + 4].copy_from_slice(&[255, 255, 255, 255]);
                    }
                }
            }
        }
        let report = mask.apply(&mut covered.view_mut(), &overlay).unwrap();
        prop_assert_eq!(report.unknown_pixels, 0);
        prop_assert_eq!(covered, clean);
    }

    #[test]
    fn pixel_rects_stay_inside_the_image(
        x in -100f32..200.0, y in -100f32..200.0, rw in -10f32..300.0, rh in -10f32..300.0,
        w in 1u32..128, h in 1u32..128,
    ) {
        if let Some(p) = PixelRect::from_rect(&Rect::new(x, y, rw, rh), w, h) {
            prop_assert!(p.width > 0 && p.height > 0);
            prop_assert!(p.right() <= w && p.bottom() <= h);
            let data = vec![0u8; (w * h) as usize];
            let view = ImageView::packed(w, h, PixelFormat::Gray8, &data).unwrap();
            let c = view.crop_pixels(p).unwrap();
            prop_assert!(c.validate().is_ok());
        }
    }
}
