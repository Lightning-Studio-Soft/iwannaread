//! Building blocks for the settings sheet, drawn in the current [`Theme`]:
//! a gradient header with the theme's mark, cards, labelled fields,
//! segmented controls, theme swatches, and styles for lists and inputs.

use iced::font::Weight;
use iced::overlay::menu;
use iced::widget::{
    Space, button, column, container, pick_list, pin, row, stack, text, text_input, toggler,
};
use iced::{
    Alignment, Background, Border, Color, Element, Length, Radians, Shadow, Vector, gradient,
};

use crate::panel::{font, with_alpha};
use crate::theme::{Colors, Ornament, Theme};

/// Corner radius of cards.
const CARD_RADIUS: f32 = 14.0;
/// Corner radius of inputs, lists and buttons.
const FIELD_RADIUS: f32 = 9.0;

/// The page: the theme's background, with an edge line against the game.
pub fn page<'a, M: 'a>(content: impl Into<Element<'a, M>>, c: Colors) -> Element<'a, M> {
    container(content)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| container::Style {
            background: Some(Background::Color(c.background)),
            text_color: Some(c.text),
            border: Border {
                color: c.border,
                width: 1.0,
                ..Border::default()
            },
            ..container::Style::default()
        })
        .into()
}

/// The header: the theme's gradient, its mark in a round badge, a title and
/// subtitle, and a close button.
pub fn header<'a, M: Clone + 'a>(
    theme: &Theme,
    title: &'a str,
    subtitle: &'a str,
    close: M,
) -> Element<'a, M> {
    let c = theme.colors;
    let badge = container(text(theme.mark.clone()).size(24.0).color(c.accent))
        .center_x(48.0)
        .center_y(48.0)
        .style(move |_| container::Style {
            background: Some(Background::Color(with_alpha(c.surface, 0.85))),
            border: Border {
                color: with_alpha(c.accent, 0.45),
                width: 1.5,
                radius: 24.0.into(),
                ..Border::default()
            },
            shadow: Shadow {
                color: Color::from_rgba(0.0, 0.0, 0.0, 0.18),
                offset: Vector::new(0.0, 2.0),
                blur_radius: 8.0,
                ..Shadow::default()
            },
            ..container::Style::default()
        });
    let titles = column![
        text(title)
            .size(22.0)
            .font(font(Weight::Bold))
            .color(c.text),
        text(subtitle).size(13.0).color(with_alpha(c.text, 0.78)),
    ]
    .spacing(2.0);
    let close = button(text("×").size(22.0).color(c.text).center())
        .width(36.0)
        .height(36.0)
        .padding(0.0)
        .on_press(close)
        .style(move |_, status| {
            let a = match status {
                button::Status::Hovered | button::Status::Pressed => 0.9,
                _ => 0.55,
            };
            button::Style {
                background: Some(Background::Color(with_alpha(c.surface, a))),
                text_color: c.text,
                border: Border {
                    radius: 18.0.into(),
                    ..Border::default()
                },
                ..button::Style::default()
            }
        });
    let content = container(
        row![badge, titles, Space::new().width(Length::Fill), close]
            .spacing(14.0)
            .align_y(Alignment::Center),
    )
    .padding([22.0, 20.0])
    .width(Length::Fill);
    // The ornament sits between the title and the close button.
    let mut layers = stack![content];
    for &(glyph, x, y, size, alpha, tone) in ornament_layout(theme.ornament) {
        let color = match tone {
            Tone::White => Color::WHITE,
            Tone::Accent => c.accent,
            Tone::Text => c.text,
        };
        layers = layers.push(
            pin(text(glyph).size(size).color(with_alpha(color, alpha)))
                .x(x)
                .y(y),
        );
    }
    container(layers)
        .width(Length::Fill)
        .style(move |_| container::Style {
            background: Some(Background::Gradient(
                gradient::Linear::new(Radians(2.2))
                    .add_stop(0.0, c.header_from)
                    .add_stop(1.0, c.header_to)
                    .into(),
            )),
            ..container::Style::default()
        })
        .into()
}

#[derive(Debug, Clone, Copy)]
enum Tone {
    White,
    Accent,
    Text,
}

