//! The fake visual novel's state and scene, shared by the `iwr-stimulus`
//! binary and by headless tests (`tests/ocr_dialogue.rs` renders the scene
//! with `iced_test` and OCRs the dialogue box).
//!
//! - Draws a scene with a dialogue box at a fixed fraction of the window:
//!   x 5%..95%, y 70%..95% (see [`DIALOGUE`]), so tests know where the text is.
//! - Logs every pointer press and key press it receives as JSON lines. If a
//!   click on the overlay shows up here, click-through works; if typed keys
//!   show up here, the overlay never took focus.
//! - `with_animate_fps(N)` repaints N times a second for capture tests: a strip
//!   of 18 cells (12x12 logical px each) at the top-left corner shows a red
//!   guard, the tick number in 16 bits and a green guard. Each tick is logged
//!   as `{"event":"tick","n":N,"mono_ns":T}` with the `CLOCK_MONOTONIC` time it
//!   was applied, so a capture can tell which tick a frame shows and how old it
//!   is. See `iwr-capture-probe`.
//! - `with_script(rows)` plays a script: one row per line, each with an
//!   optional speaker. A left click, Enter or Space shows the next row (the
//!   last row wraps to the first). Every line put on screen is logged as
//!   `{"event":"line_shown","n":i,"text":…,"speaker":…,"mono_ns":T}`, with
//!   `T` the `CLOCK_MONOTONIC` time the line was applied, so an end-to-end
//!   test can measure from "text on screen" to "translation shown". In the
//!   rhythm scene the script drives the lyric (block 4) and the next lyric
//!   (block 5), and the blocks are logged again after each change.

use std::io::Write;

use iced::event::{self, Event};
use iced::widget::{Space, column, container, row, stack, text};
use iced::{
    Background, Border, Color, Element, Length, Point, Radians, Subscription, Task, gradient,
    mouse, window,
};

/// Dialogue box as fractions of the window: (x0, y0, x1, y1).
pub const DIALOGUE: (f32, f32, f32, f32) = (0.05, 0.70, 0.95, 0.95);

/// The line shown when none is given.
pub const DEFAULT_LINE: &str = "雨がやっと止んだね。川沿いを歩いて帰ろうか？";

/// The speaker name above the line.
pub const SPEAKER: &str = "葵";

/// The `rhythm` scene: a fullscreen rhythm game with text scattered over the
/// screen (song title, score, combo, judgement, the current lyric and the
/// next one). Each block is (x, y, w, h) as fractions of the window, the text,
/// its size as a fraction of the window height, text colour and chip colour
/// (`None` = text straight on the background). The stimulus logs the blocks'
/// rects so tests can feed the overlay exactly where the text is.
type SceneBlock = (
    (f32, f32, f32, f32),
    &'static str,
    f32,
    Color,
    Option<Color>,
);

pub const RHYTHM: [SceneBlock; 6] = [
    (
        (0.03, 0.04, 0.30, 0.07),
        "♪ 真夜中のサイファー",
        0.040,
        Color::WHITE,
        Some(Color::from_rgb(0.78, 0.12, 0.52)),
    ),
    (
        (0.70, 0.04, 0.27, 0.07),
        "スコア 1,284,500",
        0.042,
        Color::from_rgb(1.0, 0.92, 0.35),
        None,
    ),
    (
        (0.76, 0.30, 0.20, 0.08),
        "コンボ 128",
        0.050,
        Color::WHITE,
        None,
    ),
    (
        (0.33, 0.42, 0.34, 0.10),
        "パーフェクト！",
        0.065,
        Color::from_rgb(0.45, 1.0, 0.95),
        None,
    ),
    (
        (0.12, 0.74, 0.76, 0.09),
        "言葉の弾丸で 夜を撃ち抜け",
        0.055,
        Color::WHITE,
        Some(Color::from_rgb(0.06, 0.04, 0.12)),
    ),
    (
        (0.20, 0.85, 0.60, 0.06),
        "マイクを握れば 俺たちは自由",
        0.036,
        Color::from_rgb(0.80, 0.78, 0.95),
        Some(Color::from_rgb(0.06, 0.04, 0.12)),
    ),
];

