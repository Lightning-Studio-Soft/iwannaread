//! The page's colours, made from the app's colour theme.
//!
//! The app's themes live in `iwr-ui` (`crates/ui/src/theme.rs`), which depends
//! on iced; this crate stays UI-free, so the app hands the colours over as a
//! [`ThemeColors`] (same names as `iwr_ui::theme::Colors`).
//!
//! A theme is dark or light, but a phone may prefer the other. The page has a
//! palette for each: the theme's own polarity uses its colours as they are;
//! the other one is a *companion* made from the theme (a light theme's dark
//! companion uses its overlay backplate and chrome; a dark theme's light
//! companion uses white with the theme's accent). Every text colour of both
//! palettes is then pushed toward black or white until it meets WCAG 2.2 AA
//! against every background it sits on, so even a user's own theme file
//! cannot make the page unreadable.

use std::fmt::Write as _;

/// An sRGB colour, 8 bits per channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub const WHITE: Rgb = Rgb::hex(0xffffff);
    pub const BLACK: Rgb = Rgb::hex(0x000000);

    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    /// `0xrrggbb`.
    pub const fn hex(v: u32) -> Self {
        Self::new((v >> 16) as u8, (v >> 8) as u8, v as u8)
    }

    /// From 0..=1 channels, rounded like `iced::Color::into_rgba8`.
    pub fn from_f32(r: f32, g: f32, b: f32) -> Self {
        let c = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        Self::new(c(r), c(g), c(b))
    }

    /// `#rrggbb`.
    pub fn css(self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }

    /// WCAG 2.2 relative luminance.
    pub fn luminance(self) -> f64 {
        let lin = |c: u8| {
            let c = f64::from(c) / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * lin(self.r) + 0.7152 * lin(self.g) + 0.0722 * lin(self.b)
    }

    /// `self` moved toward `other` by `t` (0 = self, 1 = other), in sRGB.
    pub fn mix(self, other: Rgb, t: f64) -> Rgb {
        let t = t.clamp(0.0, 1.0);
        let m = |a: u8, b: u8| (f64::from(a) + (f64::from(b) - f64::from(a)) * t).round() as u8;
        Rgb::new(m(self.r, other.r), m(self.g, other.g), m(self.b, other.b))
    }
}

