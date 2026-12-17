//! The translation panel and its Arrange-mode controls.

use iced::font::{Family, Weight};
use iced::widget::text::{Span, Wrapping};
use iced::widget::{Space, button, column, container, pin, rich_text, row, span, stack, text};
use iced::{Alignment, Background, Border, Color, Element, Font, Length, Padding};

use crate::theme::{FONT_FAMILY, PanelStyle};

/// Extra chrome drawn in Arrange mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelChrome {
    /// Reading mode: the text on its backplate, plus a faint grip pill (the
    /// only clickable pixels in Reading mode).
    None,
    /// Arrange mode: accent border, grip and corner handles.
    Arrange,
}

/// The grip's visual size; its hit area is [`GRIP_HIT`] square.
pub const GRIP_WIDTH: f32 = 44.0;
pub const GRIP_HEIGHT: f32 = 6.0;
/// Hit area of the grip pill (WCAG 2.5.8 minimum target, 24 px; 44 on touch).
pub const GRIP_HIT: f32 = 24.0;
/// The widest an error or notice badge gets before its text wraps.
const BADGE_MAX_WIDTH: f32 = 440.0;
/// Corner handles: visual size and hit size.
pub const HANDLE: f32 = 10.0;
pub const HANDLE_HIT: f32 = 24.0;

/// The line being replaced, while it dips out and the new one dips in
/// (120–180 ms in all). The two are never visible at the same time.
#[derive(Debug, Clone, Copy)]
pub struct Fade<'a> {
    pub previous: &'a str,
    pub speaker: Option<&'a str>,
    /// 0.0..0.5: the previous line fades out; 0.5..1.0: the new one fades in.
    pub progress: f32,
}

/// The speaker name's colour, inline before the line.
pub const SPEAKER_COLOR: Color = Color::from_rgb(1.0, 0.85, 0.55);

/// Everything the panel shows. Built by the overlay each frame.
#[derive(Debug, Clone, Copy)]
pub struct PanelModel<'a> {
    pub translation: &'a str,
    pub speaker: Option<&'a str>,
    /// Source text, shown under the translation when "show original" is on.
    pub source: Option<&'a str>,
    /// The wrap width (with `hug`) or the exact width (without).
    pub width: f32,
    /// Minimum height without `hug`; ignored with it.
    pub min_height: f32,
    /// Shrink the backplate to the text (the subtitle bar), or fill
    /// `width` x `min_height` (covering a source region).
    pub hug: bool,
    pub chrome: PanelChrome,
    pub style: PanelStyle,
    pub fade: Option<Fade<'a>>,
    /// Shimmer phase 0..1 while a translation is late (after 300–500 ms).
    pub shimmer: Option<f32>,
    /// A small badge such as "Offline – using local model", on its own line
    /// above the text. The last good text stays visible (dimmed); an error
    /// never replaces it.
    pub badge: Option<&'a str>,
    /// A neutral note on its own line above the text, such as where the
    /// history wheel is ("Earlier line 2 of 9"). Unlike a badge, the text
    /// under it stays at full strength.
    pub note: Option<&'a str>,
}

pub(crate) fn font(weight: Weight) -> Font {
    Font {
        family: Family::Name(FONT_FAMILY),
        weight,
        ..Font::DEFAULT
    }
}

pub(crate) fn with_alpha(c: Color, a: f32) -> Color {
    Color { a: c.a * a, ..c }
}

/// How [`outlined`] text looks.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Ink {
    pub size: f32,
    pub weight: Weight,
    pub color: Color,
    pub outline_color: Color,
    pub outline: f32,
    pub alpha: f32,
    pub align: iced::widget::text::Alignment,
    pub wrapping: Wrapping,
}

impl Ink {
    fn body(size: f32, weight: Weight, style: &PanelStyle, alpha: f32) -> Self {
        Self {
            size,
            weight,
            color: style.text_color,
            outline_color: style.outline_color,
            outline: style.outline,
            alpha,
            align: iced::widget::text::Alignment::Default,
            wrapping: Wrapping::Word,
        }
    }
}

