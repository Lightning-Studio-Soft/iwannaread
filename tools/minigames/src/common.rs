//! What both games share: command-line flags, fonts, the JSON-lines log with
//! the on-screen text diff, rectangles, a small seeded PRNG, the tick thread,
//! input decoding and drawing helpers.

use std::collections::BTreeMap;
use std::io::Write;
use std::sync::OnceLock;

use iced::widget::{Space, container, pin, text};
use iced::{Background, Border, Color, Element, Font, Length, Point, Radians, Size, gradient};

/// A rectangle in window-logical pixels (or in fractions of the window, for
/// layout constants; see [`Area::of`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Area {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Area {
    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// This fractional rectangle scaled to a window of `size`.
    pub fn of(self, size: Size) -> Self {
        Self::new(
            self.x * size.width,
            self.y * size.height,
            self.width * size.width,
            self.height * size.height,
        )
    }

    pub fn contains(&self, p: Point) -> bool {
        p.x >= self.x && p.x < self.x + self.width && p.y >= self.y && p.y < self.y + self.height
    }

    pub fn right(&self) -> f32 {
        self.x + self.width
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.height
    }

    pub fn json(&self) -> serde_json::Value {
        // Rounded to 0.1 px so the log diff does not churn on float noise.
        let r = |v: f32| (v * 10.0).round() / 10.0;
        serde_json::json!({"x": r(self.x), "y": r(self.y), "width": r(self.width), "height": r(self.height)})
    }
}

/// One piece of text on screen, as logged: what it says, who says it, where
/// it is (window-logical pixels) and its reference English translation.
#[derive(Debug, Clone, PartialEq)]
pub struct TextItem {
    /// Stable id: the same text in the same role keeps its id (see the truth file).
    pub id: String,
    /// dialogue, speaker, choice, title, ui, menu, backlog, lyric, lyric_next, ...
    pub kind: &'static str,
    pub text: String,
    pub speaker: Option<String>,
    pub en: String,
    pub rect: Area,
    /// False while a typewriter line is still typing out.
    pub complete: bool,
}

impl TextItem {
    pub fn new(
        id: impl Into<String>,
        kind: &'static str,
        text: &str,
        en: &str,
        rect: Area,
    ) -> Self {
        Self {
            id: id.into(),
            kind,
            text: text.to_owned(),
            speaker: None,
            en: en.to_owned(),
            rect,
            complete: true,
        }
    }

    fn json(&self, event: &str, t: u64) -> serde_json::Value {
        serde_json::json!({
            "event": event, "mono_ns": t, "id": self.id, "kind": self.kind,
            "text": self.text, "speaker": self.speaker, "en": self.en,
            "rect": self.rect.json(), "complete": self.complete,
        })
    }
}

/// The `--log` file: JSON lines on the shared latency clock, and the set of
/// texts on screen last time, so only changes are written.
#[derive(Default)]
pub struct Logger {
    file: Option<std::fs::File>,
    shown: BTreeMap<String, TextItem>,
    screen: String,
}

impl Logger {
    pub fn new(file: Option<std::fs::File>) -> Self {
        Self {
            file,
            ..Self::default()
        }
    }

    pub fn enabled(&self) -> bool {
        self.file.is_some()
    }

    /// Write one event; `mono_ns` is added.
    pub fn event(&mut self, mut v: serde_json::Value) {
        let Some(f) = &mut self.file else { return };
        if let Some(o) = v.as_object_mut() {
            o.entry("mono_ns")
                .or_insert_with(|| serde_json::json!(monotonic_ns()));
        }
        let _ = writeln!(f, "{v}");
        let _ = f.flush();
    }

    /// Log a screen change (`screen`), then the texts that appeared
    /// (`text_shown`), finished typing (`text_complete`) or went away
    /// (`text_hidden`). A text that moved or changed is hidden and shown again.
    pub fn sync(&mut self, screen: &str, items: Vec<TextItem>) {
        if self.file.is_none() {
            return;
        }
        let t = monotonic_ns();
        if screen != self.screen {
            self.screen = screen.to_owned();
            self.event(serde_json::json!({"event": "screen", "screen": screen, "mono_ns": t}));
        }
        let mut next = BTreeMap::new();
        for it in items {
            next.insert(it.id.clone(), it);
        }
        let old = std::mem::take(&mut self.shown);
        for (id, it) in &old {
            match next.get(id) {
                Some(n) if n.text == it.text && n.rect == it.rect => {}
                _ => self.event(serde_json::json!({
                    "event": "text_hidden", "mono_ns": t, "id": id, "kind": it.kind, "text": it.text,
                })),
            }
        }
        for (id, it) in &next {
            match old.get(id) {
                Some(o) if o.text == it.text && o.rect == it.rect => {
                    if !o.complete && it.complete {
                        self.event(it.json("text_complete", t));
                    }
                }
                _ => {
                    self.event(it.json("text_shown", t));
                }
            }
        }
        self.shown = next;
    }
}

