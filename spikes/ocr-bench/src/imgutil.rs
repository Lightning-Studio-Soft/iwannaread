//! Image helpers shared by the engines.

use image::RgbImage;

/// Bilinear resize with OpenCV's INTER_LINEAR sampling (half-pixel centres,
/// no anti-aliasing), so the meikiocr preprocessing matches its reference.
pub fn resize_bilinear(src: &RgbImage, w: u32, h: u32) -> RgbImage {
    let (sw, sh) = (src.width() as f32, src.height() as f32);
    let (fx, fy) = (sw / w as f32, sh / h as f32);
    let mut out = RgbImage::new(w, h);
    let raw = src.as_raw();
    let stride = src.width() as usize * 3;
    let maxx = src.width() as i64 - 1;
    let maxy = src.height() as i64 - 1;
    for y in 0..h {
        let syf = ((y as f32 + 0.5) * fy - 0.5).max(0.0);
        let y0 = (syf.floor() as i64).min(maxy);
        let y1 = (y0 + 1).min(maxy);
        let wy = syf - y0 as f32;
        for x in 0..w {
            let sxf = ((x as f32 + 0.5) * fx - 0.5).max(0.0);
            let x0 = (sxf.floor() as i64).min(maxx);
            let x1 = (x0 + 1).min(maxx);
            let wx = sxf - x0 as f32;
            let p =
                |xx: i64, yy: i64, c: usize| raw[yy as usize * stride + xx as usize * 3 + c] as f32;
            let mut px = [0u8; 3];
            for (c, v) in px.iter_mut().enumerate() {
                let top = p(x0, y0, c) * (1.0 - wx) + p(x1, y0, c) * wx;
                let bot = p(x0, y1, c) * (1.0 - wx) + p(x1, y1, c) * wx;
                *v = (top * (1.0 - wy) + bot * wy).round().clamp(0.0, 255.0) as u8;
            }
            out.put_pixel(x, y, image::Rgb(px));
        }
    }
    out
}

/// Crop with clamping; returns None for empty boxes.
pub fn crop(img: &RgbImage, x0: u32, y0: u32, x1: u32, y1: u32) -> Option<RgbImage> {
    let x1 = x1.min(img.width());
    let y1 = y1.min(img.height());
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    Some(image::imageops::crop_imm(img, x0, y0, x1 - x0, y1 - y0).to_image())
}

/// Write an image into a CHW float buffer of size (3, th, tw) at the top-left,
/// as BGR scaled to [0, 1] (meikiocr feeds OpenCV BGR images).
pub fn write_bgr_chw(dst: &mut [f32], th: usize, tw: usize, img: &RgbImage) {
    let plane = th * tw;
    for (x, y, p) in img.enumerate_pixels() {
        let (x, y) = (x as usize, y as usize);
        if x >= tw || y >= th {
            continue;
        }
        let i = y * tw + x;
        dst[i] = p.0[2] as f32 / 255.0;
        dst[plane + i] = p.0[1] as f32 / 255.0;
        dst[2 * plane + i] = p.0[0] as f32 / 255.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_resize_keeps_pixels() {
        let mut img = RgbImage::new(3, 2);
        img.put_pixel(1, 1, image::Rgb([10, 20, 30]));
        let r = resize_bilinear(&img, 3, 2);
        assert_eq!(r.get_pixel(1, 1).0, [10, 20, 30]);
    }

    #[test]
    fn bgr_order() {
        let mut img = RgbImage::new(1, 1);
        img.put_pixel(0, 0, image::Rgb([255, 0, 51]));
        let mut buf = vec![0f32; 3];
        write_bgr_chw(&mut buf, 1, 1, &img);
        assert!((buf[0] - 0.2).abs() < 1e-6 && buf[1] == 0.0 && buf[2] == 1.0);
    }
}
