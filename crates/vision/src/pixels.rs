//! Borrowed and owned 8-bit images, and pixel-aligned rectangles.
//!
//! Capture backends hand frames over in whatever layout the compositor uses
//! (`BGRA`/`BGRx` from PipeWire and wlroots, `RGBA` elsewhere), so every view
//! carries its [`PixelFormat`] and a row stride. Nothing here copies unless a
//! method says so.

use iwr_core::Rect;
use serde::{Deserialize, Serialize};

/// Byte layout of one pixel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PixelFormat {
    /// One luma byte.
    Gray8,
    /// `R, G, B`.
    Rgb8,
    /// `R, G, B, A`.
    Rgba8,
    /// `B, G, R, A` (Wayland `ARGB8888` in memory).
    Bgra8,
    /// `B, G, R, x`; the fourth byte is ignored (Wayland `XRGB8888`).
    Bgrx8,
}

impl PixelFormat {
    pub const fn bytes_per_pixel(self) -> usize {
        match self {
            Self::Gray8 => 1,
            Self::Rgb8 => 3,
            Self::Rgba8 | Self::Bgra8 | Self::Bgrx8 => 4,
        }
    }

    /// Read one pixel as `[r, g, b]` from the start of `px`.
    /// `px` must hold at least [`Self::bytes_per_pixel`] bytes.
    #[inline]
    pub(crate) fn rgb(self, px: &[u8]) -> [u8; 3] {
        match self {
            Self::Gray8 => [px[0], px[0], px[0]],
            Self::Rgb8 | Self::Rgba8 => [px[0], px[1], px[2]],
            Self::Bgra8 | Self::Bgrx8 => [px[2], px[1], px[0]],
        }
    }

