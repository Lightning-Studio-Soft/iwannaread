//! Colours, in two layers:
//! - [`PanelStyle`]: what the overlay draws with. Its defaults are the "Clear"
//!   preset from the design report: white text with a dark outline on a 50–60%
//!   near-black backplate, 8–12 px corners, about 0.6 em padding.
//! - [`Theme`]: a named colour theme for everything around the text: the
//!   settings sheet, and the overlay's chrome (toolbar, picker, handles,
//!   speaker names, the backplate's tint). The translated text stays white with
//!   a dark outline in every theme, so a theme never costs readability.
//!
//! Users can add their own themes as TOML files (see `docs/themes.md`); they
//! start from a built-in theme and override colours by name.

use std::collections::BTreeMap;

use iced::Color;

/// The family name of the bundled Noto Sans CJK, which covers JA/ZH/KO and Latin.
pub const FONT_FAMILY: &str = "Noto Sans CJK JP";

/// The speaker-name colour of the default theme.
const DEFAULT_SPEAKER: Color = Color::from_rgb(1.0, 0.85, 0.55);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PanelStyle {
    pub text_size: f32,
    pub speaker_size: f32,
    pub text_color: Color,
    pub outline_color: Color,
    /// Outline thickness in logical pixels (the report recommends 2–3).
    pub outline: f32,
    pub backplate: Color,
    pub corner_radius: f32,
    pub accent: Color,
    /// Text on the accent (toolbar buttons when hovered or primary).
    pub on_accent: Color,
    /// Speaker names before the line.
    pub speaker: Color,
    /// Plates behind toolbars, the position grid and the picker's hint.
    pub chrome: Color,
    /// Toolbar buttons at rest, on the chrome plate.
    pub chrome_button: Color,
}

impl Default for PanelStyle {
    fn default() -> Self {
        Self {
            text_size: 30.0,
            speaker_size: 20.0,
            text_color: Color::WHITE,
            outline_color: Color::from_rgba(0.0, 0.0, 0.0, 0.92),
            outline: 2.0,
            backplate: Color::from_rgba(0.03, 0.04, 0.06, 0.58),
            corner_radius: 10.0,
            accent: Color::from_rgb(0.36, 0.66, 1.0),
            on_accent: hex(0x0a1220),
            speaker: DEFAULT_SPEAKER,
            chrome: Color::from_rgb(0.05, 0.06, 0.09),
            chrome_button: Color::from_rgb(0.10, 0.12, 0.16),
        }
    }
}

impl PanelStyle {
    /// Horizontal padding inside the backplate: about 0.45 em. Kept small so
    /// the panel covers as little of the game as possible.
    pub fn pad_x(&self) -> f32 {
        (self.text_size * 0.45).round()
    }

    /// Vertical padding inside the backplate: about 0.25 em, enough for the
    /// grip pill to sit in the top edge.
    pub fn pad_y(&self) -> f32 {
        (self.text_size * 0.25).round().max(8.0)
    }
}

/// The id of the theme used when none is chosen, or the chosen one is gone.
pub const DEFAULT_THEME: &str = "midnight";

/// A named colour theme.
#[derive(Debug, Clone, PartialEq)]
pub struct Theme {
    /// Stable id, stored in the settings (`theme = "sakura"`).
    pub id: String,
    pub name: String,
    /// One character shown in the settings header, from the bundled CJK font.
    pub mark: String,
    /// Dark or light: picks the iced base palette for widgets we don't style.
    pub dark: bool,
    /// A light decoration in the settings header.
    pub ornament: Ornament,
    pub colors: Colors,
}

/// A light decoration scattered over the settings header, drawn with glyphs
/// of the bundled CJK font.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Ornament {
    #[default]
    None,
    /// Cherry or wisteria blossoms: ❀ ✿.
    Petals,
    /// A night sky: ★ ☆.
    Stars,
    /// Sea waves: 〜.
    Waves,
    /// Embers or leaves: ✽.
    Sparks,
}