/// Index of the rhythm scene's lyric block and of the next-lyric block.
pub const LYRIC_BLOCK: usize = 4;
pub const NEXT_LYRIC_BLOCK: usize = 5;

/// One row of a script: an optional speaker and the line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptLine {
    pub speaker: Option<String>,
    pub text: String,
}

/// Parse a script: one line per row, `speaker<TAB>line` or just `line`.
/// Blank rows and rows starting with `#` are skipped.
pub fn parse_script(source: &str) -> Vec<ScriptLine> {
    source
        .lines()
        .map(str::trim_end)
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .map(|l| match l.split_once('\t') {
            Some((speaker, text)) => ScriptLine {
                speaker: Some(speaker.trim().to_owned()).filter(|s| !s.is_empty()),
                text: text.trim().to_owned(),
            },
            None => ScriptLine {
                speaker: None,
                text: l.trim().to_owned(),
            },
        })
        .collect()
}

#[derive(Debug, Clone)]
pub enum Message {
    Moved(Point),
    Pressed,
    Key(String),
    Resized(iced::Size),
    /// Keyboard focus gained (true) or lost (false); logged so live tests
    /// send keys only while the game has focus.
    Focused(bool),
    /// One `--animate-fps` tick.
    Tick,
}

pub struct Game {
    line: String,
    cursor: Point,
    clicks: u32,
    keys: u32,
    last_click: Option<Point>,
    size: iced::Size,
    log: Option<std::fs::File>,
    /// The rhythm-game scene instead of the visual novel.
    rhythm: bool,
    /// Repaint this many times a second with a tick strip (0 = off).
    animate_fps: u32,
    tick: u32,
    /// The script being played, if any, and the row on screen.
    script: Vec<ScriptLine>,
    row: usize,
    /// Rows put on screen so far (the `n` of `line_shown`).
    shown: u64,
    /// Whether the first row has been logged (it is logged when the window opens).
    first_logged: bool,
}

impl Game {
    pub fn new(line: String, log: Option<std::fs::File>) -> Self {
        Self {
            line,
            cursor: Point::ORIGIN,
            clicks: 0,
            keys: 0,
            last_click: None,
            size: iced::Size::ZERO,
            rhythm: false,
            animate_fps: 0,
            tick: 0,
            script: Vec::new(),
            row: 0,
            shown: 0,
            first_logged: false,
            log,
        }
    }

    /// Play `script` (see [`parse_script`]); an empty script keeps the single line.
    pub fn with_script(mut self, script: Vec<ScriptLine>) -> Self {
        self.script = script;
        self.row = 0;
        self
    }

    /// The speaker and line on screen now.
    pub fn current(&self) -> (Option<&str>, &str) {
        match self.script.get(self.row) {
            Some(s) => (s.speaker.as_deref(), &s.text),
            None => (Some(SPEAKER), &self.line),
        }
    }

    /// The text of rhythm block `i`: the script drives the lyric and the next lyric.
    pub fn rhythm_text(&self, i: usize) -> &str {
        let n = self.script.len();
        match i {
            LYRIC_BLOCK if n > 0 => &self.script[self.row % n].text,
            NEXT_LYRIC_BLOCK if n > 0 => &self.script[(self.row + 1) % n].text,
            _ => RHYTHM.get(i).map(|b| b.1).unwrap_or(""),
        }
    }

    fn log_line_shown(&mut self) {
        let t = monotonic_ns();
        let (speaker, text) = self.current();
        let (speaker, text) = (speaker.map(str::to_owned), text.to_owned());
        let (n, row) = (self.shown, self.row);
        self.log(serde_json::json!({
            "event": "line_shown", "n": n, "row": row, "text": text,
            "speaker": speaker, "mono_ns": t,
        }));
        self.shown += 1;
    }

    /// Show the next script row (the last wraps to the first).
    fn advance(&mut self) {
        if self.script.is_empty() {
            return;
        }
        self.row = (self.row + 1) % self.script.len();
        self.log_line_shown();
        if self.rhythm {
            self.log_blocks();
        }
    }