/// WCAG 2.2 contrast ratio, 1..=21.
pub fn contrast(a: Rgb, b: Rgb) -> f64 {
    let (la, lb) = (a.luminance(), b.luminance());
    let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

fn worst(fg: Rgb, bgs: &[Rgb]) -> f64 {
    bgs.iter()
        .map(|&bg| contrast(fg, bg))
        .fold(f64::INFINITY, f64::min)
}

/// `fg`, or the closest colour toward black or white that reaches `min`
/// against every one of `bgs`.
pub fn ensure_contrast(fg: Rgb, bgs: &[Rgb], min: f64) -> Rgb {
    if worst(fg, bgs) >= min {
        return fg;
    }
    for step in 1..=50 {
        let t = f64::from(step) / 50.0;
        let candidates = [fg.mix(Rgb::BLACK, t), fg.mix(Rgb::WHITE, t)];
        let best = candidates
            .into_iter()
            .filter(|&c| worst(c, bgs) >= min)
            .max_by(|&a, &b| worst(a, bgs).total_cmp(&worst(b, bgs)));
        if let Some(c) = best {
            return c;
        }
    }
    // Neither end reaches `min` (the backgrounds disagree): the better end.
    if worst(Rgb::BLACK, bgs) >= worst(Rgb::WHITE, bgs) {
        Rgb::BLACK
    } else {
        Rgb::WHITE
    }
}

/// The app's colour theme, as the page needs it. Field names match
/// `iwr_ui::theme::Colors`; the app converts with `Color::into_rgba8`.
#[derive(Debug, Clone, PartialEq)]
pub struct ThemeColors {
    /// Shown nowhere yet; kept for logs.
    pub name: String,
    /// The theme is dark (`iwr_ui::theme::Theme::dark`).
    pub dark: bool,
    pub background: Rgb,
    pub surface: Rgb,
    pub field: Rgb,
    pub text: Rgb,
    pub muted: Rgb,
    pub border: Rgb,
    pub accent: Rgb,
    pub on_accent: Rgb,
    /// The overlay's backplate tint (dark in every built-in theme).
    pub plate: Rgb,
    pub chrome: Rgb,
    pub chrome_button: Rgb,
    /// Speaker names on the overlay's dark backplate.
    pub speaker: Rgb,
}

impl Default for ThemeColors {
    /// Midnight, the app's default theme (values copied from
    /// `crates/ui/src/theme.rs`).
    fn default() -> Self {
        Self {
            name: "Midnight".into(),
            dark: true,
            background: Rgb::hex(0x0f1117),
            surface: Rgb::hex(0x181b25),
            field: Rgb::hex(0x232838),
            text: Rgb::hex(0xe9ecf4),
            muted: Rgb::hex(0x9aa3b6),
            border: Rgb::hex(0x2c3242),
            accent: Rgb::from_f32(0.36, 0.66, 1.0),
            on_accent: Rgb::hex(0x0a1220),
            plate: Rgb::from_f32(0.03, 0.04, 0.06),
            chrome: Rgb::from_f32(0.05, 0.06, 0.09),
            chrome_button: Rgb::from_f32(0.10, 0.12, 0.16),
            speaker: Rgb::from_f32(1.0, 0.85, 0.55),
        }
    }
}

/// The colours of the page in one polarity. Every text colour meets WCAG AA
/// (4.5:1) on the backgrounds it is drawn on, and the main text 7:1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    pub dark: bool,
    /// The page.
    pub bg: Rgb,
    /// Cards (the current line, the header).
    pub surface: Rgb,
    /// Buttons.
    pub field: Rgb,
    pub text: Rgb,
    /// The original text, hints, the status label.
    pub muted: Rgb,
    pub border: Rgb,
    /// Focus rings, the current line's edge, pressed buttons (3:1, not text).
    pub accent: Rgb,
    pub on_accent: Rgb,
    /// Speaker names (text, 4.5:1).
    pub speaker: Rgb,
    /// The error badge and its text.
    pub danger: Rgb,
    pub on_danger: Rgb,
    /// Connection dot: live, connecting, offline (3:1, not text; the state is
    /// also written next to it).
    pub ok: Rgb,
    pub warn: Rgb,
    pub bad: Rgb,
}

/// The contrast every text colour must reach (WCAG 2.2 AA, normal text).
pub const AA_TEXT: f64 = 4.5;
/// The contrast the main text aims for (AAA).
pub const AAA_TEXT: f64 = 7.0;
/// The contrast of non-text UI (WCAG 2.2 1.4.11).
pub const AA_UI: f64 = 3.0;

/// Dark palettes keep backgrounds at or below this luminance (white text on
/// it is then 8:1 or more), light palettes at or above [`MIN_LIGHT_BG`]
/// (black text 12:1 or more). Every built-in theme is well inside both.
const MAX_DARK_BG: f64 = 0.08;
const MIN_LIGHT_BG: f64 = 0.55;

/// `c`, or the least mix of `c` toward `end` whose luminance passes `ok`.
fn fit_luminance(c: Rgb, end: Rgb, ok: impl Fn(f64) -> bool) -> Rgb {
    (0..=50)
        .map(|step| c.mix(end, f64::from(step) / 50.0))
        .find(|m| ok(m.luminance()))
        .unwrap_or(end)
}

