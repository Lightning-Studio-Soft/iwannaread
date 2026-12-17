//! Area mode: the user picks a region of the screen, and its text is shown
//! translated **in place** (each block drawn over its original, same position
//! and shape) or as a **translated copy** in a movable panel, for example on
//! another monitor. Also the picker itself.
//!
//! Coordinates here are local to the surface (or panel) that draws them; the
//! overlay maps them from global coordinates with `iwr_surface::placement`.

use iced::advanced::graphics::text::Paragraph as ShapedParagraph;
use iced::advanced::text::{Paragraph as _, Text};
use iced::alignment::Vertical;
use iced::font::Weight;
use iced::widget::text::{Alignment as TextAlign, Ellipsis, LineHeight, Shaping, Wrapping};
use iced::widget::{Space, column, container, image, pin, row, stack, text};
use iced::{Background, Border, Color, Element, Length, Pixels, Size};
use iwr_core::Rect;

use crate::panel::{
    GRIP_HEIGHT, GRIP_WIDTH, Ink, PanelChrome, Tool, font, outlined_ink, solid, tool_row,
    with_alpha,
};
use crate::theme::PanelStyle;

/// The smallest text a block may shrink to before it grows instead.
pub const BLOCK_MIN_TEXT: f32 = 11.0;
/// The largest text a block uses, however tall its box.
pub const BLOCK_MAX_TEXT: f32 = 64.0;
/// Fills hide the original text, so they are nearly opaque by default.
pub const DEFAULT_FILL: Color = Color::from_rgba(0.03, 0.04, 0.06, 0.9);
/// Picker action bar size, used to place it before layout.
pub const PICKER_BAR: Size = Size::new(520.0, 46.0);
/// Height of the picker's hint pill, and how close to the top the selection
/// may come before the pill moves to the bottom.
pub const HINT_H: f32 = 56.0;
pub const HINT_ZONE: f32 = 140.0;

/// Where a monitor's picker hint pill goes, in surface coordinates: top
/// centre, or bottom centre when the selection is near the top.
pub fn picker_hint_rect(size: Size, bottom: bool) -> Rect {
    let w = 640.0_f32.min(size.width);
    let y = if bottom {
        size.height - 16.0 - HINT_H
    } else {
        16.0
    };
    Rect::new((size.width - w) / 2.0, y, w, HINT_H)
}

/// Inner padding of a block box, kept small so the text keeps the box's shape.
pub fn block_padding(rect_height: f32) -> f32 {
    (rect_height * 0.08).clamp(1.0, 6.0)
}

/// Outline thickness for a given text size.
pub fn block_outline(size: f32) -> f32 {
    (size / 16.0).clamp(1.0, 2.0)
}

/// The laid-out size of `content` at `size`, wrapped to `width`, in the
/// bundled font, the same way the block's text widget lays it out.
pub fn measure(content: &str, size: f32, width: f32) -> Size {
    let p = ShapedParagraph::with_text(Text {
        content,
        bounds: Size::new(width.max(1.0), f32::INFINITY),
        size: Pixels(size),
        line_height: LineHeight::default(),
        font: font(Weight::Normal),
        align_x: TextAlign::Default,
        align_y: Vertical::Top,
        shaping: Shaping::default(),
        wrapping: Wrapping::WordOrGlyph,
        ellipsis: Ellipsis::None,
        hint_factor: None,
        letter_spacing: None,
    });
    p.min_bounds()
}

/// The widest space-separated word of `content` at `size`, on one line.
/// Words with CJK characters do not count: those lines may break anywhere.
fn widest_word(content: &str, size: f32) -> f32 {
    content
        .split_whitespace()
        .filter(|w| !w.chars().any(is_cjk))
        .map(|w| measure(w, size, f32::MAX).width)
        .fold(0.0, f32::max)
}

/// Kana, kanji, hangul and fullwidth forms.
fn is_cjk(c: char) -> bool {
    matches!(c as u32,
        0x3000..=0x30FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF
        | 0xFF00..=0xFFEF)
}

/// The result of fitting a translation into a block.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fit {
    pub size: f32,
    /// The text's laid-out height at `size`.
    pub height: f32,
    /// False when it does not fit even at [`BLOCK_MIN_TEXT`]; the block then
    /// grows downwards to `height`.
    pub fits: bool,
}

