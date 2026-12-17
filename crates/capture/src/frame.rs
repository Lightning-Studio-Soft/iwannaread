//! Frames in CPU memory, their pixel formats, and the buffer transforms
//! compositors apply to them.

use std::sync::Arc;
use std::time::Duration;

use iwr_core::Rect;

use crate::SourceKind;

/// Byte order of one 4-byte pixel in memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PixelFormat {
    /// B, G, R, A (`wl_shm` ARGB8888, SPA BGRA).
    Bgra8,
    /// R, G, B, A (`wl_shm` ABGR8888, SPA RGBA).
    Rgba8,
    /// B, G, R, unused (`wl_shm` XRGB8888, SPA BGRx).
    Bgrx8,
    /// R, G, B, unused (`wl_shm` XBGR8888, SPA RGBx).
    Rgbx8,
}

impl PixelFormat {
    /// The pixel as `[r, g, b]`.
    #[inline]
    pub fn rgb(self, px: [u8; 4]) -> [u8; 3] {
        match self {
            Self::Bgra8 | Self::Bgrx8 => [px[2], px[1], px[0]],
            Self::Rgba8 | Self::Rgbx8 => [px[0], px[1], px[2]],
        }
    }
}

/// A frame's pixel bytes, shared: cloning a [`Frame`] (a source keeps its
/// last one for idle repeats, the consumer gets another) copies no pixels.
/// Derefs to `[u8]`; the bytes are read-only once a frame exists. Build one
/// from a `Vec<u8>` with `.into()` (no copy).
#[derive(Clone, Default)]
pub struct FrameData(Arc<Vec<u8>>);

impl FrameData {
    /// The bytes back as a `Vec`, when nothing else shares them.
    pub fn into_vec(self) -> Result<Vec<u8>, FrameData> {
        Arc::try_unwrap(self.0).map_err(FrameData)
    }

    /// Whether `self` and `other` are the same allocation.
    pub fn ptr_eq(&self, other: &FrameData) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl std::ops::Deref for FrameData {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        &self.0
    }
}

impl AsRef<[u8]> for FrameData {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

impl From<Vec<u8>> for FrameData {
    fn from(v: Vec<u8>) -> Self {
        Self(Arc::new(v))
    }
}

impl PartialEq for FrameData {
    fn eq(&self, other: &Self) -> bool {
        self.ptr_eq(other) || self.0 == other.0
    }
}

impl std::fmt::Debug for FrameData {
    /// The length only: a frame is megabytes.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "FrameData({} bytes)", self.0.len())
    }
}

/// Pixel buffers handed back by a source for its next frame.
///
/// A source keeps its last frame (idle repeats) and the consumer may still
/// hold the one before, so a buffer comes back only once nothing else shares
/// it: [`recycle`](Self::recycle) takes a frame's data and, while others still
/// hold it, parks it until a later [`take`](Self::take) finds it free. With a
/// consumer that drops frames promptly, steady state allocates nothing.
#[derive(Debug, Default)]
pub struct FramePool {
    free: Vec<Vec<u8>>,
    parked: Vec<FrameData>,
}

impl FramePool {
    /// Buffers kept, free and parked each; more are dropped (the smallest free
    /// one, the oldest parked one).
    const KEEP: usize = 3;

    /// A buffer of exactly `len` bytes. A reused one keeps its old contents
    /// (the caller overwrites all of it); a new one is zeroed.
    pub fn take(&mut self, len: usize) -> Vec<u8> {
        let mut i = 0;
        while i < self.parked.len() {
            if Arc::strong_count(&self.parked[i].0) == 1 {
                if let Ok(v) = self.parked.remove(i).into_vec() {
                    self.give_vec(v);
                }
            } else {
                i += 1;
            }
        }
        // The smallest free buffer that is big enough, else the biggest (it
        // grows): crops and whole frames share a pool without ping-ponging.
        let fit = (0..self.free.len())
            .filter(|&i| self.free[i].capacity() >= len)
            .min_by_key(|&i| self.free[i].capacity())
            .or_else(|| (0..self.free.len()).max_by_key(|&i| self.free[i].capacity()));
        match fit.map(|i| self.free.swap_remove(i)) {
            Some(mut v) => {
                if v.len() > len {
                    v.truncate(len);
                } else {
                    v.resize(len, 0);
                }
                v
            }
            None => vec![0; len],
        }
    }

    /// Return a buffer nobody else holds.
    pub fn give_vec(&mut self, v: Vec<u8>) {
        if self.free.len() >= Self::KEEP {
            // Drop the smallest: the big ones are the costly ones to lose.
            if let Some(i) = (0..self.free.len()).min_by_key(|&i| self.free[i].capacity()) {
                self.free.swap_remove(i);
            }
        }
        self.free.push(v);
    }

    /// Remember `f` in `last` (for idle repeats) without copying its pixels,
    /// and take back the buffer of the frame it replaces.
    pub fn keep_last(&mut self, last: &mut Option<Frame>, f: &Frame) {
        if let Some(old) = last.replace(f.clone())
            && !old.data.ptr_eq(&f.data)
        {
            self.recycle(old.data);
        }
    }