/// Where an ornament's glyphs go in the header: glyph, x, y, size, alpha,
/// colour. Fixed, so renders are stable; all between x 240 and 455, clear of
/// the title and the close button.
fn ornament_layout(o: Ornament) -> &'static [(&'static str, f32, f32, f32, f32, Tone)] {
    use Tone::{Accent, Text, White};
    match o {
        Ornament::None => &[],
        Ornament::Petals => &[
            ("❀", 252.0, 10.0, 20.0, 0.70, White),
            ("✿", 300.0, 50.0, 14.0, 0.50, Accent),
            ("❀", 346.0, 16.0, 26.0, 0.35, Accent),
            ("✿", 392.0, 56.0, 16.0, 0.70, White),
            ("❀", 424.0, 8.0, 13.0, 0.45, Accent),
            ("✿", 268.0, 62.0, 11.0, 0.40, Accent),
            ("❀", 436.0, 42.0, 17.0, 0.60, White),
        ],
        Ornament::Stars => &[
            ("★", 250.0, 14.0, 12.0, 0.70, White),
            ("☆", 290.0, 52.0, 10.0, 0.50, White),
            ("★", 332.0, 24.0, 16.0, 0.55, Accent),
            ("☆", 372.0, 8.0, 9.0, 0.60, White),
            ("★", 400.0, 54.0, 11.0, 0.60, White),
            ("☆", 430.0, 22.0, 14.0, 0.50, Accent),
            ("★", 272.0, 40.0, 7.0, 0.60, White),
        ],
        Ornament::Waves => &[
            ("〜", 248.0, 10.0, 22.0, 0.35, Text),
            ("〜", 296.0, 44.0, 26.0, 0.35, Accent),
            ("〜", 356.0, 14.0, 20.0, 0.30, Text),
            ("〜", 400.0, 50.0, 24.0, 0.35, Accent),
            ("〜", 418.0, 4.0, 16.0, 0.25, Text),
        ],
        Ornament::Sparks => &[
            ("✽", 252.0, 14.0, 16.0, 0.55, Accent),
            ("✽", 304.0, 50.0, 12.0, 0.45, White),
            ("✽", 350.0, 18.0, 22.0, 0.35, Accent),
            ("✽", 398.0, 56.0, 14.0, 0.55, Accent),
            ("✽", 428.0, 12.0, 11.0, 0.45, White),
        ],
    }
}

/// A section title above a card: small, bold, muted.
pub fn section<'a, M: 'a>(title: &'a str, c: Colors) -> Element<'a, M> {
    container(
        text(title)
            .size(12.0)
            .font(font(Weight::Bold))
            .color(c.muted),
    )
    .padding([0.0, 6.0])
    .into()
}

/// A card: the surface colour, a hairline border, soft corners and shadow.
pub fn card<'a, M: 'a>(content: impl Into<Element<'a, M>>, c: Colors) -> Element<'a, M> {
    container(content)
        .padding(16.0)
        .width(Length::Fill)
        .style(move |_| container::Style {
            background: Some(Background::Color(c.surface)),
            border: Border {
                color: c.border,
                width: 1.0,
                radius: CARD_RADIUS.into(),
                ..Border::default()
            },
            shadow: Shadow {
                color: Color::from_rgba(0.0, 0.0, 0.0, 0.08),
                offset: Vector::new(0.0, 1.0),
                blur_radius: 6.0,
                ..Shadow::default()
            },
            ..container::Style::default()
        })
        .into()
}

/// A labelled field: the label (and an optional hint under it) on the left,
/// the control on the right.
pub fn field<'a, M: 'a>(
    label: &'a str,
    hint: Option<&'a str>,
    control: impl Into<Element<'a, M>>,
    c: Colors,
) -> Element<'a, M> {
    let mut l = column![text(label).size(14.0).color(c.text)].spacing(1.0);
    if let Some(h) = hint {
        l = l.push(text(h).size(12.0).color(c.muted));
    }
    row![l.width(Length::Fixed(150.0)), control.into()]
        .spacing(12.0)
        .align_y(Alignment::Center)
        .into()
}

/// A label above a full-width control, for controls too wide for a row.
pub fn stacked<'a, M: 'a>(
    label: &'a str,
    hint: Option<&'a str>,
    control: impl Into<Element<'a, M>>,
    c: Colors,
) -> Element<'a, M> {
    let mut col = column![text(label).size(14.0).color(c.text)].spacing(6.0);
    if let Some(h) = hint {
        col = col.push(text(h).size(12.0).color(c.muted));
    }
    col.push(control).into()
}