/// Text with a solid outline: eight offset copies in the outline colour under
/// the real text. Every copy gets the same total padding, so all of them wrap
/// identically and line up exactly.
pub(crate) fn outlined_ink<'a, M: 'a>(content: &'a str, ink: Ink) -> Element<'a, M> {
    let o = ink.outline;
    let alpha = ink.alpha;
    let copy = |dx: f32, dy: f32, color: Color| -> Element<'a, M> {
        container(
            text(content)
                .size(ink.size)
                .font(font(ink.weight))
                .color(with_alpha(color, alpha))
                .align_x(ink.align)
                .wrapping(ink.wrapping)
                .width(Length::Fill),
        )
        .padding(Padding {
            top: o + dy,
            right: o - dx,
            bottom: o - dy,
            left: o + dx,
        })
        .into()
    };
    let mut layers: Vec<Element<'a, M>> = Vec::with_capacity(9);
    for (dx, dy) in [
        (-1.0, -1.0),
        (0.0, -1.0),
        (1.0, -1.0),
        (-1.0, 0.0),
        (1.0, 0.0),
        (-1.0, 1.0),
        (0.0, 1.0),
        (1.0, 1.0),
    ] {
        layers.push(copy(dx * o, dy * o, ink.outline_color));
    }
    layers.push(copy(0.0, 0.0, ink.color));
    stack(layers).width(Length::Fill).into()
}

pub(crate) fn solid(color: Color, radius: f32) -> impl Fn(&iced::Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(color)),
        border: Border {
            radius: radius.into(),
            ..Border::default()
        },
        ..container::Style::default()
    }
}

/// One line of the panel: the speaker inline and bold, then the text, both
/// with the solid outline of [`outlined_ink`].
fn outlined_line<'a, M: 'a>(
    speaker: Option<&'a str>,
    line: &'a str,
    ink: Ink,
    speaker_color: Color,
    width: Length,
) -> Element<'a, M> {
    let o = ink.outline;
    let copy = |dx: f32, dy: f32, outline: Option<Color>| -> Element<'a, M> {
        let paint = |c: Color| with_alpha(outline.unwrap_or(c), ink.alpha);
        let mut spans: Vec<Span<'a, (), Font>> = Vec::with_capacity(3);
        if let Some(s) = speaker {
            spans.push(span(s).font(font(Weight::Bold)).color(paint(speaker_color)));
            spans.push(span("  ").font(font(Weight::Normal)));
        }
        spans.push(span(line).font(font(ink.weight)).color(paint(ink.color)));
        container(
            rich_text(spans)
                .size(ink.size)
                .wrapping(ink.wrapping)
                .align_x(ink.align)
                .width(width),
        )
        .padding(Padding {
            top: o + dy,
            right: o - dx,
            bottom: o - dy,
            left: o + dx,
        })
        .into()
    };
    let mut layers: Vec<Element<'a, M>> = Vec::with_capacity(9);
    for (dx, dy) in [
        (-1.0, -1.0),
        (0.0, -1.0),
        (1.0, -1.0),
        (-1.0, 0.0),
        (1.0, 0.0),
        (-1.0, 1.0),
        (0.0, 1.0),
        (1.0, 1.0),
    ] {
        layers.push(copy(dx * o, dy * o, Some(ink.outline_color)));
    }
    layers.push(copy(0.0, 0.0, None));
    stack(layers).width(width).into()
}