    /// Return a frame's data: reused now when unshared, parked otherwise.
    pub fn recycle(&mut self, data: FrameData) {
        match data.into_vec() {
            Ok(v) => self.give_vec(v),
            Err(d) => {
                if self.parked.iter().any(|p| p.ptr_eq(&d)) {
                    return;
                }
                if self.parked.len() >= Self::KEEP {
                    self.parked.remove(0);
                }
                self.parked.push(d);
            }
        }
    }
}

/// One captured frame in CPU memory, upright (any compositor transform is
/// already undone). GPU-resident frames come later; the struct will grow a
/// variant rather than change shape.
#[derive(Debug, Clone)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    /// Bytes per row; at least `width * 4`.
    pub stride: u32,
    pub format: PixelFormat,
    pub data: FrameData,
    /// Regions that changed since the previous frame **returned to the
    /// caller**, in frame pixels.
    /// - The first frame of a session, and the first after a size change,
    ///   carries one rectangle covering the whole frame.
    /// - Empty means nothing changed: an idle frame (see
    ///   [`Pacing::idle_interval`](crate::Pacing::idle_interval)).
    /// - When the backend cannot tell what changed (a PipeWire stream without
    ///   damage metadata) it reports the whole frame and sets
    ///   [`damage_exact`](Self::damage_exact) to false.
    pub damage: Vec<Rect>,
    /// The damage came from the compositor (true), or is a whole-frame guess.
    pub damage_exact: bool,
    /// When the compositor presented this content, as `CLOCK_MONOTONIC`
    /// (see [`clock::monotonic_now`](crate::clock::monotonic_now)).
    /// Normalised: compositors that report another clock (cosmic-comp 1.9 on
    /// undamaged frames) are converted, and a missing time becomes the
    /// arrival time.
    pub timestamp: Duration,
    /// Frames returned so far in this session, starting at 0.
    pub sequence: u64,
    /// A window's own buffers (never contains overlays) or a whole output.
    pub source: SourceKind,
    /// Where the frame's pixels are on screen, in global logical
    /// coordinates, when the backend could find out (see [`FrameGeometry`]).
    pub geometry: Option<FrameGeometry>,
}

/// Where a frame lies on screen, so boxes found in frame pixels (OCR) can be
/// mapped to global logical rectangles (overlay placement).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FrameGeometry {
    /// The global logical rectangle covered by the frame's pixels, from
    /// pixel (0, 0) to (width, height). For a content-only window capture
    /// (ext-image-copy-capture) this is the window's content area; for a
    /// stream that includes server-side decorations (KWin's portal window
    /// streams include the title bar) it is the decorated window; for an
    /// output it is the output.
    pub logical: Rect,
    /// The window's content area (no title bar or border) in global logical
    /// coordinates. Equal to `logical` for content-only frames and outputs.
    pub content: Rect,
    /// Frame pixels per logical unit, horizontally and vertically (1.0 at
    /// scale 1, 2.0 for a 2x buffer).
    pub scale_x: f32,
    pub scale_y: f32,
    /// The output the window is on (`wl_output.name`), when known.
    pub output: Option<String>,
    /// The window covers its whole output.
    pub fullscreen: bool,
    /// Where the geometry came from: a [`GeometryProvider`] id, `output`
    /// (output capture) or `portal-stream` (a portal monitor stream's own
    /// position and size).
    ///
    /// [`GeometryProvider`]: crate::geometry::GeometryProvider
    pub provider: String,
    /// When it was measured, `CLOCK_MONOTONIC`: when the query that found it
    /// started. Window captures measure on a background thread (every 250 ms,
    /// at once on a resize or a compositor event) and frames carry the latest
    /// answer, so a window moved in between is reported at its old place, with
    /// its old stamp, until the next answer.
    pub measured_at: Duration,
}

impl FrameGeometry {
    /// Geometry for a frame of `width`×`height` pixels covering `logical`.
    pub fn covering(
        logical: Rect,
        content: Rect,
        width: u32,
        height: u32,
        provider: impl Into<String>,
    ) -> Self {
        Self {
            logical,
            content,
            scale_x: if logical.width > 0.0 {
                width as f32 / logical.width
            } else {
                1.0
            },
            scale_y: if logical.height > 0.0 {
                height as f32 / logical.height
            } else {
                1.0
            },
            output: None,
            fullscreen: false,
            provider: provider.into(),
            measured_at: crate::clock::monotonic_now(),
        }
    }

    /// Map a rectangle in frame pixels to global logical coordinates.
    pub fn frame_to_logical(&self, r: &Rect) -> Rect {
        Rect::new(
            self.logical.x + r.x / self.scale_x,
            self.logical.y + r.y / self.scale_y,
            r.width / self.scale_x,
            r.height / self.scale_y,
        )
    }

    /// Map a global logical rectangle to frame pixels.
    pub fn logical_to_frame(&self, r: &Rect) -> Rect {
        Rect::new(
            (r.x - self.logical.x) * self.scale_x,
            (r.y - self.logical.y) * self.scale_y,
            r.width * self.scale_x,
            r.height * self.scale_y,
        )
    }
}

impl Frame {
    /// Map a rectangle in this frame's pixels to global logical coordinates,
    /// when the frame's geometry is known.
    pub fn to_logical(&self, r: &Rect) -> Option<Rect> {
        self.geometry.as_ref().map(|g| g.frame_to_logical(r))
    }