/// A segmented control: one option selected, on a track.
pub fn segmented<'a, T: Copy + PartialEq + 'a, M: Clone + 'a>(
    options: &[(T, &'a str)],
    selected: T,
    on: impl Fn(T) -> M,
    c: Colors,
) -> Element<'a, M> {
    let mut r = row![].spacing(2.0);
    for &(value, label) in options {
        let on_it = value == selected;
        r = r.push(
            button(text(label).size(13.0).center().width(Length::Fill))
                .width(Length::Fill)
                .padding([6.0, 8.0])
                .on_press(on(value))
                .style(move |_, status| {
                    let hover = matches!(status, button::Status::Hovered | button::Status::Pressed);
                    let (bg, ink) = if on_it {
                        (c.accent, c.on_accent)
                    } else if hover {
                        (with_alpha(c.accent, 0.14), c.text)
                    } else {
                        (Color::TRANSPARENT, c.text)
                    };
                    button::Style {
                        background: Some(Background::Color(bg)),
                        text_color: ink,
                        border: Border {
                            radius: (FIELD_RADIUS - 2.0).into(),
                            ..Border::default()
                        },
                        ..button::Style::default()
                    }
                }),
        );
    }
    container(r)
        .padding(3.0)
        .width(Length::Fill)
        .style(move |_| container::Style {
            background: Some(Background::Color(c.field)),
            border: Border {
                color: c.border,
                width: 1.0,
                radius: FIELD_RADIUS.into(),
                ..Border::default()
            },
            ..container::Style::default()
        })
        .into()
}

/// A theme swatch: a preview of `t` (its header gradient, mark and a
/// subtitle-like plate with the speaker colour), and its name. `ui` is the
/// sheet's current colours.
pub fn theme_chip<'a, M: Clone + 'a>(
    t: &Theme,
    selected: bool,
    msg: M,
    ui: Colors,
) -> Element<'a, M> {
    let tc = t.colors;
    let plate = container(
        row![
            container(Space::new().width(10.0).height(4.0)).style(move |_| solid(tc.speaker, 2.0)),
            container(Space::new().width(Length::Fill).height(4.0))
                .style(|_| solid(Color::from_rgba(1.0, 1.0, 1.0, 0.85), 2.0)),
        ]
        .spacing(3.0),
    )
    .padding([4.0, 5.0])
    .width(Length::Fill)
    .style(move |_| solid(with_alpha(tc.plate, 0.85), 4.0));
    let preview = container(
        column![
            row![
                text(t.mark.clone()).size(16.0).color(tc.text),
                Space::new().width(Length::Fill),
                container(Space::new().width(9.0).height(9.0))
                    .style(move |_| solid(tc.accent, 4.5)),
            ]
            .align_y(Alignment::Center),
            plate,
        ]
        .spacing(4.0),
    )
    .padding(6.0)
    .width(Length::Fill)
    .style(move |_| container::Style {
        background: Some(Background::Gradient(
            gradient::Linear::new(Radians(2.2))
                .add_stop(0.0, tc.header_from)
                .add_stop(1.0, tc.background)
                .into(),
        )),
        border: Border {
            color: with_alpha(tc.border, 0.9),
            width: 1.0,
            radius: 8.0.into(),
            ..Border::default()
        },
        ..container::Style::default()
    });
    // Never bold or wrapped: a longer selected name would shift the sheet.
    let name = text(t.name.clone())
        .size(12.0)
        .color(if selected { ui.text } else { ui.muted })
        .wrapping(iced::widget::text::Wrapping::None)
        .center()
        .width(Length::Fill);
    button(column![preview, name].spacing(5.0))
        .width(Length::Fill)
        .padding(4.0)
        .on_press(msg)
        .style(move |_, status| {
            let hover = matches!(status, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: Some(Background::Color(if hover && !selected {
                    with_alpha(ui.accent, 0.08)
                } else {
                    Color::TRANSPARENT
                })),
                text_color: ui.text,
                border: Border {
                    color: if selected {
                        ui.accent
                    } else {
                        Color::TRANSPARENT
                    },
                    width: 2.0,
                    radius: 12.0.into(),
                    ..Border::default()
                },
                ..button::Style::default()
            }
        })
        .into()
}

/// A grid of theme swatches, `per_row` to a row.
pub fn theme_grid<'a, M: Clone + 'a>(
    themes: &[Theme],
    selected: &str,
    on: impl Fn(String) -> M,
    per_row: usize,
    ui: Colors,
) -> Element<'a, M> {
    let mut grid = column![].spacing(6.0);
    for chunk in themes.chunks(per_row.max(1)) {
        let mut r = row![].spacing(6.0);
        for t in chunk {
            r = r.push(theme_chip(t, t.id == selected, on(t.id.clone()), ui));
        }
        for _ in chunk.len()..per_row {
            r = r.push(Space::new().width(Length::Fill));
        }
        grid = grid.push(r);
    }
    grid.into()
}