/// Nanoseconds on the clock every latency measurement uses (`CLOCK_MONOTONIC`,
/// `QueryPerformanceCounter` on Windows), comparable across processes.
pub fn monotonic_ns() -> u64 {
    iwr_bus::clock::monotonic_ns()
}

/// xorshift64*: small, fast and the same on every platform.
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        // splitmix64 the seed so 0, 1, 2 give unrelated streams.
        let mut z = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        Self((z ^ (z >> 31)) | 1)
    }

    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// Uniform in 0..1.
    pub fn unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }

    /// Uniform in 0..n (n > 0).
    pub fn below(&mut self, n: usize) -> usize {
        (self.unit() * n as f64) as usize % n.max(1)
    }
}

/// Flags both games take. See the crate docs for the list.
#[derive(Debug, Clone)]
pub struct CommonArgs {
    pub autoplay: bool,
    /// Time multiplier: 2.0 plays everything twice as fast.
    pub speed: f64,
    pub seed: u64,
    pub log: Option<String>,
    pub truth: Option<String>,
    pub size: (f32, f32),
    pub fullscreen: bool,
    /// Where the window opens, in logical pixels (the platform scales them
    /// by the DPI of the monitor it starts on); `--fullscreen` then fills the
    /// monitor there.
    pub position: Option<(f32, f32)>,
    pub title: String,
    pub fonts: Vec<String>,
    pub font_family: Option<String>,
    pub quit_at_end: bool,
    /// Autoplay waits this long (game time) before it starts.
    pub hold_ms: f64,
}

impl CommonArgs {
    pub fn new(title: &str) -> Self {
        Self {
            autoplay: false,
            speed: 1.0,
            seed: 1,
            log: None,
            truth: None,
            size: (1280.0, 800.0),
            fullscreen: false,
            position: None,
            title: title.to_owned(),
            fonts: Vec::new(),
            font_family: None,
            quit_at_end: false,
            hold_ms: 0.0,
        }
    }

    /// Parse `args`; flags this does not know go to `extra(flag, next)`,
    /// which returns `Ok(true)` if it took the flag.
    pub fn parse(
        title: &str,
        args: impl IntoIterator<Item = String>,
        mut extra: impl FnMut(&str, &mut dyn Iterator<Item = String>) -> Result<bool, String>,
    ) -> Result<Self, String> {
        let mut a = Self::new(title);
        let mut it = args.into_iter();
        let value = |it: &mut dyn Iterator<Item = String>, f: &str| {
            it.next().ok_or_else(|| format!("{f} needs a value"))
        };
        while let Some(flag) = it.next() {
            match flag.as_str() {
                "--autoplay" => a.autoplay = true,
                "--fullscreen" => a.fullscreen = true,
                "--quit-at-end" => a.quit_at_end = true,
                "--speed" => {
                    a.speed = value(&mut it, &flag)?
                        .parse()
                        .map_err(|e| format!("--speed: {e}"))?;
                    if !(a.speed > 0.0 && a.speed <= 100.0) {
                        return Err("--speed must be in (0, 100]".into());
                    }
                }
                "--seed" => {
                    a.seed = value(&mut it, &flag)?
                        .parse()
                        .map_err(|e| format!("--seed: {e}"))?
                }
                "--hold" => {
                    a.hold_ms = value(&mut it, &flag)?
                        .parse()
                        .map_err(|e| format!("--hold: {e}"))?
                }
                "--log" => a.log = Some(value(&mut it, &flag)?),
                "--truth" => a.truth = Some(value(&mut it, &flag)?),
                "--title" => a.title = value(&mut it, &flag)?,
                "--font" => a.fonts.push(value(&mut it, &flag)?),
                "--font-family" => a.font_family = Some(value(&mut it, &flag)?),
                "--position" => {
                    let v = value(&mut it, &flag)?;
                    let (x, y) = v.split_once(',').ok_or("--position is X,Y")?;
                    a.position = Some((
                        x.parse().map_err(|_| "--position is X,Y")?,
                        y.parse().map_err(|_| "--position is X,Y")?,
                    ));
                }
                "--size" => {
                    let v = value(&mut it, &flag)?;
                    let (w, h) = v.split_once('x').ok_or("--size is WxH")?;
                    a.size = (
                        w.parse().map_err(|_| "--size is WxH")?,
                        h.parse().map_err(|_| "--size is WxH")?,
                    );
                }
                "-h" | "--help" => return Err("help".into()),
                f => {
                    if !extra(f, &mut it)? {
                        return Err(format!("unknown option {f}"));
                    }
                }
            }
        }
        Ok(a)
    }
}