/// The largest text size in `[min, max]` (0.5 px steps) at which `content`
/// fits inside `bounds` (wrapping allowed). Binary search: the laid-out height
/// grows monotonically with the size.
pub fn fit_text(content: &str, bounds: Size, min: f32, max: f32) -> Fit {
    // Hinting at the real scale factor can widen glyphs slightly; keep 3% spare.
    let width = (bounds.width * 0.97).max(1.0);
    let height = bounds.height;
    let max = max.max(min);
    // A size fits only if every word stays whole: blocks wrap glyph by glyph
    // when a word is wider than the line, which "fits" as "Perfe / ct!".
    let try_size = |s: f32| {
        let m = measure(content, s, width);
        let whole = widest_word(content, s) <= width + 0.5;
        (
            whole && m.width <= width + 0.5 && m.height <= height + 0.5,
            m.height,
        )
    };
    if content.trim().is_empty() {
        return Fit {
            size: min,
            height: 0.0,
            fits: true,
        };
    }
    let (ok, h) = try_size(max);
    if ok {
        return Fit {
            size: max,
            height: h,
            fits: true,
        };
    }
    let (ok, h) = try_size(min);
    if !ok {
        return Fit {
            size: min,
            height: h,
            fits: false,
        };
    }
    let (mut lo, mut lo_h, mut hi) = (min, h, max);
    while hi - lo > 0.5 {
        let mid = ((lo + hi) / 2.0 * 2.0).floor() / 2.0;
        if mid <= lo {
            break;
        }
        let (ok, h) = try_size(mid);
        if ok {
            lo = mid;
            lo_h = h;
        } else {
            hi = mid;
        }
    }
    Fit {
        size: lo,
        height: lo_h,
        fits: true,
    }
}

/// WCAG relative luminance of an sRGB colour.
pub fn luminance(c: Color) -> f32 {
    let lin = |v: f32| {
        if v <= 0.03928 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b)
}

/// WCAG contrast ratio between two opaque colours (1..=21).
pub fn contrast(a: Color, b: Color) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// Text and outline colours for a block on `fill`: the original text colour
/// when it reaches 4.5:1 against the fill (so the translation looks like the
/// game's own text), otherwise white or near-black, whichever contrasts more.
pub fn ink_for(fill: Color, original: Option<Color>) -> (Color, Color) {
    let opaque = Color { a: 1.0, ..fill };
    let text = match original {
        Some(c) if contrast(Color { a: 1.0, ..c }, opaque) >= 4.5 => Color { a: 1.0, ..c },
        _ => {
            let white = Color::WHITE;
            let dark = Color::from_rgb(0.06, 0.06, 0.08);
            if contrast(white, opaque) >= contrast(dark, opaque) {
                white
            } else {
                dark
            }
        }
    };
    // The outline pushes away from the background: dark around text lighter
    // than its fill, light around darker text. Keying it on the text alone
    // gave mid-tone text on a dark fill a white halo.
    let outline = if luminance(text) >= luminance(opaque) {
        Color::from_rgba(0.0, 0.0, 0.0, 0.85)
    } else {
        Color::from_rgba(1.0, 1.0, 1.0, 0.85)
    };
    (text, outline)
}

/// One translated block, ready to draw.
#[derive(Debug, Clone, Copy)]
pub struct BlockView<'a> {
    /// Box in the drawing surface's coordinates (already grown if needed).
    pub rect: Rect,
    pub text: &'a str,
    pub size: f32,
    pub fill: Color,
    pub color: Color,
    pub outline: Color,
    pub align: TextAlign,
    /// The whole block's opacity, fill and text, 0 to 1: the per-block crossfade
    /// (1 when it is not fading).
    pub alpha: f32,
}