impl ThemeColors {
    /// The page's palette for a device that prefers `dark`.
    pub fn palette(&self, dark: bool) -> Palette {
        let t = self;
        // Backgrounds first; text is then fitted to them.
        let (bg, surface, field, text, muted, border, accent_in, on_accent_in, speaker_in) =
            if dark == t.dark {
                (
                    t.background,
                    t.surface,
                    t.field,
                    t.text,
                    t.muted,
                    t.border,
                    t.accent,
                    t.on_accent,
                    // The theme's speaker colour is made for dark plates.
                    if dark { t.speaker } else { t.accent },
                )
            } else if dark {
                // A light theme's dark companion: its overlay plate and chrome.
                let surface = t.plate.mix(t.chrome_button, 0.45);
                let text = Rgb::WHITE.mix(t.speaker, 0.12);
                (
                    t.plate,
                    surface,
                    t.chrome_button,
                    text,
                    text.mix(t.plate, 0.38),
                    surface.mix(text, 0.16),
                    t.accent,
                    t.on_accent,
                    t.speaker,
                )
            } else {
                // A dark theme's light companion: white, tinted by its accent.
                let bg = Rgb::WHITE.mix(t.accent, 0.05);
                let text = t.background;
                (
                    bg,
                    Rgb::WHITE,
                    Rgb::WHITE.mix(t.accent, 0.12),
                    text,
                    text.mix(Rgb::WHITE, 0.42),
                    Rgb::WHITE.mix(t.accent, 0.25),
                    t.accent,
                    t.on_accent,
                    t.accent,
                )
            };
        // A user's theme may mix dark and light backgrounds, where no text
        // colour reads on both: keep every background on the palette's side.
        let side = |c: Rgb| {
            if dark {
                fit_luminance(c, Rgb::BLACK, |l| l <= MAX_DARK_BG)
            } else {
                fit_luminance(c, Rgb::WHITE, |l| l >= MIN_LIGHT_BG)
            }
        };
        let (bg, surface, field) = (side(bg), side(surface), side(field));
        let pages = [bg, surface];
        let text = ensure_contrast(text, &[bg, surface, field], AAA_TEXT);
        let muted = ensure_contrast(muted, &[bg, surface, field], AA_TEXT);
        let accent = ensure_contrast(accent_in, &pages, AA_UI);
        let on_accent = ensure_contrast(on_accent_in, &[accent], AA_TEXT);
        let speaker = ensure_contrast(speaker_in, &pages, AA_TEXT);
        let danger = Rgb::hex(0xb3261e);
        let on_danger = ensure_contrast(Rgb::WHITE, &[danger], AA_TEXT);
        let (ok, warn, bad) = if dark {
            (Rgb::hex(0x3ecf8e), Rgb::hex(0xf5b84a), Rgb::hex(0xff6b6b))
        } else {
            (Rgb::hex(0x1a7f4b), Rgb::hex(0xa35f00), Rgb::hex(0xc62828))
        };
        Palette {
            dark,
            bg,
            surface,
            field,
            text,
            muted,
            border,
            accent,
            on_accent,
            speaker,
            danger,
            on_danger,
            ok: ensure_contrast(ok, &pages, AA_UI),
            warn: ensure_contrast(warn, &pages, AA_UI),
            bad: ensure_contrast(bad, &pages, AA_UI),
        }
    }
}

impl Palette {
    /// The palette as CSS custom properties (one declaration block's body).
    pub fn css_vars(&self) -> String {
        let mut s = format!("color-scheme:{};", if self.dark { "dark" } else { "light" });
        for (name, c) in [
            ("bg", self.bg),
            ("surface", self.surface),
            ("field", self.field),
            ("text", self.text),
            ("muted", self.muted),
            ("border", self.border),
            ("accent", self.accent),
            ("on-accent", self.on_accent),
            ("speaker", self.speaker),
            ("danger", self.danger),
            ("on-danger", self.on_danger),
            ("ok", self.ok),
            ("warn", self.warn),
            ("bad", self.bad),
        ] {
            let _ = write!(s, "--{name}:{};", c.css());
        }
        s
    }
}

