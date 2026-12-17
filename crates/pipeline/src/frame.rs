//! A captured frame as the change gate and OCR see it, and pixel helpers.

use std::borrow::Cow;

use iwr_capture::{Frame, FrameGeometry, PixelFormat as CapFormat};
use iwr_core::Rect;
use iwr_vision::gate::GateFrame;
use iwr_vision::{ImageView, PixelFormat, PixelRect};

/// Now on the clock that stamps `CapturedFrame::received_ns` (the capture
/// clock: `CLOCK_MONOTONIC` on Linux, process-relative elsewhere). Anything
/// compared with a frame's time must take its "now" from here, not from
/// another clock.
pub fn now_ns() -> u64 {
    iwr_capture::clock::monotonic_now().as_nanos() as u64
}

/// A captured frame, shared between the capture thread, the gate and OCR.
#[derive(Debug)]
pub struct CapturedFrame {
    pub frame: Frame,
    /// When the pipeline received it, in ns on the capture clock
    /// (`iwr_capture::clock::monotonic_now`; [`now_ns`] reads the same).
    pub received_ns: u64,
}

/// The vision crate's name for a capture pixel format. RGBx reads as RGBA:
/// OCR and the gate never look at the fourth byte.
pub fn vision_format(f: CapFormat) -> PixelFormat {
    match f {
        CapFormat::Bgra8 => PixelFormat::Bgra8,
        CapFormat::Bgrx8 => PixelFormat::Bgrx8,
        CapFormat::Rgba8 | CapFormat::Rgbx8 => PixelFormat::Rgba8,
    }
}

impl CapturedFrame {
    pub fn view(&self) -> ImageView<'_> {
        let f = &self.frame;
        // Unchecked on purpose: every reader validates the view first, so a
        // malformed buffer is an error there, never a panic here.
        ImageView {
            width: f.width,
            height: f.height,
            stride: f.stride,
            format: vision_format(f.format),
            data: &f.data,
        }
    }

    pub fn bounds(&self) -> Rect {
        Rect::new(0.0, 0.0, self.frame.width as f32, self.frame.height as f32)
    }

    /// The pixel at (x, y) as RGB; black outside the frame.
    pub fn rgb(&self, x: u32, y: u32) -> [u8; 3] {
        let f = &self.frame;
        if x >= f.width || y >= f.height {
            return [0, 0, 0];
        }
        let i = (y * f.stride + x * 4) as usize;
        match f.data.get(i..i + 4) {
            Some(p) => f.format.rgb([p[0], p[1], p[2], p[3]]),
            None => [0, 0, 0],
        }
    }

    /// Tightly packed RGBA of the pixels under `r` (frame pixels, clamped),
    /// opaque. `None` when `r` misses the frame.
    pub fn crop_rgba(&self, r: &Rect) -> Option<(u32, u32, Vec<u8>)> {
        let mut out = Vec::new();
        let (w, h) = self.crop_rgba_into(r, &mut out)?;
        Some((w, h, out))
    }

    /// [`Self::crop_rgba`] into `out`, whose allocation is reused: it is
    /// resized (not cleared and refilled) to the crop, and every byte is
    /// written. On `None`, `out` holds nothing useful.
    pub fn crop_rgba_into(&self, r: &Rect, out: &mut Vec<u8>) -> Option<(u32, u32)> {
        let f = &self.frame;
        let p = PixelRect::from_rect(r, f.width, f.height)?;
        let (w, h) = (p.width as usize, p.height as usize);
        if out.capacity() == 0 {
            // Fresh zeroed pages from the allocator, not a pass of writes.
            *out = vec![0u8; w * h * 4];
        } else {
            out.resize(w * h * 4, 0);
        }
        for (row, dst) in out.chunks_exact_mut(w * 4).enumerate() {
            let start = (p.y as usize + row) * f.stride as usize + p.x as usize * 4;
            let src = f.data.get(start..start + w * 4)?;
            let (dst, src) = (dst.as_chunks_mut::<4>().0, src.as_chunks::<4>().0);
            match f.format {
                CapFormat::Rgba8 | CapFormat::Rgbx8 => {
                    for (d, s) in dst.iter_mut().zip(src) {
                        *d = [s[0], s[1], s[2], 255];
                    }
                }
                CapFormat::Bgra8 | CapFormat::Bgrx8 => {
                    for (d, s) in dst.iter_mut().zip(src) {
                        *d = [s[2], s[1], s[0], 255];
                    }
                }
            }
        }
        Some((p.width, p.height))
    }
}

