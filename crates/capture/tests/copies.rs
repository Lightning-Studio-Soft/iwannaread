//! Per-frame copies of the window-capture path (`ExtImageCopyCapture::complete`)
//! and the portal path (`pw::copy_buffer`, `PortalCapture::convert`), and of
//! the sources that keep their last frame (V4L2, portal), measured with a
//! counting allocator. The compositor and the device are not needed: these
//! are the same buffer steps (`Transform::read_region` out of the mapped
//! buffer into a `FramePool` buffer, `Frame::cropped`, `FramePool::keep_last`)
//! run on a byte slice standing in for the mapped shm or PipeWire buffer.
//!
//! A 1920x1080 frame is 8.3 MB. Before the shared frames the window path
//! allocated about 25 MB per frame (zeroed read buffer, transform copy, clone
//! into `last`), and V4L2 and the portal 8.3 MB per delivery; before the
//! fused read a cropped window frame still allocated its crop, and the portal
//! a whole buffer (plus its crop) per frame. Now each path reads the buffer
//! once, only the crop when there is one, into a reused buffer: steady state
//! allocates no pixels at all.
//!
//! The X11 path (`X11Capture::read`: the server writes only the crop into a
//! MIT-SHM segment, read once into a pooled buffer, masks painted in place)
//! has the same bound.
//!
//! Linux only: these sources exist there.

#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::time::Duration;

use iwr_capture::{Frame, FrameData, FramePool, PixelFormat, PixelRect, SourceKind, Transform};
use iwr_core::Rect;

struct Counting;

thread_local! {
    static BYTES: Cell<u64> = const { Cell::new(0) };
    static ALLOCS: Cell<u64> = const { Cell::new(0) };
}

fn count(n: usize) {
    let _ = BYTES.try_with(|c| c.set(c.get() + n as u64));
    let _ = ALLOCS.try_with(|c| c.set(c.get() + 1));
}

// SAFETY: forwards to the system allocator; the counters are thread-local.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        count(l.size());
        unsafe { System.alloc(l) }
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        count(l.size());
        unsafe { System.alloc_zeroed(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, new: usize) -> *mut u8 {
        count(new);
        unsafe { System.realloc(p, l, new) }
    }
}

#[global_allocator]
static A: Counting = Counting;

/// Bytes and allocations made by `f` on this thread.
fn measure<R>(f: impl FnOnce() -> R) -> (R, u64, u64) {
    let (b0, a0) = (BYTES.get(), ALLOCS.get());
    let r = f();
    (r, BYTES.get() - b0, ALLOCS.get() - a0)
}

const W: u32 = 1920;
const H: u32 = 1080;

const ALL: [Transform; 8] = [
    Transform::Normal,
    Transform::Rot90,
    Transform::Rot180,
    Transform::Rot270,
    Transform::Flipped,
    Transform::Flipped90,
    Transform::Flipped180,
    Transform::Flipped270,
];

/// A recognisable `w`x`h` picture, standing in for the mapped buffer.
fn shm(w: u32, h: u32, tag: u8) -> Vec<u8> {
    (0..w * h)
        .flat_map(|i| [i as u8, (i >> 8) as u8, tag, 255])
        .collect()
}

fn full_frame(w: u32, h: u32) -> Frame {
    Frame {
        width: w,
        height: h,
        stride: w * 4,
        format: PixelFormat::Bgra8,
        data: FrameData::default(),
        damage: vec![Rect::new(0.0, 0.0, w as f32, h as f32)],
        damage_exact: true,
        timestamp: Duration::ZERO,
        sequence: 0,
        source: SourceKind::Window,
        geometry: None,
    }
}

/// What `ExtImageCopyCapture::complete` does with the pixels of one frame:
/// the frame's fields, then one read of the mapped buffer (transform undone,
/// only the region) into a pooled buffer.
fn window_frame(
    src: &[u8],
    pool: &mut FramePool,
    last: &mut Option<Frame>,
    transform: Transform,
    region: Option<Rect>,
) -> Frame {
    let inverse = transform.inverse();
    let (w, h) = inverse.output_size(W, H);
    let mut frame = full_frame(w, h);
    let mut crop = PixelRect::whole(w, h);
    if let Some(r) = region {
        crop = PixelRect::clamp(r, w, h);
        frame = frame.cropped(crop, FrameData::default());
    }
    frame.data = inverse.read_region(src, W, H, W * 4, crop, pool).into();
    pool.keep_last(last, &frame);
    frame
}

/// What `pw::copy_buffer` (copy the stream's crop out of the mapped buffer
/// into a buffer from the stream's pool), `PortalCapture::convert` and
/// `deliver` (keep the frame, recycle the one it replaces) do.
fn portal_frame(
    src: &[u8],
    pool: &mut FramePool,
    last: &mut Option<Frame>,
    crop: Option<Rect>,
) -> Frame {
    let rect = crop.map_or(PixelRect::whole(W, H), |c| PixelRect::clamp(c, W, H));
    let mut data = pool.take(rect.byte_len());
    Transform::Normal.apply_region_into(src, W, H, W * 4, rect, &mut data);
    let full = full_frame(W, H);
    let frame = match crop {
        Some(_) => full.cropped(rect, data.into()),
        None => Frame {
            data: data.into(),
            ..full
        },
    };
    pool.keep_last(last, &frame);
    frame
}

