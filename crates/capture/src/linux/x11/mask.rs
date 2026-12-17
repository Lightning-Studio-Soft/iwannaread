//! The root crop's masks: where windows of this process (the overlay, the
//! settings window) cover the crop, painted flat before the frame leaves the
//! source, so OCR never reads the overlay's own drawing. Pure functions over
//! rectangles and pixel bytes.

use iwr_core::Rect;

use crate::PixelRect;

/// The colour masked pixels get: opaque black, which holds no text.
pub(super) const MASK_PIXEL: [u8; 4] = [0, 0, 0, 0xff];

/// `r` (root pixels) inside `crop` (root pixels), in crop-local pixels;
/// `None` when they do not overlap.
pub(super) fn to_crop(r: &Rect, crop: PixelRect) -> Option<PixelRect> {
    let local = r.translate(-(crop.x as f32), -(crop.y as f32));
    let p = PixelRect::clamp(local, crop.width, crop.height);
    (p.width > 0 && p.height > 0).then_some(p)
}

/// The masks for `windows` (root pixels, borders included) in crop-local
/// pixels, into `out` (reused).
pub(super) fn masks_in(crop: PixelRect, windows: &[Rect], out: &mut Vec<PixelRect>) {
    out.clear();
    out.extend(windows.iter().filter_map(|w| to_crop(w, crop)));
}

fn covers(m: &PixelRect, r: &Rect) -> bool {
    r.x >= m.x as f32
        && r.y >= m.y as f32
        && r.right() <= (m.x + m.width) as f32
        && r.bottom() <= (m.y + m.height) as f32
}

/// Drop damage (crop-local) that lies wholly inside one mask: the overlay
/// redrawing itself changes nothing anyone may read.
pub(super) fn drop_masked(damage: &mut Vec<Rect>, masks: &[PixelRect]) {
    damage.retain(|d| !masks.iter().any(|m| covers(m, d)));
}

/// Paint `masks` with [`MASK_PIXEL`] in a tightly packed 4-byte-per-pixel
/// image `width` pixels wide.
pub(super) fn fill(buf: &mut [u8], width: u32, masks: &[PixelRect]) {
    let row = width as usize * 4;
    for m in masks {
        for y in m.y..m.y + m.height {
            let start = y as usize * row + m.x as usize * 4;
            let end = start + m.width as usize * 4;
            let Some(px) = buf.get_mut(start..end) else {
                continue;
            };
            for p in px.as_chunks_mut::<4>().0 {
                p.copy_from_slice(&MASK_PIXEL);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn crop() -> PixelRect {
        PixelRect {
            x: 100,
            y: 50,
            width: 400,
            height: 300,
        }
    }

    #[test]
    fn windows_become_crop_local_and_are_clipped() {
        let mut out = vec![];
        masks_in(
            crop(),
            &[
                // Straddles the crop's top-left corner.
                Rect::new(80.0, 40.0, 50.0, 30.0),
                // Wholly outside.
                Rect::new(600.0, 0.0, 10.0, 10.0),
                // Inside.
                Rect::new(200.0, 100.0, 20.0, 10.0),
            ],
            &mut out,
        );
        assert_eq!(
            out,
            vec![
                PixelRect {
                    x: 0,
                    y: 0,
                    width: 30,
                    height: 20
                },
                PixelRect {
                    x: 100,
                    y: 50,
                    width: 20,
                    height: 10
                },
            ]
        );
    }

    #[test]
    fn damage_inside_a_mask_is_dropped_and_damage_beside_it_kept() {
        let masks = [PixelRect {
            x: 10,
            y: 10,
            width: 100,
            height: 50,
        }];
        let mut d = vec![
            Rect::new(20.0, 20.0, 30.0, 10.0),
            Rect::new(100.0, 20.0, 30.0, 10.0),
            Rect::new(0.0, 0.0, 5.0, 5.0),
        ];
        drop_masked(&mut d, &masks);
        assert_eq!(
            d,
            vec![
                Rect::new(100.0, 20.0, 30.0, 10.0),
                Rect::new(0.0, 0.0, 5.0, 5.0)
            ]
        );
    }

    #[test]
    fn fill_paints_only_the_masks() {
        let (w, h) = (8u32, 4u32);
        let mut buf = vec![0x77u8; (w * h * 4) as usize];
        fill(
            &mut buf,
            w,
            &[PixelRect {
                x: 2,
                y: 1,
                width: 3,
                height: 2,
            }],
        );
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                let inside = (2..5).contains(&x) && (1..3).contains(&y);
                let want = if inside { MASK_PIXEL } else { [0x77; 4] };
                assert_eq!(buf[i..i + 4], want, "pixel {x},{y}");
            }
        }
        // A mask past the buffer's end is skipped, not a panic.
        fill(
            &mut buf,
            w,
            &[PixelRect {
                x: 0,
                y: 10,
                width: 8,
                height: 1,
            }],
        );
    }
}
