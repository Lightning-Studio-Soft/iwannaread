//! The overlay's content, platform-neutral: the geometry in physical surface
//! pixels (what the Win32 side needs for its input windows and the test's
//! probe points) and the iced view that draws it.
//!
//! Two things are drawn, as iwannaread does:
//! - the subtitle panel (bottom centre): the source line, its translation and
//!   the grip, which stays clickable in Reading mode;
//! - an in-place translation block over where the game drew its text (area
//!   mode's "replace" look).

use iced_wgpu::Renderer;
use iced_widget::core::alignment::Horizontal;
use iced_widget::core::font::Weight;
use iced_widget::core::{Background, Border, Color, Element, Font, Length, Theme};
use iced_widget::{Space, column, container, pin, stack, text};

/// Straight (not premultiplied) sRGB colours with their alpha, as `[r, g, b, a]`.
pub const PANEL_BG: [u8; 4] = [16, 24, 40, 180];
pub const GRIP: [u8; 4] = [234, 138, 20, 255];
pub const BLOCK_BG: [u8; 4] = [250, 246, 235, 235];
const SOURCE_FG: [u8; 4] = [196, 208, 228, 255];
const BLOCK_FG: [u8; 4] = [24, 24, 28, 255];

fn color(c: [u8; 4]) -> Color {
    Color::from_rgba8(c[0], c[1], c[2], c[3] as f32 / 255.0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }

    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }

    pub fn json(&self) -> String {
        format!("[{},{},{},{}]", self.x, self.y, self.w, self.h)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Click-through, except the grip.
    Reading,
    /// The panel takes the pointer and can be dragged.
    Arrange,
}

pub struct Scene {
    pub mode: Mode,
    /// The surface's DPI (96 = scale 1).
    pub dpi: u32,
    /// The surface size in physical pixels (its monitor).
    pub size: (i32, i32),
    /// The subtitle panel, physical pixels relative to the surface.
    pub panel: Rect,
    pub source: String,
    pub text: String,
    pub block_text: String,
}

impl Scene {
    pub fn new(size: (i32, i32), dpi: u32) -> Self {
        let dpi = if dpi == 0 { 96 } else { dpi };
        Self {
            mode: Mode::Reading,
            dpi,
            size,
            panel: default_panel(size, dpi),
            source: "「おはようございます。今日もいい天気ですね。」".into(),
            text: "\u{201c}Good morning. Lovely weather again today.\u{201d}".into(),
            block_text: "The festival starts at six. Don't be late!".into(),
        }
    }

    pub fn scale(&self) -> f32 {
        self.dpi as f32 / 96.0
    }

    fn s(&self, v: f32) -> i32 {
        (v * self.scale()).round() as i32
    }

    /// A new monitor or DPI: the panel goes back to its default place.
    pub fn relayout(&mut self, size: (i32, i32), dpi: u32) {
        self.size = size;
        self.dpi = if dpi == 0 { 96 } else { dpi };
        self.panel = default_panel(self.size, self.dpi);
    }

    pub fn grip(&self) -> Rect {
        Rect::new(
            self.panel.x + self.s(8.0),
            self.panel.y + self.s(8.0),
            self.s(36.0),
            self.s(36.0),
        )
    }

    /// The in-place block: upper left, where a game's text box would be.
    pub fn block(&self) -> Rect {
        Rect::new(
            (self.size.0 as f32 * 0.12) as i32,
            (self.size.1 as f32 * 0.14) as i32,
            self.s(560.0),
            self.s(120.0),
        )
    }

    /// Where the overlay takes the pointer, in surface pixels.
    pub fn input_rects(&self) -> Vec<Rect> {
        match self.mode {
            Mode::Reading => vec![self.grip()],
            Mode::Arrange => vec![self.panel],
        }
    }