/// Steady-state bytes and allocations per frame, the consumer dropping each
/// frame `hold` frames later (the pipeline's `prev` holds one).
fn steady(
    mut one: impl FnMut(&mut FramePool, &mut Option<Frame>) -> Frame,
    hold: usize,
) -> (u64, u64, Frame) {
    let mut pool = FramePool::default();
    let mut last = None;
    let mut consumer: std::collections::VecDeque<Frame> = Default::default();
    let mut frame = None;
    let (mut bytes, mut allocs, n) = (0, 0, 20u64);
    for i in 0..n + 6 {
        let (f, b, a) = measure(|| one(&mut pool, &mut last));
        consumer.push_back(f.clone());
        if consumer.len() > hold {
            consumer.pop_front();
        }
        if i >= 6 {
            bytes += b;
            allocs += a;
        }
        frame = Some(f);
    }
    (bytes / n, allocs / n, frame.unwrap())
}

fn steady_window(transform: Transform, region: Option<Rect>, hold: usize) -> (u64, u64, Frame) {
    let src = shm(W, H, 7);
    steady(
        |pool, last| window_frame(&src, pool, last, transform, region),
        hold,
    )
}

#[test]
fn an_untransformed_window_frame_allocates_no_pixels_in_steady_state() {
    for hold in [0, 1, 2] {
        let (bytes, allocs, f) = steady_window(Transform::Normal, None, hold);
        assert!(
            bytes < 4096,
            "hold {hold}: {bytes} bytes in {allocs} allocations per frame"
        );
        assert_eq!(
            (f.width, f.height, f.data.len()),
            (W, H, (W * H * 4) as usize)
        );
    }
}

#[test]
fn a_rotated_window_frame_allocates_no_pixels_in_steady_state() {
    for t in ALL {
        let (bytes, allocs, f) = steady_window(t, None, 1);
        assert!(bytes < 4096, "{t:?}: {bytes} bytes in {allocs} allocations");
        assert_eq!(f.data.len(), (W * H * 4) as usize);
    }
}

#[test]
fn a_cropped_window_frame_allocates_no_pixels_in_steady_state() {
    let region = Rect::new(100.0, 700.0, 800.0, 200.0);
    for t in ALL {
        let (bytes, allocs, f) = steady_window(t, Some(region), 1);
        assert_eq!((f.width, f.height), (800, 200), "{t:?}");
        assert_eq!(f.data.len(), 800 * 200 * 4);
        assert!(bytes < 4096, "{t:?}: {bytes} bytes in {allocs} allocations");
    }
}

#[test]
fn a_portal_frame_allocates_no_pixels_in_steady_state_and_copies_only_the_crop() {
    let src = shm(W, H, 9);
    let crop = Rect::new(320.0, 180.0, 1280.0, 720.0);
    for (c, len) in [(None, W * H * 4), (Some(crop), 1280 * 720 * 4)] {
        for hold in [0, 1, 2] {
            let (bytes, allocs, f) = steady(|pool, last| portal_frame(&src, pool, last, c), hold);
            assert!(
                bytes < 4096,
                "{c:?} hold {hold}: {bytes} bytes in {allocs} allocations"
            );
            assert_eq!(f.data.len(), len as usize);
        }
    }
    let mut pool = FramePool::default();
    let f = portal_frame(&src, &mut pool, &mut None, Some(crop));
    let whole = Frame {
        data: src.clone().into(),
        ..full_frame(W, H)
    };
    assert_eq!(f.data, whole.crop(crop).data);
}

/// What `X11Capture::read` does with one frame: the server writes only the
/// crop into the MIT-SHM segment (`src`, crop-sized), which is read once into
/// a pooled buffer; in output mode this process's windows are then painted
/// black in place (`mask::fill`, mirrored here), and the frame is kept.
fn x11_frame(
    src: &[u8],
    pool: &mut FramePool,
    last: &mut Option<Frame>,
    crop: PixelRect,
    masks: &[PixelRect],
) -> Frame {
    let mut frame = full_frame(W, H);
    if !crop.is_whole(W, H) {
        frame = frame.cropped(crop, FrameData::default());
    }
    let (cw, ch) = (crop.width, crop.height);
    let mut pixels =
        Transform::Normal.read_region(src, cw, ch, cw * 4, PixelRect::whole(cw, ch), pool);
    for m in masks {
        for y in m.y..m.y + m.height {
            let row = ((y * cw + m.x) * 4) as usize;
            for px in pixels[row..row + (m.width * 4) as usize]
                .as_chunks_mut::<4>()
                .0
            {
                px.copy_from_slice(&[0, 0, 0, 0xff]);
            }
        }
    }
    frame.data = pixels.into();
    pool.keep_last(last, &frame);
    frame
}

