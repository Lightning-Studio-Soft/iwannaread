//! Auto-contrast: every translation reaches WCAG 4.5:1 against what is
//! actually behind it.
//!
//! A translation's text sits on a tint (the backplate or a block's fill)
//! that is drawn over something: the game, our blur of it, or the
//! compositor's blur. With a tint below full opacity, the colour under the
//! text is the tint blended with that, so the tint alone says nothing about
//! contrast. Here what is behind comes as samples of the captured frame, and
//! [`readable`] picks the text colour, and if it must the tint's opacity, so
//! the worst sample still reaches [`WCAG_AA`].

use iced::Color;

use crate::area::{contrast, luminance};
use crate::backdrop::{Picture, PxRect};

/// WCAG 2.2 AA for body text.
pub const WCAG_AA: f32 = 4.5;

/// What is behind when nothing is known (no captured frame covers it): it
/// may be anything from black to white.
pub const UNKNOWN: [Color; 2] = [Color::BLACK, Color::WHITE];

/// Near-black text: softer than pure black, used when it reaches the bar.
const DARK: Color = Color::from_rgb(0.06, 0.06, 0.08);
/// How much more than the minimum the game's own text colour must reach to
/// be kept for a block ([`readable`]); white or black need only the minimum.
const GAME_COLOUR_MARGIN: f32 = 1.4;

/// `tint` drawn over the opaque `under`. Blending happens either on the
/// stored sRGB values (compositors, most framebuffers) or in linear light
/// (an sRGB render target); both are returned so a check can take the worse.
pub fn composite(tint: Color, under: Color) -> [Color; 2] {
    let a = tint.a.clamp(0.0, 1.0);
    let encoded = |t: f32, u: f32| a * t + (1.0 - a) * u;
    let to_lin = |v: f32| {
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    let to_srgb = |v: f32| {
        if v <= 0.003_130_8 {
            v * 12.92
        } else {
            1.055 * v.powf(1.0 / 2.4) - 0.055
        }
    };
    let linear = |t: f32, u: f32| to_srgb(a * to_lin(t) + (1.0 - a) * to_lin(u));
    [
        Color::from_rgb(
            encoded(tint.r, under.r),
            encoded(tint.g, under.g),
            encoded(tint.b, under.b),
        ),
        Color::from_rgb(
            linear(tint.r, under.r),
            linear(tint.g, under.g),
            linear(tint.b, under.b),
        ),
    ]
}

/// The lowest contrast of opaque `text` over `tint` drawn on any of
/// `behind`, either way of blending. With no samples, over the tint alone.
pub fn worst_contrast(text: Color, tint: Color, behind: &[Color]) -> f32 {
    let text = Color { a: 1.0, ..text };
    if behind.is_empty() || tint.a >= 1.0 {
        return contrast(text, Color { a: 1.0, ..tint });
    }
    behind
        .iter()
        .flat_map(|&b| composite(tint, b))
        .map(|bg| contrast(text, bg))
        .fold(f32::INFINITY, f32::min)
}

/// The text colour and tint opacity a translation is drawn with.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Readable {
    pub text: Color,
    /// The outline: away from the background (dark around light text).
    pub outline: Color,
    /// The tint's opacity: the one asked for, or higher where needed.
    pub alpha: f32,
    /// The lowest contrast of `text` over any sample, as drawn.
    pub contrast: f32,
}

/// What to keep when the text cannot reach the bar as asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keep {
    /// The text colour is fixed (the subtitle bar's theme text): only the
    /// tint gets more opaque.
    Text,
    /// The preferred colour (the game's own text colour) if it reaches the
    /// bar, else white or near-black; the tint only gets more opaque when
    /// none of them reaches it.
    Tint,
}

/// The text colour and tint opacity so text over `tint` (its alpha is the
/// opacity asked for) reaches `min` against every colour in `behind`.
///
/// With [`Keep::Tint`], candidates are `preferred`, white, near-black and
/// black, in that order; the first that reaches `min` wins. The opacity rises
/// in steps of 0.02 only when none does. At full opacity white or black
/// always reaches 4.58:1 against any tint, so the bar is always met then.
pub fn readable(
    preferred: Option<Color>,
    tint: Color,
    behind: &[Color],
    min: f32,
    keep: Keep,
) -> Readable {
    let opaque = |c: Color| Color { a: 1.0, ..c };
    let candidates: Vec<Color> = match keep {
        Keep::Text => vec![opaque(preferred.unwrap_or(Color::WHITE))],
        Keep::Tint => preferred
            .map(opaque)
            .into_iter()
            .chain([Color::WHITE, DARK, Color::BLACK])
            .collect(),
    };
    let mut alpha = tint.a.clamp(0.0, 1.0);
    // The game's own colour needs a margin: drawn thin, anti-aliased and
    // outlined, a mid-tone that reaches 4.97 on paper measured 2.1 at its
    // worst 1% in a screenshot (rhythm-area, the song card's 「うた」 line).
    let game_colour = matches!(keep, Keep::Tint) && preferred.is_some();
    let need = |i: usize| {
        if game_colour && i == 0 {
            min * GAME_COLOUR_MARGIN
        } else {
            min
        }
    };
    loop {
        let t = Color { a: alpha, ..tint };
        let scored = candidates
            .iter()
            .enumerate()
            .map(|(i, &c)| (c, worst_contrast(c, t, behind), need(i)));
        let pick = if alpha >= 1.0 {
            // Nothing more to raise: the best there is (white or black
            // reach 4.58:1 on anything, unless a fixed text colour rules
            // them out).
            scored
                .clone()
                .find(|&(_, k, need)| k >= need)
                .or_else(|| scored.max_by(|a, b| a.1.total_cmp(&b.1)))
        } else {
            scored.clone().find(|&(_, k, need)| k >= need)
        };
        if let Some((text, k, _)) = pick {
            return Readable {
                text,
                outline: outline_for(text, t, behind),
                alpha,
                contrast: k,
            };
        }
        alpha = (alpha + 0.02).min(1.0);
    }
}

