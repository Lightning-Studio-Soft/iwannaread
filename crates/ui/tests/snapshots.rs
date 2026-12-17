//! L1 snapshot test: render the translation panel and the area-mode views
//! headlessly, with the same iced fork, fonts and widgets the overlay uses, but
//! no window and no compositor. It runs on every platform, which makes it the
//! way to see the views drawn by Metal (macOS), DX12/Vulkan (Windows) and
//! Vulkan/GL (Linux).
//!
//! PNGs go to `$IWR_SNAPSHOT_DIR` (default `target/ui-snapshots`), named
//! `<scene>-<renderer>.png`. Pick the renderer with `ICED_TEST_BACKEND=wgpu`
//! or `tiny-skia`. Fonts come from `IWR_FONT_REGULAR` / `IWR_FONT_BOLD` (set by
//! the Nix dev shell); without them the test is skipped, because iced_test
//! deliberately ignores host fonts and Japanese would render as boxes.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::borrow::Cow;
use std::path::PathBuf;

use iced::font::Family;
use iced::widget::text::Alignment as TextAlign;
use iced::widget::{Space, column, container, pin, row, stack, text};
use iced::{Background, Border, Color, Element, Font, Length, Radians, Settings, Theme, gradient};
use iced_test::Simulator;
use iwr_core::Rect;
use iwr_ui::area::{BLOCK_MAX_TEXT, BLOCK_MIN_TEXT, fit_bounds};
use iwr_ui::{
    BlockView, CopyModel, FONT_FAMILY, Fade, PanelChrome, PanelModel, PanelStyle, PickerActions,
    PickerModel, ToolbarActions, copy_panel, fit_text, ink_for, panel, picker, toolbar,
};

const W: f32 = 960.0;
const H: f32 = 540.0;

fn backdrop(stops: [(f32, Color); 3]) -> Element<'static, ()> {
    container(Space::new().width(Length::Fill).height(Length::Fill))
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| container::Style {
            background: Some(Background::Gradient(
                gradient::Linear::new(Radians(2.4))
                    .add_stop(stops[0].0, stops[0].1)
                    .add_stop(stops[1].0, stops[1].1)
                    .add_stop(stops[2].0, stops[2].1)
                    .into(),
            )),
            ..container::Style::default()
        })
        .into()
}

/// A small caption naming the scene, top-left (`bottom` = bottom-left, for
/// scenes with game text in the top-left corner).
fn label(s: &'static str, bottom: bool) -> Element<'static, ()> {
    pin(row![text(s).size(14).color(Color::WHITE)])
        .x(10.0)
        .y(if bottom { H - 24.0 } else { 8.0 })
        .into()
}

/// A visual-novel-like scene: gradient background, a game dialogue box at the
/// bottom, and the translation panel above it.
fn vn_scene(name: &'static str, model: PanelModel<'static>) -> Element<'static, ()> {
    let dialogue = container(
        column![
            text("葵").size(18).color(Color::from_rgb(1.0, 0.85, 0.55)),
            text("雨がやっと止んだね。川沿いを歩いて帰ろうか？")
                .size(24)
                .color(Color::WHITE),
        ]
        .spacing(4),
    )
    .padding(14)
    .width(W * 0.9)
    .height(H * 0.24)
    .style(|_| container::Style {
        background: Some(Background::Color(Color::from_rgba(0.08, 0.10, 0.22, 0.92))),
        border: Border {
            color: Color::from_rgb(0.85, 0.75, 0.45),
            width: 3.0,
            radius: 12.0.into(),
            ..Border::default()
        },
        ..container::Style::default()
    });
    stack![
        backdrop([
            (0.0, Color::from_rgb(0.95, 0.55, 0.45)),
            (0.55, Color::from_rgb(0.45, 0.35, 0.65)),
            (1.0, Color::from_rgb(0.10, 0.12, 0.30)),
        ]),
        pin(dialogue).x(W * 0.05).y(H * 0.72),
        // The hugging bar is centred like the overlay centres it.
        pin(container(panel(model)).center_x(Length::Fixed(W)))
            .x(0.0)
            .y(H * 0.40),
        label(name, false),
    ]
    .width(W)
    .height(H)
    .into()
}