    fn log_blocks(&mut self) {
        let s = self.size;
        let blocks: Vec<_> = RHYTHM
            .iter()
            .enumerate()
            .map(|(i, ((x, y, w, h), _, _, _, _))| {
                serde_json::json!({
                    "x": x * s.width, "y": y * s.height,
                    "width": w * s.width, "height": h * s.height,
                    "text": self.rhythm_text(i),
                })
            })
            .collect();
        self.log(serde_json::json!({"event": "blocks", "blocks": blocks}));
    }

    /// Show the rhythm-game scene ([`RHYTHM`]) instead of the visual novel.
    pub fn with_rhythm(mut self, on: bool) -> Self {
        self.rhythm = on;
        self
    }

    /// Repaint `fps` times a second with the tick strip (see [`STRIP_CELL`]).
    pub fn with_animate_fps(mut self, fps: u32) -> Self {
        self.animate_fps = fps;
        self
    }

    fn log(&mut self, v: serde_json::Value) {
        if let Some(f) = &mut self.log {
            let _ = writeln!(f, "{v}");
            let _ = f.flush();
        }
    }

    pub fn update(&mut self, m: Message) -> Task<Message> {
        match m {
            Message::Moved(p) => self.cursor = p,
            Message::Pressed => {
                self.clicks += 1;
                self.last_click = Some(self.cursor);
                let (x, y) = (self.cursor.x, self.cursor.y);
                self.log(serde_json::json!({"event": "pointer_press", "x": x, "y": y}));
                self.advance();
            }
            Message::Key(k) => {
                self.keys += 1;
                let advances = matches!(
                    k.as_str(),
                    "Named(Enter)" | "Named(Space)" | "Character(\" \")"
                );
                self.log(serde_json::json!({"event": "key_press", "key": k}));
                if advances {
                    self.advance();
                }
            }
            Message::Tick => {
                self.tick = self.tick.wrapping_add(1);
                let n = self.tick & 0xffff;
                self.log(serde_json::json!({"event": "tick", "n": n, "mono_ns": monotonic_ns()}));
            }
            Message::Focused(f) => {
                self.log(serde_json::json!({"event": "focus", "focused": f}));
            }
            Message::Resized(s) => {
                self.size = s;
                self.log(
                    serde_json::json!({"event": "resized", "width": s.width, "height": s.height}),
                );
                if self.rhythm {
                    // Where every text block is, in window logical coordinates.
                    self.log_blocks();
                }
                if !self.first_logged && !self.script.is_empty() {
                    self.first_logged = true;
                    self.log_line_shown();
                }
            }
        }
        Task::none()
    }