impl Ornament {
    pub const ALL: [Ornament; 5] = [
        Ornament::None,
        Ornament::Petals,
        Ornament::Stars,
        Ornament::Waves,
        Ornament::Sparks,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Ornament::None => "none",
            Ornament::Petals => "petals",
            Ornament::Stars => "stars",
            Ornament::Waves => "waves",
            Ornament::Sparks => "sparks",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|o| o.name() == s)
    }
}

/// Every colour a theme sets. The names are the keys of a theme file.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Colors {
    /// The settings sheet's page.
    pub background: Color,
    /// Cards on the page.
    pub surface: Color,
    /// Inputs, lists and the track of segmented controls.
    pub field: Color,
    pub text: Color,
    /// Secondary text: hints, section titles.
    pub muted: Color,
    pub border: Color,
    /// Selected and active things: sliders, toggles, the chosen segment.
    pub accent: Color,
    /// Text on the accent.
    pub on_accent: Color,
    /// The settings header's gradient.
    pub header_from: Color,
    pub header_to: Color,
    /// The overlay: the backplate's tint (its opacity is a setting).
    pub plate: Color,
    /// The overlay: toolbar and hint plates, and toolbar buttons at rest.
    pub chrome: Color,
    pub chrome_button: Color,
    /// The overlay: speaker names.
    pub speaker: Color,
}

/// The colour names a theme file may set, in display order.
pub const COLOR_KEYS: [&str; 14] = [
    "background",
    "surface",
    "field",
    "text",
    "muted",
    "border",
    "accent",
    "on_accent",
    "header_from",
    "header_to",
    "plate",
    "chrome",
    "chrome_button",
    "speaker",
];

impl Colors {
    fn slot(&mut self, key: &str) -> Option<&mut Color> {
        Some(match key {
            "background" => &mut self.background,
            "surface" => &mut self.surface,
            "field" => &mut self.field,
            "text" => &mut self.text,
            "muted" => &mut self.muted,
            "border" => &mut self.border,
            "accent" => &mut self.accent,
            "on_accent" => &mut self.on_accent,
            "header_from" => &mut self.header_from,
            "header_to" => &mut self.header_to,
            "plate" => &mut self.plate,
            "chrome" => &mut self.chrome,
            "chrome_button" => &mut self.chrome_button,
            "speaker" => &mut self.speaker,
            _ => return None,
        })
    }
}

