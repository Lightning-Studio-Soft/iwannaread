//! YCbCr → BGRA conversion and MJPEG decoding for capture devices.
//!
//! Capture cards deliver YCbCr (packed 4:2:2 `YUYV`/`UYVY`, planar 4:2:0
//! `NV12`) or Motion JPEG. Everything here is a pure function on byte slices,
//! so it is tested without a device and can serve any platform's capture-card
//! backend.
//!
//! - **Matrix.** HDMI video at 720p and above is BT.709; SD is BT.601.
//! - **Range.** HDMI sources almost always send *limited* range (Y 16–235,
//!   Cb/Cr 16–240) for video formats, so limited is the default unless the
//!   driver reports full range. A wrong guess shows as washed-out blacks
//!   (limited read as full) or crushed shadows (full read as limited).
//! - **MJPEG.** JFIF is full-range BT.601 by definition; the decoder does its
//!   own colour conversion. Many UVC devices omit the Huffman tables (the
//!   AVI1 convention), which [`decode_mjpeg`] handles.
//!
//! Output is always BGRA with opaque alpha ([`PixelFormat::Bgra8`](crate::PixelFormat)).

use std::borrow::Cow;

/// How the YCbCr values map to RGB.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum YuvMatrix {
    /// ITU-R BT.601 (SD video, JPEG).
    Bt601,
    /// ITU-R BT.709 (HD video).
    Bt709,
}

impl YuvMatrix {
    /// (Kr, Kb) luma coefficients.
    pub fn kr_kb(self) -> (f64, f64) {
        match self {
            Self::Bt601 => (0.299, 0.114),
            Self::Bt709 => (0.2126, 0.0722),
        }
    }
}

/// The numeric range of the YCbCr samples.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum YuvRange {
    /// Y 16–235, Cb/Cr 16–240 ("TV", "studio", "limited").
    Limited,
    /// Y 0–255, Cb/Cr 0–255 ("PC", "full", JPEG).
    Full,
}

/// Override the colour interpretation a capture device implies (a card that
/// sends full-range video but labels it limited, for instance). Shared by
/// every capture-card backend: V4L2 today, Media Foundation later.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ColorOverride {
    pub range: Option<YuvRange>,
    pub matrix: Option<YuvMatrix>,
}

/// Fractional bits of the fixed-point coefficients.
const SHIFT: u32 = 16;
const HALF: i32 = 1 << (SHIFT - 1);

/// Precomputed fixed-point coefficients for one matrix and range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct YuvToRgb {
    pub matrix: YuvMatrix,
    pub range: YuvRange,
    y_offset: i32,
    y_gain: i32,
    r_cr: i32,
    g_cb: i32,
    g_cr: i32,
    b_cb: i32,
}

impl YuvToRgb {
    pub fn new(matrix: YuvMatrix, range: YuvRange) -> Self {
        let (kr, kb) = matrix.kr_kb();
        let kg = 1.0 - kr - kb;
        let (y_offset, y_scale, c_scale) = match range {
            YuvRange::Limited => (16, 255.0 / 219.0, 255.0 / 224.0),
            YuvRange::Full => (0, 1.0, 1.0),
        };
        let fix = |v: f64| (v * f64::from(1u32 << SHIFT)).round() as i32;
        Self {
            matrix,
            range,
            y_offset,
            y_gain: fix(y_scale),
            r_cr: fix(c_scale * 2.0 * (1.0 - kr)),
            g_cb: fix(c_scale * 2.0 * (1.0 - kb) * kb / kg),
            g_cr: fix(c_scale * 2.0 * (1.0 - kr) * kr / kg),
            b_cb: fix(c_scale * 2.0 * (1.0 - kb)),
        }
    }

    /// One pixel as `[b, g, r, 255]`.
    #[inline(always)]
    pub fn bgra(&self, y: u8, cb: u8, cr: u8) -> [u8; 4] {
        let yy = (i32::from(y) - self.y_offset) * self.y_gain + HALF;
        self.bgra_pre(yy, self.chroma(cb, cr))
    }