    /// The pixel at `(x, y)` as `[r, g, b]`. Panics if out of bounds.
    #[inline]
    pub fn rgb_at(&self, x: u32, y: u32) -> [u8; 3] {
        let i = (y * self.stride + x * 4) as usize;
        self.format.rgb([
            self.data[i],
            self.data[i + 1],
            self.data[i + 2],
            self.data[i + 3],
        ])
    }

    /// Tightly packed RGB bytes (`width * height * 3`), e.g. for a PNG.
    pub fn to_rgb8(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity((self.width * self.height * 3) as usize);
        for y in 0..self.height {
            let row = &self.data[(y * self.stride) as usize..][..(self.width * 4) as usize];
            for px in row.as_chunks::<4>().0 {
                out.extend_from_slice(&self.format.rgb([px[0], px[1], px[2], px[3]]));
            }
        }
        out
    }

    /// True when every changed pixel between `prev` and `self` lies inside
    /// `self.damage` (frames of equal size). Returns the bounding box of the
    /// changed pixels too: `(covered, bbox)`.
    pub fn damage_covers_changes(&self, prev: &Frame) -> (bool, Option<Rect>) {
        if prev.width != self.width || prev.height != self.height {
            return (true, None);
        }
        let mut covered = true;
        let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
        for y in 0..self.height {
            let a = &self.data[(y * self.stride) as usize..][..(self.width * 4) as usize];
            let b = &prev.data[(y * prev.stride) as usize..][..(prev.width * 4) as usize];
            if a == b {
                continue;
            }
            for x in 0..self.width {
                let i = (x * 4) as usize;
                if self.format.rgb([a[i], a[i + 1], a[i + 2], a[i + 3]])
                    == prev.format.rgb([b[i], b[i + 1], b[i + 2], b[i + 3]])
                {
                    continue;
                }
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x);
                y1 = y1.max(y);
                let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
                if !self
                    .damage
                    .iter()
                    .any(|d| fx >= d.x && fy >= d.y && fx < d.x + d.width && fy < d.y + d.height)
                {
                    covered = false;
                }
            }
        }
        let bbox = (x0 != u32::MAX).then(|| {
            Rect::new(
                x0 as f32,
                y0 as f32,
                (x1 - x0 + 1) as f32,
                (y1 - y0 + 1) as f32,
            )
        });
        (covered, bbox)
    }

    /// [`crop`](Self::crop), then give this frame's buffer back to `pool`
    /// (it was scratch: only the crop is delivered).
    pub fn crop_recycling(self, region: Rect, pool: &mut FramePool) -> Frame {
        let cropped = self.crop(region);
        pool.recycle(self.data);
        cropped
    }

    /// A copy of `region` (frame pixels, clamped to the frame), with damage
    /// clipped and translated into it.
    pub fn crop(&self, region: Rect) -> Frame {
        let b = PixelRect::clamp(region, self.width, self.height);
        let data = if b.is_whole(self.width, self.height) && self.stride == self.width * 4 {
            // The whole frame: share the pixels.
            self.data.clone()
        } else {
            let mut data = Vec::with_capacity(b.byte_len());
            for y in b.y..b.y + b.height {
                let start = (y * self.stride + b.x * 4) as usize;
                data.extend_from_slice(&self.data[start..start + (b.width * 4) as usize]);
            }
            data.into()
        };
        self.cropped(b, data)
    }

    /// This frame cut to `bounds` (inside the frame, e.g. from
    /// [`PixelRect::clamp`]) with `data` as the crop's pixels, tightly packed:
    /// damage clipped and translated, geometry narrowed, the other fields
    /// kept. Its own pixels are not read, so a source can build the frame
    /// with empty data, decide from the damage whether the crop changed, and
    /// only then read the crop out of its buffer into `data` (`bounds.byte_len()`
    /// bytes once set).
    pub fn cropped(&self, bounds: PixelRect, data: FrameData) -> Frame {
        let (w, h) = (bounds.width, bounds.height);
        let bounds = Rect::new(bounds.x as f32, bounds.y as f32, w as f32, h as f32);
        let geometry = self.geometry.as_ref().map(|g| FrameGeometry {
            logical: g.frame_to_logical(&bounds),
            ..g.clone()
        });
        let damage = self
            .damage
            .iter()
            .filter_map(|d| intersect(d, &bounds))
            .map(|d| d.translate(-bounds.x, -bounds.y))
            .collect::<Vec<_>>();
        Frame {
            width: w,
            height: h,
            stride: w * 4,
            format: self.format,
            data,
            // A crop of a damaged frame whose damage misses the region is an
            // unchanged crop: empty damage, as for idle frames.
            damage,
            damage_exact: self.damage_exact,
            timestamp: self.timestamp,
            sequence: self.sequence,
            source: self.source,
            geometry,
        }
    }
}