/// The fonts to load and the family to draw with. Order: `--font FILE`
/// (repeatable; family from `--font-family` or the first file's name table),
/// then `$IWR_FONT_REGULAR`/`$IWR_FONT_BOLD` (the dev shell's Noto Sans CJK),
/// then a Japanese system font found on disk (Windows: Yu Gothic, Meiryo,
/// MS Gothic; macOS: Hiragino Sans), else the system default (`None`).
pub fn resolve_fonts(args: &CommonArgs) -> Result<(Vec<Vec<u8>>, Option<String>), String> {
    let read = |p: &str| std::fs::read(p).map_err(|e| format!("{p}: {e}"));
    if !args.fonts.is_empty() {
        let fonts = args
            .fonts
            .iter()
            .map(|p| read(p))
            .collect::<Result<Vec<_>, _>>()?;
        let family = match &args.font_family {
            Some(f) => Some(f.clone()),
            None => fonts.first().and_then(|f| family_name(f)),
        };
        return Ok((fonts, family));
    }
    let env: Vec<String> = ["IWR_FONT_REGULAR", "IWR_FONT_BOLD"]
        .iter()
        .filter_map(|v| std::env::var(v).ok())
        .filter(|p| std::path::Path::new(p).is_file())
        .collect();
    if !env.is_empty() {
        let fonts = env.iter().map(|p| read(p)).collect::<Result<Vec<_>, _>>()?;
        let family = args
            .font_family
            .clone()
            .or_else(|| fonts.first().and_then(|f| family_name(f)));
        return Ok((fonts, family));
    }
    // System fonts are loaded by iced already; name a Japanese family so the
    // kanji are not drawn with a Chinese face (cosmic-text picks the Han
    // fallback from the locale, and en-US gets Microsoft YaHei / PingFang SC).
    let family = system_japanese_family().map(str::to_owned);
    Ok((Vec::new(), args.font_family.clone().or(family)))
}

/// The family name in a font file's name table (the first face).
pub fn family_name(font: &[u8]) -> Option<String> {
    use iced::advanced::graphics::text::cosmic_text::fontdb;
    let mut db = fontdb::Database::new();
    db.load_font_data(font.to_vec());
    db.faces()
        .next()
        .and_then(|f| f.families.first().map(|(name, _)| name.clone()))
}

/// A Japanese system font family that is installed, if this OS has a known one.
pub fn system_japanese_family() -> Option<&'static str> {
    let candidates: &[(&str, &str)] = if cfg!(windows) {
        &[
            ("C:\\Windows\\Fonts\\YuGothM.ttc", "Yu Gothic"),
            ("C:\\Windows\\Fonts\\YuGothR.ttc", "Yu Gothic"),
            ("C:\\Windows\\Fonts\\meiryo.ttc", "Meiryo"),
            ("C:\\Windows\\Fonts\\msgothic.ttc", "MS Gothic"),
        ]
    } else if cfg!(target_os = "macos") {
        &[
            (
                "/System/Library/Fonts/ヒラギノ角ゴシック W3.ttc",
                "Hiragino Sans",
            ),
            (
                "/System/Library/Fonts/Hiragino Sans GB.ttc",
                "Hiragino Sans GB",
            ),
        ]
    } else {
        &[]
    };
    candidates
        .iter()
        .find(|(p, _)| std::path::Path::new(p).exists())
        .map(|(_, f)| *f)
}