/// Each block as a filled box with its fitted, outlined text, positioned for
/// a `stack` over the surface.
pub fn blocks<'a, M: 'a>(views: &[BlockView<'a>]) -> Vec<Element<'a, M>> {
    views
        .iter()
        .map(|b| {
            let pad = block_padding(b.rect.height);
            let ink = Ink {
                size: b.size,
                weight: Weight::Normal,
                color: b.color,
                outline_color: b.outline,
                outline: block_outline(b.size),
                alpha: b.alpha,
                align: b.align,
                wrapping: Wrapping::WordOrGlyph,
            };
            let fill = with_alpha(b.fill, b.alpha);
            pin(container(outlined_ink(b.text, ink))
                .padding(pad)
                .width(b.rect.width)
                .height(b.rect.height)
                .align_y(Vertical::Center)
                .style(move |_| container::Style {
                    background: Some(Background::Color(fill)),
                    border: Border {
                        radius: 3.0.into(),
                        ..Border::default()
                    },
                    ..container::Style::default()
                }))
            .x(b.rect.x)
            .y(b.rect.y)
            .into()
        })
        .collect()
}

/// The fit bounds for a block box: its size minus padding and outline.
pub fn fit_bounds(rect: &Rect, size_hint: f32) -> Size {
    let pad = block_padding(rect.height);
    let o = block_outline(size_hint);
    Size::new(
        (rect.width - 2.0 * (pad + o)).max(1.0),
        (rect.height - 2.0 * (pad + o)).max(1.0),
    )
}

/// An outline drawn around the area in Arrange mode.
pub fn area_outline<'a, M: 'a>(rect: Rect, style: PanelStyle) -> Element<'a, M> {
    let accent = style.accent;
    pin(
        container(Space::new().width(rect.width).height(rect.height)).style(move |_| {
            container::Style {
                border: Border {
                    color: accent,
                    width: 2.0,
                    radius: 4.0.into(),
                    ..Border::default()
                },
                ..container::Style::default()
            }
        }),
    )
    .x(rect.x)
    .y(rect.y)
    .into()
}

/// The close mark of a panel (its top-right corner, `rect` its hit area):
/// an overlay never has the keyboard, so Alt+F4 cannot close it, and a panel
/// filling the screen needs a visible way out.
pub fn close_mark<'a, M: 'a>(rect: Rect, style: PanelStyle) -> Element<'a, M> {
    let size = rect.width.min(rect.height);
    pin(container(
        text("×")
            .size(size * 0.72)
            .color(Color::WHITE)
            .line_height(LineHeight::Absolute(size.into())),
    )
    .center_x(Length::Fixed(size))
    .center_y(Length::Fixed(size))
    .style(move |_| container::Style {
        background: Some(Background::Color(with_alpha(style.chrome, 0.85))),
        border: Border {
            color: Color::from_rgba(1.0, 1.0, 1.0, 0.35),
            width: 1.0,
            radius: (size / 2.0).into(),
            ..Border::default()
        },
        ..container::Style::default()
    }))
    .x(rect.x)
    .y(rect.y)
    .into()
}

/// The grip pill alone, for surfaces whose content is not the panel.
pub fn grip<'a, M: 'a>(rect: Rect, arrange: bool, style: PanelStyle) -> Element<'a, M> {
    let color = if arrange {
        style.accent
    } else {
        Color::from_rgba(1.0, 1.0, 1.0, 0.55)
    };
    pin(
        container(Space::new().width(GRIP_WIDTH).height(GRIP_HEIGHT))
            .style(solid(color, GRIP_HEIGHT / 2.0)),
    )
    .x(rect.x + (rect.width - GRIP_WIDTH) / 2.0)
    .y(rect.y + 6.0)
    .into()
}

/// Everything the translated-copy panel shows.
pub struct CopyModel<'a, M> {
    pub width: f32,
    pub height: f32,
    /// The captured picture of the area, if there is one yet, filling the
    /// size it is given ([`picture_image`] for a still).
    pub picture: Option<Element<'a, M>>,
    /// Where the area's picture goes inside the panel (letterboxed).
    pub view: Rect,
    /// Blurred crops of the picture under each block (panel coordinates),
    /// drawn between the picture and the blocks.
    pub backdrops: Vec<(Rect, image::Handle)>,
    /// Blocks already mapped into panel coordinates.
    pub blocks: Vec<BlockView<'a>>,
    /// A badge on the copy, e.g. why in place was refused.
    pub badge: Option<&'a str>,
    pub chrome: PanelChrome,
    pub style: PanelStyle,
}

/// A still picture for [`CopyModel::picture`], stretched over its box.
pub fn picture_image<'a, M: 'a>(handle: image::Handle) -> Element<'a, M> {
    image(handle)
        .width(Length::Fill)
        .height(Length::Fill)
        .content_fit(iced::ContentFit::Fill)
        .into()
}