/// A rectangle of whole pixels: the part of an image a crop takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PixelRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl PixelRect {
    /// The whole of a `w`×`h` image.
    pub fn whole(w: u32, h: u32) -> Self {
        Self {
            x: 0,
            y: 0,
            width: w,
            height: h,
        }
    }

    /// `region` clamped to a `w`×`h` image, rounded outwards to whole pixels.
    /// A region partly outside (the window shrank under a saved region) is
    /// cut; one wholly outside is empty (0×0).
    pub fn clamp(region: Rect, w: u32, h: u32) -> Self {
        let x0 = (region.x.max(0.0).floor() as u32).min(w);
        let y0 = (region.y.max(0.0).floor() as u32).min(h);
        let x1 = (region.right().ceil().max(0.0) as u32).min(w);
        let y1 = (region.bottom().ceil().max(0.0) as u32).min(h);
        match (x1.saturating_sub(x0), y1.saturating_sub(y0)) {
            (0, _) | (_, 0) => Self::default(),
            (width, height) => Self {
                x: x0,
                y: y0,
                width,
                height,
            },
        }
    }

    pub fn is_whole(&self, w: u32, h: u32) -> bool {
        *self == Self::whole(w, h)
    }

    /// Bytes of its pixels, tightly packed at 4 bytes a pixel.
    pub fn byte_len(&self) -> usize {
        self.width as usize * self.height as usize * 4
    }
}

/// The intersection of two rectangles, if it has an area.
pub(crate) fn intersect(a: &Rect, b: &Rect) -> Option<Rect> {
    let x0 = a.x.max(b.x);
    let y0 = a.y.max(b.y);
    let x1 = a.right().min(b.right());
    let y1 = a.bottom().min(b.bottom());
    (x1 > x0 && y1 > y0).then(|| Rect::new(x0, y0, x1 - x0, y1 - y0))
}

/// `wl_output.transform`: what the compositor did to the buffer contents.
/// Frames are returned upright, so backends apply the inverse.
///
/// Rotations are counter-clockwise; the flipped variants mirror around the
/// vertical axis first, then rotate. Only `Normal` and `Flipped180` were seen
/// in the harness (nested cosmic-comp output captures report `Flipped180`);
/// the 90/270 cases follow the protocol text and the unit tests below.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum Transform {
    #[default]
    Normal,
    Rot90,
    Rot180,
    Rot270,
    Flipped,
    Flipped90,
    Flipped180,
    Flipped270,
}

impl Transform {
    pub fn from_wl(v: u32) -> Self {
        match v {
            1 => Self::Rot90,
            2 => Self::Rot180,
            3 => Self::Rot270,
            4 => Self::Flipped,
            5 => Self::Flipped90,
            6 => Self::Flipped180,
            7 => Self::Flipped270,
            _ => Self::Normal,
        }
    }

    pub fn as_wl(self) -> u32 {
        self as u32
    }

    /// The transform that undoes this one.
    pub fn inverse(self) -> Self {
        match self {
            Self::Rot90 => Self::Rot270,
            Self::Rot270 => Self::Rot90,
            // Rot180 and every flipped variant are their own inverse.
            t => t,
        }
    }

    /// Whether width and height swap.
    pub fn swaps_axes(self) -> bool {
        matches!(
            self,
            Self::Rot90 | Self::Rot270 | Self::Flipped90 | Self::Flipped270
        )
    }

    /// Where the pixel `(x, y)` of a `w`×`h` image lands after this transform.
    #[inline]
    pub fn map_point(self, x: u32, y: u32, w: u32, h: u32) -> (u32, u32) {
        // Mirror first (flipped variants), then rotate counter-clockwise.
        let x = match self {
            Self::Flipped | Self::Flipped90 | Self::Flipped180 | Self::Flipped270 => w - 1 - x,
            _ => x,
        };
        let quarter_turns = match self {
            Self::Normal | Self::Flipped => 0,
            Self::Rot90 | Self::Flipped90 => 1,
            Self::Rot180 | Self::Flipped180 => 2,
            Self::Rot270 | Self::Flipped270 => 3,
        };
        match quarter_turns {
            // 90° counter-clockwise: the top-right corner becomes the top-left.
            1 => (y, w - 1 - x),
            2 => (w - 1 - x, h - 1 - y),
            3 => (h - 1 - y, x),
            _ => (x, y),
        }
    }

    /// Apply this transform to a rectangle of a `w`×`h` image.
    pub fn map_rect(self, r: &Rect, w: u32, h: u32) -> Rect {
        if self == Self::Normal || w == 0 || h == 0 {
            return *r;
        }
        let x0 = r.x.max(0.0) as u32;
        let y0 = r.y.max(0.0) as u32;
        let x1 = ((r.right().ceil() as u32).min(w)).max(x0 + 1) - 1;
        let y1 = ((r.bottom().ceil() as u32).min(h)).max(y0 + 1) - 1;
        let (ax, ay) = self.map_point(x0.min(w - 1), y0.min(h - 1), w, h);
        let (bx, by) = self.map_point(x1.min(w - 1), y1.min(h - 1), w, h);
        let (lx, ly) = (ax.min(bx), ay.min(by));
        Rect::new(
            lx as f32,
            ly as f32,
            (ax.max(bx) - lx + 1) as f32,
            (ay.max(by) - ly + 1) as f32,
        )
    }

    /// Apply this transform to 4-byte pixels. Returns `(data, width, height)`,
    /// tightly packed (stride `width * 4`).
    pub fn apply(self, data: &[u8], w: u32, h: u32, stride: u32) -> (Vec<u8>, u32, u32) {
        let (ow, oh) = if self.swaps_axes() { (h, w) } else { (w, h) };
        let mut out = vec![0u8; (ow * oh * 4) as usize];
        self.apply_into(data, w, h, stride, &mut out);
        (out, ow, oh)
    }