/// The bar in Arrange with its toolbar, in a theme: the backplate tint, the
/// speaker colour, the accent border and the toolbar's plate and buttons all
/// come from the theme; the text stays white with a dark outline.
fn themed_arrange_scene(id: &str, caption: &'static str) -> Element<'static, ()> {
    let themes = iwr_ui::theme::builtin();
    let theme = iwr_ui::theme::find(&themes, id).expect("built-in theme");
    let style = theme.panel_style(PanelStyle::default());
    let model = PanelModel {
        style,
        ..panel_model(PanelChrome::Arrange)
    };
    let bar = toolbar(
        ToolbarActions {
            select_area: (),
            grid: (),
            over_source: Some(()),
            smaller: (),
            larger: (),
            settings: (),
            quit: (),
            done: (),
        },
        style,
    );
    stack![
        vn_scene(caption, model),
        pin(container(bar).center_x(Length::Fixed(W)))
            .x(0.0)
            .y(H * 0.40 - 50.0),
    ]
    .width(W)
    .height(H)
    .into()
}

/// The panel exactly over the game's dialogue box ("over source"): not
/// hugging, and with the 0.92 backplate the overlay uses there, so the
/// Japanese underneath does not show through.
fn cover_scene() -> Element<'static, ()> {
    let model = PanelModel {
        width: W * 0.9,
        min_height: H * 0.24,
        hug: false,
        style: PanelStyle {
            backplate: Color::from_rgba(0.03, 0.04, 0.06, 0.92),
            ..PanelStyle::default()
        },
        ..panel_model(PanelChrome::None)
    };
    stack![
        vn_scene("Over source", panel_model(PanelChrome::None)),
        pin(panel(model)).x(W * 0.05).y(H * 0.72),
    ]
    .width(W)
    .height(H)
    .into()
}

fn panel_model(chrome: PanelChrome) -> PanelModel<'static> {
    PanelModel {
        translation: "The rain has finally stopped. Shall we walk home along the river?",
        speaker: Some("Aoi"),
        source: None,
        width: 620.0,
        min_height: 0.0,
        hug: true,
        chrome,
        style: PanelStyle::default(),
        fade: None,
        shimmer: None,
        badge: None,
        note: None,
    }
}

/// The rhythm-game blocks, as fractions of the scene: rect, original, size
/// (fraction of height), colour, chip.
#[allow(clippy::type_complexity)]
const RHYTHM: [((f32, f32, f32, f32), &str, &str, f32, Color, Option<Color>); 4] = [
    (
        (0.03, 0.04, 0.30, 0.07),
        "♪ 真夜中のサイファー",
        "♪ Midnight Cypher",
        0.040,
        Color::WHITE,
        Some(Color::from_rgb(0.78, 0.12, 0.52)),
    ),
    (
        (0.70, 0.04, 0.27, 0.07),
        "スコア 1,284,500",
        "Score 1,284,500",
        0.042,
        Color::from_rgb(1.0, 0.92, 0.35),
        None,
    ),
    (
        (0.12, 0.74, 0.76, 0.09),
        "言葉の弾丸で 夜を撃ち抜け",
        "Shoot through the night with bullets of words",
        0.055,
        Color::WHITE,
        Some(Color::from_rgb(0.06, 0.04, 0.12)),
    ),
    (
        (0.20, 0.85, 0.60, 0.06),
        "マイクを握れば 俺たちは自由",
        "Grab the mic and we are free",
        0.036,
        Color::from_rgb(0.80, 0.78, 0.95),
        Some(Color::from_rgb(0.06, 0.04, 0.12)),
    ),
];

const RHYTHM_BG: Color = Color::from_rgb(0.24, 0.05, 0.34);

fn rhythm_game() -> Element<'static, ()> {
    let mut layers = vec![backdrop([
        (0.0, Color::from_rgb(0.10, 0.02, 0.22)),
        (0.5, Color::from_rgb(0.32, 0.06, 0.40)),
        (1.0, Color::from_rgb(0.02, 0.10, 0.28)),
    ])];
    for ((x, y, w, h), original, _, size, color, chip) in RHYTHM {
        layers.push(
            pin(container(text(original).size(size * H).color(color))
                .center_x(Length::Fixed(w * W))
                .center_y(Length::Fixed(h * H))
                .style(move |_| container::Style {
                    background: chip.map(Background::Color),
                    border: Border {
                        radius: 8.0.into(),
                        ..Border::default()
                    },
                    ..container::Style::default()
                }))
            .x(x * W)
            .y(y * H)
            .into(),
        );
    }
    stack(layers).width(W).height(H).into()
}