#[test]
fn an_x11_frame_allocates_no_pixels_in_steady_state_and_reads_only_the_crop() {
    // Window mode (the whole window, then a region of it) and output mode
    // (the root crop with two of our windows masked).
    let crop = PixelRect {
        x: 100,
        y: 700,
        width: 800,
        height: 200,
    };
    let masks = [
        PixelRect {
            x: 0,
            y: 0,
            width: 50,
            height: 40,
        },
        PixelRect {
            x: 700,
            y: 150,
            width: 100,
            height: 50,
        },
    ];
    for (c, m) in [
        (PixelRect::whole(W, H), &[][..]),
        (crop, &[][..]),
        (crop, &masks[..]),
    ] {
        let src = shm(c.width, c.height, 3);
        for hold in [0, 1, 2] {
            let (bytes, allocs, f) = steady(|pool, last| x11_frame(&src, pool, last, c, m), hold);
            assert!(
                bytes < 4096,
                "{c:?} masks {} hold {hold}: {bytes} bytes in {allocs} allocations",
                m.len()
            );
            assert_eq!((f.width, f.height), (c.width, c.height));
            assert_eq!(f.data.len(), c.byte_len());
        }
    }
}

#[test]
fn a_whole_frame_region_shares_the_pixels() {
    let src = shm(W, H, 1);
    let mut pool = FramePool::default();
    let mut last = None;
    let whole = Rect::new(0.0, 0.0, W as f32, H as f32);
    let (f, bytes, _) =
        measure(|| window_frame(&src, &mut pool, &mut last, Transform::Normal, Some(whole)));
    assert!(bytes < (W * H * 4) as u64 * 5 / 4, "{bytes}");
    assert!(f.data.ptr_eq(&last.as_ref().unwrap().data));
}

#[test]
fn the_pixels_are_the_same_as_before() {
    // The fused read against the old transform (`Transform::apply`, then
    // `Frame::crop`): every transform, odd sizes, tight and padded strides,
    // with and without a crop.
    for (w, h, stride) in [(37u32, 23u32, 37 * 4), (37, 23, 37 * 4 + 12), (64, 33, 320)] {
        let mut src = vec![0xEEu8; (stride * h) as usize];
        for y in 0..h {
            for x in 0..w {
                src[(y * stride + x * 4) as usize..][..4]
                    .copy_from_slice(&[x as u8, y as u8, 3, 255]);
            }
        }
        for t in ALL {
            let (want, ow, oh) = t.apply(&src, w, h, stride);
            let mut pool = FramePool::default();
            let got = t.read_region(&src, w, h, stride, PixelRect::whole(ow, oh), &mut pool);
            assert_eq!(got, want, "{t:?} {w}x{h} stride {stride}");
            let r = Rect::new(3.0, 2.0, ow as f32 / 2.0, oh as f32 / 2.0);
            let want = Frame {
                data: want.into(),
                ..full_frame(ow, oh)
            }
            .crop(r);
            let crop = PixelRect::clamp(r, ow, oh);
            let got = t.read_region(&src, w, h, stride, crop, &mut pool);
            assert_eq!(got, *want.data, "{t:?} {w}x{h} stride {stride} crop");
        }
    }
}

/// V4L2 and the portal: deliver a frame and keep it in `last`; an idle
/// repeat clones `last` and delivers (and keeps) it again.
#[test]
fn keeping_the_last_frame_and_idle_repeats_copy_no_pixels() {
    let src = shm(W, H, 5);
    let mut pool = FramePool::default();
    let mut last = None;
    let f = window_frame(&src, &mut pool, &mut last, Transform::Normal, None);
    let (idle, bytes, _) = measure(|| {
        let mut idle = last.clone().unwrap();
        idle.damage.clear();
        idle.sequence += 1;
        pool.keep_last(&mut last, &idle);
        let mut again = last.clone().unwrap();
        again.damage.clear();
        pool.keep_last(&mut last, &again);
        again
    });
    assert!(bytes < 4096, "{bytes} bytes for two idle repeats");
    assert!(idle.data.ptr_eq(&f.data));
    assert_eq!(idle.data, f.data);
}

#[test]
fn a_buffer_held_by_the_consumer_is_never_overwritten() {
    let src = shm(64, 32, 2);
    let mut pool = FramePool::default();
    let mut last = None;
    let mut held = Vec::new();
    for _ in 0..8 {
        let raw = {
            let mut r = pool.take(64 * 32 * 4);
            r.copy_from_slice(&src);
            r
        };
        let mut f = Frame {
            data: raw.into(),
            sequence: held.len() as u64,
            ..full_frame(64, 32)
        };
        // Stamp the frame the consumer keeps: if the pool handed a held
        // buffer out again, an earlier stamp would be overwritten by the read.
        let mut px = f.data.to_vec();
        px[0] = f.sequence as u8 + 100;
        f.data = px.into();
        pool.keep_last(&mut last, &f);
        held.push(f);
    }
    for (i, f) in held.iter().enumerate() {
        assert_eq!(f.data[0], i as u8 + 100);
    }
}