/// `theme.css`: the theme's own polarity by default, the device's preferred
/// one under `prefers-color-scheme`, and the page's manual choice
/// (`<html data-look="light|dark">`) over both.
pub(crate) fn theme_css(theme: &ThemeColors) -> String {
    let dark = theme.palette(true).css_vars();
    let light = theme.palette(false).css_vars();
    let own = if theme.dark { &dark } else { &light };
    format!(
        "/* iwannaread phone view: theme {name:?} */\n\
         :root{{{own}}}\n\
         @media (prefers-color-scheme: light){{:root:not([data-look]){{{light}}}}}\n\
         @media (prefers-color-scheme: dark){{:root:not([data-look]){{{dark}}}}}\n\
         :root[data-look=light]{{{light}}}\n\
         :root[data-look=dark]{{{dark}}}\n",
        name = theme.name.replace(['*', '/'], ""),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contrast_matches_wcag_reference_values() {
        assert!((contrast(Rgb::WHITE, Rgb::BLACK) - 21.0).abs() < 1e-9);
        assert!((contrast(Rgb::WHITE, Rgb::WHITE) - 1.0).abs() < 1e-9);
        // #767676 on white is the classic 4.54:1.
        let c = contrast(Rgb::hex(0x767676), Rgb::WHITE);
        assert!((c - 4.54).abs() < 0.01, "{c}");
    }

    #[test]
    fn ensure_contrast_keeps_good_colours_and_fixes_bad_ones() {
        let bg = Rgb::hex(0xffffff);
        let good = Rgb::hex(0x333333);
        assert_eq!(ensure_contrast(good, &[bg], 4.5), good);
        let pale = Rgb::hex(0xffb7cb);
        let fixed = ensure_contrast(pale, &[bg], 4.5);
        assert!(contrast(fixed, bg) >= 4.5);
        assert_ne!(fixed, Rgb::BLACK, "should darken only as far as needed");
        let dark_bg = Rgb::hex(0x101010);
        let fixed = ensure_contrast(Rgb::hex(0x404040), &[dark_bg], 7.0);
        assert!(contrast(fixed, dark_bg) >= 7.0);
    }

    #[test]
    fn midnight_dark_uses_the_theme_colours_unchanged() {
        let t = ThemeColors::default();
        let p = t.palette(true);
        assert_eq!(p.bg, t.background);
        assert_eq!(p.surface, t.surface);
        assert_eq!(p.text, t.text);
        assert_eq!(p.muted, t.muted);
        assert_eq!(p.accent, t.accent);
        assert_eq!(p.speaker, t.speaker);
        assert_eq!(t.accent.css(), "#5ca8ff");
        assert_eq!(t.speaker.css(), "#ffd98c");
    }

    fn check(p: &Palette, what: &str) -> Vec<String> {
        let mut bad = Vec::new();
        let mut need = |name: &str, fg: Rgb, bgs: &[Rgb], min: f64| {
            for &bg in bgs {
                let c = contrast(fg, bg);
                if c < min {
                    bad.push(format!(
                        "{what} {name} {} on {}: {c:.2} < {min}",
                        fg.css(),
                        bg.css()
                    ));
                }
            }
        };
        need("text", p.text, &[p.bg, p.surface, p.field], AAA_TEXT);
        need("muted", p.muted, &[p.bg, p.surface, p.field], AA_TEXT);
        need("speaker", p.speaker, &[p.bg, p.surface], AA_TEXT);
        need("accent", p.accent, &[p.bg, p.surface], AA_UI);
        need("on_accent", p.on_accent, &[p.accent], AA_TEXT);
        need("on_danger", p.on_danger, &[p.danger], AA_TEXT);
        need("ok", p.ok, &[p.bg, p.surface], AA_UI);
        need("warn", p.warn, &[p.bg, p.surface], AA_UI);
        need("bad", p.bad, &[p.bg, p.surface], AA_UI);
        bad
    }

    /// Sakura, as in `crates/ui/src/theme.rs`.
    fn sakura() -> ThemeColors {
        ThemeColors {
            name: "Sakura".into(),
            dark: false,
            background: Rgb::hex(0xfff5f8),
            surface: Rgb::hex(0xffffff),
            field: Rgb::hex(0xfde7ee),
            text: Rgb::hex(0x48283a),
            muted: Rgb::hex(0x8a5f72),
            border: Rgb::hex(0xf4cfdc),
            accent: Rgb::hex(0xc2416e),
            on_accent: Rgb::hex(0xffffff),
            plate: Rgb::hex(0x2a0f1c),
            chrome: Rgb::hex(0x2e1222),
            chrome_button: Rgb::hex(0x4a2236),
            speaker: Rgb::hex(0xffb7cb),
        }
    }

    #[test]
    fn named_themes_meet_wcag_aa_in_both_polarities() {
        let mut bad = Vec::new();
        for t in [ThemeColors::default(), sakura()] {
            for dark in [true, false] {
                bad.extend(check(&t.palette(dark), &format!("{} dark={dark}", t.name)));
            }
        }
        assert!(bad.is_empty(), "{bad:#?}");
        // Sakura's own (light) palette keeps its page colours.
        let p = sakura().palette(false);
        assert_eq!(p.bg, Rgb::hex(0xfff5f8));
        assert_eq!(p.text, Rgb::hex(0x48283a));
    }

    /// Any theme at all, even random colours from a user's theme file, gives
    /// both palettes AA contrast.
    #[test]
    fn random_themes_meet_wcag_aa_in_both_polarities() {
        let mut seed: u64 = 0x5eed_1234_abcd_0001;
        let mut next = move || {
            // xorshift64*
            seed ^= seed >> 12;
            seed ^= seed << 25;
            seed ^= seed >> 27;
            let v = seed.wrapping_mul(0x2545_f491_4f6c_dd1d);
            Rgb::hex((v >> 40) as u32 & 0xff_ffff)
        };
        let mut bad = Vec::new();
        for i in 0..3000 {
            let t = ThemeColors {
                name: format!("random{i}"),
                dark: i % 2 == 0,
                background: next(),
                surface: next(),
                field: next(),
                text: next(),
                muted: next(),
                border: next(),
                accent: next(),
                on_accent: next(),
                plate: next(),
                chrome: next(),
                chrome_button: next(),
                speaker: next(),
            };
            for dark in [true, false] {
                bad.extend(check(&t.palette(dark), &format!("{} dark={dark}", t.name)));
            }
        }
        assert!(
            bad.is_empty(),
            "{} failures: {:#?}",
            bad.len(),
            &bad[..bad.len().min(20)]
        );
    }

    #[test]
    fn mixed_backgrounds_are_pulled_to_the_palette_side() {
        let t = ThemeColors {
            surface: Rgb::hex(0xf0f0f0), // a light card in a dark theme
            ..ThemeColors::default()
        };
        let p = t.palette(true);
        assert!(p.surface.luminance() <= MAX_DARK_BG);
        assert!(check(&p, "mixed").is_empty());
    }

    #[test]
    fn theme_css_has_both_palettes_and_the_manual_override() {
        let css = theme_css(&ThemeColors::default());
        assert!(css.contains("@media (prefers-color-scheme: light)"));
        assert!(css.contains(":root[data-look=dark]"));
        assert!(css.contains("--speaker:#ffd98c;"));
        assert!(!css.contains("</"), "no markup in CSS");
        let evil = ThemeColors {
            name: "*/ body{display:none} /*".into(),
            ..ThemeColors::default()
        };
        let css = theme_css(&evil);
        assert_eq!(css.matches("*/").count(), 1, "{css}");
    }
}