/// The translated copy: the area's picture with every block drawn over it at
/// the same relative position, scaled to the panel.
pub fn copy_panel<'a, M: 'a>(m: CopyModel<'a, M>) -> Element<'a, M> {
    let style = m.style;
    let arrange = m.chrome == PanelChrome::Arrange;
    let backplate =
        container(Space::new().width(m.width).height(m.height)).style(move |_| container::Style {
            background: Some(Background::Color(Color::from_rgba(0.02, 0.02, 0.03, 0.94))),
            border: Border {
                color: if arrange {
                    style.accent
                } else {
                    Color::from_rgba(1.0, 1.0, 1.0, 0.12)
                },
                width: 1.0,
                radius: style.corner_radius.into(),
                ..Border::default()
            },
            ..container::Style::default()
        });
    let mut layers: Vec<Element<'a, M>> = vec![backplate.into()];
    match m.picture {
        Some(picture) => layers.push(
            pin(container(picture).width(m.view.width).height(m.view.height))
                .x(m.view.x)
                .y(m.view.y)
                .into(),
        ),
        None if m.blocks.is_empty() => layers.push(
            pin(container(
                text("Waiting for the first capture of the area…")
                    .size(16.0)
                    .color(with_alpha(Color::WHITE, 0.7)),
            )
            .width(m.width)
            .height(m.height)
            .center(Length::Fill))
            .x(0.0)
            .y(0.0)
            .into(),
        ),
        None => {}
    }
    for (r, h) in m.backdrops {
        layers.push(
            pin(image(h)
                .width(r.width)
                .height(r.height)
                .content_fit(iced::ContentFit::Fill)
                .filter_method(image::FilterMethod::Linear)
                .border_radius(3.0))
            .x(r.x)
            .y(r.y)
            .into(),
        );
    }
    layers.extend(blocks(&m.blocks));
    if let Some(badge) = m.badge {
        layers.push(
            pin(container(text(badge).size(13.0).color(Color::WHITE))
                .padding([1.0, 8.0])
                .style(solid(Color::from_rgb(0.75, 0.18, 0.18), 9.0)))
            .x(8.0)
            .y(8.0)
            .into(),
        );
    }
    layers.push(grip(Rect::new(0.0, 0.0, m.width, m.height), arrange, style));
    stack(layers).width(m.width).height(m.height).into()
}

/// Buttons under a finished selection.
pub struct PickerActions<M> {
    pub in_place: M,
    pub copy: M,
    pub subtitle: M,
    pub cancel: M,
}

/// Everything one picker surface (one per monitor) shows.
pub struct PickerModel<M> {
    /// The surface size (the whole monitor).
    pub size: Size,
    /// The selection on this monitor, if any.
    pub selection: Option<Rect>,
    /// True while the user is still dragging it out.
    pub dragging: bool,
    /// Detected text boxes on this monitor, offered as one-click picks.
    pub candidates: Vec<Rect>,
    /// The candidate under the pointer.
    pub hover: Option<Rect>,
    /// Where the action bar goes (set once a selection exists).
    pub bar: Option<(Rect, PickerActions<M>)>,
    /// "Whole game window", when the game window is known and on this monitor.
    pub whole_window: Option<M>,
    /// Put the hint at the bottom instead of the top, so it never hides the
    /// selection. Never decided by the pointer: a hint that moved away from
    /// the pointer could never be clicked (the real-card PC, 2026-10-18).
    pub hint_bottom: bool,
    /// The picker has the keyboard, so Esc cancels (a capture card's mirror).
    pub escape: bool,
    pub cancel: M,
    pub style: PanelStyle,
}

const DIM: Color = Color::from_rgba(0.0, 0.0, 0.0, 0.45);

fn dim<'a, M: 'a>(x: f32, y: f32, w: f32, h: f32) -> Option<Element<'a, M>> {
    (w > 0.0 && h > 0.0).then(|| {
        pin(container(Space::new().width(w).height(h)).style(solid(DIM, 0.0)))
            .x(x)
            .y(y)
            .into()
    })
}