    fn rhythm_view(&self) -> Element<'_, Message> {
        let (w, h) = (self.size.width.max(1.0), self.size.height.max(1.0));
        let background = container(Space::new().width(Length::Fill).height(Length::Fill))
            .width(Length::Fill)
            .height(Length::Fill)
            .style(|_| container::Style {
                background: Some(Background::Gradient(
                    gradient::Linear::new(Radians(2.0))
                        .add_stop(0.0, Color::from_rgb(0.10, 0.02, 0.22))
                        .add_stop(0.5, Color::from_rgb(0.32, 0.06, 0.40))
                        .add_stop(1.0, Color::from_rgb(0.02, 0.10, 0.28))
                        .into(),
                )),
                ..container::Style::default()
            });
        let mut layers: Vec<Element<'_, Message>> = vec![background.into()];
        // Note lanes, so the background is busy like a real rhythm game.
        for i in 0..4 {
            let x = w * (0.30 + 0.1 * i as f32);
            layers.push(
                iced::widget::pin(container(Space::new().width(4.0).height(h * 0.55)).style(
                    |_| container::Style {
                        background: Some(Background::Color(Color::from_rgba(1.0, 1.0, 1.0, 0.18))),
                        ..container::Style::default()
                    },
                ))
                .x(x)
                .y(h * 0.15)
                .into(),
            );
        }
        for (i, ((x, y, bw, bh), _, size, color, chip)) in RHYTHM.into_iter().enumerate() {
            layers.push(
                iced::widget::pin(
                    container(text(self.rhythm_text(i)).size(size * h).color(color))
                        .width(bw * w)
                        .height(bh * h)
                        .center_x(Length::Fixed(bw * w))
                        .center_y(Length::Fixed(bh * h))
                        .style(move |_| container::Style {
                            background: chip.map(Background::Color),
                            border: Border {
                                radius: 8.0.into(),
                                ..Border::default()
                            },
                            ..container::Style::default()
                        }),
                )
                .x(x * w)
                .y(y * h)
                .into(),
            );
        }
        iced::widget::stack(layers)
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }

    pub fn view(&self) -> Element<'_, Message> {
        if self.rhythm {
            return self.rhythm_view();
        }
        let status = text(format!(
            "clicks: {}   keys: {}   last click: {}",
            self.clicks,
            self.keys,
            self.last_click
                .map(|p| format!("({:.0}, {:.0})", p.x, p.y))
                .unwrap_or_else(|| "-".into())
        ))
        .size(18)
        .color(Color::WHITE);

        let (speaker, line) = self.current();
        let dialogue = container(
            column![
                text(speaker.unwrap_or(""))
                    .size(22)
                    .color(Color::from_rgb(1.0, 0.85, 0.55)),
                text(line).size(30).color(Color::WHITE),
            ]
            .spacing(6),
        )
        .padding(18)
        .width(Length::FillPortion(90))
        .height(Length::Fill)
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

        let (x0, y0, x1, y1) = DIALOGUE;
        let portion = |f: f32| Length::FillPortion((f * 100.0).round() as u16);
        let scene = column![
            container(status).padding(12).height(portion(y0)),
            row![
                Space::new().width(portion(x0)),
                dialogue,
                Space::new().width(portion(1.0 - x1)),
            ]
            .height(portion(y1 - y0)),
            Space::new().height(portion(1.0 - y1)),
        ];
        let scene = container(scene)
            .width(Length::Fill)
            .height(Length::Fill)
            .style(|_| container::Style {
                background: Some(Background::Gradient(
                    gradient::Linear::new(Radians(2.4))
                        .add_stop(0.0, Color::from_rgb(0.95, 0.55, 0.45))
                        .add_stop(0.55, Color::from_rgb(0.45, 0.35, 0.65))
                        .add_stop(1.0, Color::from_rgb(0.10, 0.12, 0.30))
                        .into(),
                )),
                ..container::Style::default()
            });
        if self.animate_fps == 0 {
            return scene.into();
        }
        // The tick strip over the top-left corner: a red guard, the tick
        // number in 16 bits (white = 1, black = 0, most significant first)
        // and a green guard, so a capture can decode which tick it shows.
        let n = self.tick & 0xffff;
        let cell = |c: Color| {
            container(Space::new())
                .width(STRIP_CELL)
                .height(STRIP_CELL)
                .style(move |_| container::Style {
                    background: Some(Background::Color(c)),
                    ..container::Style::default()
                })
        };
        let mut strip = row![cell(Color::from_rgb(1.0, 0.0, 0.0))];
        for bit in (0..16).rev() {
            strip = strip.push(cell(if (n >> bit) & 1 == 1 {
                Color::WHITE
            } else {
                Color::BLACK
            }));
        }
        strip = strip.push(cell(Color::from_rgb(0.0, 1.0, 0.0)));
        debug_assert_eq!(STRIP_CELLS, 18);
        stack![scene, strip].into()
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let input = event::listen_with(|e, _status, _window| match e {
            Event::Mouse(mouse::Event::CursorMoved { position }) => Some(Message::Moved(position)),
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                Some(Message::Pressed)
            }
            Event::Keyboard(iced::keyboard::Event::KeyPressed { key, .. }) => {
                Some(Message::Key(format!("{key:?}")))
            }
            Event::Window(window::Event::Resized(s)) => Some(Message::Resized(s)),
            Event::Window(window::Event::Opened { size, .. }) => Some(Message::Resized(size)),
            Event::Window(window::Event::Focused) => Some(Message::Focused(true)),
            Event::Window(window::Event::Unfocused) => Some(Message::Focused(false)),
            _ => None,
        });
        if self.animate_fps == 0 {
            return input;
        }
        Subscription::batch([input, Subscription::run_with(self.animate_fps, ticks)])
    }
}