    /// Points the test reads pixels at and clicks at, in surface pixels:
    /// `(name, x, y)`.
    pub fn probe_points(&self) -> Vec<(&'static str, i32, i32)> {
        let (p, g, b) = (self.panel, self.grip(), self.block());
        vec![
            // Nothing drawn: above the panel, below the block.
            ("transparent", p.x + p.w / 2, p.y - self.s(250.0)),
            // The panel's background, bottom left (under the grip, left of the text).
            ("panel_bg", p.x + self.s(20.0), p.y + p.h - self.s(20.0)),
            ("grip", g.x + g.w / 2, g.y + g.h / 2),
            // The block's background, bottom left corner inside the radius.
            ("block_bg", b.x + self.s(8.0), b.y + b.h - self.s(8.0)),
            // Clicks: the panel's body (text area) and the block.
            ("panel_body", p.x + p.w / 2, p.y + p.h - p.h / 4),
            ("block_body", b.x + b.w / 2, b.y + b.h / 2),
        ]
    }

    fn logical(&self, v: i32) -> f32 {
        v as f32 / self.scale()
    }

    pub fn view(&self) -> Element<'_, (), Theme, Renderer> {
        let arrange = self.mode == Mode::Arrange;
        let border = move |radius: f32| Border {
            color: if arrange {
                color(GRIP)
            } else {
                Color::TRANSPARENT
            },
            width: if arrange { 2.0 } else { 0.0 },
            radius: radius.into(),
            ..Border::default()
        };
        let words = container(
            column![
                text(self.source.as_str()).size(18).color(color(SOURCE_FG)),
                text(self.text.as_str())
                    .size(30)
                    .color(Color::WHITE)
                    .font(Font {
                        weight: Weight::Bold,
                        ..Font::DEFAULT
                    }),
            ]
            .spacing(10),
        )
        .padding(iced_widget::core::Padding {
            top: 22.0,
            right: 28.0,
            bottom: 18.0,
            left: 64.0,
        })
        .width(Length::Fill)
        .height(Length::Fill);
        let grip =
            container(Space::new().width(36.0).height(36.0)).style(|_: &Theme| container::Style {
                background: Some(Background::Color(color(GRIP))),
                border: Border {
                    radius: 6.0.into(),
                    ..Border::default()
                },
                ..container::Style::default()
            });
        let label = container(if arrange {
            text("Arrange: drag to move").size(14).color(color(GRIP))
        } else {
            text("")
        })
        .width(Length::Fill)
        .align_x(Horizontal::Right)
        .padding(10);
        let panel = container(stack![words, pin(grip).x(8.0).y(8.0), label])
            .width(self.logical(self.panel.w))
            .height(self.logical(self.panel.h))
            .style(move |_: &Theme| container::Style {
                background: Some(Background::Color(color(PANEL_BG))),
                border: border(14.0),
                ..container::Style::default()
            });
        let b = self.block();
        let block = container(
            text(self.block_text.as_str())
                .size(24)
                .color(color(BLOCK_FG))
                .font(Font {
                    weight: Weight::Semibold,
                    ..Font::DEFAULT
                }),
        )
        .padding(18)
        .width(self.logical(b.w))
        .height(self.logical(b.h))
        .style(move |_: &Theme| container::Style {
            background: Some(Background::Color(color(BLOCK_BG))),
            border: border(8.0),
            ..container::Style::default()
        });
        stack![
            pin(block).x(self.logical(b.x)).y(self.logical(b.y)),
            pin(panel)
                .x(self.logical(self.panel.x))
                .y(self.logical(self.panel.y)),
        ]
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
    }
}

/// The default subtitle placement (as S6 and iwr_surface::placement): bottom
/// centre, 70% wide (at most 1400 logical px), 170 logical px high, 8% off the
/// bottom.
pub fn default_panel(size: (i32, i32), dpi: u32) -> Rect {
    let scale = dpi as f32 / 96.0;
    let (w, h) = size;
    let pw = ((w as f32 * 0.70) as i32).min((1400.0 * scale).round() as i32);
    let ph = (170.0 * scale).round() as i32;
    let x = (w - pw) / 2;
    let y = (h as f32 - h as f32 * 0.08) as i32 - ph;
    Rect::new(x, y.max(0), pw, ph)
}