impl GateFrame for CapturedFrame {
    fn image(&self) -> ImageView<'_> {
        self.view()
    }
}

/// Where a frame is on screen. Without a known geometry the frame is taken to
/// cover a window at the origin, at scale 1 (logged once by the caller).
/// Borrowed when the frame has one: the capture thread asks for every frame,
/// and a clone allocates the provider's name.
pub fn geometry_or_default(frame: &Frame) -> Cow<'_, FrameGeometry> {
    match &frame.geometry {
        Some(g) => Cow::Borrowed(g),
        None => {
            let r = Rect::new(0.0, 0.0, frame.width as f32, frame.height as f32);
            Cow::Owned(FrameGeometry::covering(
                r,
                r,
                frame.width,
                frame.height,
                "assumed",
            ))
        }
    }
}

/// `r` clipped to `bounds`; `None` when nothing is left.
pub fn clip(r: &Rect, bounds: &Rect) -> Option<Rect> {
    let x0 = r.x.max(bounds.x);
    let y0 = r.y.max(bounds.y);
    let x1 = r.right().min(bounds.right());
    let y1 = r.bottom().min(bounds.bottom());
    (x1 - x0 >= 1.0 && y1 - y0 >= 1.0).then(|| Rect::new(x0, y0, x1 - x0, y1 - y0))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use iwr_capture::SourceKind;

    /// A `w`×`h` frame whose pixel i is [i, i+1, i+2, 7] (BGRA or RGBA).
    pub(crate) fn frame(w: u32, h: u32, stride: u32, format: CapFormat) -> CapturedFrame {
        let mut data = vec![0u8; (stride * h) as usize];
        for y in 0..h {
            for x in 0..w {
                let i = (y * stride + x * 4) as usize;
                let n = (y * w + x) as u8;
                data[i..i + 4].copy_from_slice(&[n, n.wrapping_add(1), n.wrapping_add(2), 7]);
            }
        }
        CapturedFrame {
            received_ns: 0,
            frame: Frame {
                width: w,
                height: h,
                stride,
                format,
                data: data.into(),
                damage: Vec::new(),
                damage_exact: true,
                timestamp: std::time::Duration::ZERO,
                sequence: 0,
                source: SourceKind::External,
                geometry: None,
            },
        }
    }

    #[test]
    fn crop_into_a_reused_buffer_equals_a_fresh_crop() {
        let f = frame(5, 4, 5 * 4 + 8, CapFormat::Bgra8);
        let whole = f.bounds();
        let small = Rect::new(1.0, 1.0, 3.0, 2.0);
        let (w, h, fresh) = f.crop_rgba(&whole).unwrap();
        assert_eq!((w, h), (5, 4));
        // BGRA to opaque RGBA.
        assert_eq!(&fresh[..4], &[2, 1, 0, 255]);
        // A buffer left full of other data, a different size.
        let mut buf = vec![0xAA; 1000];
        assert_eq!(f.crop_rgba_into(&whole, &mut buf), Some((5, 4)));
        assert_eq!(buf, fresh);
        let (_, _, fresh_small) = f.crop_rgba(&small).unwrap();
        assert_eq!(f.crop_rgba_into(&small, &mut buf), Some((3, 2)));
        assert_eq!(buf, fresh_small);
        assert_eq!(buf.len(), 3 * 2 * 4);
    }

    #[test]
    fn a_geometry_the_frame_has_is_borrowed() {
        let mut f = frame(4, 4, 16, CapFormat::Rgba8);
        assert!(matches!(geometry_or_default(&f.frame), Cow::Owned(_)));
        let r = Rect::new(0.0, 0.0, 4.0, 4.0);
        f.frame.geometry = Some(FrameGeometry::covering(r, r, 4, 4, "t"));
        assert!(matches!(geometry_or_default(&f.frame), Cow::Borrowed(_)));
    }
}
