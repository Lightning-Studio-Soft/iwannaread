//! QR codes of the page's URL, for the settings UI to show.

use qrcode::{EcLevel, QrCode};

use crate::RemoteError;

/// Light modules around the code, as the QR spec asks.
pub const QUIET_ZONE: usize = 4;

/// A QR code as a square grid of modules, without the quiet zone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QrMatrix {
    width: usize,
    dark: Vec<bool>,
}

impl QrMatrix {
    /// Modules per side (21 for version 1, +4 per version).
    pub fn width(&self) -> usize {
        self.width
    }

    /// The QR version (1..=40), from the width.
    pub fn version(&self) -> usize {
        (self.width - 17) / 4
    }

    /// Whether the module at column `x`, row `y` is dark. Outside the grid
    /// (the quiet zone) is light.
    pub fn is_dark(&self, x: usize, y: usize) -> bool {
        x < self.width && y < self.width && self.dark[y * self.width + x]
    }

    /// Row-major modules, `true` = dark.
    pub fn modules(&self) -> &[bool] {
        &self.dark
    }
}

/// `data` as a QR code, error correction level M (15 %), which keeps a
/// 22-character-token URL at version 3 or 4: big modules, easy to scan from
/// a screen.
pub fn qr_matrix(data: &str) -> Result<QrMatrix, RemoteError> {
    let code = QrCode::with_error_correction_level(data.as_bytes(), EcLevel::M)
        .map_err(|e| RemoteError::Qr(e.to_string()))?;
    let width = code.width();
    let dark = code
        .to_colors()
        .into_iter()
        .map(|c| c == qrcode::Color::Dark)
        .collect();
    Ok(QrMatrix { width, dark })
}

/// `data` as a greyscale PNG: black modules on white, `scale` pixels per
/// module (1..=64), with the quiet zone.
pub fn qr_png(data: &str, scale: u32) -> Result<Vec<u8>, RemoteError> {
    let m = qr_matrix(data)?;
    let scale = scale.clamp(1, 64) as usize;
    let side = (m.width + 2 * QUIET_ZONE) * scale;
    let mut pixels = vec![255u8; side * side];
    for y in 0..side {
        for x in 0..side {
            let mx = (x / scale).wrapping_sub(QUIET_ZONE);
            let my = (y / scale).wrapping_sub(QUIET_ZONE);
            if m.is_dark(mx, my) {
                pixels[y * side + x] = 0;
            }
        }
    }
    let side32 = u32::try_from(side).map_err(|_| RemoteError::Qr("image too large".into()))?;
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, side32, side32);
        enc.set_color(png::ColorType::Grayscale);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc
            .write_header()
            .map_err(|e| RemoteError::Qr(e.to_string()))?;
        w.write_image_data(&pixels)
            .map_err(|e| RemoteError::Qr(e.to_string()))?;
        w.finish().map_err(|e| RemoteError::Qr(e.to_string()))?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const URL: &str = "http://192.168.0.20:47615/?t=AAECAwQFBgcICQoLDA0ODw";

    /// Decode a matrix with rqrr, a QR reader written independently of the
    /// `qrcode` crate.
    fn decode(m: &QrMatrix, scale: usize) -> String {
        let side = (m.width() + 2 * QUIET_ZONE) * scale;
        let mut img = rqrr::PreparedImage::prepare_from_greyscale(side, side, |x, y| {
            let mx = (x / scale).wrapping_sub(QUIET_ZONE);
            let my = (y / scale).wrapping_sub(QUIET_ZONE);
            if m.is_dark(mx, my) { 0 } else { 255 }
        });
        let grids = img.detect_grids();
        assert_eq!(grids.len(), 1, "one code");
        let (_, content) = grids[0].decode().unwrap();
        content
    }

    #[test]
    fn the_code_decodes_back_to_the_url() {
        let m = qr_matrix(URL).unwrap();
        assert_eq!(decode(&m, 4), URL);
        assert_eq!(m.width(), 33, "version 4 at level M for this URL");
        assert_eq!(m.version(), 4);
        assert_eq!(m.modules().len(), 33 * 33);
        // Finder patterns: the three corners are dark, the quiet zone light.
        assert!(m.is_dark(0, 0) && m.is_dark(32, 0) && m.is_dark(0, 32));
        assert!(!m.is_dark(33, 0) && !m.is_dark(usize::MAX, 0));
        // An IPv6 URL too.
        let v6 = "http://[fd12:3456::10]:47615/?t=AAECAwQFBgcICQoLDA0ODw";
        assert_eq!(decode(&qr_matrix(v6).unwrap(), 3), v6);
    }

    #[test]
    fn the_png_is_the_matrix_with_a_quiet_zone() {
        let png_bytes = qr_png(URL, 8).unwrap();
        assert_eq!(&png_bytes[..8], b"\x89PNG\r\n\x1a\n");
        let dec = png::Decoder::new(std::io::Cursor::new(png_bytes));
        let mut reader = dec.read_info().unwrap();
        let mut buf = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut buf).unwrap();
        let side = (33 + 2 * QUIET_ZONE) * 8;
        assert_eq!((info.width as usize, info.height as usize), (side, side));
        assert_eq!(info.color_type, png::ColorType::Grayscale);
        // Top-left pixel: quiet zone (white); first module: dark.
        assert_eq!(buf[0], 255);
        assert_eq!(buf[(QUIET_ZONE * 8) * side + QUIET_ZONE * 8], 0);
        // And the pixels decode to the URL.
        let mut img =
            rqrr::PreparedImage::prepare_from_greyscale(side, side, |x, y| buf[y * side + x]);
        let grids = img.detect_grids();
        assert_eq!(grids[0].decode().unwrap().1, URL);
    }

    #[test]
    fn too_much_data_is_an_error_not_a_panic() {
        assert!(qr_matrix(&"x".repeat(5000)).is_err());
    }
}