/// The panel.
///
/// - `hug` (the subtitle bar): the backplate is only as large as its text,
///   which wraps at `width`, so the panel covers as little of the game as
///   possible.
/// - Otherwise (covering a source region): exactly `width` wide and at least
///   `min_height` tall, so it hides what it covers.
///
/// Wrap it in `iced::widget::sensor` to learn the laid-out size.
pub fn panel<'a, M: 'a>(m: PanelModel<'a>) -> Element<'a, M> {
    let style = m.style;
    let text_width = if m.hug { Length::Shrink } else { Length::Fill };
    // Under an error badge the last good text stays, dimmed.
    let dim = if m.badge.is_some() { 0.55 } else { 1.0 };
    let ink = |alpha: f32| Ink {
        alpha,
        ..Ink::body(style.text_size, Weight::Normal, &style, 1.0)
    };
    // The crossfade is a dip: the old line fades out, then the new one fades
    // in, so two lines are never drawn over each other.
    let (speaker, line, alpha) = match m.fade {
        Some(f) if f.progress < 0.5 => (f.speaker, f.previous, 1.0 - 2.0 * f.progress),
        Some(f) if f.progress < 1.0 => (m.speaker, m.translation, 2.0 * f.progress - 1.0),
        _ => (m.speaker, m.translation, 1.0),
    };
    let mut body = column![].spacing(2.0);
    if let Some(note) = m.note {
        body = body.push(
            container(text(note).size(13.0).color(Color::WHITE))
                .padding([1.0, 8.0])
                .style(solid(style.chrome, 9.0)),
        );
    }
    // A long notice (why Local AI is not translating yet) wraps instead of running
    // on under whatever covers the screen next to the bar.
    if let Some(badge) = m.badge {
        body = body.push(
            container(text(badge).size(13.0).color(Color::WHITE))
                .max_width(BADGE_MAX_WIDTH)
                .padding([1.0, 8.0])
                .style(solid(Color::from_rgb(0.75, 0.18, 0.18), 9.0)),
        );
    }
    body = body.push(outlined_line(
        speaker,
        line,
        ink(dim * alpha),
        style.speaker,
        text_width,
    ));
    if let Some(src) = m.source {
        body = body.push(
            text(src)
                .size((style.text_size * 0.55).max(14.0))
                .font(font(Weight::Normal))
                .color(with_alpha(style.text_color, 0.8)),
        );
    }

    let arrange = m.chrome == PanelChrome::Arrange;
    let shimmer = m.shimmer;
    let padded: Element<'a, M> = if m.hug {
        container(body.width(Length::Shrink))
            .padding([style.pad_y(), style.pad_x()])
            .into()
    } else {
        // The row's spacer sets the minimum height; the text sets anything taller.
        let inner_min = (m.min_height - 2.0 * style.pad_y()).max(0.0);
        container(row![
            body.width(Length::Fill),
            Space::new().width(1.0).height(inner_min)
        ])
        .padding([style.pad_y(), style.pad_x()])
        .width(m.width)
        .into()
    };
    // The grip pill sits on the top edge: faint in Reading mode, accent in Arrange.
    let grip_color = if arrange {
        style.accent
    } else {
        Color::from_rgba(1.0, 1.0, 1.0, 0.45)
    };
    let grip = container(
        container(Space::new().width(GRIP_WIDTH).height(GRIP_HEIGHT))
            .style(solid(grip_color, GRIP_HEIGHT / 2.0)),
    )
    .center_x(Length::Fill)
    .padding(Padding {
        top: 3.0,
        ..Padding::ZERO
    });
    // iced sizes a stack to its first layer, so the text goes first.
    let content = stack![padded, grip];
    let backplate = container(content).style(move |_theme| {
        // While a translation is late the border pulses softly; in Arrange
        // it is the solid accent.
        let (bcolor, bwidth) = if arrange {
            (style.accent, 1.0)
        } else if let Some(phase) = shimmer {
            let a = 0.25 + 0.5 * (std::f32::consts::PI * 2.0 * phase).sin().abs();
            (with_alpha(style.accent, a), 2.0)
        } else {
            (Color::TRANSPARENT, 0.0)
        };
        container::Style {
            background: Some(Background::Color(style.backplate)),
            border: Border {
                color: bcolor,
                width: bwidth,
                radius: style.corner_radius.into(),
                ..Border::default()
            },
            ..container::Style::default()
        }
    });
    if m.hug {
        backplate.max_width(m.width).into()
    } else {
        backplate.width(m.width).into()
    }
}

/// Corner handles for a panel of `width` x `height`, positioned for a stack over it.
pub fn handles<'a, M: 'a>(width: f32, height: f32, style: PanelStyle) -> Vec<Element<'a, M>> {
    let e = HANDLE / 2.0;
    [
        (-e + 1.0, -e + 1.0),
        (width - e - 1.0, -e + 1.0),
        (-e + 1.0, height - e - 1.0),
        (width - e - 1.0, height - e - 1.0),
    ]
    .into_iter()
    .map(|(x, y)| {
        pin(container(Space::new().width(HANDLE).height(HANDLE)).style(solid(style.accent, 2.0)))
            .x(x)
            .y(y)
            .into()
    })
    .collect()
}

/// Buttons shown under the panel in Arrange mode.
pub struct ToolbarActions<M> {
    /// Open the area picker.
    pub select_area: M,
    pub grid: M,
    /// `None` when no source region is known yet (button disabled).
    pub over_source: Option<M>,
    pub smaller: M,
    pub larger: M,
    pub settings: M,
    /// Close the app: an overlay never has the keyboard, so Alt+F4 cannot.
    pub quit: M,
    pub done: M,
}

/// One toolbar button: a label, its message (`None` = disabled) and whether it
/// is the primary action (always accent-filled).
pub struct Tool<'a, M> {
    pub label: &'a str,
    pub msg: Option<M>,
    pub primary: bool,
}