    /// The chroma terms shared by the pixels of one chroma sample:
    /// (r, g, b) contributions in fixed point.
    #[inline(always)]
    fn chroma(&self, cb: u8, cr: u8) -> (i32, i32, i32) {
        let (u, v) = (i32::from(cb) - 128, i32::from(cr) - 128);
        (self.r_cr * v, -self.g_cb * u - self.g_cr * v, self.b_cb * u)
    }

    #[inline(always)]
    fn luma(&self, y: u8) -> i32 {
        (i32::from(y) - self.y_offset) * self.y_gain + HALF
    }

    #[inline(always)]
    fn bgra_pre(&self, yy: i32, (r, g, b): (i32, i32, i32)) -> [u8; 4] {
        let c = |v: i32| (v >> SHIFT).clamp(0, 255) as u8;
        [c(yy + b), c(yy + g), c(yy + r), 255]
    }
}

/// What went wrong converting a frame.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ConvertError {
    #[error("frame buffer too small: {have} bytes, need {need}")]
    TooSmall { have: usize, need: usize },
    #[error("odd width {0}: 4:2:2 and 4:2:0 need an even width")]
    OddWidth(u32),
    #[error("MJPEG decode failed: {0}")]
    Jpeg(String),
    #[error("MJPEG frame is {got:?}, the stream negotiated {want:?}")]
    JpegSize { got: (u32, u32), want: (u32, u32) },
}

fn check(have: usize, need: usize) -> Result<(), ConvertError> {
    if have < need {
        Err(ConvertError::TooSmall { have, need })
    } else {
        Ok(())
    }
}

/// Packed 4:2:2 with Y at byte `y0`, Cb at `cb`, Cr at `cr` of every
/// 4-byte, 2-pixel group.
fn packed422_to_bgra<const Y0: usize, const CB: usize, const CR: usize, const Y1: usize>(
    src: &[u8],
    width: u32,
    height: u32,
    stride: u32,
    conv: &YuvToRgb,
    dst: &mut [u8],
) -> Result<(), ConvertError> {
    if !width.is_multiple_of(2) {
        return Err(ConvertError::OddWidth(width));
    }
    let (w, h, s) = (width as usize, height as usize, stride as usize);
    if h == 0 || w == 0 {
        return Ok(());
    }
    check(src.len(), s * (h - 1) + w * 2)?;
    check(dst.len(), w * h * 4)?;
    for (row, out) in dst.chunks_exact_mut(w * 4).take(h).enumerate() {
        let line = &src[row * s..row * s + w * 2];
        for (px, o) in line
            .as_chunks::<4>()
            .0
            .iter()
            .zip(out.as_chunks_mut::<8>().0)
        {
            let c = conv.chroma(px[CB], px[CR]);
            o[..4].copy_from_slice(&conv.bgra_pre(conv.luma(px[Y0]), c));
            o[4..].copy_from_slice(&conv.bgra_pre(conv.luma(px[Y1]), c));
        }
    }
    Ok(())
}

/// `V4L2_PIX_FMT_YUYV` (YUY2): Y0 Cb Y1 Cr. `stride` is bytes per row
/// (at least `width * 2`); `dst` gets `width * height * 4` BGRA bytes.
pub fn yuyv_to_bgra(
    src: &[u8],
    width: u32,
    height: u32,
    stride: u32,
    conv: &YuvToRgb,
    dst: &mut [u8],
) -> Result<(), ConvertError> {
    packed422_to_bgra::<0, 1, 3, 2>(src, width, height, stride, conv, dst)
}

/// `V4L2_PIX_FMT_UYVY`: Cb Y0 Cr Y1.
pub fn uyvy_to_bgra(
    src: &[u8],
    width: u32,
    height: u32,
    stride: u32,
    conv: &YuvToRgb,
    dst: &mut [u8],
) -> Result<(), ConvertError> {
    packed422_to_bgra::<1, 0, 2, 3>(src, width, height, stride, conv, dst)
}