/// Translated blocks over the rhythm game, mapped into `into` (the whole scene
/// for in place, the copy's picture rect for the copy).
fn translated_blocks(into: Rect) -> Vec<BlockView<'static>> {
    RHYTHM
        .iter()
        .map(|&((x, y, w, h), _, translation, _, color, chip)| {
            let rect = Rect::new(
                into.x + x * into.width,
                into.y + y * into.height,
                w * into.width,
                h * into.height,
            );
            let max = BLOCK_MAX_TEXT.min(rect.height);
            let b = fit_bounds(&rect, max);
            let fit = fit_text(
                translation,
                iced::Size::new(b.width, b.height),
                BLOCK_MIN_TEXT,
                max,
            );
            let fill = chip.unwrap_or(RHYTHM_BG);
            let (text_color, outline) = ink_for(fill, Some(color));
            BlockView {
                rect,
                text: translation,
                size: fit.size,
                fill,
                color: text_color,
                outline,
                align: TextAlign::Center,
                alpha: 1.0,
            }
        })
        .collect()
}

fn in_place_scene() -> Element<'static, ()> {
    let mut layers = vec![rhythm_game()];
    layers.extend(iwr_ui::blocks(&translated_blocks(Rect::new(
        0.0, 0.0, W, H,
    ))));
    layers.push(label("In place", true));
    stack(layers).width(W).height(H).into()
}

fn copy_scene() -> Element<'static, ()> {
    let (pw, ph) = (560.0, 315.0);
    let copy = copy_panel(CopyModel {
        width: pw,
        height: ph,
        picture: None,
        backdrops: Vec::new(),
        badge: None,
        view: Rect::new(0.0, 0.0, pw, ph),
        blocks: translated_blocks(Rect::new(0.0, 0.0, pw, ph)),
        chrome: PanelChrome::Arrange,
        style: PanelStyle::default(),
    });
    stack![
        backdrop([
            (0.0, Color::from_rgb(0.14, 0.15, 0.17)),
            (0.5, Color::from_rgb(0.16, 0.17, 0.19)),
            (1.0, Color::from_rgb(0.12, 0.13, 0.15)),
        ]),
        pin(copy).x((W - pw) / 2.0).y((H - ph) / 2.0),
        label("Translated copy (Arrange)", false),
    ]
    .width(W)
    .height(H)
    .into()
}

fn picker_scene(selection: Rect, hint_bottom: bool) -> Element<'static, ()> {
    let candidates: Vec<Rect> = RHYTHM
        .iter()
        .map(|&((x, y, w, h), ..)| Rect::new(x * W, y * H, w * W, h * H))
        .collect();
    let p = picker(PickerModel {
        size: iced::Size::new(W, H),
        selection: Some(selection),
        dragging: false,
        candidates,
        hover: None,
        bar: Some((
            if hint_bottom {
                Rect::new(selection.x, selection.bottom() + 8.0, 520.0, 46.0)
            } else {
                Rect::new(selection.x, selection.y - 8.0 - 46.0, 520.0, 46.0)
            },
            PickerActions {
                in_place: (),
                copy: (),
                subtitle: (),
                cancel: (),
            },
        )),
        whole_window: Some(()),
        hint_bottom,
        escape: false,
        cancel: (),
        style: PanelStyle::default(),
    });
    stack![rhythm_game(), p].width(W).height(H).into()
}

fn fonts() -> Option<Vec<Cow<'static, [u8]>>> {
    ["IWR_FONT_REGULAR", "IWR_FONT_BOLD"]
        .iter()
        .map(|var| {
            std::env::var(var)
                .ok()
                .and_then(|p| std::fs::read(p).ok())
                .map(Cow::Owned)
        })
        .collect()
}