    /// Luma of one pixel, the plain mean of the three channels (channel-order
    /// agnostic, which is all change detection needs).
    #[inline]
    pub(crate) fn luma(self, px: &[u8]) -> u8 {
        match self {
            Self::Gray8 => px[0],
            _ => ((px[0] as u16 + px[1] as u16 + px[2] as u16) / 3) as u8,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ImageError {
    #[error("image has zero width or height ({width}x{height})")]
    Empty { width: u32, height: u32 },
    #[error("stride {stride} is smaller than one row ({row} bytes)")]
    StrideTooSmall { stride: u32, row: usize },
    #[error("buffer holds {len} bytes, {needed} needed for {width}x{height}")]
    BufferTooSmall {
        len: usize,
        needed: usize,
        width: u32,
        height: u32,
    },
    #[error("image sizes differ: {0}x{1} vs {2}x{3}")]
    SizeMismatch(u32, u32, u32, u32),
    #[error("pixel formats differ: {0:?} vs {1:?}")]
    FormatMismatch(PixelFormat, PixelFormat),
}

fn check(
    width: u32,
    height: u32,
    stride: u32,
    format: PixelFormat,
    len: usize,
) -> Result<(), ImageError> {
    if width == 0 || height == 0 {
        return Err(ImageError::Empty { width, height });
    }
    let row = width as usize * format.bytes_per_pixel();
    if (stride as usize) < row {
        return Err(ImageError::StrideTooSmall { stride, row });
    }
    let needed = (height as usize - 1) * stride as usize + row;
    if len < needed {
        return Err(ImageError::BufferTooSmall {
            len,
            needed,
            width,
            height,
        });
    }
    Ok(())
}

/// A rectangle snapped to whole pixels and clamped to an image. Half-open:
/// it covers columns `x..x + width` and rows `y..y + height`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PixelRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl PixelRect {
    pub const fn new(x: u32, y: u32, width: u32, height: u32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub const fn right(&self) -> u32 {
        self.x + self.width
    }

    pub const fn bottom(&self) -> u32 {
        self.y + self.height
    }

    pub const fn area(&self) -> u64 {
        self.width as u64 * self.height as u64
    }

    /// Round `rect` outwards to whole pixels and clamp it to a
    /// `width`×`height` image. `None` when nothing is left (or the input is
    /// not finite).
    pub fn from_rect(rect: &Rect, width: u32, height: u32) -> Option<Self> {
        if !(rect.x.is_finite()
            && rect.y.is_finite()
            && rect.width.is_finite()
            && rect.height.is_finite())
        {
            return None;
        }
        let x0 = rect.x.floor().clamp(0.0, width as f32) as u32;
        let y0 = rect.y.floor().clamp(0.0, height as f32) as u32;
        let x1 = rect.right().ceil().clamp(0.0, width as f32) as u32;
        let y1 = rect.bottom().ceil().clamp(0.0, height as f32) as u32;
        (x1 > x0 && y1 > y0).then(|| Self::new(x0, y0, x1 - x0, y1 - y0))
    }

    pub fn to_rect(&self) -> Rect {
        Rect::new(
            self.x as f32,
            self.y as f32,
            self.width as f32,
            self.height as f32,
        )
    }

    pub fn intersect(&self, other: &Self) -> Option<Self> {
        let x0 = self.x.max(other.x);
        let y0 = self.y.max(other.y);
        let x1 = self.right().min(other.right());
        let y1 = self.bottom().min(other.bottom());
        (x1 > x0 && y1 > y0).then(|| Self::new(x0, y0, x1 - x0, y1 - y0))
    }
}

/// Intersection of two float rectangles, `None` when they do not overlap.
pub fn intersect_rects(a: &Rect, b: &Rect) -> Option<Rect> {
    let x0 = a.x.max(b.x);
    let y0 = a.y.max(b.y);
    let x1 = a.right().min(b.right());
    let y1 = a.bottom().min(b.bottom());
    (x1 > x0 && y1 > y0).then(|| Rect::new(x0, y0, x1 - x0, y1 - y0))
}

/// Intersection over union of two rectangles, in `0.0..=1.0`.
pub fn iou(a: &Rect, b: &Rect) -> f32 {
    let Some(i) = intersect_rects(a, b) else {
        return 0.0;
    };
    let inter = i.width * i.height;
    let union = a.width * a.height + b.width * b.height - inter;
    if union <= 0.0 { 0.0 } else { inter / union }
}

/// A borrowed 8-bit image: `height` rows of `stride` bytes, each starting with
/// `width` pixels in `format`.
#[derive(Debug, Clone, Copy)]
pub struct ImageView<'a> {
    pub width: u32,
    pub height: u32,
    /// Bytes per row.
    pub stride: u32,
    pub format: PixelFormat,
    pub data: &'a [u8],
}

impl<'a> ImageView<'a> {
    /// A checked view: fails if the buffer is too small for the geometry.
    pub fn new(
        width: u32,
        height: u32,
        stride: u32,
        format: PixelFormat,
        data: &'a [u8],
    ) -> Result<Self, ImageError> {
        check(width, height, stride, format, data.len())?;
        Ok(Self {
            width,
            height,
            stride,
            format,
            data,
        })
    }

    /// A checked view of tightly packed rows (`stride = width × bytes per pixel`).
    pub fn packed(
        width: u32,
        height: u32,
        format: PixelFormat,
        data: &'a [u8],
    ) -> Result<Self, ImageError> {
        let stride = (width as usize * format.bytes_per_pixel()) as u32;
        Self::new(width, height, stride, format, data)
    }

    /// Check that the buffer covers the declared geometry. Every function in
    /// this crate that reads pixels calls this first, so a malformed view is
    /// an error, never a panic.
    pub fn validate(&self) -> Result<(), ImageError> {
        check(
            self.width,
            self.height,
            self.stride,
            self.format,
            self.data.len(),
        )
    }

    pub fn bounds(&self) -> PixelRect {
        PixelRect::new(0, 0, self.width, self.height)
    }

    /// A sub-view of the pixels under `rect` (rounded outwards and clamped).
    /// Coordinates of the sub-view start at the rectangle's top-left corner.
    pub fn crop(&self, rect: &Rect) -> Option<ImageView<'a>> {
        self.crop_pixels(PixelRect::from_rect(rect, self.width, self.height)?)
    }

    /// Like [`Self::crop`] for an already pixel-aligned rectangle.
    pub fn crop_pixels(&self, r: PixelRect) -> Option<ImageView<'a>> {
        self.validate().ok()?;
        let r = r.intersect(&self.bounds())?;
        let offset =
            r.y as usize * self.stride as usize + r.x as usize * self.format.bytes_per_pixel();
        Some(ImageView {
            width: r.width,
            height: r.height,
            stride: self.stride,
            format: self.format,
            data: self.data.get(offset..)?,
        })
    }