const fn hex(v: u32) -> Color {
    Color::from_rgb8((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

/// Parse `#rgb`, `#rrggbb` or `#rrggbbaa` (the `#` is optional).
pub fn parse_hex(s: &str) -> Result<Color, String> {
    let h = s.trim().trim_start_matches('#');
    let bad = || format!("not a colour: {s:?} (use #rrggbb)");
    if !h.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(bad());
    }
    let byte = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).map_err(|_| bad());
    match h.len() {
        3 => {
            let n = |i: usize| u8::from_str_radix(&h[i..=i], 16).map(|v| v * 17);
            let (r, g, b) = (n(0), n(1), n(2));
            match (r, g, b) {
                (Ok(r), Ok(g), Ok(b)) => Ok(Color::from_rgb8(r, g, b)),
                _ => Err(bad()),
            }
        }
        6 => Ok(Color::from_rgb8(byte(0)?, byte(2)?, byte(4)?)),
        8 => Ok(Color::from_rgba8(
            byte(0)?,
            byte(2)?,
            byte(4)?,
            f32::from(byte(6)?) / 255.0,
        )),
        _ => Err(bad()),
    }
}

/// `#rrggbb` (or `#rrggbbaa` when not opaque).
pub fn to_hex(c: Color) -> String {
    let [r, g, b, a] = c.into_rgba8();
    if a == 255 {
        format!("#{r:02x}{g:02x}{b:02x}")
    } else {
        format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
    }
}

#[allow(clippy::too_many_arguments)]
fn theme(id: &str, name: &str, mark: &str, dark: bool, colors: Colors) -> Theme {
    Theme {
        id: id.into(),
        name: name.into(),
        mark: mark.into(),
        dark,
        ornament: Ornament::None,
        colors,
    }
}

/// The built-in themes, in the order the settings show them.
pub fn builtin() -> Vec<Theme> {
    let mut all = vec![
        // The overlay's original look: cool blue on near-black glass.
        theme(
            "midnight",
            "Midnight",
            "訳",
            true,
            Colors {
                background: hex(0x0f1117),
                surface: hex(0x181b25),
                field: hex(0x232838),
                text: hex(0xe9ecf4),
                muted: hex(0x9aa3b6),
                border: hex(0x2c3242),
                accent: Color::from_rgb(0.36, 0.66, 1.0),
                on_accent: hex(0x0a1220),
                header_from: hex(0x1d3157),
                header_to: hex(0x141826),
                plate: Color::from_rgb(0.03, 0.04, 0.06),
                chrome: Color::from_rgb(0.05, 0.06, 0.09),
                chrome_button: Color::from_rgb(0.10, 0.12, 0.16),
                speaker: DEFAULT_SPEAKER,
            },
        ),
        // Cherry blossom: petal pink on white, a deep plum backplate.
        theme(
            "sakura",
            "Sakura",
            "桜",
            false,
            Colors {
                background: hex(0xfff5f8),
                surface: hex(0xffffff),
                field: hex(0xfde7ee),
                text: hex(0x48283a),
                muted: hex(0x8a5f72),
                border: hex(0xf4cfdc),
                accent: hex(0xc2416e),
                on_accent: hex(0xffffff),
                header_from: hex(0xffc4d6),
                header_to: hex(0xffeef3),
                plate: hex(0x2a0f1c),
                chrome: hex(0x2e1222),
                chrome_button: hex(0x4a2236),
                speaker: hex(0xffb7cb),
            },
        ),
        // Night sky: indigo and soft violet starlight.
        theme(
            "yozora",
            "Yozora",
            "夜",
            true,
            Colors {
                background: hex(0x0d1024),
                surface: hex(0x161a37),
                field: hex(0x212649),
                text: hex(0xe7e8ff),
                muted: hex(0x9a9fd0),
                border: hex(0x2a3060),
                accent: hex(0xa594ff),
                on_accent: hex(0x120e2b),
                header_from: hex(0x33287a),
                header_to: hex(0x111430),
                plate: hex(0x0a0b1f),
                chrome: hex(0x10122b),
                chrome_button: hex(0x1f2350),
                speaker: hex(0xcbbcff),
            },
        ),
        // Green tea: whisked green on cream.
        theme(
            "matcha",
            "Matcha",
            "茶",
            false,
            Colors {
                background: hex(0xf3f6ec),
                surface: hex(0xfdfefa),
                field: hex(0xe5eed8),
                text: hex(0x2c3820),
                muted: hex(0x5f6e4f),
                border: hex(0xd3dfc2),
                accent: hex(0x4f7a2c),
                on_accent: hex(0xffffff),
                header_from: hex(0xc9e0aa),
                header_to: hex(0xf1f6e8),
                plate: hex(0x0d150a),
                chrome: hex(0x121c0e),
                chrome_button: hex(0x24331b),
                speaker: hex(0xcfe9a4),
            },
        ),
        // Autumn maple: ember orange on dark bark.
        theme(
            "momiji",
            "Momiji",
            "楓",
            true,
            Colors {
                background: hex(0x1a1110),
                surface: hex(0x251916),
                field: hex(0x33231f),
                text: hex(0xf8ebe5),
                muted: hex(0xbca196),
                border: hex(0x402c26),
                accent: hex(0xf27c3d),
                on_accent: hex(0x1a0b04),
                header_from: hex(0x6a2614),
                header_to: hex(0x201513),
                plate: hex(0x150a07),
                chrome: hex(0x1d100c),
                chrome_button: hex(0x3a2119),
                speaker: hex(0xffb877),
            },
        ),
        // Sea: teal and foam.
        theme(
            "umi",
            "Umi",
            "海",
            true,
            Colors {
                background: hex(0x0a1a20),
                surface: hex(0x10262e),
                field: hex(0x17343e),
                text: hex(0xe2f6f8),
                muted: hex(0x8bb2ba),
                border: hex(0x1f3f4a),
                accent: hex(0x37c6cf),
                on_accent: hex(0x03181b),
                header_from: hex(0x0f4a58),
                header_to: hex(0x0d2028),
                plate: hex(0x041014),
                chrome: hex(0x08181d),
                chrome_button: hex(0x153640),
                speaker: hex(0x9de9ed),
            },
        ),
        // Wisteria: lavender on white.
        theme(
            "fuji",
            "Fuji",
            "藤",
            false,
            Colors {
                background: hex(0xf7f3fd),
                surface: hex(0xffffff),
                field: hex(0xebe3f8),
                text: hex(0x31264a),
                muted: hex(0x6d6088),
                border: hex(0xddd0f0),
                accent: hex(0x7553c2),
                on_accent: hex(0xffffff),
                header_from: hex(0xd8c6f6),
                header_to: hex(0xf6f1fd),
                plate: hex(0x140d23),
                chrome: hex(0x1a122b),
                chrome_button: hex(0x33264f),
                speaker: hex(0xdccaff),
            },
        ),
        // Paper: warm washi and a brown ink accent.
        theme(
            "washi",
            "Washi",
            "紙",
            false,
            Colors {
                background: hex(0xf8f3e8),
                surface: hex(0xfffcf5),
                field: hex(0xefe5d1),
                text: hex(0x382f22),
                muted: hex(0x75684f),
                border: hex(0xe2d5bb),
                accent: hex(0x99602c),
                on_accent: hex(0xffffff),
                header_from: hex(0xead6b0),
                header_to: hex(0xf8f2e6),
                plate: hex(0x15100a),
                chrome: hex(0x1c160e),
                chrome_button: hex(0x3a2f20),
                speaker: hex(0xffd9a0),
            },
        ),
        // Ink: black and white with a vermilion seal.
        theme(
            "sumi",
            "Sumi",
            "墨",
            true,
            Colors {
                background: hex(0x0c0c0c),
                surface: hex(0x161616),
                field: hex(0x222222),
                text: hex(0xf2f2f2),
                muted: hex(0xa3a3a3),
                border: hex(0x2e2e2e),
                accent: hex(0xe8503f),
                on_accent: hex(0x000000),
                header_from: hex(0x2a2a2a),
                header_to: hex(0x111111),
                plate: hex(0x000000),
                chrome: hex(0x0a0a0a),
                chrome_button: hex(0x262626),
                speaker: hex(0xff9c8f),
            },
        ),
        // Maximum contrast: white on black, yellow accent.
        theme(
            "contrast",
            "High contrast",
            "字",
            true,
            Colors {
                background: hex(0x000000),
                surface: hex(0x000000),
                field: hex(0x1c1c1c),
                text: hex(0xffffff),
                muted: hex(0xd6d6d6),
                border: hex(0xffffff),
                accent: hex(0xffd400),
                on_accent: hex(0x000000),
                header_from: hex(0x000000),
                header_to: hex(0x000000),
                plate: hex(0x000000),
                chrome: hex(0x000000),
                chrome_button: hex(0x262626),
                speaker: hex(0xffd400),
            },
        ),
    ];
    for t in &mut all {
        t.ornament = match t.id.as_str() {
            "sakura" | "fuji" => Ornament::Petals,
            "yozora" => Ornament::Stars,
            "umi" => Ornament::Waves,
            "momiji" => Ornament::Sparks,
            _ => Ornament::None,
        };
    }
    all
}

/// The theme with `id`, else the default one (themes always has it first).
pub fn find<'a>(themes: &'a [Theme], id: &str) -> Option<&'a Theme> {
    themes
        .iter()
        .find(|t| t.id == id)
        .or_else(|| themes.iter().find(|t| t.id == DEFAULT_THEME))
        .or_else(|| themes.first())
}