static FAMILY: OnceLock<&'static str> = OnceLock::new();

/// Set the family the views name for bold text (call once, before drawing).
pub fn set_font_family(family: Option<&str>) {
    if let Some(f) = family {
        let _ = FAMILY.set(Box::leak(f.to_owned().into_boxed_str()));
    }
}

/// The drawing font, regular weight.
pub fn regular() -> Font {
    match FAMILY.get() {
        Some(f) => Font::with_name(f),
        None => Font::DEFAULT,
    }
}

/// The drawing font, bold.
pub fn bold() -> Font {
    Font {
        weight: iced::font::Weight::Bold,
        ..regular()
    }
}

/// Keys the games understand, decoded from iced's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Key {
    Enter,
    Space,
    Escape,
    Backspace,
    Up,
    Down,
    Left,
    Right,
    Char(char),
    Other(String),
}

impl Key {
    pub fn from_iced(key: &iced::keyboard::Key) -> Self {
        use iced::keyboard::key::{Key as K, Named};
        match key {
            K::Named(Named::Enter) => Self::Enter,
            K::Named(Named::Space) => Self::Space,
            K::Named(Named::Escape) => Self::Escape,
            K::Named(Named::Backspace) => Self::Backspace,
            K::Named(Named::ArrowUp) => Self::Up,
            K::Named(Named::ArrowDown) => Self::Down,
            K::Named(Named::ArrowLeft) => Self::Left,
            K::Named(Named::ArrowRight) => Self::Right,
            K::Character(c) => match c.chars().next() {
                Some(' ') => Self::Space,
                Some(ch) => Self::Char(ch.to_ascii_lowercase()),
                None => Self::Other(String::new()),
            },
            other => Self::Other(format!("{other:?}")),
        }
    }

    pub fn name(&self) -> String {
        match self {
            Self::Char(c) => c.to_string(),
            Self::Other(s) => s.clone(),
            k => format!("{k:?}"),
        }
    }
}

/// Raw input and window events, the same for both games.
#[derive(Debug, Clone)]
pub enum Input {
    Moved(Point),
    Click,
    RightClick,
    /// Wheel lines, positive = up.
    Wheel(f32),
    Key(Key),
    KeyUp(Key),
    Resized(Size),
    Focused(bool),
}

/// Minimise the game's window and bring it back after `d`.
pub fn minimise_for(d: std::time::Duration) -> iced::Task<()> {
    use iced::window;
    window::latest().and_then(move |id| {
        let (tx, rx) = futures::channel::oneshot::channel::<()>();
        std::thread::spawn(move || {
            std::thread::sleep(d);
            let _ = tx.send(());
        });
        window::minimize(id, true)
            .chain(iced::Task::future(rx).then(move |_| window::minimize(id, false)))
            .chain(iced::Task::done(()))
    })
}

/// The subscription half: iced events → [`Input`].
pub fn input_events() -> iced::Subscription<Input> {
    use iced::event::{self, Event};
    use iced::{keyboard, mouse, window};
    event::listen_with(|e, _status, _window| match e {
        Event::Mouse(mouse::Event::CursorMoved { position }) => Some(Input::Moved(position)),
        Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => Some(Input::Click),
        Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)) => Some(Input::RightClick),
        Event::Mouse(mouse::Event::WheelScrolled { delta }) => Some(Input::Wheel(match delta {
            mouse::ScrollDelta::Lines { y, .. } => y,
            mouse::ScrollDelta::Pixels { y, .. } => y / 40.0,
        })),
        Event::Keyboard(keyboard::Event::KeyPressed { key, repeat, .. }) if !repeat => {
            Some(Input::Key(Key::from_iced(&key)))
        }
        Event::Keyboard(keyboard::Event::KeyReleased { key, .. }) => {
            Some(Input::KeyUp(Key::from_iced(&key)))
        }
        Event::Window(window::Event::Resized(s)) => Some(Input::Resized(s)),
        Event::Window(window::Event::Opened { size, .. }) => Some(Input::Resized(size)),
        Event::Window(window::Event::Focused) => Some(Input::Focused(true)),
        Event::Window(window::Event::Unfocused) => Some(Input::Focused(false)),
        _ => None,
    })
}