    /// Row `y` (only the `width` pixels, without stride padding).
    /// The view must be valid and `y < height`.
    #[inline]
    pub(crate) fn row(&self, y: u32) -> &'a [u8] {
        let start = y as usize * self.stride as usize;
        &self.data[start..start + self.width as usize * self.format.bytes_per_pixel()]
    }

    /// Copy into a packed RGB image, the input format of the OCR models.
    /// RGB already: a copy of each row, no per-pixel work.
    pub(crate) fn to_rgb_image(self) -> Result<image::RgbImage, ImageError> {
        self.validate()?;
        let bpp = self.format.bytes_per_pixel();
        let mut out = Vec::with_capacity(self.width as usize * self.height as usize * 3);
        for y in 0..self.height {
            if self.format == PixelFormat::Rgb8 {
                out.extend_from_slice(self.row(y));
                continue;
            }
            for px in self.row(y).chunks_exact(bpp) {
                out.extend_from_slice(&self.format.rgb(px));
            }
        }
        image::RgbImage::from_raw(self.width, self.height, out).ok_or(ImageError::BufferTooSmall {
            len: 0,
            needed: self.width as usize * self.height as usize * 3,
            width: self.width,
            height: self.height,
        })
    }

    /// A packed RGB copy. Each engine call converts its image to RGB; a
    /// caller that runs several on the same pixels (detection, recognition,
    /// re-reading split lines) converts once with this and passes the copy's
    /// view, which the engines then copy row by row.
    pub fn to_rgb_owned(self) -> Result<OwnedImage, ImageError> {
        let rgb = self.to_rgb_image()?;
        Ok(OwnedImage {
            width: rgb.width(),
            height: rgb.height(),
            format: PixelFormat::Rgb8,
            data: rgb.into_raw(),
        })
    }
}

/// A mutable view, used by [`crate::mask`] to paint over overlay pixels in a
/// captured frame without copying it.
#[derive(Debug)]
pub struct ImageViewMut<'a> {
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub format: PixelFormat,
    pub data: &'a mut [u8],
}

impl<'a> ImageViewMut<'a> {
    pub fn new(
        width: u32,
        height: u32,
        stride: u32,
        format: PixelFormat,
        data: &'a mut [u8],
    ) -> Result<Self, ImageError> {
        check(width, height, stride, format, data.len())?;
        Ok(Self {
            width,
            height,
            stride,
            format,
            data,
        })
    }

    pub fn as_view(&self) -> ImageView<'_> {
        ImageView {
            width: self.width,
            height: self.height,
            stride: self.stride,
            format: self.format,
            data: self.data,
        }
    }

    pub fn validate(&self) -> Result<(), ImageError> {
        self.as_view().validate()
    }
}

/// An owned, tightly packed image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnedImage {
    pub width: u32,
    pub height: u32,
    pub format: PixelFormat,
    /// `height` rows of `width × bytes per pixel` bytes.
    pub data: Vec<u8>,
}

impl OwnedImage {
    /// An image filled with one pixel value (`fill` is in `format`'s byte order).
    pub fn filled(width: u32, height: u32, format: PixelFormat, fill: &[u8]) -> Self {
        let bpp = format.bytes_per_pixel();
        let mut px = vec![0u8; bpp];
        for (d, s) in px.iter_mut().zip(fill) {
            *d = *s;
        }
        let data = px.repeat(width as usize * height as usize);
        Self {
            width,
            height,
            format,
            data,
        }
    }

    /// Copy a view into packed storage.
    pub fn from_view(view: ImageView<'_>) -> Result<Self, ImageError> {
        view.validate()?;
        let mut data = Vec::with_capacity(
            view.width as usize * view.height as usize * view.format.bytes_per_pixel(),
        );
        for y in 0..view.height {
            data.extend_from_slice(view.row(y));
        }
        Ok(Self {
            width: view.width,
            height: view.height,
            format: view.format,
            data,
        })
    }

    pub fn stride(&self) -> u32 {
        (self.width as usize * self.format.bytes_per_pixel()) as u32
    }