/// An outline that pushes the text away from its background: dark around
/// text lighter than what is behind it on average, light around darker text.
fn outline_for(text: Color, tint: Color, behind: &[Color]) -> Color {
    let bg = if behind.is_empty() {
        luminance(Color { a: 1.0, ..tint })
    } else {
        behind
            .iter()
            .map(|&b| luminance(composite(tint, b)[0]))
            .sum::<f32>()
            / behind.len() as f32
    };
    if luminance(text) >= bg {
        Color::from_rgba(0.0, 0.0, 0.0, 0.85)
    } else {
        Color::from_rgba(1.0, 1.0, 1.0, 0.85)
    }
}

/// What is behind `rect` of `pic`, as samples for [`readable`]: the darkest
/// and the lightest pixel of each cell of a grid of up to `cols` × `rows`
/// cells, scanning every `step`-th pixel. Thin strokes (the game's own
/// glyphs) count: they are behind the tint too. Empty when `rect` misses
/// the picture.
pub fn samples(pic: &Picture, rect: PxRect, cols: u32, rows: u32, step: u32) -> Vec<Color> {
    let (x0, y0) = (rect.0.max(0), rect.1.max(0));
    let x1 = (rect.0 + rect.2).min(i64::from(pic.width));
    let y1 = (rect.1 + rect.3).min(i64::from(pic.height));
    if x1 <= x0 || y1 <= y0 || pic.pixels.len() < (pic.width * pic.height * 4) as usize {
        return Vec::new();
    }
    let (w, h) = ((x1 - x0) as u32, (y1 - y0) as u32);
    let (cols, rows) = (cols.clamp(1, w), rows.clamp(1, h));
    let step = step.max(1);
    let px = |x: u32, y: u32| {
        let i = (y as usize * pic.width as usize + x as usize) * 4;
        let p = &pic.pixels[i..i + 3];
        Color::from_rgb8(p[0], p[1], p[2])
    };
    let mut out = Vec::with_capacity((cols * rows * 2) as usize);
    for r in 0..rows {
        for c in 0..cols {
            let (cx0, cx1) = (x0 as u32 + c * w / cols, x0 as u32 + (c + 1) * w / cols);
            let (cy0, cy1) = (y0 as u32 + r * h / rows, y0 as u32 + (r + 1) * h / rows);
            let mut lo: Option<(f32, Color)> = None;
            let mut hi: Option<(f32, Color)> = None;
            for y in (cy0..cy1).step_by(step as usize) {
                for x in (cx0..cx1).step_by(step as usize) {
                    let p = px(x, y);
                    let l = luminance(p);
                    if lo.is_none_or(|(m, _)| l < m) {
                        lo = Some((l, p));
                    }
                    if hi.is_none_or(|(m, _)| l > m) {
                        hi = Some((l, p));
                    }
                }
            }
            out.extend(lo.map(|p| p.1));
            out.extend(hi.map(|p| p.1).filter(|h| Some(*h) != lo.map(|p| p.1)));
        }
    }
    out
}

impl crate::PanelStyle {
    /// This style with its backplate opaque enough that the text and the
    /// speaker reach [`WCAG_AA`] over every colour in `behind`. The text
    /// colours stay the theme's; only the backplate's opacity rises.
    pub fn readable_over(self, behind: &[Color]) -> Self {
        let alpha = [self.text_color, self.speaker]
            .into_iter()
            .map(|c| readable(Some(c), self.backplate, behind, WCAG_AA, Keep::Text).alpha)
            .fold(self.backplate.a, f32::max);
        Self {
            backplate: Color {
                a: alpha,
                ..self.backplate
            },
            ..self
        }
    }
}

