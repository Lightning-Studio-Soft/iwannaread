//! RGB → what a capture card sends: YUYV (4:2:2), NV12 (4:2:0) or Motion
//! JPEG. The YCbCr conversion is written here from the BT.709/BT.601
//! definitions in floating point, independently of `iwr_capture::yuv`'s
//! fixed-point decoder, so a round trip through both tests the decoder.

use crate::scene::Rgb;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutFormat {
    Yuyv,
    Nv12,
    Mjpeg,
}

impl OutFormat {
    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "yuyv" | "yuy2" => Some(Self::Yuyv),
            "nv12" => Some(Self::Nv12),
            "mjpeg" | "mjpg" => Some(Self::Mjpeg),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Yuyv => "YUYV",
            Self::Nv12 => "NV12",
            Self::Mjpeg => "MJPG",
        }
    }
}

/// How YCbCr is produced (raw formats only; JPEG is full-range BT.601).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Encoding {
    /// (Kr, Kb): BT.709 (0.2126, 0.0722) or BT.601 (0.299, 0.114).
    pub kr_kb: (f32, f32),
    pub limited: bool,
}

impl Encoding {
    #[inline]
    fn y(&self, r: f32, g: f32, b: f32) -> f32 {
        let (kr, kb) = self.kr_kb;
        (kr * r + (1.0 - kr - kb) * g + kb * b) / 255.0
    }
    #[inline]
    fn q_y(&self, y: f32) -> u8 {
        let v = if self.limited {
            16.0 + 219.0 * y
        } else {
            255.0 * y
        };
        v.round().clamp(0.0, 255.0) as u8
    }
    /// Cb, Cr from the (averaged) RGB and its luma.
    #[inline]
    fn cbcr(&self, r: f32, b: f32, y: f32) -> (u8, u8) {
        let (kr, kb) = self.kr_kb;
        let pb = (b / 255.0 - y) / (2.0 * (1.0 - kb));
        let pr = (r / 255.0 - y) / (2.0 * (1.0 - kr));
        let s = if self.limited { 224.0 } else { 255.0 };
        let q = |v: f32| (128.0 + s * v).round().clamp(0.0, 255.0) as u8;
        (q(pb), q(pr))
    }
}

fn px(img: &Rgb, x: u32, y: u32) -> (f32, f32, f32) {
    let i = ((y * img.width + x) * 3) as usize;
    (
        f32::from(img.data[i]),
        f32::from(img.data[i + 1]),
        f32::from(img.data[i + 2]),
    )
}

/// Bytes of a whole raw frame.
pub fn raw_size(format: OutFormat, w: u32, h: u32) -> usize {
    match format {
        OutFormat::Yuyv => (w * h * 2) as usize,
        OutFormat::Nv12 => (w * h * 3 / 2) as usize,
        OutFormat::Mjpeg => 0,
    }
}

/// Encode rows `y0..y1` of `img` (even, for NV12's 2×2 chroma) into `dst`,
/// a whole raw frame of [`raw_size`] bytes. A frame that differs from a
/// cached one only in a band (the tick strip) re-encodes just that band.
pub fn encode_rows(format: OutFormat, img: &Rgb, e: &Encoding, y0: u32, y1: u32, dst: &mut [u8]) {
    let (w, h) = (img.width, img.height);
    let y1 = y1.min(h);
    match format {
        // YUYV: each pair's chroma from the pair's mean.
        OutFormat::Yuyv => {
            for y in y0..y1 {
                let row = &mut dst[(y * w * 2) as usize..((y + 1) * w * 2) as usize];
                for (i, x) in (0..w).step_by(2).enumerate() {
                    let (r0, g0, b0) = px(img, x, y);
                    let (r1, g1, b1) = px(img, (x + 1).min(w - 1), y);
                    let (ya, yb) = (e.y(r0, g0, b0), e.y(r1, g1, b1));
                    let (r, g, b) = ((r0 + r1) / 2.0, (g0 + g1) / 2.0, (b0 + b1) / 2.0);
                    let (cb, cr) = e.cbcr(r, b, e.y(r, g, b));
                    row[i * 4..i * 4 + 4].copy_from_slice(&[e.q_y(ya), cb, e.q_y(yb), cr]);
                }
            }
        }
        // NV12: the Y plane, then CbCr for every 2×2 block from its mean.
        OutFormat::Nv12 => {
            for y in y0..y1 {
                for x in 0..w {
                    let (r, g, b) = px(img, x, y);
                    dst[(y * w + x) as usize] = e.q_y(e.y(r, g, b));
                }
            }
            let chroma = (w * h) as usize;
            for y in (y0 & !1..y1).step_by(2) {
                for x in (0..w).step_by(2) {
                    let (mut r, mut g, mut b) = (0.0, 0.0, 0.0);
                    for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        let p = px(img, (x + dx).min(w - 1), (y + dy).min(h - 1));
                        r += p.0;
                        g += p.1;
                        b += p.2;
                    }
                    let (r, g, b) = (r / 4.0, g / 4.0, b / 4.0);
                    let (cb, cr) = e.cbcr(r, b, e.y(r, g, b));
                    let o = chroma + ((y / 2) * w + x) as usize;
                    dst[o] = cb;
                    dst[o + 1] = cr;
                }
            }
        }
        OutFormat::Mjpeg => {}
    }
}

/// Baseline JPEG, 4:2:2, standard Huffman tables. `strip_dht` removes the
/// DHT segments, as many UVC devices send MJPEG (the decoder must then use
/// the standard tables).
pub fn to_mjpeg(img: &Rgb, quality: u8, strip_dht: bool, out: &mut Vec<u8>) -> Result<(), String> {
    out.clear();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut *out, quality)
        .encode(
            &img.data,
            img.width,
            img.height,
            image::ExtendedColorType::Rgb8,
        )
        .map_err(|e| format!("JPEG encode: {e}"))?;
    if strip_dht {
        let mut v = out[..2].to_vec();
        let mut i = 2;
        while i + 4 <= out.len() {
            let marker = out[i + 1];
            if marker == 0xDA {
                v.extend_from_slice(&out[i..]);
                break;
            }
            let len = usize::from(u16::from_be_bytes([out[i + 2], out[i + 3]]));
            if marker != 0xC4 {
                v.extend_from_slice(&out[i..i + 2 + len]);
            }
            i += 2 + len;
        }
        *out = v;
    }
    Ok(())
}

/// Add uniform noise in `[-amp, amp]` to every RGB byte (xorshift, seeded
/// per frame), like a card's dithering or an analogue stage.
pub fn add_noise(img: &mut Rgb, amp: u8, seed: u64) {
    if amp == 0 {
        return;
    }
    let mut s = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let span = 2 * u64::from(amp) + 1;
    for v in &mut img.data {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        let n = (s % span) as i32 - i32::from(amp);
        *v = (i32::from(*v) + n).clamp(0, 255) as u8;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The published BT.709 75% bars (SMPTE RP 219), from this encoder.
    #[test]
    fn bt709_bars() {
        let e = Encoding {
            kr_kb: (0.2126, 0.0722),
            limited: true,
        };
        let l = 0.75 * 255.0;
        let yellow = e.y(l, l, 0.0);
        assert_eq!(e.q_y(yellow), 168);
        assert_eq!(e.cbcr(l, 0.0, yellow), (44, 136));
        let blue = e.y(0.0, 0.0, l);
        assert_eq!(e.q_y(blue), 28);
        assert_eq!(e.cbcr(0.0, l, blue), (212, 120));
    }
}