impl<'a, M> Tool<'a, M> {
    pub fn new(label: &'a str, msg: impl Into<Option<M>>) -> Self {
        Self {
            label,
            msg: msg.into(),
            primary: false,
        }
    }

    pub fn primary(label: &'a str, msg: M) -> Self {
        Self {
            label,
            msg: Some(msg),
            primary: true,
        }
    }
}

pub(crate) fn tool<'a, M: Clone + 'a>(
    label: &'a str,
    msg: Option<M>,
    style: PanelStyle,
) -> Element<'a, M> {
    tool_button(
        Tool {
            label,
            msg,
            primary: false,
        },
        style,
    )
}

fn tool_button<'a, M: Clone + 'a>(t: Tool<'a, M>, style: PanelStyle) -> Element<'a, M> {
    let primary = t.primary;
    let b = button(text(t.label).size(15.0))
        .padding([6.0, 12.0])
        .style(move |_theme, status| {
            let rest = |a| (with_alpha(style.chrome_button, a), Color::WHITE);
            let (bg, ink) = match status {
                button::Status::Hovered | button::Status::Pressed | button::Status::Focused => {
                    if primary {
                        (with_alpha(style.accent, 0.8), style.on_accent)
                    } else {
                        (style.accent, style.on_accent)
                    }
                }
                button::Status::Disabled => rest(0.5),
                button::Status::Active if primary => (style.accent, style.on_accent),
                button::Status::Active => rest(0.92),
            };
            button::Style {
                background: Some(Background::Color(bg)),
                text_color: ink,
                border: Border {
                    radius: 8.0.into(),
                    ..Border::default()
                },
                ..button::Style::default()
            }
        });
    match t.msg {
        Some(m) => b.on_press(m).into(),
        None => b.into(),
    }
}

/// A row of toolbar buttons on its own dark plate, so game text never shows
/// between the buttons.
pub fn tool_row<'a, M: Clone + 'a>(tools: Vec<Tool<'a, M>>, style: PanelStyle) -> Element<'a, M> {
    let mut r = row![].spacing(6.0).align_y(Alignment::Center);
    for t in tools {
        r = r.push(tool_button(t, style));
    }
    container(r)
        .padding(4.0)
        .style(solid(with_alpha(style.chrome, 0.94), 10.0))
        .into()
}

/// The Arrange-mode toolbar of the subtitle bar.
pub fn toolbar<'a, M: Clone + 'a>(a: ToolbarActions<M>, style: PanelStyle) -> Element<'a, M> {
    tool_row(
        vec![
            Tool::new("Select area", a.select_area),
            Tool::new("Position", a.grid),
            Tool::new("Over source", a.over_source),
            Tool::new("A−", a.smaller),
            Tool::new("A+", a.larger),
            Tool::new("Settings", a.settings),
            Tool::new("Quit", a.quit),
            Tool::new("Done", a.done),
        ],
        style,
    )
}

/// The 3×3 position grid popover; `on_pick(col, row)`.
pub fn position_grid<'a, M: Clone + 'a>(
    on_pick: impl Fn(u8, u8) -> M + 'a,
    style: PanelStyle,
) -> Element<'a, M> {
    const GLYPHS: [&str; 9] = ["↖", "↑", "↗", "←", "•", "→", "↙", "↓", "↘"];
    let mut rows = column![].spacing(4.0);
    for r in 0..3u8 {
        let mut cells = row![].spacing(4.0);
        for c in 0..3u8 {
            cells = cells.push(tool(
                GLYPHS[usize::from(r * 3 + c)],
                Some(on_pick(c, r)),
                style,
            ));
        }
        rows = rows.push(cells);
    }
    container(rows)
        .padding(8.0)
        .style(solid(with_alpha(style.chrome, 0.95), 10.0))
        .into()
}

/// A snap guide line across the surface: vertical at `at` (x) or horizontal at `at` (y).
pub fn guide<'a, M: 'a>(vertical: bool, at: f32, extent: f32, style: PanelStyle) -> Element<'a, M> {
    let line = if vertical {
        container(Space::new().width(1.0).height(extent))
    } else {
        container(Space::new().width(extent).height(1.0))
    }
    .style(solid(with_alpha(style.accent, 0.8), 0.0));
    if vertical {
        pin(line).x(at).y(0.0).into()
    } else {
        pin(line).x(0.0).y(at).into()
    }
}