/// A unit message `fps` times a second, from a plain thread (no async timer
/// feature needed). The games measure the real time between ticks.
pub fn ticks(fps: &u32) -> futures::channel::mpsc::UnboundedReceiver<()> {
    let (tx, rx) = futures::channel::mpsc::unbounded();
    let period = std::time::Duration::from_secs_f64(1.0 / f64::from((*fps).max(1)));
    std::thread::spawn(move || {
        let mut next = std::time::Instant::now();
        loop {
            next += period;
            match next.checked_duration_since(std::time::Instant::now()) {
                Some(d) => std::thread::sleep(d),
                None => next = std::time::Instant::now(),
            }
            if tx.unbounded_send(()).is_err() {
                break;
            }
        }
    });
    rx
}

/// Milliseconds of game time since the last tick: real time × speed, capped
/// so a stalled window does not jump ahead.
pub fn tick_ms(last: &mut Option<std::time::Instant>, speed: f64) -> f64 {
    let now = std::time::Instant::now();
    let dt = last.map_or(0.0, |l| now.duration_since(l).as_secs_f64() * 1000.0);
    *last = Some(now);
    dt.min(100.0) * speed
}

// ---- drawing helpers ----

/// `content` placed at `r` (window-logical pixels), sized to it.
pub fn place<'a, M: 'a>(r: Area, content: impl Into<Element<'a, M>>) -> Element<'a, M> {
    pin(container(content)
        .width(Length::Fixed(r.width.max(0.0)))
        .height(Length::Fixed(r.height.max(0.0))))
    .x(r.x)
    .y(r.y)
    .into()
}

/// A filled, optionally rounded and bordered box at `r`.
pub fn panel<'a, M: 'a>(r: Area, fill: Background, border: Border) -> Element<'a, M> {
    place(
        r,
        container(Space::new().width(Length::Fill).height(Length::Fill))
            .width(Length::Fill)
            .height(Length::Fill)
            .style(move |_| container::Style {
                background: Some(fill),
                border,
                ..container::Style::default()
            }),
    )
}

pub fn border(color: Color, width: f32, radius: f32) -> Border {
    Border {
        color,
        width,
        radius: radius.into(),
        ..Border::default()
    }
}

/// A vertical-ish linear gradient over `stops` (offset, colour).
pub fn linear(angle: f32, stops: &[(f32, Color)]) -> Background {
    let mut g = gradient::Linear::new(Radians(angle));
    for (o, c) in stops {
        g = g.add_stop(*o, *c);
    }
    Background::Gradient(g.into())
}

/// A full-window background: a gradient and soft "bokeh" circles placed by
/// a fixed seed (static, so the picture settles for OCR).
pub fn backdrop<'a, M: 'a>(
    size: Size,
    stops: &[(f32, Color)],
    angle: f32,
    dots: usize,
    dot: Color,
    seed: u64,
) -> Vec<Element<'a, M>> {
    let mut layers = vec![panel(
        Area::new(0.0, 0.0, size.width, size.height),
        linear(angle, stops),
        Border::default(),
    )];
    let mut rng = Rng::new(seed);
    let unit = size.height.max(1.0);
    for _ in 0..dots {
        let d = unit * (0.02 + 0.10 * rng.unit() as f32);
        let x = size.width * rng.unit() as f32 - d / 2.0;
        let y = size.height * rng.unit() as f32 - d / 2.0;
        let a = dot.a * (0.3 + 0.7 * rng.unit() as f32);
        layers.push(panel(
            Area::new(x, y, d, d),
            Background::Color(Color { a, ..dot }),
            border(Color { a: a * 1.5, ..dot }, 1.0, d / 2.0),
        ));
    }
    layers
}

/// A text with a soft dark shadow (two layers), centred in `r`.
pub fn shadow_text<'a, M: 'a>(
    r: Area,
    s: &str,
    size: f32,
    color: Color,
    font: Font,
) -> Vec<Element<'a, M>> {
    let off = (size * 0.05).max(1.0);
    let t = |c: Color| {
        text(s.to_owned())
            .size(size)
            .font(font)
            .color(c)
            .wrapping(text::Wrapping::None)
    };
    vec![
        place(
            Area::new(r.x + off, r.y + off, r.width, r.height),
            container(t(Color::from_rgba(0.0, 0.0, 0.0, 0.55))).center(Length::Fill),
        ),
        place(r, container(t(color)).center(Length::Fill)),
    ]
}