/// One monitor's picker: the screen dimmed except for the selection, the
/// detected text boxes, a hint, and the action bar once something is selected.
pub fn picker<'a, M: Clone + 'a>(m: PickerModel<M>) -> Element<'a, M> {
    let style = m.style;
    let (w, h) = (m.size.width, m.size.height);
    let mut layers: Vec<Element<'a, M>> = Vec::new();
    // Dim everything but the selection: four rectangles around the hole.
    match m.selection {
        Some(s) => {
            layers.extend(dim(0.0, 0.0, w, s.y));
            layers.extend(dim(0.0, s.bottom(), w, h - s.bottom()));
            layers.extend(dim(0.0, s.y, s.x, s.height));
            layers.extend(dim(s.right(), s.y, w - s.right(), s.height));
        }
        None => layers.extend(dim(0.0, 0.0, w, h)),
    }
    // Detected text boxes: outlined; the hovered one highlighted.
    if m.selection.is_none() || m.dragging {
        for c in &m.candidates {
            let hovered = m.hover == Some(*c);
            let accent = style.accent;
            layers.push(
                pin(
                    container(Space::new().width(c.width).height(c.height)).style(move |_| {
                        container::Style {
                            background: Some(Background::Color(with_alpha(
                                accent,
                                if hovered { 0.28 } else { 0.10 },
                            ))),
                            border: Border {
                                color: if hovered {
                                    accent
                                } else {
                                    Color::from_rgba(1.0, 1.0, 1.0, 0.7)
                                },
                                width: if hovered { 2.0 } else { 1.5 },
                                radius: 4.0.into(),
                                ..Border::default()
                            },
                            ..container::Style::default()
                        }
                    }),
                )
                .x(c.x)
                .y(c.y)
                .into(),
            );
        }
    }
    if let Some(s) = m.selection {
        layers.push(area_outline(s, style));
        if !m.dragging {
            for hnd in crate::panel::handles(s.width, s.height, style) {
                layers.push(pin(container(hnd)).x(s.x).y(s.y).into());
            }
        }
        // Size label inside the bottom-right corner.
        let label = format!("{:.0} × {:.0}", s.width, s.height);
        let lw = label.chars().count() as f32 * 7.5 + 16.0;
        layers.push(
            pin(container(text(label).size(13.0).color(style.on_accent))
                .padding([2.0, 8.0])
                .style(solid(with_alpha(style.accent, 0.9), 8.0)))
            .x((s.right() - lw - 4.0).max(s.x))
            .y((s.bottom() - 24.0).max(s.y))
            .into(),
        );
    }
    // The hint pill, top centre.
    let mut hint = column![
        text("Drag around the text you want translated")
            .size(17.0)
            .color(Color::WHITE),
    ]
    .spacing(2.0)
    .align_x(iced::Alignment::Center);
    let stop = if m.escape {
        "Esc, right-click or Cancel to stop"
    } else {
        "Right-click or Cancel to stop"
    };
    let sub = if m.candidates.is_empty() {
        stop.to_owned()
    } else {
        format!("or click a highlighted box · {stop}")
    };
    hint = hint.push(text(sub).size(13.0).color(with_alpha(Color::WHITE, 0.75)));
    let mut tools = Vec::new();
    if let Some(msg) = m.whole_window {
        tools.push(Tool::new("Whole game window", msg));
    }
    tools.push(Tool::new("Cancel", m.cancel.clone()));
    // The pill spans its whole rect with the buttons at its right end, so
    // Cancel sits at a known place (`picker_hint_rect`; tests click it).
    let at = picker_hint_rect(m.size, m.hint_bottom);
    let pill = container(
        row![hint.width(Length::Fill), tool_row(tools, style)]
            .spacing(16.0)
            .align_y(iced::Alignment::Center),
    )
    .width(at.width)
    .padding([8.0, 14.0])
    .style(solid(with_alpha(style.chrome, 0.92), 12.0));
    layers.push(pin(pill).x(at.x).y(at.y).into());
    if let Some((bar, a)) = m.bar {
        layers.push(
            pin(tool_row(
                vec![
                    Tool::primary("Translate here", a.in_place),
                    Tool::new("Translated copy", a.copy),
                    Tool::new("Subtitle bar", a.subtitle),
                    Tool::new("Cancel", a.cancel),
                ],
                style,
            ))
            .x(bar.x)
            .y(bar.y)
            .into(),
        );
    }
    stack(layers).width(w).height(h).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load_fonts() -> bool {
        let Ok(path) = std::env::var("IWR_FONT_REGULAR") else {
            return false;
        };
        let Ok(bytes) = std::fs::read(path) else {
            return false;
        };
        if let Ok(mut fs) = iced::advanced::graphics::text::font_system().write() {
            fs.load_font(std::borrow::Cow::Owned(bytes));
        }
        true
    }

    #[test]
    fn contrast_matches_wcag_reference_values() {
        assert!((contrast(Color::WHITE, Color::BLACK) - 21.0).abs() < 0.01);
        assert!((contrast(Color::WHITE, Color::WHITE) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn ink_keeps_the_game_colour_only_when_it_is_readable() {
        let dark = Color::from_rgb(0.1, 0.1, 0.2);
        let yellow = Color::from_rgb(1.0, 0.9, 0.3);
        assert_eq!(ink_for(dark, Some(yellow)).0, yellow);
        // Dark grey text on a dark fill is not readable: fall back to white.
        let grey = Color::from_rgb(0.25, 0.25, 0.25);
        assert_eq!(ink_for(dark, Some(grey)).0, Color::WHITE);
        // Light fill without a known colour: dark text.
        let light = Color::from_rgb(0.95, 0.95, 0.9);
        assert!(luminance(ink_for(light, None).0) < 0.1);
    }

    #[test]
    fn outline_pushes_away_from_the_background() {
        let dark = Color::from_rgb(0.06, 0.04, 0.12);
        // Mid-tone text on a dark fill: a dark outline, not a white halo.
        let mid = Color::from_rgb(0.45, 0.42, 0.6);
        let (_, outline) = ink_for(dark, Some(mid));
        assert!(luminance(outline) < 0.1);
        // Dark text on a light fill: a light outline.
        let (text, outline) = ink_for(Color::from_rgb(0.95, 0.95, 0.9), None);
        assert!(luminance(text) < 0.1 && luminance(outline) > 0.5);
    }

    #[test]
    fn fit_is_the_largest_size_that_fits() {
        if !load_fonts() {
            eprintln!("skipping: IWR_FONT_REGULAR not set");
            return;
        }
        let bounds = Size::new(300.0, 40.0);
        let text = "The rain has finally stopped.";
        let f = fit_text(text, bounds, BLOCK_MIN_TEXT, BLOCK_MAX_TEXT);
        assert!(f.fits);
        let w = bounds.width * 0.97;
        let m = measure(text, f.size, w);
        assert!(m.height <= bounds.height + 0.5 && m.width <= w + 0.5);
        // Half a pixel larger no longer fits.
        let m = measure(text, f.size + 0.5, w);
        assert!(
            m.height > bounds.height + 0.5
                || m.width > w + 0.5
                || widest_word(text, f.size + 0.5) > w + 0.5
        );
    }

    #[test]
    fn a_word_is_never_broken_to_fit() {
        if !load_fonts() {
            eprintln!("skipping: IWR_FONT_REGULAR not set");
            return;
        }
        // The rhythm game's "Perfect!": a narrow, tall room. Its height
        // would allow 64 px, which only "fits" as "Perfe / ct!".
        let bounds = Size::new(180.0, 190.0);
        let f = fit_text("Perfect!", bounds, BLOCK_MIN_TEXT, BLOCK_MAX_TEXT);
        assert!(f.fits);
        let one_line = measure("Perfect!", f.size, f32::MAX);
        assert!(
            one_line.width <= bounds.width * 0.97 + 0.5,
            "{} px wide at {}",
            one_line.width,
            f.size
        );
        // CJK lines may still break anywhere.
        assert!(widest_word("今日は参考書だよ。来週から試験なんだ。", 40.0) == 0.0);
        assert!(widest_word("Score 1,284,500", 40.0) > 0.0);
    }

    #[test]
    fn long_text_in_a_tiny_box_reports_overflow() {
        if !load_fonts() {
            return;
        }
        let f = fit_text(
            "A very long translated sentence that cannot possibly fit in here",
            Size::new(60.0, 14.0),
            BLOCK_MIN_TEXT,
            BLOCK_MAX_TEXT,
        );
        assert!(!f.fits);
        assert_eq!(f.size, BLOCK_MIN_TEXT);
        assert!(f.height > 14.0);
    }

    #[test]
    fn cjk_wraps_by_glyph_inside_narrow_boxes() {
        if !load_fonts() {
            return;
        }
        let f = fit_text(
            "雨がやっと止んだね。川沿いを歩いて帰ろうか？",
            Size::new(120.0, 200.0),
            BLOCK_MIN_TEXT,
            BLOCK_MAX_TEXT,
        );
        assert!(f.fits);
        assert!(f.size >= 14.0, "size {}", f.size);
    }
}