    pub fn view(&self) -> ImageView<'_> {
        ImageView {
            width: self.width,
            height: self.height,
            stride: self.stride(),
            format: self.format,
            data: &self.data,
        }
    }

    pub fn view_mut(&mut self) -> ImageViewMut<'_> {
        ImageViewMut {
            width: self.width,
            height: self.height,
            stride: self.stride(),
            format: self.format,
            data: &mut self.data,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_short_buffers_and_bad_strides() {
        let data = [0u8; 11];
        assert!(matches!(
            ImageView::new(2, 2, 6, PixelFormat::Rgb8, &data),
            Err(ImageError::BufferTooSmall { needed: 12, .. })
        ));
        assert!(matches!(
            ImageView::new(2, 2, 5, PixelFormat::Rgb8, &[0u8; 64]),
            Err(ImageError::StrideTooSmall { .. })
        ));
        assert!(matches!(
            ImageView::new(0, 2, 6, PixelFormat::Rgb8, &[0u8; 64]),
            Err(ImageError::Empty { .. })
        ));
        // The last row needs no stride padding.
        assert!(ImageView::new(2, 2, 8, PixelFormat::Rgb8, &[0u8; 14]).is_ok());
    }

    #[test]
    fn bgra_and_rgba_give_the_same_rgb() {
        let rgba = [10u8, 20, 30, 255];
        let bgra = [30u8, 20, 10, 255];
        assert_eq!(PixelFormat::Rgba8.rgb(&rgba), [10, 20, 30]);
        assert_eq!(PixelFormat::Bgra8.rgb(&bgra), [10, 20, 30]);
        assert_eq!(PixelFormat::Bgrx8.rgb(&bgra), [10, 20, 30]);
        assert_eq!(PixelFormat::Gray8.rgb(&[7]), [7, 7, 7]);
    }

    #[test]
    fn crop_is_a_window_into_the_same_buffer() {
        // 4x3 gray image, padded rows of 6 bytes; pixel value = 10*y + x.
        let mut data = vec![0u8; 6 * 3];
        for y in 0..3 {
            for x in 0..4 {
                data[y * 6 + x] = (10 * y + x) as u8;
            }
        }
        let v = ImageView::new(4, 3, 6, PixelFormat::Gray8, &data).unwrap();
        let c = v.crop(&Rect::new(1.2, 0.5, 2.0, 2.0)).unwrap();
        // Rounded outwards: x 1..4, y 0..3.
        assert_eq!((c.width, c.height), (3, 3));
        assert!(c.validate().is_ok());
        assert_eq!(c.row(0), &[1, 2, 3]);
        assert_eq!(c.row(2), &[21, 22, 23]);
        assert!(v.crop(&Rect::new(10.0, 10.0, 5.0, 5.0)).is_none());
        assert!(v.crop(&Rect::new(f32::NAN, 0.0, 5.0, 5.0)).is_none());
    }

    #[test]
    fn rgb_conversion_follows_the_format() {
        let bgrx = [3u8, 2, 1, 0, 6, 5, 4, 0];
        let v = ImageView::packed(2, 1, PixelFormat::Bgrx8, &bgrx).unwrap();
        let rgb = v.to_rgb_image().unwrap();
        assert_eq!(rgb.as_raw(), &[1, 2, 3, 4, 5, 6]);
    }

    #[test]
    fn an_rgb_copy_converts_to_the_same_pixels() {
        // A cropped view with stride padding, in every format.
        for format in [
            PixelFormat::Gray8,
            PixelFormat::Rgb8,
            PixelFormat::Rgba8,
            PixelFormat::Bgra8,
            PixelFormat::Bgrx8,
        ] {
            let bpp = format.bytes_per_pixel();
            let (w, h, stride) = (5u32, 4u32, 5 * bpp + 3);
            let data: Vec<u8> = (0..stride * h as usize)
                .map(|i| (i * 37 % 251) as u8)
                .collect();
            let v = ImageView::new(w, h, stride as u32, format, &data).unwrap();
            let crop = v.crop_pixels(PixelRect::new(1, 1, 3, 2)).unwrap();
            let once = crop.to_rgb_owned().unwrap();
            assert_eq!(once.format, PixelFormat::Rgb8);
            let direct = crop.to_rgb_image().unwrap();
            assert_eq!(once.data, direct.as_raw().as_slice(), "{format:?}");
            let again = once.view().to_rgb_image().unwrap();
            assert_eq!(again.as_raw(), direct.as_raw(), "{format:?}");
        }
    }

    #[test]
    fn iou_of_identical_and_disjoint_rects() {
        let a = Rect::new(0.0, 0.0, 10.0, 10.0);
        assert!((iou(&a, &a) - 1.0).abs() < 1e-6);
        assert_eq!(iou(&a, &Rect::new(20.0, 0.0, 5.0, 5.0)), 0.0);
        let half = Rect::new(5.0, 0.0, 10.0, 10.0);
        assert!((iou(&a, &half) - 50.0 / 150.0).abs() < 1e-6);
    }

    #[test]
    fn owned_round_trip() {
        let data: Vec<u8> = (0..24).collect();
        let v = ImageView::new(2, 3, 8, PixelFormat::Rgb8, &data).unwrap();
        let o = OwnedImage::from_view(v).unwrap();
        assert_eq!(o.stride(), 6);
        assert_eq!(
            o.data,
            vec![
                0, 1, 2, 3, 4, 5, 8, 9, 10, 11, 12, 13, 16, 17, 18, 19, 20, 21
            ]
        );
    }
}
