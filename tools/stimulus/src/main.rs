//! A fake visual novel used as the "game" in end-to-end tests. The scene and
//! input log live in the library (`src/lib.rs`), so tests can render it
//! headlessly.
//!
//! ```text
//! iwr-stimulus [--fullscreen] [--log FILE] [--title T] [--line TEXT] [--size WxH] [--scene vn|rhythm]
//!              [--animate-fps N] [--script FILE] [--at X,Y]
//! ```
//!
//! `--script FILE` plays one line per row (`speaker<TAB>line`, or just the
//! line); a left click, Enter or Space shows the next one, and each line put
//! on screen is logged as `line_shown` with its `CLOCK_MONOTONIC` time.
//!
//! `--cjk-font` draws with Noto Sans CJK (`$IWR_FONT_REGULAR`/`$IWR_FONT_BOLD`,
//! set by the dev shell), as the headless OCR test renders the scene. Without
//! it, Japanese falls back to whatever the system offers (a pixel font in the
//! dev shell).
//!
//! `--at X,Y` opens a window without borders there (with `--size`, a game that
//! fills a monitor other than the primary one, where `--fullscreen` always
//! goes). X and Y are in the primary monitor's logical pixels, the size in
//! those of the monitor the window lands on.

use iced::window;
use iwr_stimulus::{DEFAULT_LINE, Game, ScriptLine, parse_script};

struct Args {
    fullscreen: bool,
    log: Option<String>,
    title: String,
    line: String,
    size: (f32, f32),
    rhythm: bool,
    animate_fps: u32,
    script: Vec<ScriptLine>,
    cjk_font: bool,
    at: Option<(f32, f32)>,
}

fn parse_args() -> Result<Args, String> {
    let mut a = Args {
        fullscreen: false,
        log: None,
        title: "iwr-stimulus".into(),
        line: DEFAULT_LINE.into(),
        size: (1024.0, 640.0),
        rhythm: false,
        animate_fps: 0,
        script: Vec::new(),
        cjk_font: false,
        at: None,
    };
    let mut it = std::env::args().skip(1);
    while let Some(flag) = it.next() {
        match flag.as_str() {
            "--fullscreen" => a.fullscreen = true,
            "--cjk-font" => a.cjk_font = true,
            "--scene" => a.rhythm = it.next().as_deref() == Some("rhythm"),
            "--animate-fps" => {
                a.animate_fps = it.next().and_then(|s| s.parse().ok()).unwrap_or(0);
            }
            "--log" => a.log = it.next(),
            "--title" => a.title = it.next().unwrap_or(a.title),
            "--line" => a.line = it.next().unwrap_or(a.line),
            "--size" => {
                if let Some((w, h)) = it.next().as_deref().and_then(|s| s.split_once('x')) {
                    a.size = (w.parse().unwrap_or(a.size.0), h.parse().unwrap_or(a.size.1));
                }
            }
            "--at" => {
                let at = it.next().ok_or("--at needs X,Y")?;
                let p = at
                    .split_once(',')
                    .and_then(|(x, y)| Some((x.parse().ok()?, y.parse().ok()?)));
                a.at = Some(p.ok_or(format!("--at {at}: not X,Y"))?);
            }
            "--script" => {
                let path = it.next().ok_or("--script needs a file")?;
                let text = std::fs::read_to_string(&path).map_err(|e| format!("{path}: {e}"))?;
                a.script = parse_script(&text);
                if a.script.is_empty() {
                    return Err(format!("{path}: no lines"));
                }
            }
            other => eprintln!("ignoring unknown option {other}"),
        }
    }
    Ok(a)
}

fn main() -> iced::Result {
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("iwr-stimulus: {e}");
            std::process::exit(2);
        }
    };
    let log = args
        .log
        .as_ref()
        .and_then(|p| std::fs::File::create(p).ok());
    let line = args.line.clone();
    let rhythm = args.rhythm;
    let animate_fps = args.animate_fps;
    let script = args.script.clone();
    let mut fonts: Vec<Vec<u8>> = Vec::new();
    if args.cjk_font {
        for var in ["IWR_FONT_REGULAR", "IWR_FONT_BOLD"] {
            match std::env::var(var).map(std::fs::read) {
                Ok(Ok(bytes)) => fonts.push(bytes),
                _ => {
                    eprintln!("iwr-stimulus: --cjk-font needs {var} (set by the dev shell)");
                    std::process::exit(2);
                }
            }
        }
    }
    let mut app = iced::application(
        move || {
            (
                Game::new(line.clone(), log.as_ref().and_then(|f| f.try_clone().ok()))
                    .with_rhythm(rhythm)
                    .with_animate_fps(animate_fps)
                    .with_script(script.clone()),
                iced::Task::none(),
            )
        },
        Game::update,
        Game::view,
    )
    .title(move |_: &Game| args.title.clone())
    .subscription(Game::subscription)
    .window(window::Settings {
        size: iced::Size::new(args.size.0, args.size.1),
        fullscreen: args.fullscreen,
        position: args.at.map_or(window::Position::Default, |(x, y)| {
            window::Position::Specific(iced::Point::new(x, y))
        }),
        decorations: args.at.is_none(),
        resizable: args.at.is_none(),
        ..window::Settings::default()
    });
    if !fonts.is_empty() {
        for f in fonts {
            app = app.font(f);
        }
        app = app.default_font(iced::Font {
            family: iced::font::Family::Name("Noto Sans CJK JP"),
            ..iced::Font::DEFAULT
        });
    }
    app.run()
}