#[test]
fn snapshots() {
    let Some(fonts) = fonts() else {
        eprintln!("skipping: IWR_FONT_REGULAR / IWR_FONT_BOLD not set");
        return;
    };
    // Text fitting measures with the global font system before the simulator
    // loads the fonts, so load them there first.
    if let Ok(mut fs) = iced::advanced::graphics::text::font_system().write() {
        for f in &fonts {
            fs.load_font(f.clone());
        }
    }
    // Two modes:
    // - IWR_SNAPSHOT_DIR set: write this run's renders there (evidence).
    // - unset: compare against the committed goldens in tests/golden. Only
    //   tiny-skia is compared, because it is byte-identical on every platform
    //   (verified on Linux, macOS and Windows); GPU renders differ by rounding.
    let backend = std::env::var("ICED_TEST_BACKEND").unwrap_or_else(|_| "wgpu".into());
    let (dir, write) = match std::env::var_os("IWR_SNAPSHOT_DIR") {
        Some(d) => (PathBuf::from(d), true),
        None => (
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden"),
            false,
        ),
    };
    if !write && backend != "tiny-skia" {
        eprintln!("skipping golden comparison: set ICED_TEST_BACKEND=tiny-skia");
        return;
    }
    std::fs::create_dir_all(&dir).unwrap();

    let streaming = PanelModel {
        translation: "The rain has finally",
        fade: Some(Fade {
            previous: "",
            speaker: None,
            progress: 1.0,
        }),
        badge: Some("Offline – using local model"),
        note: None,
        ..panel_model(PanelChrome::None)
    };
    let scenes: Vec<(&str, Element<'static, ()>)> = vec![
        (
            "panel-reading",
            vn_scene("Reading", panel_model(PanelChrome::None)),
        ),
        (
            "panel-arrange",
            vn_scene("Arrange", panel_model(PanelChrome::Arrange)),
        ),
        ("panel-badge", vn_scene("Error badge", streaming)),
        (
            "panel-crossfade",
            vn_scene(
                "Dip fade at 30%: the old line fading out alone",
                PanelModel {
                    translation: "Shall we walk home along the river?",
                    fade: Some(Fade {
                        previous: "The rain has finally stopped.",
                        speaker: Some("Aoi"),
                        progress: 0.3,
                    }),
                    ..panel_model(PanelChrome::None)
                },
            ),
        ),
        ("panel-cover", cover_scene()),
        (
            "panel-arrange-sakura",
            themed_arrange_scene("sakura", "Sakura theme: Arrange"),
        ),
        (
            "panel-waiting",
            vn_scene(
                "Waiting: shimmer",
                PanelModel {
                    translation: "",
                    shimmer: Some(0.25),
                    ..panel_model(PanelChrome::None)
                },
            ),
        ),
        ("area-in-place", in_place_scene()),
        ("area-copy", copy_scene()),
        (
            "area-picker",
            picker_scene(Rect::new(0.10 * W, 0.72 * H, 0.80 * W, 0.21 * H), false),
        ),
        (
            "area-picker-top",
            picker_scene(Rect::new(0.02 * W, 0.02 * H, 0.33 * W, 0.11 * H), true),
        ),
    ];
    let render = |name: &str, element: Element<'static, ()>, scale: f32| {
        let settings = Settings {
            fonts: fonts.clone(),
            default_font: Font {
                family: Family::Name(FONT_FAMILY),
                ..Font::DEFAULT
            },
            ..Settings::default()
        };
        let mut sim = Simulator::with_size(settings, (W, H), element).scale_factor(scale);
        let snapshot = sim.snapshot(&Theme::Dark).unwrap();
        if write {
            // matches_image() writes the PNG when none exists, so remove this
            // renderer's previous file (other renderers' files stay).
            let _ = std::fs::remove_file(dir.join(format!("{name}-{backend}.png")));
        }
        assert!(
            snapshot.matches_image(dir.join(name)).unwrap(),
            "{name}: render differs from tests/golden/{name}-{backend}.png"
        );
    };
    // Every scene at the simulator's default 2x (a HiDPI monitor).
    for (name, element) in scenes {
        render(name, element, 2.0);
    }
    // DPI scales: the same layout at 1x and 1.5x must stay inside its boxes
    // (hinting and text fitting change with the scale).
    for scale in [1.0, 1.5] {
        // No dots in names: matches_image() would read ".5x" as an extension.
        let tag = if scale == 1.0 { "1x" } else { "1_5x" };
        render(
            &format!("panel-reading-{tag}"),
            vn_scene("Reading", panel_model(PanelChrome::None)),
            scale,
        );
        render(&format!("area-in-place-{tag}"), in_place_scene(), scale);
    }
}