impl Default for Theme {
    fn default() -> Self {
        builtin().swap_remove(0)
    }
}

impl Theme {
    /// A theme from a user's file: `base` with colours overridden by name.
    pub fn customised(
        base: &Theme,
        id: &str,
        name: Option<&str>,
        mark: Option<&str>,
        dark: Option<bool>,
        ornament: Option<&str>,
        colors: &BTreeMap<String, String>,
    ) -> Result<Theme, String> {
        let mut t = base.clone();
        t.id = id.to_owned();
        t.name = name.unwrap_or(id).to_owned();
        if let Some(m) = mark.and_then(|m| m.chars().next()) {
            t.mark = m.to_string();
        }
        if let Some(d) = dark {
            t.dark = d;
        }
        if let Some(o) = ornament {
            let names: Vec<&str> = Ornament::ALL.iter().map(|o| o.name()).collect();
            t.ornament = Ornament::parse(o)
                .ok_or_else(|| format!("unknown ornament {o:?}; known: {}", names.join(", ")))?;
        }
        for (k, v) in colors {
            let slot = t
                .colors
                .slot(k)
                .ok_or_else(|| format!("unknown colour {k:?}; known: {}", COLOR_KEYS.join(", ")))?;
            *slot = parse_hex(v).map_err(|e| format!("{k}: {e}"))?;
        }
        Ok(t)
    }