    /// [`apply`](Self::apply) into `out`, which must be `w * h * 4` bytes
    /// (every byte is written).
    pub fn apply_into(self, data: &[u8], w: u32, h: u32, stride: u32, out: &mut [u8]) {
        let ow = if self.swaps_axes() { h } else { w };
        if self == Self::Normal {
            for y in 0..h {
                out[(y * w * 4) as usize..][..(w * 4) as usize]
                    .copy_from_slice(&data[(y * stride) as usize..][..(w * 4) as usize]);
            }
            return;
        }
        for y in 0..h {
            let row = &data[(y * stride) as usize..][..(w * 4) as usize];
            for x in 0..w {
                let (nx, ny) = self.map_point(x, y, w, h);
                let o = ((ny * ow + nx) * 4) as usize;
                out[o..o + 4].copy_from_slice(&row[(x * 4) as usize..][..4]);
            }
        }
    }

    /// The size of a `w`×`h` image after this transform.
    pub fn output_size(self, w: u32, h: u32) -> (u32, u32) {
        if self.swaps_axes() { (h, w) } else { (w, h) }
    }

    /// The part `crop` of this transform applied to `src` (`h` rows of
    /// `stride` bytes, `w` 4-byte pixels wide), written tightly packed to
    /// `out` (`crop.byte_len()` bytes, every byte written). `crop` is in the
    /// transformed image's pixels and must lie inside it
    /// ([`PixelRect::clamp`]). Same pixels as [`apply`](Self::apply) then
    /// [`Frame::crop`], without the intermediate image.
    ///
    /// One pass over the source, reading only the pixels the crop needs. Rows
    /// that stay rows are copied whole (or reversed). A transform that swaps
    /// the axes walks the output in 128×128 tiles, so the source lines one
    /// tile reads (128 rows of 512 bytes) stay in cache until its output rows
    /// have used all of them; 128 measured best of 16 to 256
    /// (docs/phase2/capture-cost.md).
    pub fn apply_region_into(
        self,
        src: &[u8],
        w: u32,
        h: u32,
        stride: u32,
        crop: PixelRect,
        out: &mut [u8],
    ) {
        const TILE: usize = 128;
        let (ow, oh) = self.output_size(w, h);
        assert!(
            crop.x + crop.width <= ow && crop.y + crop.height <= oh,
            "crop {crop:?} outside {ow}x{oh}"
        );
        assert_eq!(out.len(), crop.byte_len(), "output buffer size");
        if crop.width == 0 || crop.height == 0 {
            return;
        }
        assert!(
            stride >= w * 4 && src.len() >= (h as usize - 1) * stride as usize + w as usize * 4,
            "source shorter than {h} rows of {stride} bytes"
        );
        // Output pixel (ox, oy) comes from source pixel inverse(ox, oy). The
        // map is affine, so its byte offset is base + ox*step_x + oy*step_y;
        // the linear part is the same for any image size.
        let inv = self.inverse();
        let at = |x, y, w, h| {
            let (a, b) = inv.map_point(x, y, w, h);
            (a as isize, b as isize)
        };
        let (x0, y0) = at(0, 0, ow, oh);
        let (zx, zy) = at(0, 0, 2, 2);
        let (ax, ay) = at(1, 0, 2, 2);
        let (bx, by) = at(0, 1, 2, 2);
        let s = stride as isize;
        let step_x = (ax - zx) * 4 + (ay - zy) * s;
        let step_y = (bx - zx) * 4 + (by - zy) * s;
        let base = x0 * 4 + y0 * s + crop.x as isize * step_x + crop.y as isize * step_y;
        let (cw, ch) = (crop.width as usize, crop.height as usize);
        let row_bytes = cw * 4;
        let first = |ox: usize, oy: usize| base + ox as isize * step_x + oy as isize * step_y;
        if step_x == 4 {
            for (oy, row) in out.chunks_exact_mut(row_bytes).enumerate() {
                let o = first(0, oy) as usize;
                row.copy_from_slice(&src[o..o + row_bytes]);
            }
        } else if step_x == -4 {
            for (oy, row) in out.chunks_exact_mut(row_bytes).enumerate() {
                // The row's first pixel is the right end of its source run.
                let end = first(0, oy) as usize + 4;
                let run = &src[end - row_bytes..end];
                let (dst, _) = row.as_chunks_mut::<4>();
                let (px, _) = run.as_chunks::<4>();
                for (d, p) in dst.iter_mut().zip(px.iter().rev()) {
                    *d = *p;
                }
            }
        } else {
            // The axes swap: each output row walks down a source column.
            // Every offset `first(ox, oy)` for (ox, oy) in the crop is the
            // offset of a source pixel inside the w×h image (the crop lies in
            // the output image, which the inverse maps onto the source image),
            // so it is at most (h-1)*stride + (w-1)*4, and the asserts above
            // checked that 4 bytes from there are inside `src`.
            let sp = src.as_ptr();
            for ty in (0..ch).step_by(TILE) {
                for tx in (0..cw).step_by(TILE) {
                    let tw = TILE.min(cw - tx);
                    for oy in ty..(ty + TILE).min(ch) {
                        let mut o = first(tx, oy);
                        let row = &mut out[oy * row_bytes + tx * 4..][..tw * 4];
                        for d in row.as_chunks_mut::<4>().0 {
                            // SAFETY: `o` is a source pixel's offset (above);
                            // read_unaligned needs no alignment.
                            let px = unsafe { sp.offset(o).cast::<[u8; 4]>().read_unaligned() };
                            *d = px;
                            o += step_x;
                        }
                    }
                }
            }
        }
    }