/// `V4L2_PIX_FMT_NV12` (single plane): a Y plane of `height` rows, then an
/// interleaved Cb Cr plane of `height / 2` rows, both `stride` bytes per row.
/// Each chroma sample covers 2×2 pixels.
pub fn nv12_to_bgra(
    src: &[u8],
    width: u32,
    height: u32,
    stride: u32,
    conv: &YuvToRgb,
    dst: &mut [u8],
) -> Result<(), ConvertError> {
    if !width.is_multiple_of(2) {
        return Err(ConvertError::OddWidth(width));
    }
    let (w, h, s) = (width as usize, height as usize, stride as usize);
    if h == 0 || w == 0 {
        return Ok(());
    }
    let chroma_rows = h.div_ceil(2);
    check(src.len(), s * h + s * (chroma_rows - 1) + w)?;
    check(dst.len(), w * h * 4)?;
    let (luma, chroma) = src.split_at(s * h);
    for (row, out) in dst.chunks_exact_mut(w * 4).take(h).enumerate() {
        let y = &luma[row * s..row * s + w];
        let uv = &chroma[(row / 2) * s..(row / 2) * s + w];
        for ((yy, c), o) in y
            .as_chunks::<2>()
            .0
            .iter()
            .zip(uv.as_chunks::<2>().0)
            .zip(out.as_chunks_mut::<8>().0)
        {
            let c = conv.chroma(c[0], c[1]);
            o[..4].copy_from_slice(&conv.bgra_pre(conv.luma(yy[0]), c));
            o[4..].copy_from_slice(&conv.bgra_pre(conv.luma(yy[1]), c));
        }
    }
    Ok(())
}

/// True when a JPEG stream defines its own Huffman tables (a DHT segment
/// before the first scan). Motion JPEG from many UVC devices omits them and
/// relies on the standard tables (JPEG Annex K.3, as AVI's MJPEG does).
pub fn jpeg_has_huffman_tables(jpeg: &[u8]) -> bool {
    let mut i = 2; // after SOI
    while i + 4 <= jpeg.len() {
        if jpeg[i] != 0xFF {
            return false;
        }
        let marker = jpeg[i + 1];
        match marker {
            0xFF => {
                i += 1; // fill byte
                continue;
            }
            0xC4 => return true,
            0xDA | 0xD9 => return false, // start of scan / end of image
            0xD0..=0xD7 | 0x01 => {
                i += 2;
                continue;
            }
            _ => {}
        }
        let len = usize::from(u16::from_be_bytes([jpeg[i + 2], jpeg[i + 3]]));
        i += 2 + len;
    }
    false
}

/// The APP0 segment that marks AVI1-style MJPEG: decoders then use the
/// standard Huffman tables for any the stream leaves out.
const AVI1_APP0: [u8; 9] = [0xFF, 0xE0, 0x00, 0x07, b'A', b'V', b'I', b'1', 0x00];

/// `jpeg`, with an AVI1 APP0 marker after SOI when it has no Huffman tables
/// of its own (borrowed unchanged otherwise).
pub fn with_default_huffman_tables(jpeg: &[u8]) -> Cow<'_, [u8]> {
    if jpeg.len() < 4 || jpeg[0] != 0xFF || jpeg[1] != 0xD8 || jpeg_has_huffman_tables(jpeg) {
        return Cow::Borrowed(jpeg);
    }
    let mut v = Vec::with_capacity(jpeg.len() + AVI1_APP0.len());
    v.extend_from_slice(&jpeg[..2]);
    v.extend_from_slice(&AVI1_APP0);
    v.extend_from_slice(&jpeg[2..]);
    Cow::Owned(v)
}