/// The tick strip: cell size in logical px, and its cell count (red guard,
/// 16 bits, green guard).
pub const STRIP_CELL: f32 = 12.0;
pub const STRIP_CELLS: usize = 18;

/// Nanoseconds on the clock every latency measurement uses (`CLOCK_MONOTONIC`,
/// `QueryPerformanceCounter` on Windows), comparable across processes.
fn monotonic_ns() -> u64 {
    iwr_bus::clock::monotonic_ns()
}

/// Ticks from a plain thread, `fps` times a second (no async timer needed).
fn ticks(fps: &u32) -> futures::channel::mpsc::UnboundedReceiver<Message> {
    let (tx, rx) = futures::channel::mpsc::unbounded();
    let period = std::time::Duration::from_secs_f64(1.0 / f64::from((*fps).max(1)));
    std::thread::spawn(move || {
        let mut next = std::time::Instant::now();
        loop {
            next += period;
            if let Some(d) = next.checked_duration_since(std::time::Instant::now()) {
                std::thread::sleep(d);
            }
            if tx.unbounded_send(Message::Tick).is_err() {
                break;
            }
        }
    });
    rx
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn script_rows_with_and_without_speaker() {
        let s = parse_script("# comment\n葵\t雨だね。\n\n地の文だけ。\n\t空の話者\n");
        assert_eq!(
            s,
            vec![
                ScriptLine {
                    speaker: Some("葵".into()),
                    text: "雨だね。".into()
                },
                ScriptLine {
                    speaker: None,
                    text: "地の文だけ。".into()
                },
                ScriptLine {
                    speaker: None,
                    text: "空の話者".into()
                },
            ]
        );
    }

    #[test]
    fn advancing_wraps_and_logs_each_line() {
        let dir = std::env::temp_dir().join(format!("iwr-stimulus-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("log.jsonl");
        let log = std::fs::File::create(&path).unwrap();
        let mut g = Game::new(DEFAULT_LINE.into(), Some(log))
            .with_rhythm(true)
            .with_script(parse_script("一行目\n二行目\n"));
        let _ = g.update(Message::Resized(iced::Size::new(1280.0, 800.0)));
        assert_eq!(g.rhythm_text(LYRIC_BLOCK), "一行目");
        assert_eq!(g.rhythm_text(NEXT_LYRIC_BLOCK), "二行目");
        let _ = g.update(Message::Pressed);
        assert_eq!(g.current().1, "二行目");
        assert_eq!(g.rhythm_text(NEXT_LYRIC_BLOCK), "一行目");
        let _ = g.update(Message::Key("Named(Space)".into()));
        assert_eq!(g.current().1, "一行目");
        let _ = g.update(Message::Key("Character(\"a\")".into()));
        assert_eq!(g.current().1, "一行目");
        let log = std::fs::read_to_string(&path).unwrap();
        let lines: Vec<serde_json::Value> = log
            .lines()
            .map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap())
            .filter(|v| v["event"] == "line_shown")
            .collect();
        let texts: Vec<&str> = lines.iter().map(|v| v["text"].as_str().unwrap()).collect();
        assert_eq!(texts, ["一行目", "二行目", "一行目"]);
        let t: Vec<u64> = lines
            .iter()
            .map(|v| v["mono_ns"].as_u64().unwrap())
            .collect();
        assert!(t.windows(2).all(|w| w[0] <= w[1]) && t[0] > 0);
        // The blocks are logged again with the new lyrics after each change.
        let blocks = log.lines().filter(|l| l.contains("\"blocks\"")).count();
        assert_eq!(blocks, 3);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn without_a_script_the_line_and_speaker_stay() {
        let mut g = Game::new("台詞".into(), None);
        let _ = g.update(Message::Pressed);
        assert_eq!(g.current(), (Some(SPEAKER), "台詞"));
    }
}