    /// [`apply_region_into`](Self::apply_region_into) into a buffer from
    /// `pool`: the one read a source makes out of its buffer.
    pub fn read_region(
        self,
        src: &[u8],
        w: u32,
        h: u32,
        stride: u32,
        crop: PixelRect,
        pool: &mut FramePool,
    ) -> Vec<u8> {
        let mut out = pool.take(crop.byte_len());
        self.apply_region_into(src, w, h, stride, crop, &mut out);
        out
    }

    /// Make `raw` (`h` rows of `stride` bytes, `w` pixels wide) upright:
    /// returns `(pixels, width, height)`, tightly packed. The untransformed
    /// case reuses `raw` itself (rows are moved up in place when `stride` has
    /// padding); a transformed one is written to a buffer from `pool` and
    /// `raw` goes back to it.
    pub fn upright(
        self,
        mut raw: Vec<u8>,
        w: u32,
        h: u32,
        stride: u32,
        pool: &mut FramePool,
    ) -> (Vec<u8>, u32, u32) {
        let row = (w * 4) as usize;
        if self == Self::Normal {
            if stride as usize != row {
                for y in 1..h as usize {
                    let src = y * stride as usize;
                    raw.copy_within(src..src + row, y * row);
                }
            }
            raw.truncate(row * h as usize);
            return (raw, w, h);
        }
        let (ow, oh) = if self.swaps_axes() { (h, w) } else { (w, h) };
        let mut out = pool.take((ow * oh * 4) as usize);
        self.apply_into(&raw, w, h, stride, &mut out);
        pool.give_vec(raw);
        (out, ow, oh)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

    fn numbered(w: u32, h: u32) -> Vec<u8> {
        (0..w * h)
            .flat_map(|i| [i as u8, (i >> 8) as u8, 0, 255])
            .collect()
    }

    #[test]
    fn inverse_undoes_every_transform() {
        let (w, h) = (5, 3);
        let src = numbered(w, h);
        for t in ALL {
            let (a, aw, ah) = t.apply(&src, w, h, w * 4);
            let (b, bw, bh) = t.inverse().apply(&a, aw, ah, aw * 4);
            assert_eq!((bw, bh), (w, h), "{t:?}");
            assert_eq!(b, src, "{t:?} then its inverse is not the identity");
        }
    }

    #[test]
    fn rot90_moves_top_right_to_top_left() {
        // Counter-clockwise, per wl_output.transform.
        assert_eq!(Transform::Rot90.map_point(4, 0, 5, 3), (0, 0));
        assert_eq!(Transform::Rot90.map_point(0, 0, 5, 3), (0, 4));
    }

    #[test]
    fn flipped_180_is_a_vertical_flip() {
        // What nested cosmic-comp reports for output captures (spike evidence).
        let (w, h) = (4, 3);
        for y in 0..h {
            for x in 0..w {
                assert_eq!(Transform::Flipped180.map_point(x, y, w, h), (x, h - 1 - y));
            }
        }
    }

    #[test]
    fn rects_follow_their_pixels() {
        let (w, h) = (7, 4);
        let r = Rect::new(1.0, 2.0, 3.0, 1.0);
        for t in ALL {
            let m = t.map_rect(&r, w, h);
            for y in 2..3 {
                for x in 1..4 {
                    let (nx, ny) = t.map_point(x, y, w, h);
                    assert!(
                        (nx as f32) >= m.x
                            && (ny as f32) >= m.y
                            && (nx as f32) < m.right()
                            && (ny as f32) < m.bottom(),
                        "{t:?}: pixel ({x},{y}) -> ({nx},{ny}) outside {m:?}"
                    );
                }
            }
            assert_eq!(m.width * m.height, 3.0, "{t:?}: {m:?}");
        }
    }

    fn frame(w: u32, h: u32, fill: u8) -> Frame {
        Frame {
            width: w,
            height: h,
            stride: w * 4,
            format: PixelFormat::Bgrx8,
            data: vec![fill; (w * h * 4) as usize].into(),
            damage: vec![],
            damage_exact: true,
            timestamp: Duration::ZERO,
            sequence: 0,
            source: SourceKind::Window,
            geometry: None,
        }
    }

    #[test]
    fn geometry_maps_frame_pixels_to_global_logical() {
        // A 2x buffer of a window whose content is at 100,50 (logical) on an
        // output at 1280,0, with a 36 px title bar included in the frame.
        let logical = Rect::new(1380.0, 50.0, 400.0, 268.0);
        let content = Rect::new(1380.0, 86.0, 400.0, 232.0);
        let g = FrameGeometry::covering(logical, content, 800, 536, "test");
        assert_eq!((g.scale_x, g.scale_y), (2.0, 2.0));
        let px = Rect::new(80.0, 72.0, 200.0, 40.0);
        let l = g.frame_to_logical(&px);
        assert_eq!(l, Rect::new(1420.0, 86.0, 100.0, 20.0));
        assert_eq!(g.logical_to_frame(&l), px);
        let mut f = frame(800, 536, 0);
        f.geometry = Some(g);
        let c = f.crop(Rect::new(80.0, 72.0, 200.0, 40.0));
        assert_eq!(c.geometry.unwrap().logical, l);
    }

    #[test]
    fn damage_coverage_finds_misses() {
        let prev = frame(10, 10, 0);
        let mut cur = frame(10, 10, 0);
        let i = (3 * 10 + 4) * 4;
        let mut px = cur.data.to_vec();
        px[i] = 200; // pixel (4, 3)
        cur.data = px.into();
        cur.damage = vec![Rect::new(4.0, 3.0, 1.0, 1.0)];
        assert_eq!(
            cur.damage_covers_changes(&prev),
            (true, Some(Rect::new(4.0, 3.0, 1.0, 1.0)))
        );
        cur.damage = vec![Rect::new(0.0, 0.0, 4.0, 10.0)];
        assert!(!cur.damage_covers_changes(&prev).0);
    }

    #[test]
    fn crop_clips_damage() {
        let mut f = frame(10, 10, 7);
        f.damage = vec![Rect::new(0.0, 0.0, 6.0, 6.0)];
        let c = f.crop(Rect::new(4.0, 4.0, 4.0, 4.0));
        assert_eq!((c.width, c.height, c.data.len()), (4, 4, 64));
        assert_eq!(c.damage, vec![Rect::new(0.0, 0.0, 2.0, 2.0)]);
        let outside = f.crop(Rect::new(7.0, 7.0, 2.0, 2.0));
        assert!(outside.damage.is_empty());
    }

    #[test]
    fn a_region_past_the_frame_is_an_empty_crop() {
        // A saved region of a window that has since shrunk to 1280x720.
        let f = frame(1280, 720, 7);
        let c = f.crop(Rect::new(1300.0, 600.0, 500.0, 300.0));
        assert_eq!((c.width, c.height, c.data.len()), (0, 0, 0));
        let c = f.crop(Rect::new(100.0, 800.0, 50.0, 50.0));
        assert_eq!((c.width, c.height, c.data.len()), (0, 0, 0));
        let c = f.crop(Rect::new(1270.0, 710.0, 50.0, 50.0));
        assert_eq!((c.width, c.height, c.data.len()), (10, 10, 400));
    }

    #[test]
    fn rgb_reads_each_format() {
        let px = [10, 20, 30, 40];
        assert_eq!(PixelFormat::Bgra8.rgb(px), [30, 20, 10]);
        assert_eq!(PixelFormat::Bgrx8.rgb(px), [30, 20, 10]);
        assert_eq!(PixelFormat::Rgba8.rgb(px), [10, 20, 30]);
        assert_eq!(PixelFormat::Rgbx8.rgb(px), [10, 20, 30]);
    }

    #[test]
    fn a_pool_reuses_a_free_buffer() {
        let mut pool = FramePool::default();
        let v = pool.take(100);
        assert_eq!(v, vec![0; 100]);
        let ptr = v.as_ptr();
        pool.recycle(v.into());
        let again = pool.take(100);
        assert_eq!(again.as_ptr(), ptr);
        assert_eq!(again.len(), 100);
    }

    #[test]
    fn a_shared_buffer_comes_back_only_when_the_other_holder_drops_it() {
        let mut pool = FramePool::default();
        let data: FrameData = vec![9u8; 64].into();
        let ptr = data.as_ptr();
        let other = data.clone();
        pool.recycle(data);
        // Still held: a take gets a new buffer, and the held one is intact.
        let fresh = pool.take(64);
        assert_ne!(fresh.as_ptr(), ptr);
        assert!(other.iter().all(|b| *b == 9));
        drop(other);
        pool.give_vec(fresh);
        // Free now: the parked buffer is found, with its old contents.
        let a = pool.take(64);
        let b = pool.take(64);
        assert!(a.as_ptr() == ptr || b.as_ptr() == ptr);
    }

    #[test]
    fn recycling_the_same_shared_buffer_twice_parks_it_once() {
        let mut pool = FramePool::default();
        let data: FrameData = vec![0u8; 8].into();
        let held = data.clone();
        for _ in 0..10 {
            pool.recycle(data.clone());
        }
        assert_eq!(pool.parked.len(), 1);
        drop(held);
    }

    #[test]
    fn the_pool_keeps_the_big_buffers() {
        let mut pool = FramePool::default();
        pool.give_vec(vec![0; 1000]);
        for _ in 0..5 {
            pool.give_vec(vec![0; 10]);
        }
        assert_eq!(pool.free.len(), FramePool::KEEP);
        let big = pool.take(900);
        assert!(big.capacity() >= 1000, "kept the 1000-byte buffer");
        // Nothing big enough: the biggest grows.
        let mut pool = FramePool::default();
        pool.give_vec(vec![0; 10]);
        pool.give_vec(vec![0; 20]);
        assert_eq!(pool.take(50).len(), 50);
        assert_eq!(pool.free.len(), 1);
    }

    #[test]
    fn a_cloned_frame_shares_its_pixels_and_a_crop_of_the_whole_does_too() {
        let f = frame(8, 4, 7);
        assert!(f.clone().data.ptr_eq(&f.data));
        let whole = f.crop(Rect::new(0.0, 0.0, 8.0, 4.0));
        assert!(whole.data.ptr_eq(&f.data));
        let part = f.crop(Rect::new(1.0, 1.0, 3.0, 2.0));
        assert!(!part.data.ptr_eq(&f.data));
        assert_eq!(part.data.len(), 3 * 2 * 4);
    }

    #[test]
    fn upright_without_a_transform_reuses_the_buffer() {
        let mut pool = FramePool::default();
        let raw = vec![1u8; 6 * 4 * 3];
        let ptr = raw.as_ptr();
        let (out, w, h) = Transform::Normal.upright(raw, 6, 3, 24, &mut pool);
        assert_eq!((out.as_ptr(), w, h), (ptr, 6, 3));
    }

    /// `w`x`h` distinct pixels laid out with `stride` (padding 0xEE).
    fn padded(w: u32, h: u32, stride: u32) -> Vec<u8> {
        let mut px = vec![0xEEu8; (stride * h) as usize];
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                px[(y * stride + x * 4) as usize..][..4].copy_from_slice(&[
                    i as u8,
                    (i >> 8) as u8,
                    x as u8,
                    y as u8,
                ]);
            }
        }
        px
    }

    #[test]
    fn a_fused_region_read_equals_transform_then_crop() {
        // Odd sizes, tight and padded strides, sizes around the 32-pixel tile,
        // and crops: whole, inner, edge, one pixel, one row, one column, empty.
        for (w, h) in [
            (1, 1),
            (1, 7),
            (7, 1),
            (5, 3),
            (37, 23),
            (33, 65),
            (64, 31),
            (97, 70),
        ] {
            for pad in [0, 4, 28] {
                let stride = w * 4 + pad;
                let src = padded(w, h, stride);
                for t in ALL {
                    let (full, ow, oh) = t.apply(&src, w, h, stride);
                    let upright = frame_of(full, ow, oh);
                    let regions = [
                        Rect::new(0.0, 0.0, ow as f32, oh as f32),
                        Rect::new(1.0, 1.0, ow as f32 - 2.0, oh as f32 - 2.0),
                        Rect::new(ow as f32 / 3.0, oh as f32 / 2.0, ow as f32, oh as f32),
                        Rect::new((ow - 1) as f32, (oh - 1) as f32, 1.0, 1.0),
                        Rect::new(0.0, (oh / 2) as f32, ow as f32, 1.0),
                        Rect::new((ow / 2) as f32, 0.0, 1.0, oh as f32),
                        Rect::new(ow as f32 + 5.0, 0.0, 4.0, 4.0),
                    ];
                    for r in regions {
                        let crop = PixelRect::clamp(r, ow, oh);
                        let mut got = vec![0x55; crop.byte_len()];
                        t.apply_region_into(&src, w, h, stride, crop, &mut got);
                        let want = upright.crop(r);
                        assert_eq!(
                            (crop.width, crop.height),
                            (want.width, want.height),
                            "{t:?} {w}x{h}+{pad} {r:?}"
                        );
                        assert!(
                            got == *want.data,
                            "{t:?} {w}x{h} stride {stride}, crop {crop:?}: pixels differ"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_fused_read_of_a_big_rotated_frame_matches() {
        // Many tiles in both directions, a ragged last tile, a padded stride.
        let (w, h, stride) = (301, 203, 301 * 4 + 64);
        let src = padded(w, h, stride);
        for t in ALL {
            let (want, ow, oh) = t.apply(&src, w, h, stride);
            let mut pool = FramePool::default();
            let got = t.read_region(&src, w, h, stride, PixelRect::whole(ow, oh), &mut pool);
            assert!(got == want, "{t:?}");
        }
    }

    #[test]
    #[should_panic(expected = "outside")]
    fn a_crop_outside_the_image_is_refused() {
        let src = padded(4, 4, 16);
        let crop = PixelRect {
            x: 2,
            y: 0,
            width: 3,
            height: 1,
        };
        Transform::Rot90.apply_region_into(&src, 4, 4, 16, crop, &mut [0; 12]);
    }

    #[test]
    fn cropped_with_the_crops_pixels_is_crop() {
        let mut f = frame(9, 6, 3);
        f.damage = vec![Rect::new(2.0, 1.0, 4.0, 4.0), Rect::new(8.0, 0.0, 1.0, 1.0)];
        f.geometry = Some(FrameGeometry::covering(
            Rect::new(100.0, 50.0, 9.0, 6.0),
            Rect::new(0.0, 0.0, 1920.0, 1080.0),
            9,
            6,
            "test",
        ));
        let r = Rect::new(1.5, 2.0, 5.0, 3.0);
        let want = f.crop(r);
        let b = PixelRect::clamp(r, 9, 6);
        let got = f.cropped(b, want.data.clone());
        assert_eq!(
            (
                got.width,
                got.height,
                got.stride,
                &got.damage,
                &got.geometry
            ),
            (
                want.width,
                want.height,
                want.stride,
                &want.damage,
                &want.geometry
            )
        );
        assert_eq!(
            b,
            PixelRect {
                x: 1,
                y: 2,
                width: 6,
                height: 3
            }
        );
    }

    fn frame_of(data: Vec<u8>, w: u32, h: u32) -> Frame {
        Frame {
            data: data.into(),
            ..frame(w, h, 0)
        }
    }
}