/// [`samples`] of an RGBA8 image given as (width, height, pixels), such as
/// a blurred backdrop: every cell's darkest and lightest pixel.
pub fn samples_rgba(width: u32, height: u32, rgba: &[u8], cols: u32, rows: u32) -> Vec<Color> {
    let pic = Picture {
        width,
        height,
        pixels: std::sync::Arc::new(rgba.to_vec()),
    };
    samples(
        &pic,
        (0, 0, i64::from(width), i64::from(height)),
        cols,
        rows,
        1,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLATE: Color = Color::from_rgba(0.03, 0.04, 0.06, 0.45);

    #[test]
    fn a_dark_game_keeps_the_light_tint() {
        let dark = [
            Color::from_rgb(0.05, 0.05, 0.1),
            Color::from_rgb(0.2, 0.2, 0.3),
        ];
        let r = readable(None, PLATE, &dark, WCAG_AA, Keep::Text);
        assert_eq!(r.alpha, 0.45);
        assert_eq!(r.text, Color::WHITE);
        assert!(r.contrast >= WCAG_AA);
    }

    #[test]
    fn a_light_game_makes_the_tint_more_opaque() {
        let light = [
            Color::from_rgb(0.95, 0.93, 0.85),
            Color::from_rgb(1.0, 1.0, 1.0),
        ];
        let r = readable(None, PLATE, &light, WCAG_AA, Keep::Text);
        assert!(r.alpha > 0.45 && r.alpha < 1.0, "{r:?}");
        assert!(r.contrast >= WCAG_AA, "{r:?}");
        // One step less would not have reached the bar.
        let less = Color {
            a: r.alpha - 0.02,
            ..PLATE
        };
        assert!(worst_contrast(Color::WHITE, less, &light) < WCAG_AA);
    }

    #[test]
    fn unknown_backgrounds_need_the_most() {
        let r = readable(None, PLATE, &UNKNOWN, WCAG_AA, Keep::Text);
        assert!(r.contrast >= WCAG_AA);
        let light = [Color::from_rgb(0.8, 0.8, 0.8)];
        assert!(r.alpha >= readable(None, PLATE, &light, WCAG_AA, Keep::Text).alpha);
    }

    #[test]
    fn a_block_switches_ink_before_it_hides_more_of_the_game() {
        // A cream fill over a light game: dark text reaches the bar at the
        // opacity asked for, white would not.
        let cream = Color::from_rgba(0.93, 0.9, 0.8, 0.62);
        let light = [Color::from_rgb(0.85, 0.85, 0.8)];
        let r = readable(Some(Color::WHITE), cream, &light, WCAG_AA, Keep::Tint);
        assert_eq!(r.alpha, 0.62);
        assert!(luminance(r.text) < 0.1, "{r:?}");
        assert!(r.outline.r > 0.5, "light outline around dark text");
        // The game's own colour wins when it is readable.
        let navy = Color::from_rgb(0.05, 0.1, 0.35);
        let r = readable(Some(navy), cream, &light, WCAG_AA, Keep::Tint);
        assert_eq!(r.text, navy);
        // A mid-tone game colour just over 4.5 on paper (the song card's
        // #8d80a4 on its dark fill, 4.97) gives way to white: thin and
        // anti-aliased it measured 2.1 at its worst in a screenshot.
        let card = Color::from_rgb(0.114, 0.047, 0.212);
        let lilac = Color::from_rgb(0.553, 0.502, 0.643);
        let k = worst_contrast(lilac, card, &[]);
        assert!((4.5..WCAG_AA * GAME_COLOUR_MARGIN).contains(&k), "{k}");
        let r = readable(Some(lilac), card, &[], WCAG_AA, Keep::Tint);
        assert_eq!(r.text, Color::WHITE);
    }

    #[test]
    fn a_mid_grey_fill_still_reaches_the_bar() {
        // L = 0.19: neither white (4.37) nor near-black clear 4.5 at
        // 0.06 grey, black does.
        for g in [0.45, 0.47, 0.5, 0.53] {
            let fill = Color::from_rgb(g, g, g);
            let r = readable(None, fill, &[], WCAG_AA, Keep::Tint);
            assert!(r.contrast >= WCAG_AA, "grey {g}: {r:?}");
        }
    }

    #[test]
    fn contrast_is_measured_both_ways_of_blending() {
        let [enc, lin] = composite(Color::from_rgba(0.0, 0.0, 0.0, 0.5), Color::WHITE);
        assert!((enc.r - 0.5).abs() < 1e-6);
        // Half of white's light, encoded: about 0.735.
        assert!((lin.r - 0.735).abs() < 0.01, "{lin:?}");
    }

    #[test]
    fn samples_keep_thin_strokes() {
        // A grey picture with one white 1 px line: it must be in the samples.
        let (w, h) = (40u32, 20u32);
        let mut px = vec![0u8; (w * h * 4) as usize];
        for (i, p) in px.chunks_mut(4).enumerate() {
            let x = i as u32 % w;
            let v = if x == 13 { 255 } else { 90 };
            p.copy_from_slice(&[v, v, v, 255]);
        }
        let pic = Picture {
            width: w,
            height: h,
            pixels: std::sync::Arc::new(px),
        };
        let s = samples(&pic, (0, 0, 40, 20), 4, 2, 1);
        assert!(s.contains(&Color::WHITE), "{s:?}");
        assert!(samples(&pic, (100, 100, 5, 5), 4, 2, 1).is_empty());
    }
}