fn srgb_to_linear(c: f64) -> f64 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(l: f64) -> f64 {
    if l <= 0.003_130_8 {
        l * 12.92
    } else {
        1.055 * l.powf(1.0 / 2.4) - 0.055
    }
}

/// What a straight colour `fg` drawn by iced over a transparent clear should
/// look like once DWM puts it over `bg`, for an sRGB swap chain view (iced's
/// default, colours blended in linear light): iced stores
/// `to_srgb(linear(c) × a)` with alpha `a`, and DWM composes the
/// premultiplied pixel in sRGB space, `stored + bg × (1 − a)`.
pub fn expected_over(fg: [u8; 4], bg: [u8; 3]) -> [u8; 3] {
    let a = fg[3] as f64 / 255.0;
    let mut out = [0u8; 3];
    for i in 0..3 {
        let stored = linear_to_srgb(srgb_to_linear(fg[i] as f64 / 255.0) * a);
        let v = stored + bg[i] as f64 / 255.0 * (1.0 - a);
        out[i] = (v * 255.0).round().clamp(0.0, 255.0) as u8;
    }
    out
}

/// The same with the colour blended in sRGB space (`web-colors`, or a UNORM
/// view): `c × a + bg × (1 − a)`.
pub fn expected_over_gamma(fg: [u8; 4], bg: [u8; 3]) -> [u8; 3] {
    let a = fg[3] as f64 / 255.0;
    let mut out = [0u8; 3];
    for i in 0..3 {
        let v = fg[i] as f64 * a + bg[i] as f64 * (1.0 - a);
        out[i] = v.round().clamp(0.0, 255.0) as u8;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panel_scales_with_dpi() {
        let s = Scene::new((3840, 2160), 168);
        assert_eq!(s.panel.h, 298); // round(170 × 1.75), as S6
        assert_eq!(s.panel.w, 2450); // 1400 × 1.75 < 70% of 3840
        let s = Scene::new((2560, 1440), 96);
        assert_eq!(s.panel, Rect::new(580, 1154, 1400, 170));
    }

    #[test]
    fn probe_points_land_where_they_should() {
        for (size, dpi) in [((3840, 2160), 168), ((2560, 1440), 96)] {
            let s = Scene::new(size, dpi);
            let (p, g, b) = (s.panel, s.grip(), s.block());
            let pt = |n: &str| {
                s.probe_points()
                    .into_iter()
                    .find(|(k, _, _)| *k == n)
                    .map(|(_, x, y)| (x, y))
                    .unwrap()
            };
            let (x, y) = pt("transparent");
            assert!(!p.contains(x, y) && !b.contains(x, y) && y > b.y + b.h);
            let (x, y) = pt("panel_bg");
            assert!(p.contains(x, y) && !g.contains(x, y));
            let (x, y) = pt("grip");
            assert!(g.contains(x, y));
            let (x, y) = pt("block_bg");
            assert!(b.contains(x, y));
            let (x, y) = pt("panel_body");
            assert!(p.contains(x, y) && !g.contains(x, y));
            // Reading mode takes only the grip; Arrange the whole panel.
            assert_eq!(s.input_rects(), vec![g]);
        }
    }

    #[test]
    fn blends() {
        // Opaque and fully transparent are exact either way.
        assert_eq!(expected_over(GRIP, [40, 120, 200]), [234, 138, 20]);
        assert_eq!(expected_over([9, 9, 9, 0], [40, 120, 200]), [40, 120, 200]);
        assert_eq!(expected_over_gamma(PANEL_BG, [40, 120, 200]), [23, 52, 87]);
        // Linear-light blending stores a lighter premultiplied colour (the
        // sRGB curve is concave: to_srgb(lin × a) > srgb × a).
        let lin = expected_over(PANEL_BG, [40, 120, 200]);
        assert_eq!(lin, [24, 54, 92]);
    }
}