/// A keycap, for shortcuts.
pub fn kbd<'a, M: 'a>(key: &'a str, c: Colors) -> Element<'a, M> {
    container(text(key).size(12.0).font(font(Weight::Bold)).color(c.text))
        .padding([2.0, 7.0])
        .style(move |_| container::Style {
            background: Some(Background::Color(c.field)),
            border: Border {
                color: c.border,
                width: 1.0,
                radius: 5.0.into(),
                ..Border::default()
            },
            shadow: Shadow {
                color: with_alpha(c.border, 0.9),
                offset: Vector::new(0.0, 1.5),
                blur_radius: 0.0,
                ..Shadow::default()
            },
            ..container::Style::default()
        })
        .into()
}

/// A filled accent button (`primary`) or a quiet one on the field colour.
pub fn button_style(
    c: Colors,
    primary: bool,
) -> impl Fn(&iced::Theme, button::Status) -> button::Style {
    move |_, status| {
        let hover = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let (bg, ink, border) = if primary {
            (
                if hover {
                    with_alpha(c.accent, 0.88)
                } else {
                    c.accent
                },
                c.on_accent,
                Color::TRANSPARENT,
            )
        } else {
            (
                if hover {
                    with_alpha(c.accent, 0.14)
                } else {
                    c.field
                },
                c.text,
                c.border,
            )
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: ink,
            border: Border {
                color: border,
                width: 1.0,
                radius: FIELD_RADIUS.into(),
                ..Border::default()
            },
            ..button::Style::default()
        }
    }
}

/// Toggles: an accent track when on; when off, a field-coloured track with a
/// border, so it shows on any surface (black on black in High contrast
/// otherwise).
pub fn toggler_style(c: Colors) -> impl Fn(&iced::Theme, toggler::Status) -> toggler::Style {
    move |_, status| {
        let (on, hover) = match status {
            toggler::Status::Active { is_toggled } | toggler::Status::Disabled { is_toggled } => {
                (is_toggled, false)
            }
            toggler::Status::Hovered { is_toggled } => (is_toggled, true),
        };
        let track = if on {
            if hover {
                with_alpha(c.accent, 0.88)
            } else {
                c.accent
            }
        } else {
            c.field
        };
        toggler::Style {
            background: Background::Color(track),
            background_border_width: 1.0,
            background_border_color: if on { c.accent } else { c.muted },
            foreground: Background::Color(if on { c.on_accent } else { c.muted }),
            foreground_border_width: 0.0,
            foreground_border_color: Color::TRANSPARENT,
            text_color: Some(c.text),
            border_radius: None,
            padding_ratio: 0.18,
        }
    }
}

/// Drop-down lists on the field colour.
pub fn pick_style(c: Colors) -> impl Fn(&iced::Theme, pick_list::Status) -> pick_list::Style {
    move |_, status| {
        let active = !matches!(status, pick_list::Status::Active);
        pick_list::Style {
            text_color: c.text,
            placeholder_color: c.muted,
            handle_color: if active { c.accent } else { c.muted },
            background: Background::Color(c.field),
            border: Border {
                color: if active { c.accent } else { c.border },
                width: 1.0,
                radius: FIELD_RADIUS.into(),
                ..Border::default()
            },
            outline: None,
        }
    }
}

/// The open list of a drop-down.
pub fn menu_style(c: Colors) -> impl Fn(&iced::Theme) -> menu::Style {
    move |_| menu::Style {
        background: Background::Color(c.surface),
        border: Border {
            color: c.border,
            width: 1.0,
            radius: FIELD_RADIUS.into(),
            ..Border::default()
        },
        text_color: c.text,
        selected_text_color: c.on_accent,
        selected_background: Background::Color(c.accent),
        item_border_radius: Some(6.0.into()),
        shadow: Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, 0.25),
            offset: Vector::new(0.0, 4.0),
            blur_radius: 14.0,
            ..Shadow::default()
        },
    }
}

/// Text inputs on the field colour.
pub fn input_style(c: Colors) -> impl Fn(&iced::Theme, text_input::Status) -> text_input::Style {
    move |_, status| {
        let focused = matches!(status, text_input::Status::Focused { .. });
        text_input::Style {
            background: Background::Color(c.field),
            border: Border {
                color: if focused { c.accent } else { c.border },
                width: if focused { 1.5 } else { 1.0 },
                radius: FIELD_RADIUS.into(),
                ..Border::default()
            },
            outline: None,
            icon: c.muted,
            placeholder: c.muted,
            value: c.text,
            selection: with_alpha(c.accent, 0.35),
        }
    }
}

fn solid(color: Color, radius: f32) -> container::Style {
    container::Style {
        background: Some(Background::Color(color)),
        border: Border {
            radius: radius.into(),
            ..Border::default()
        },
        ..container::Style::default()
    }
}