/// Decode one Motion JPEG frame into BGRA (`dst` is resized to
/// `width * height * 4`). Returns the decoded size.
pub fn decode_mjpeg(jpeg: &[u8], dst: &mut Vec<u8>) -> Result<(u32, u32), ConvertError> {
    use zune_jpeg::JpegDecoder;
    use zune_jpeg::zune_core::bytestream::ZCursor;
    use zune_jpeg::zune_core::colorspace::ColorSpace;
    use zune_jpeg::zune_core::options::DecoderOptions;

    let data = with_default_huffman_tables(jpeg);
    let options = DecoderOptions::default()
        .jpeg_set_out_colorspace(ColorSpace::BGRA)
        .set_max_width(16384)
        .set_max_height(16384);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(&data[..]), options);
    decoder
        .decode_headers()
        .map_err(|e| ConvertError::Jpeg(format!("{e:?}")))?;
    let (w, h) = decoder
        .dimensions()
        .ok_or_else(|| ConvertError::Jpeg("no dimensions after the headers".into()))?;
    let size = decoder
        .output_buffer_size()
        .ok_or_else(|| ConvertError::Jpeg("no output size after the headers".into()))?;
    if size != w * h * 4 {
        return Err(ConvertError::Jpeg(format!(
            "decoder wants {size} bytes for {w}x{h} BGRA"
        )));
    }
    dst.resize(size, 0);
    decoder
        .decode_into(dst)
        .map_err(|e| ConvertError::Jpeg(format!("{e:?}")))?;
    Ok((w as u32, h as u32))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reference RGB → YCbCr, straight from the BT.601/BT.709 definitions
    /// in floating point (independent of the fixed-point decoder).
    fn ycbcr(rgb: [f64; 3], matrix: YuvMatrix, range: YuvRange) -> [u8; 3] {
        let (kr, kb) = matrix.kr_kb();
        let kg = 1.0 - kr - kb;
        let [r, g, b] = rgb.map(|v| v / 255.0);
        let y = kr * r + kg * g + kb * b;
        let pb = (b - y) / (2.0 * (1.0 - kb));
        let pr = (r - y) / (2.0 * (1.0 - kr));
        let q = |v: f64| v.round().clamp(0.0, 255.0) as u8;
        match range {
            YuvRange::Limited => [
                q(16.0 + 219.0 * y),
                q(128.0 + 224.0 * pb),
                q(128.0 + 224.0 * pr),
            ],
            YuvRange::Full => [q(255.0 * y), q(128.0 + 255.0 * pb), q(128.0 + 255.0 * pr)],
        }
    }

    /// The eight bars (white, yellow, cyan, green, magenta, red, blue,
    /// black) at `level` (0–255).
    fn bars(level: f64) -> [[f64; 3]; 8] {
        let l = level;
        [
            [l, l, l],
            [l, l, 0.0],
            [0.0, l, l],
            [0.0, l, 0.0],
            [l, 0.0, l],
            [l, 0.0, 0.0],
            [0.0, 0.0, l],
            [0.0, 0.0, 0.0],
        ]
    }

    fn close(got: [u8; 4], want: [f64; 3], tol: f64, what: &str) {
        let bgr = [want[2], want[1], want[0]];
        for i in 0..3 {
            assert!(
                (f64::from(got[i]) - bgr[i]).abs() <= tol,
                "{what}: got BGRA {got:?}, want RGB {want:?} (±{tol})"
            );
        }
        assert_eq!(got[3], 255, "{what}: alpha");
    }

    /// The reference encoder itself reproduces the published BT.709 75%
    /// colour-bar values (SMPTE RP 219, 8-bit limited range), so the decoder
    /// tests below check against the standard, not against themselves.
    #[test]
    fn reference_encoder_matches_published_bt709_bars() {
        let published: [[u8; 3]; 8] = [
            [180, 128, 128],
            [168, 44, 136],
            [145, 147, 44],
            [133, 63, 52],
            [63, 193, 204],
            [51, 109, 212],
            [28, 212, 120],
            [16, 128, 128],
        ];
        for (bar, want) in bars(0.75 * 255.0).iter().zip(published) {
            assert_eq!(
                ycbcr(*bar, YuvMatrix::Bt709, YuvRange::Limited),
                want,
                "{bar:?}"
            );
        }
    }

    #[test]
    fn colour_bars_decode_within_2_every_matrix_and_range() {
        for matrix in [YuvMatrix::Bt709, YuvMatrix::Bt601] {
            for range in [YuvRange::Limited, YuvRange::Full] {
                let conv = YuvToRgb::new(matrix, range);
                for level in [255.0, 0.75 * 255.0] {
                    for bar in bars(level) {
                        let [y, cb, cr] = ycbcr(bar, matrix, range);
                        close(
                            conv.bgra(y, cb, cr),
                            bar,
                            2.0,
                            &format!("{matrix:?} {range:?} {bar:?}"),
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn limited_range_clamps_footroom_and_headroom() {
        let conv = YuvToRgb::new(YuvMatrix::Bt709, YuvRange::Limited);
        assert_eq!(conv.bgra(0, 128, 128), [0, 0, 0, 255]);
        assert_eq!(conv.bgra(16, 128, 128), [0, 0, 0, 255]);
        assert_eq!(conv.bgra(235, 128, 128), [255, 255, 255, 255]);
        assert_eq!(conv.bgra(255, 128, 128), [255, 255, 255, 255]);
        // Full range keeps 16 as dark grey.
        let full = YuvToRgb::new(YuvMatrix::Bt709, YuvRange::Full);
        assert_eq!(full.bgra(16, 128, 128), [16, 16, 16, 255]);
    }

    /// A 16×4 test card: eight 2-px-wide bars (100% top half, 75% bottom
    /// half), as `(rgb per pixel, width, height)`.
    fn card() -> (Vec<[f64; 3]>, u32, u32) {
        let (w, h) = (16u32, 4u32);
        let mut px = vec![];
        for y in 0..h {
            let level = if y < 2 { 255.0 } else { 0.75 * 255.0 };
            for x in 0..w {
                px.push(bars(level)[(x / 2) as usize]);
            }
        }
        (px, w, h)
    }

    fn check_card(dst: &[u8], px: &[[f64; 3]], what: &str) {
        for (i, want) in px.iter().enumerate() {
            let got: [u8; 4] = dst[i * 4..i * 4 + 4].try_into().unwrap();
            close(got, *want, 2.0, &format!("{what} pixel {i}"));
        }
    }

    #[test]
    fn yuyv_and_uyvy_bars() {
        let (px, w, h) = card();
        let stride = w * 2 + 8; // padded rows
        for matrix in [YuvMatrix::Bt709, YuvMatrix::Bt601] {
            for range in [YuvRange::Limited, YuvRange::Full] {
                let conv = YuvToRgb::new(matrix, range);
                let mut yuyv = vec![0xAAu8; (stride * h) as usize];
                let mut uyvy = yuyv.clone();
                for y in 0..h {
                    for x in (0..w).step_by(2) {
                        let i = (y * w + x) as usize;
                        let a = ycbcr(px[i], matrix, range);
                        let b = ycbcr(px[i + 1], matrix, range);
                        // Both pixels of a pair share one bar, so one chroma.
                        let o = (y * stride + x * 2) as usize;
                        yuyv[o..o + 4].copy_from_slice(&[a[0], a[1], b[0], a[2]]);
                        uyvy[o..o + 4].copy_from_slice(&[a[1], a[0], a[2], b[0]]);
                    }
                }
                let mut dst = vec![0u8; (w * h * 4) as usize];
                yuyv_to_bgra(&yuyv, w, h, stride, &conv, &mut dst).unwrap();
                check_card(&dst, &px, &format!("YUYV {matrix:?} {range:?}"));
                dst.fill(0);
                uyvy_to_bgra(&uyvy, w, h, stride, &conv, &mut dst).unwrap();
                check_card(&dst, &px, &format!("UYVY {matrix:?} {range:?}"));
            }
        }
    }

    #[test]
    fn nv12_bars() {
        let (px, w, h) = card();
        let stride = w + 16;
        for matrix in [YuvMatrix::Bt709, YuvMatrix::Bt601] {
            for range in [YuvRange::Limited, YuvRange::Full] {
                let conv = YuvToRgb::new(matrix, range);
                let mut buf = vec![0x55u8; (stride * h + stride * h / 2) as usize];
                for y in 0..h {
                    for x in 0..w {
                        let c = ycbcr(px[(y * w + x) as usize], matrix, range);
                        buf[(y * stride + x) as usize] = c[0];
                        // 2×2 blocks share a bar (rows 0-1 and 2-3 have one level each).
                        if y % 2 == 0 && x % 2 == 0 {
                            let o = (stride * h + (y / 2) * stride + x) as usize;
                            buf[o] = c[1];
                            buf[o + 1] = c[2];
                        }
                    }
                }
                let mut dst = vec![0u8; (w * h * 4) as usize];
                nv12_to_bgra(&buf, w, h, stride, &conv, &mut dst).unwrap();
                check_card(&dst, &px, &format!("NV12 {matrix:?} {range:?}"));
            }
        }
    }

    #[test]
    fn short_buffers_and_odd_widths_are_errors_not_panics() {
        let conv = YuvToRgb::new(YuvMatrix::Bt709, YuvRange::Limited);
        let mut dst = vec![0u8; 64];
        assert!(matches!(
            yuyv_to_bgra(&[0; 10], 4, 2, 8, &conv, &mut dst),
            Err(ConvertError::TooSmall { .. })
        ));
        assert!(matches!(
            nv12_to_bgra(&[0; 10], 4, 2, 4, &conv, &mut dst),
            Err(ConvertError::TooSmall { .. })
        ));
        assert_eq!(
            yuyv_to_bgra(&[0; 64], 3, 2, 8, &conv, &mut dst),
            Err(ConvertError::OddWidth(3))
        );
        let mut small = vec![0u8; 8];
        assert!(matches!(
            yuyv_to_bgra(&[0; 16], 4, 2, 8, &conv, &mut small),
            Err(ConvertError::TooSmall { .. })
        ));
        let mut v = vec![];
        assert!(decode_mjpeg(&[0xFF, 0xD8, 0xFF, 0xD9], &mut v).is_err());
        assert!(decode_mjpeg(&[], &mut v).is_err());
    }

    /// A JPEG made by an independent encoder (the `image` crate), with the
    /// colour bars; then the same stream without its Huffman tables, as
    /// many UVC devices send it.
    fn bars_jpeg() -> (Vec<u8>, u32, u32, Vec<[f64; 3]>) {
        let (w, h) = (128u32, 64u32);
        let mut img = image::RgbImage::new(w, h);
        let mut px = vec![];
        for y in 0..h {
            for x in 0..w {
                let c = bars(255.0)[(x / 16) as usize];
                img.put_pixel(x, y, image::Rgb(c.map(|v| v as u8)));
                px.push(c);
            }
        }
        let mut out = vec![];
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 95)
            .encode_image(&img)
            .unwrap();
        (out, w, h, px)
    }

    fn strip_dht(jpeg: &[u8]) -> Vec<u8> {
        let mut out = jpeg[..2].to_vec();
        let mut i = 2;
        while i + 4 <= jpeg.len() {
            let marker = jpeg[i + 1];
            if marker == 0xDA {
                out.extend_from_slice(&jpeg[i..]);
                break;
            }
            let len = usize::from(u16::from_be_bytes([jpeg[i + 2], jpeg[i + 3]]));
            if marker != 0xC4 {
                out.extend_from_slice(&jpeg[i..i + 2 + len]);
            }
            i += 2 + len;
        }
        out
    }

    #[test]
    fn mjpeg_bars_decode_with_and_without_huffman_tables() {
        let (jpeg, w, h, px) = bars_jpeg();
        assert!(jpeg_has_huffman_tables(&jpeg));
        let mut a = vec![];
        assert_eq!(decode_mjpeg(&jpeg, &mut a).unwrap(), (w, h));
        // Away from bar edges (chroma subsampling and the DCT blur edges),
        // the flat bars come back within a few levels.
        for y in 4..h - 4 {
            for x in 0..w {
                if x % 16 < 4 || x % 16 >= 12 {
                    continue;
                }
                let i = (y * w + x) as usize;
                let got: [u8; 4] = a[i * 4..i * 4 + 4].try_into().unwrap();
                close(got, px[i], 6.0, &format!("JPEG pixel {x},{y}"));
            }
        }
        let stripped = strip_dht(&jpeg);
        assert!(stripped.len() < jpeg.len());
        assert!(!jpeg_has_huffman_tables(&stripped));
        assert!(matches!(
            with_default_huffman_tables(&stripped),
            Cow::Owned(_)
        ));
        assert!(matches!(
            with_default_huffman_tables(&jpeg),
            Cow::Borrowed(_)
        ));
        let mut b = vec![];
        // image's encoder writes the standard Annex K tables, so the decode
        // with the defaults filled in is identical.
        assert_eq!(decode_mjpeg(&stripped, &mut b).unwrap(), (w, h));
        assert_eq!(a, b);
    }
}