/// A chip: a rounded box with centred text.
pub fn chip<'a, M: 'a>(
    r: Area,
    s: &str,
    size: f32,
    color: Color,
    fill: Option<Background>,
    edge: Border,
    font: Font,
) -> Element<'a, M> {
    place(
        r,
        container(
            text(s.to_owned())
                .size(size)
                .font(font)
                .color(color)
                .wrapping(text::Wrapping::None),
        )
        .center(Length::Fill)
        .style(move |_| container::Style {
            background: fill,
            border: edge,
            ..container::Style::default()
        }),
    )
}

/// A left-aligned single-line label at `r`, vertically centred.
pub fn label<'a, M: 'a>(r: Area, s: &str, size: f32, color: Color, font: Font) -> Element<'a, M> {
    place(
        r,
        container(
            text(s.to_owned())
                .size(size)
                .font(font)
                .color(color)
                .wrapping(text::Wrapping::None),
        )
        .center_y(Length::Fill)
        .width(Length::Fill),
    )
}

/// Format a number with thousands separators (score counters).
pub fn thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Write the truth file: one JSON object per line.
pub fn write_truth(path: &str, rows: &[serde_json::Value]) -> std::io::Result<()> {
    let mut f = std::fs::File::create(path)?;
    for r in rows {
        writeln!(f, "{r}")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn rng_is_deterministic_and_seeds_differ() {
        let a: Vec<u64> = (0..4).map(|_| Rng::new(7).next_u64()).collect();
        assert!(a.windows(2).all(|w| w[0] == w[1]));
        let mut r1 = Rng::new(1);
        let mut r2 = Rng::new(2);
        assert_ne!(r1.next_u64(), r2.next_u64());
        let mut r = Rng::new(3);
        assert!((0..1000).all(|_| r.below(3) < 3));
    }

    #[test]
    fn thousands_separators() {
        assert_eq!(thousands(0), "0");
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(1000), "1,000");
        assert_eq!(thousands(1_284_500), "1,284,500");
    }

    #[test]
    fn common_flags_parse() {
        let args = [
            "--autoplay",
            "--speed",
            "2.5",
            "--seed",
            "9",
            "--size",
            "800x600",
            "--position",
            "2286,57.5",
            "--song",
            "1",
        ]
        .map(String::from);
        let mut song = None;
        let a = CommonArgs::parse("t", args, |f, it| {
            if f == "--song" {
                song = it.next();
                return Ok(true);
            }
            Ok(false)
        })
        .unwrap();
        assert!(a.autoplay);
        assert_eq!((a.speed, a.seed, a.size), (2.5, 9, (800.0, 600.0)));
        assert_eq!(a.position, Some((2286.0, 57.5)));
        assert_eq!(song.as_deref(), Some("1"));
        assert!(CommonArgs::parse("t", ["--bogus".to_string()], |_, _| Ok(false)).is_err());
        assert!(
            CommonArgs::parse("t", ["--speed", "0"].map(String::from), |_, _| Ok(false)).is_err()
        );
    }

    #[test]
    fn logger_diffs_texts() {
        let dir = std::env::temp_dir().join(format!("iwr-minigames-log-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("log.jsonl");
        let mut l = Logger::new(Some(std::fs::File::create(&path).unwrap()));
        let r = Area::new(1.0, 2.0, 3.0, 4.0);
        let mut a = TextItem::new("a", "dialogue", "あ", "A", r);
        a.complete = false;
        l.sync("s1", vec![a.clone()]);
        l.sync("s1", vec![a.clone()]);
        a.complete = true;
        l.sync("s1", vec![a.clone(), TextItem::new("b", "ui", "B", "B", r)]);
        l.sync("s2", vec![TextItem::new("b", "ui", "B", "B", r)]);
        let ev: Vec<String> = std::fs::read_to_string(&path)
            .unwrap()
            .lines()
            .map(|s| {
                let v: serde_json::Value = serde_json::from_str(s).unwrap();
                format!(
                    "{}:{}",
                    v["event"].as_str().unwrap(),
                    v["id"].as_str().unwrap_or("")
                )
            })
            .collect();
        assert_eq!(
            ev,
            [
                "screen:",
                "text_shown:a",
                "text_complete:a",
                "text_shown:b",
                "screen:",
                "text_hidden:a"
            ]
        );
        std::fs::remove_dir_all(&dir).ok();
    }
}