    /// The iced theme for widgets the sheet does not style itself (sliders,
    /// togglers, scrollbars).
    pub fn iced(&self) -> iced::Theme {
        let c = self.colors;
        let base = if self.dark {
            iced::theme::Palette::DARK
        } else {
            iced::theme::Palette::LIGHT
        };
        iced::Theme::custom(
            self.name.clone(),
            iced::theme::Palette {
                background: c.surface,
                text: c.text,
                primary: c.accent,
                ..base
            },
        )
    }

    /// `base` with this theme's chrome, accent, speaker colour and backplate
    /// tint. The backplate keeps its opacity, which is a setting of its own.
    pub fn panel_style(&self, base: PanelStyle) -> PanelStyle {
        let c = self.colors;
        PanelStyle {
            accent: c.accent,
            on_accent: c.on_accent,
            speaker: c.speaker,
            chrome: c.chrome,
            chrome_button: c.chrome_button,
            backplate: Color {
                a: base.backplate.a,
                ..c.plate
            },
            ..base
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::area::contrast;

    #[test]
    fn hex_round_trips_and_rejects_garbage() {
        assert_eq!(parse_hex("#ff8000").unwrap(), Color::from_rgb8(255, 128, 0));
        assert_eq!(parse_hex("f80").unwrap(), Color::from_rgb8(255, 136, 0));
        assert_eq!(to_hex(parse_hex("#C2416E").unwrap()), "#c2416e");
        assert_eq!(to_hex(parse_hex("#11223380").unwrap()), "#11223380");
        for bad in [
            "",
            "#12",
            "#12345",
            "#gg0000",
            "pink",
            "#ffffffffff",
            "#ff00é",
        ] {
            assert!(parse_hex(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn ids_are_unique_and_default_is_first() {
        let all = builtin();
        assert_eq!(all[0].id, DEFAULT_THEME);
        let mut ids: Vec<_> = all.iter().map(|t| t.id.as_str()).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), all.len());
        assert!(all.len() >= 10);
        assert_eq!(find(&all, "sakura").unwrap().name, "Sakura");
        assert_eq!(find(&all, "gone").unwrap().id, DEFAULT_THEME);
        for t in &all {
            assert_eq!(t.mark.chars().count(), 1, "{}", t.id);
        }
    }

    /// Every built-in theme passes WCAG 2.2 AA: 4.5:1 for text (secondary
    /// text included), 3:1 for controls against the page.
    #[test]
    fn builtin_themes_meet_wcag_aa() {
        let mut failures = Vec::new();
        for t in builtin() {
            let c = t.colors;
            let checks = [
                ("text/background", contrast(c.text, c.background), 7.0),
                ("text/surface", contrast(c.text, c.surface), 7.0),
                ("text/field", contrast(c.text, c.field), 4.5),
                ("muted/surface", contrast(c.muted, c.surface), 4.5),
                ("muted/background", contrast(c.muted, c.background), 4.5),
                ("on_accent/accent", contrast(c.on_accent, c.accent), 4.5),
                ("accent/surface", contrast(c.accent, c.surface), 3.0),
                ("text/header_from", contrast(c.text, c.header_from), 4.5),
                ("text/header_to", contrast(c.text, c.header_to), 4.5),
                ("white/plate", contrast(Color::WHITE, c.plate), 7.0),
                ("speaker/plate", contrast(c.speaker, c.plate), 7.0),
                (
                    "white/chrome_button",
                    contrast(Color::WHITE, c.chrome_button),
                    4.5,
                ),
                ("white/chrome", contrast(Color::WHITE, c.chrome), 7.0),
            ];
            let row: Vec<String> = checks
                .iter()
                .map(|(what, got, _)| format!("{what} {got:.1}"))
                .collect();
            eprintln!("{:<9} {}", t.id, row.join(" | "));
            for (what, got, min) in checks {
                if got < min {
                    failures.push(format!("{} {what}: {got:.2} < {min}", t.id));
                }
            }
        }
        assert!(failures.is_empty(), "{failures:#?}");
    }

    #[test]
    fn a_theme_file_overrides_colours_by_name() {
        let base = find(&builtin(), "sakura").unwrap().clone();
        let mut colors = BTreeMap::new();
        colors.insert("accent".to_owned(), "#ff0080".to_owned());
        let t = Theme::customised(
            &base,
            "mine",
            Some("Mine"),
            Some("猫です"),
            None,
            Some("stars"),
            &colors,
        )
        .unwrap();
        assert_eq!(t.id, "mine");
        assert_eq!(t.name, "Mine");
        assert_eq!(t.mark, "猫");
        assert_eq!(to_hex(t.colors.accent), "#ff0080");
        assert_eq!(t.colors.surface, base.colors.surface);
        assert_eq!(t.ornament, Ornament::Stars);
        assert!(
            Theme::customised(
                &base,
                "x",
                None,
                None,
                None,
                Some("hearts"),
                &BTreeMap::new()
            )
            .unwrap_err()
            .contains("hearts")
        );
        colors.insert("acent".to_owned(), "#000".to_owned());
        assert!(
            Theme::customised(&base, "x", None, None, None, None, &colors)
                .unwrap_err()
                .contains("acent")
        );
        colors.remove("acent");
        colors.insert("text".to_owned(), "red".to_owned());
        assert!(
            Theme::customised(&base, "x", None, None, None, None, &colors)
                .unwrap_err()
                .starts_with("text:")
        );
    }

    #[test]
    fn the_default_theme_keeps_the_original_overlay_colours() {
        let base = PanelStyle::default();
        assert_eq!(Theme::default().panel_style(base), base);
        let sakura = find(&builtin(), "sakura").unwrap().panel_style(base);
        assert_eq!(sakura.backplate.a, base.backplate.a);
        assert_eq!(sakura.text_color, Color::WHITE);
        assert_ne!(sakura.accent, base.accent);
    }
}
