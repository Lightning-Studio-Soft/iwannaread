//! The visual novel: state, logic and view (shared by `iwr-novel` and the
//! headless tests). Time comes in through [`Novel::step`] (milliseconds of
//! game time), so tests drive it without a clock.

use iced::widget::stack;
use iced::{Background, Color, Element, Point, Size, Subscription, Task};

use crate::common::{
    self, Area, Input, Key, Logger, Rng, TextItem, backdrop, border, chip, label, linear, panel,
    place, shadow_text,
};
use crate::ruby;
use crate::story::{self, Bg, Node, STORY, Speaker};

/// Layout, as fractions of the window.
pub mod layout {
    use crate::common::Area;
    /// The dialogue box.
    pub const BOX: Area = Area::new(0.04, 0.68, 0.92, 0.27);
    /// The speaker's name plate: its own block above the box's left edge,
    /// inside the bottom 38 % iwannaread's default dialogue region reads.
    pub const PLATE: Area = Area::new(0.06, 0.623, 0.20, 0.055);
    /// Where the line's text goes, inside the box.
    pub const TEXT: Area = Area::new(0.07, 0.70, 0.86, 0.185);
    /// The first quick-menu label (Auto, Skip, ...); the others follow to the right.
    pub const QUICK: Area = Area::new(0.535, 0.893, 0.065, 0.045);
    pub const QUICK_STEP: f32 = 0.067;
    pub const CHOICE_X: f32 = 0.25;
    pub const CHOICE_W: f32 = 0.50;
    pub const CHOICE_H: f32 = 0.085;
    pub const CHOICE_GAP: f32 = 0.03;
    pub const CHOICE_CENTER_Y: f32 = 0.36;
    pub const CHOICE_HINT: Area = Area::new(0.35, 0.08, 0.30, 0.06);
    pub const TITLE: Area = Area::new(0.10, 0.27, 0.80, 0.19);
    pub const SUBTITLE: Area = Area::new(0.10, 0.52, 0.80, 0.10);
    pub const BACKLOG_TITLE: Area = Area::new(0.06, 0.03, 0.40, 0.07);
    pub const BACKLOG_TOP: f32 = 0.12;
    pub const BACKLOG_ROW: f32 = 0.088;
    pub const BACKLOG_ROWS: usize = 9;
    pub const BACKLOG_SPEAKER_X: f32 = 0.06;
    pub const BACKLOG_SPEAKER_W: f32 = 0.14;
    pub const BACKLOG_TEXT_X: f32 = 0.21;
    pub const BACKLOG_TEXT_W: f32 = 0.74;
    pub const BACKLOG_HINT: Area = Area::new(0.06, 0.925, 0.88, 0.05);
    pub const MENU_PANEL: Area = Area::new(0.32, 0.13, 0.36, 0.74);
    pub const MENU_TITLE: Area = Area::new(0.32, 0.15, 0.36, 0.08);
    pub const MENU_ITEM: Area = Area::new(0.36, 0.26, 0.28, 0.07);
    pub const MENU_STEP: f32 = 0.09;
    pub const TOAST: Area = Area::new(0.70, 0.03, 0.27, 0.06);
    pub const AUTO_BADGE: Area = Area::new(0.04, 0.03, 0.14, 0.05);
}

/// Base text size for a window: scales with height, capped by width.
pub fn text_size(size: Size) -> f32 {
    (size.height * 0.042).min(size.width * 0.026).max(8.0)
}

#[derive(Debug, Clone)]
pub struct Config {
    pub autoplay: bool,
    /// Game time multiplier (2.0 = twice as fast).
    pub speed: f64,
    pub seed: u64,
    /// Typewriter speed, characters per second of game time (0 = instant).
    pub cps: f64,
    /// Auto mode and autoplay: wait this long after a line is complete.
    pub auto_delay_ms: f64,
    /// Autoplay also opens the backlog and the pause menu once each.
    pub tour: bool,
    /// Autoplay quits at the end card; Enter there quits too.
    pub quit_at_end: bool,
    /// Autoplay waits this long (game time) before it starts, so a reader
    /// started after the game sees it from the first screen.
    pub hold_ms: f64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            autoplay: false,
            speed: 1.0,
            seed: 1,
            cps: 30.0,
            auto_delay_ms: 1800.0,
            tour: false,
            quit_at_end: false,
            hold_ms: 0.0,
        }
    }
}

/// How long autoplay keeps the title card, a choice menu and the end card up.
pub const TITLE_HOLD_MS: f64 = 2500.0;
pub const CHOICE_HOLD_MS: f64 = 1500.0;
pub const END_HOLD_MS: f64 = 3000.0;
/// The tour: open the backlog after this many lines (for this long), then
/// the menu after that many.
pub const TOUR_BACKLOG_AT: usize = 14;
pub const TOUR_MENU_AT: usize = 20;
pub const TOUR_HOLD_MS: f64 = 3000.0;
const TOAST_MS: f64 = 1600.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Title,
    Dialogue,
    Choice,
    End,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Overlay {
    None,
    Backlog,
    Menu,
}

#[derive(Debug, Clone)]
pub enum Message {
    Input(Input),
    Tick,
    /// The window came back after `N`.
    Restored,
}

/// How long `N` keeps the window minimised.
const MINIMISED: std::time::Duration = std::time::Duration::from_secs(6);

#[derive(Debug, Clone)]
struct Save {
    pc: usize,
    backlog: Vec<usize>,
    last_say: Option<usize>,
}

pub struct Novel {
    cfg: Config,
    size: Size,
    cursor: Point,
    log: Logger,
    rng: Rng,
    /// The node on screen (index into [`STORY`]).
    pc: usize,
    /// Characters revealed so far (fractional).
    typed: f64,
    /// Game time since the screen settled (line complete, card or menu up).
    idle_ms: f64,
    /// The last line shown (stays in the box behind a choice).
    last_say: Option<usize>,
    choice_sel: usize,
    /// Every line shown, oldest first (indices into [`STORY`]).
    backlog: Vec<usize>,
    /// Backlog rows scrolled up from the newest.
    backlog_scroll: usize,
    overlay: Overlay,
    menu_sel: usize,
    auto: bool,
    skip: bool,
    save: Option<Save>,
    toast: Option<((&'static str, &'static str), f64)>,
    last_tick: Option<std::time::Instant>,
    /// Choices made: (node index, option).
    choices: Vec<(usize, usize)>,
    tour_stage: u8,
    tour_ms: f64,
    held: f64,
    quit: bool,
}

impl Novel {
    pub fn new(cfg: Config, log: Option<std::fs::File>) -> Self {
        let rng = Rng::new(cfg.seed);
        let mut n = Self {
            cfg,
            size: Size::new(1280.0, 800.0),
            cursor: Point::ORIGIN,
            log: Logger::new(log),
            rng,
            pc: 0,
            typed: 0.0,
            idle_ms: 0.0,
            last_say: None,
            choice_sel: 0,
            backlog: Vec::new(),
            backlog_scroll: 0,
            overlay: Overlay::None,
            menu_sel: 0,
            auto: false,
            skip: false,
            save: None,
            toast: None,
            last_tick: None,
            choices: Vec::new(),
            tour_stage: 0,
            tour_ms: 0.0,
            held: 0.0,
            quit: false,
        };
        n.enter();
        n
    }

    /// Set the window size (logical pixels); the binary gets it from the window.
    pub fn with_size(mut self, size: Size) -> Self {
        self.size = size;
        self
    }

    // ---- state queries (tests use these) ----

    pub fn screen(&self) -> Screen {
        match STORY.get(self.pc) {
            Some(Node::Title { .. }) => Screen::Title,
            Some(Node::Choice(_)) => Screen::Choice,
            Some(Node::End { .. }) | None => Screen::End,
            _ => Screen::Dialogue,
        }
    }

    pub fn overlay(&self) -> Overlay {
        self.overlay
    }

    pub fn pc(&self) -> usize {
        self.pc
    }

    pub fn backlog(&self) -> &[usize] {
        &self.backlog
    }

    pub fn choices(&self) -> &[(usize, usize)] {
        &self.choices
    }

    pub fn auto(&self) -> bool {
        self.auto
    }

    pub fn wants_quit(&self) -> bool {
        self.quit
    }

    /// The line in the box: (speaker, markup, English, background).
    pub fn current_line(&self) -> Option<(Option<Speaker>, &'static str, &'static str, Bg)> {
        let i = match self.screen() {
            Screen::Dialogue => Some(self.pc),
            Screen::Choice => self.last_say,
            _ => None,
        }?;
        match STORY.get(i) {
            Some(Node::Say {
                speaker,
                ja,
                en,
                bg,
                ..
            }) => Some((*speaker, ja, en, *bg)),
            _ => None,
        }
    }

    /// Characters of the current line on screen, and its length.
    pub fn revealed(&self) -> (usize, usize) {
        let len = self.current_line().map_or(0, |l| ruby::char_count(l.1));
        if self.screen() == Screen::Choice {
            return (len, len);
        }
        ((self.typed.floor() as usize).min(len), len)
    }

    pub fn line_complete(&self) -> bool {
        let (r, n) = self.revealed();
        r >= n
    }

    // ---- logic ----

    /// Settle on the node at `pc`: follow labels and jumps, start the line.
    fn enter(&mut self) {
        for _ in 0..STORY.len() {
            match STORY.get(self.pc) {
                Some(Node::Label(_)) => self.pc += 1,
                Some(Node::Goto(l)) => self.pc = story::label(l).unwrap_or(STORY.len()),
                _ => break,
            }
        }
        self.idle_ms = 0.0;
        self.choice_sel = 0;
        match STORY.get(self.pc) {
            Some(Node::Say { .. }) => {
                self.typed = if self.cfg.cps <= 0.0 || self.skip {
                    f64::INFINITY
                } else {
                    0.0
                };
                self.last_say = Some(self.pc);
                self.backlog.push(self.pc);
                self.backlog_scroll = 0;
            }
            Some(Node::Choice(_)) => self.skip = false,
            _ => {}
        }
    }

    /// Click, Enter or Space on the scene: finish the line, or go on.
    pub fn advance(&mut self) {
        if self.overlay != Overlay::None {
            return;
        }
        match self.screen() {
            Screen::Title => {
                self.pc += 1;
                self.enter();
            }
            Screen::Dialogue => {
                if self.line_complete() {
                    self.pc += 1;
                    self.enter();
                } else {
                    self.typed = f64::INFINITY;
                    self.idle_ms = 0.0;
                }
            }
            Screen::Choice => {}
            Screen::End => {
                if self.cfg.quit_at_end {
                    self.quit = true;
                } else {
                    self.restart();
                }
            }
        }
    }

    /// Pick option `i` of the choice on screen.
    pub fn choose(&mut self, i: usize) {
        let Some(Node::Choice(opts)) = STORY.get(self.pc) else {
            return;
        };
        let Some((ja, en, target)) = opts.get(i) else {
            return;
        };
        self.log.event(serde_json::json!({
            "event": "choice", "node": self.pc, "index": i, "text": ja, "en": en,
        }));
        self.choices.push((self.pc, i));
        self.pc = story::label(target).unwrap_or(self.pc + 1);
        self.enter();
    }

    pub fn restart(&mut self) {
        self.pc = 0;
        self.backlog.clear();
        self.last_say = None;
        self.overlay = Overlay::None;
        self.skip = false;
        self.enter();
    }

    pub fn open_backlog(&mut self) {
        self.overlay = Overlay::Backlog;
        self.backlog_scroll = 0;
    }

    pub fn open_menu(&mut self) {
        self.overlay = Overlay::Menu;
        self.menu_sel = 0;
    }

    pub fn close_overlay(&mut self) {
        self.overlay = Overlay::None;
    }

    pub fn toggle_auto(&mut self) {
        self.auto = !self.auto;
        self.idle_ms = 0.0;
    }

    pub fn save(&mut self) {
        self.save = Some(Save {
            pc: self.pc,
            backlog: self.backlog.clone(),
            last_say: self.last_say,
        });
        self.toast = Some((story::TOAST_SAVED, TOAST_MS));
    }

    pub fn load(&mut self) {
        let Some(s) = self.save.clone() else {
            self.toast = Some((story::TOAST_NO_SAVE, TOAST_MS));
            return;
        };
        self.pc = s.pc;
        self.backlog = s.backlog;
        self.last_say = s.last_say;
        self.overlay = Overlay::None;
        self.idle_ms = 0.0;
        self.typed = f64::INFINITY;
        self.toast = Some((story::TOAST_LOADED, TOAST_MS));
    }

    fn menu_activate(&mut self, i: usize) {
        match i {
            0 => self.close_overlay(),
            1 => self.open_backlog(),
            2 => {
                self.save();
                self.close_overlay();
            }
            3 => self.load(),
            4 => self.restart(),
            5 => self.quit = true,
            _ => {}
        }
    }

    fn quick(&mut self, id: &str) {
        match id {
            "quick-auto" => self.toggle_auto(),
            "quick-skip" => {
                self.skip = !self.skip;
                if self.skip {
                    self.typed = f64::INFINITY;
                }
            }
            "quick-log" => self.open_backlog(),
            "quick-save" => self.save(),
            "quick-load" => self.load(),
            "quick-menu" => self.open_menu(),
            _ => {}
        }
    }

    /// Advance game time by `ms` (already multiplied by the speed).
    pub fn step(&mut self, ms: f64) {
        if self.cfg.autoplay && self.held < self.cfg.hold_ms {
            self.held += ms;
            return;
        }
        if let Some((_, left)) = &mut self.toast {
            *left -= ms;
            if *left <= 0.0 {
                self.toast = None;
            }
        }
        if self.cfg.autoplay && self.cfg.tour && self.overlay != Overlay::None {
            self.tour_ms += ms;
            if self.tour_ms >= TOUR_HOLD_MS {
                self.close_overlay();
            }
            return;
        }
        if self.overlay != Overlay::None {
            return; // the game waits while a menu is up
        }
        let auto = self.cfg.autoplay || self.auto;
        match self.screen() {
            Screen::Title => {
                self.idle_ms += ms;
                if self.cfg.autoplay && self.idle_ms >= TITLE_HOLD_MS {
                    self.advance();
                }
            }
            Screen::Dialogue => {
                if !self.line_complete() {
                    self.typed += ms * self.cfg.cps / 1000.0;
                    if self.line_complete() {
                        self.idle_ms = 0.0;
                    }
                    return;
                }
                self.idle_ms += ms;
                if self.cfg.autoplay && self.cfg.tour && self.tour_due() {
                    return;
                }
                if (self.skip && self.idle_ms >= 80.0)
                    || (auto && self.idle_ms >= self.cfg.auto_delay_ms)
                {
                    self.advance();
                }
            }
            Screen::Choice => {
                self.idle_ms += ms;
                if self.cfg.autoplay && self.idle_ms >= CHOICE_HOLD_MS {
                    let n = match STORY.get(self.pc) {
                        Some(Node::Choice(o)) => o.len(),
                        _ => 1,
                    };
                    let i = self.rng.below(n);
                    self.choose(i);
                }
            }
            Screen::End => {
                self.idle_ms += ms;
                if self.cfg.autoplay && self.cfg.quit_at_end && self.idle_ms >= END_HOLD_MS {
                    self.quit = true;
                }
            }
        }
    }

    /// The tour opens the backlog, then the menu, once each, when a line
    /// has been read for half the auto delay.
    fn tour_due(&mut self) -> bool {
        if self.idle_ms < self.cfg.auto_delay_ms / 2.0 {
            return false;
        }
        let n = self.backlog.len();
        let open = match self.tour_stage {
            0 if n >= TOUR_BACKLOG_AT => Some(Overlay::Backlog),
            1 if n >= TOUR_MENU_AT => Some(Overlay::Menu),
            _ => None,
        };
        let Some(o) = open else { return false };
        self.tour_stage += 1;
        self.tour_ms = 0.0;
        match o {
            Overlay::Backlog => self.open_backlog(),
            _ => self.open_menu(),
        }
        true
    }

    /// Handle one input event (the binary's and the tests' entry point).
    pub fn input(&mut self, i: Input) {
        match i {
            Input::Moved(p) => self.cursor = p,
            Input::Resized(s) => {
                self.size = s;
                self.log.event(
                    serde_json::json!({"event": "resized", "width": s.width, "height": s.height}),
                );
            }
            Input::Focused(f) => self
                .log
                .event(serde_json::json!({"event": "focus", "focused": f})),
            Input::KeyUp(_) => {}
            Input::Click => {
                let p = self.cursor;
                self.log.event(
                    serde_json::json!({"event": "input", "kind": "click", "x": p.x, "y": p.y}),
                );
                self.click(p);
            }
            Input::RightClick => {
                self.log
                    .event(serde_json::json!({"event": "input", "kind": "right_click"}));
                match self.overlay {
                    Overlay::None => self.open_menu(),
                    _ => self.close_overlay(),
                }
            }
            Input::Wheel(y) => {
                self.log
                    .event(serde_json::json!({"event": "input", "kind": "wheel", "y": y}));
                match self.overlay {
                    Overlay::None if y > 0.0 && !self.backlog.is_empty() => self.open_backlog(),
                    Overlay::Backlog => self.scroll_backlog(y > 0.0),
                    _ => {}
                }
            }
            Input::Key(k) => {
                self.log
                    .event(serde_json::json!({"event": "input", "kind": "key", "key": k.name()}));
                self.key(k);
            }
        }
    }

    fn scroll_backlog(&mut self, up: bool) {
        let max = self.backlog.len().saturating_sub(layout::BACKLOG_ROWS);
        if up {
            self.backlog_scroll = (self.backlog_scroll + 1).min(max);
        } else if self.backlog_scroll == 0 {
            self.close_overlay();
        } else {
            self.backlog_scroll -= 1;
        }
    }

    fn key(&mut self, k: Key) {
        match self.overlay {
            Overlay::Menu => match k {
                Key::Escape | Key::Backspace => self.close_overlay(),
                Key::Up => {
                    self.menu_sel = (self.menu_sel + story::MENU.len() - 1) % story::MENU.len()
                }
                Key::Down => self.menu_sel = (self.menu_sel + 1) % story::MENU.len(),
                Key::Enter | Key::Space => self.menu_activate(self.menu_sel),
                _ => {}
            },
            Overlay::Backlog => match k {
                Key::Escape | Key::Backspace | Key::Char('l') => self.close_overlay(),
                Key::Up => self.scroll_backlog(true),
                Key::Down => self.scroll_backlog(false),
                _ => {}
            },
            Overlay::None => match k {
                Key::Escape => self.open_menu(),
                Key::Char('l') => self.open_backlog(),
                Key::Char('a') => self.toggle_auto(),
                Key::Up | Key::Down if self.screen() == Screen::Choice => {
                    let n = self.choice_count();
                    self.choice_sel = if k == Key::Up {
                        (self.choice_sel + n - 1) % n
                    } else {
                        (self.choice_sel + 1) % n
                    };
                }
                Key::Char(c @ '1'..='9') if self.screen() == Screen::Choice => {
                    self.choose(c as usize - '1' as usize);
                }
                Key::Enter | Key::Space => {
                    if self.screen() == Screen::Choice {
                        self.choose(self.choice_sel);
                    } else {
                        self.advance();
                    }
                }
                _ => {}
            },
        }
    }

    fn choice_count(&self) -> usize {
        match STORY.get(self.pc) {
            Some(Node::Choice(o)) => o.len().max(1),
            _ => 1,
        }
    }

    fn click(&mut self, p: Point) {
        match self.overlay {
            Overlay::Menu => {
                let hit = (0..story::MENU.len()).find(|&i| menu_item(i).of(self.size).contains(p));
                match hit {
                    Some(i) => self.menu_activate(i),
                    None if !layout::MENU_PANEL.of(self.size).contains(p) => self.close_overlay(),
                    None => {}
                }
                return;
            }
            Overlay::Backlog => return,
            Overlay::None => {}
        }
        if matches!(self.screen(), Screen::Dialogue | Screen::Choice) {
            for (i, (id, _, _)) in story::QUICK_MENU.iter().enumerate() {
                if quick_rect(i).of(self.size).contains(p) {
                    self.quick(id);
                    return;
                }
            }
        }
        if self.screen() == Screen::Choice {
            let n = self.choice_count();
            if let Some(i) = (0..n).find(|&i| choice_rect(i, n).of(self.size).contains(p)) {
                self.choose(i);
            }
            return;
        }
        self.advance();
    }

    /// iced's update: inputs and ticks, then the log of what changed on screen.
    pub fn update(&mut self, m: Message) -> Task<Message> {
        // N: minimise for a while, for tests of what an app says meanwhile.
        if matches!(&m, Message::Input(Input::Key(Key::Char('n')))) {
            self.log.event(serde_json::json!({"event": "minimised"}));
            return common::minimise_for(MINIMISED).map(|()| Message::Restored);
        }
        match m {
            Message::Input(i) => self.input(i),
            Message::Restored => self.log.event(serde_json::json!({"event": "restored"})),
            Message::Tick => {
                let ms = common::tick_ms(&mut self.last_tick, self.cfg.speed);
                self.step(ms);
            }
        }
        self.sync_log();
        if self.quit {
            self.log.event(serde_json::json!({"event": "quit"}));
            return iced::exit();
        }
        Task::none()
    }

    /// Log the screen and the texts on it (only what changed).
    pub fn sync_log(&mut self) {
        if !self.log.enabled() {
            return;
        }
        let name = match (self.overlay, self.screen()) {
            (Overlay::Backlog, _) => "backlog",
            (Overlay::Menu, _) => "menu",
            (_, Screen::Title) => "title_card",
            (_, Screen::Dialogue) => "dialogue",
            (_, Screen::Choice) => "choice",
            (_, Screen::End) => "end_card",
        };
        let texts = self.texts();
        self.log.sync(name, texts);
    }

    /// Ticks only while something moves on its own (typing, autoplay, auto
    /// mode, a toast), so a settled scene stops repainting.
    pub fn subscription(&self) -> Subscription<Message> {
        let input = common::input_events().map(Message::Input);
        let moving = self.cfg.autoplay
            || self.auto
            || self.skip
            || self.toast.is_some()
            || (self.screen() == Screen::Dialogue && !self.line_complete());
        if moving {
            Subscription::batch([
                input,
                Subscription::run_with(60u32, common::ticks).map(|()| Message::Tick),
            ])
        } else {
            input
        }
    }

    // ---- what is on screen ----

    /// Every text on screen with its rect in window-logical pixels (the log
    /// and the tests use this; the view draws at the same rects).
    pub fn texts(&self) -> Vec<TextItem> {
        let s = self.size;
        let mut out = Vec::new();
        match self.screen() {
            Screen::Title | Screen::End => {
                let (ja, en, sub) = match STORY.get(self.pc) {
                    Some(Node::Title {
                        ja,
                        en,
                        sub_ja,
                        sub_en,
                    }) => (*ja, *en, Some((*sub_ja, *sub_en))),
                    Some(Node::End { ja, en }) => (*ja, *en, None),
                    _ => ("", "", None),
                };
                out.push(TextItem::new(
                    format!("card-{:02}", self.pc),
                    "title",
                    ja,
                    en,
                    layout::TITLE.of(s),
                ));
                if let Some((sj, se)) = sub {
                    out.push(TextItem::new(
                        format!("card-{:02}-sub", self.pc),
                        "title",
                        sj,
                        se,
                        layout::SUBTITLE.of(s),
                    ));
                }
            }
            Screen::Dialogue | Screen::Choice => {
                if let Some((speaker, ja, en, _)) = self.current_line() {
                    let i = if self.screen() == Screen::Choice {
                        self.last_say.unwrap_or(self.pc)
                    } else {
                        self.pc
                    };
                    if let Some(sp) = speaker {
                        out.push(TextItem::new(
                            format!("speaker-{i:02}"),
                            "speaker",
                            sp.ja,
                            sp.en,
                            layout::PLATE.of(s),
                        ));
                    }
                    let mut line = TextItem::new(
                        format!("line-{i:02}"),
                        "dialogue",
                        &ruby::plain(ja),
                        en,
                        layout::TEXT.of(s),
                    );
                    line.speaker = speaker.map(|sp| sp.ja.to_owned());
                    line.complete = self.line_complete();
                    out.push(line);
                }
                for (i, (id, ja, en)) in story::QUICK_MENU.iter().enumerate() {
                    out.push(TextItem::new(*id, "ui", ja, en, quick_rect(i).of(s)));
                }
                if let Some(Node::Choice(opts)) = STORY.get(self.pc) {
                    let (hj, he) = story::CHOICE_HINT;
                    out.push(TextItem::new(
                        "choice-hint",
                        "ui",
                        hj,
                        he,
                        layout::CHOICE_HINT.of(s),
                    ));
                    for (k, (ja, en, _)) in opts.iter().enumerate() {
                        out.push(TextItem::new(
                            format!("choice-{:02}-{k}", self.pc),
                            "choice",
                            ja,
                            en,
                            choice_rect(k, opts.len()).of(s),
                        ));
                    }
                }
                if self.auto {
                    let (aj, ae) = story::AUTO_ON;
                    out.push(TextItem::new(
                        "auto-badge",
                        "ui",
                        aj,
                        ae,
                        layout::AUTO_BADGE.of(s),
                    ));
                }
            }
        }
        match self.overlay {
            Overlay::Backlog => {
                out.retain(|_| false);
                let (tj, te) = story::BACKLOG_TITLE;
                out.push(TextItem::new(
                    "backlog-title",
                    "ui",
                    tj,
                    te,
                    layout::BACKLOG_TITLE.of(s),
                ));
                let (hj, he) = story::BACKLOG_HINT;
                out.push(TextItem::new(
                    "backlog-hint",
                    "ui",
                    hj,
                    he,
                    layout::BACKLOG_HINT.of(s),
                ));
                for (row, i) in self.backlog_rows() {
                    if let Some(Node::Say {
                        speaker, ja, en, ..
                    }) = STORY.get(i)
                    {
                        if let Some(sp) = speaker {
                            out.push(TextItem::new(
                                format!("backlog-speaker-{i:02}"),
                                "backlog_speaker",
                                sp.ja,
                                sp.en,
                                backlog_speaker_rect(row).of(s),
                            ));
                        }
                        let mut t = TextItem::new(
                            format!("backlog-{i:02}"),
                            "backlog",
                            &ruby::plain(ja),
                            en,
                            backlog_text_rect(row).of(s),
                        );
                        t.speaker = speaker.map(|sp| sp.ja.to_owned());
                        out.push(t);
                    }
                }
            }
            Overlay::Menu => {
                // The scene stays visible, dimmed, under the menu.
                let (tj, te) = story::MENU_TITLE;
                out.push(TextItem::new(
                    "menu-title",
                    "menu",
                    tj,
                    te,
                    layout::MENU_TITLE.of(s),
                ));
                for (i, (id, ja, en)) in story::MENU.iter().enumerate() {
                    out.push(TextItem::new(*id, "menu", ja, en, menu_item(i).of(s)));
                }
            }
            Overlay::None => {}
        }
        if let Some(((ja, en), _)) = self.toast {
            out.push(TextItem::new("toast", "ui", ja, en, layout::TOAST.of(s)));
        }
        out
    }

    /// The backlog rows on screen: (row, story index), oldest at the top.
    fn backlog_rows(&self) -> Vec<(usize, usize)> {
        let n = self.backlog.len();
        let end = n.saturating_sub(self.backlog_scroll);
        let start = end.saturating_sub(layout::BACKLOG_ROWS);
        self.backlog[start..end]
            .iter()
            .enumerate()
            .map(|(r, i)| (r, *i))
            .collect()
    }

    pub fn view(&self) -> Element<'_, Message> {
        let s = self.size;
        let ts = text_size(s);
        let mut layers: Vec<Element<'_, Message>> = Vec::new();
        let bg = match self.screen() {
            Screen::Title | Screen::End => None,
            _ => self.current_line().map(|l| l.3),
        };
        layers.extend(background(s, bg));
        let gold = Color::from_rgb(1.0, 0.86, 0.52);
        match self.screen() {
            Screen::Title | Screen::End => {
                for t in self.texts().iter().filter(|t| t.kind == "title") {
                    let big = t.id.ends_with("-sub");
                    let size = if big {
                        s.height * 0.06
                    } else {
                        s.height * 0.13
                    };
                    let color = if big { Color::WHITE } else { gold };
                    layers.extend(shadow_text(t.rect, &t.text, size, color, common::bold()));
                }
                // Ornaments: thin gold rules above and below the title.
                for y in [0.25, 0.48, 0.64] {
                    let w = if y == 0.48 { 0.30 } else { 0.46 };
                    layers.push(panel(
                        Area::new(0.5 - w / 2.0, y, w, 0.004).of(s),
                        linear(
                            0.0,
                            &[
                                (0.0, Color::from_rgba(1.0, 0.86, 0.52, 0.0)),
                                (0.5, Color::from_rgba(1.0, 0.86, 0.52, 0.9)),
                                (1.0, Color::from_rgba(1.0, 0.86, 0.52, 0.0)),
                            ],
                        ),
                        border(Color::TRANSPARENT, 0.0, 0.0),
                    ));
                }
            }
            Screen::Dialogue | Screen::Choice => {
                self.dialogue_layers(&mut layers, ts);
                if let Some(Node::Choice(opts)) = STORY.get(self.pc) {
                    let (hj, _) = story::CHOICE_HINT;
                    layers.push(chip(
                        layout::CHOICE_HINT.of(s),
                        hj,
                        ts * 0.7,
                        Color::WHITE,
                        Some(Background::Color(Color::from_rgba(0.0, 0.0, 0.0, 0.45))),
                        border(Color::TRANSPARENT, 0.0, ts),
                        common::regular(),
                    ));
                    for (k, (ja, _, _)) in opts.iter().enumerate() {
                        let sel = k == self.choice_sel;
                        let r = choice_rect(k, opts.len()).of(s);
                        layers.push(chip(
                            r,
                            ja,
                            ts * 0.95,
                            if sel {
                                Color::from_rgb(0.15, 0.10, 0.05)
                            } else {
                                Color::WHITE
                            },
                            Some(if sel {
                                linear(
                                    1.57,
                                    &[(0.0, gold), (1.0, Color::from_rgb(1.0, 0.95, 0.80))],
                                )
                            } else {
                                linear(
                                    1.57,
                                    &[
                                        (0.0, Color::from_rgba(0.12, 0.10, 0.30, 0.92)),
                                        (1.0, Color::from_rgba(0.22, 0.16, 0.42, 0.92)),
                                    ],
                                )
                            }),
                            border(gold, 2.0, r.height * 0.5),
                            common::regular(),
                        ));
                    }
                }
                if self.auto {
                    let (aj, _) = story::AUTO_ON;
                    layers.push(chip(
                        layout::AUTO_BADGE.of(s),
                        aj,
                        ts * 0.6,
                        Color::WHITE,
                        Some(Background::Color(Color::from_rgba(0.85, 0.30, 0.35, 0.9))),
                        border(Color::WHITE, 1.0, 6.0),
                        common::bold(),
                    ));
                }
            }
        }
        match self.overlay {
            Overlay::Backlog => self.backlog_layers(&mut layers, ts),
            Overlay::Menu => self.menu_layers(&mut layers, ts),
            Overlay::None => {}
        }
        if let Some(((ja, _), _)) = self.toast {
            layers.push(chip(
                layout::TOAST.of(s),
                ja,
                ts * 0.6,
                Color::WHITE,
                Some(Background::Color(Color::from_rgba(0.05, 0.25, 0.20, 0.92))),
                border(Color::from_rgb(0.5, 1.0, 0.8), 1.5, 8.0),
                common::regular(),
            ));
        }
        stack(layers).into()
    }

    fn dialogue_layers<'a>(&'a self, layers: &mut Vec<Element<'a, Message>>, ts: f32) {
        let s = self.size;
        let gold = Color::from_rgb(1.0, 0.86, 0.52);
        layers.push(panel(
            layout::BOX.of(s),
            linear(
                1.57,
                &[
                    (0.0, Color::from_rgba(0.06, 0.07, 0.18, 0.90)),
                    (1.0, Color::from_rgba(0.12, 0.10, 0.26, 0.94)),
                ],
            ),
            border(Color::from_rgba(1.0, 0.86, 0.52, 0.85), 2.5, ts * 0.45),
        ));
        if let Some((speaker, ja, _, _)) = self.current_line() {
            if let Some(sp) = speaker {
                layers.push(chip(
                    layout::PLATE.of(s),
                    sp.ja,
                    ts * 0.8,
                    Color::from_rgb(0.18, 0.10, 0.04),
                    Some(linear(
                        1.57,
                        &[(0.0, gold), (1.0, Color::from_rgb(0.95, 0.70, 0.40))],
                    )),
                    border(Color::WHITE, 2.0, ts * 0.3),
                    common::bold(),
                ));
            }
            let r = layout::TEXT.of(s);
            let (shown, _) = self.revealed();
            layers.push(place(
                r,
                ruby::view(ja, shown, ts, r.width, Color::WHITE, common::regular()),
            ));
            if self.line_complete() && self.screen() == Screen::Dialogue {
                // The "next" marker at the box's bottom-right.
                let m = Area::new(0.925, 0.835, 0.012, 0.02).of(s);
                layers.push(panel(
                    m,
                    Background::Color(gold),
                    border(gold, 0.0, m.width / 2.0),
                ));
            }
        }
        for (i, (id, ja, _)) in story::QUICK_MENU.iter().enumerate() {
            let on = (*id == "quick-auto" && self.auto) || (*id == "quick-skip" && self.skip);
            layers.push(chip(
                quick_rect(i).of(s),
                ja,
                ts * 0.5,
                if on {
                    gold
                } else {
                    Color::from_rgb(0.80, 0.82, 0.95)
                },
                None,
                border(Color::TRANSPARENT, 0.0, 0.0),
                common::bold(),
            ));
        }
    }

    fn backlog_layers<'a>(&'a self, layers: &mut Vec<Element<'a, Message>>, ts: f32) {
        let s = self.size;
        layers.push(panel(
            Area::new(0.0, 0.0, s.width, s.height),
            linear(
                1.57,
                &[
                    (0.0, Color::from_rgba(0.02, 0.03, 0.10, 0.94)),
                    (1.0, Color::from_rgba(0.08, 0.05, 0.18, 0.96)),
                ],
            ),
            border(Color::TRANSPARENT, 0.0, 0.0),
        ));
        let gold = Color::from_rgb(1.0, 0.86, 0.52);
        for t in self.texts() {
            let el = match t.kind {
                "backlog" => label(t.rect, &t.text, ts * 0.72, Color::WHITE, common::regular()),
                "backlog_speaker" => label(t.rect, &t.text, ts * 0.65, gold, common::bold()),
                _ if t.id == "backlog-title" => {
                    label(t.rect, &t.text, ts * 1.1, gold, common::bold())
                }
                _ if t.id == "backlog-hint" => label(
                    t.rect,
                    &t.text,
                    ts * 0.5,
                    Color::from_rgb(0.7, 0.72, 0.85),
                    common::regular(),
                ),
                _ => continue,
            };
            if t.kind == "backlog" {
                // A faint rule under each entry.
                let r = t.rect;
                layers.push(panel(
                    Area::new(s.width * 0.06, r.bottom() - 1.0, s.width * 0.88, 1.0),
                    Background::Color(Color::from_rgba(1.0, 1.0, 1.0, 0.12)),
                    border(Color::TRANSPARENT, 0.0, 0.0),
                ));
            }
            layers.push(el);
        }
    }

    fn menu_layers<'a>(&'a self, layers: &mut Vec<Element<'a, Message>>, ts: f32) {
        let s = self.size;
        let gold = Color::from_rgb(1.0, 0.86, 0.52);
        // Dim the whole scene.
        layers.push(panel(
            Area::new(0.0, 0.0, s.width, s.height),
            Background::Color(Color::from_rgba(0.0, 0.0, 0.0, 0.6)),
            border(Color::TRANSPARENT, 0.0, 0.0),
        ));
        layers.push(panel(
            layout::MENU_PANEL.of(s),
            linear(
                1.57,
                &[
                    (0.0, Color::from_rgba(0.10, 0.08, 0.22, 0.96)),
                    (1.0, Color::from_rgba(0.04, 0.04, 0.12, 0.96)),
                ],
            ),
            border(gold, 2.0, ts * 0.5),
        ));
        let (tj, _) = story::MENU_TITLE;
        layers.push(chip(
            layout::MENU_TITLE.of(s),
            tj,
            ts * 0.9,
            gold,
            None,
            border(Color::TRANSPARENT, 0.0, 0.0),
            common::bold(),
        ));
        for (i, (_, ja, _)) in story::MENU.iter().enumerate() {
            let sel = i == self.menu_sel;
            layers.push(chip(
                menu_item(i).of(s),
                ja,
                ts * 0.75,
                if sel {
                    Color::from_rgb(0.12, 0.08, 0.04)
                } else {
                    Color::WHITE
                },
                Some(if sel {
                    Background::Color(gold)
                } else {
                    Background::Color(Color::from_rgba(1.0, 1.0, 1.0, 0.08))
                }),
                border(Color::from_rgba(1.0, 0.86, 0.52, 0.6), 1.0, ts * 0.3),
                common::regular(),
            ));
        }
    }
}

/// Quick-menu label `i`, as fractions of the window.
pub fn quick_rect(i: usize) -> Area {
    let q = layout::QUICK;
    Area::new(q.x + layout::QUICK_STEP * i as f32, q.y, q.width, q.height)
}

/// Choice option `i` of `n`, as fractions of the window.
pub fn choice_rect(i: usize, n: usize) -> Area {
    let total = n as f32 * layout::CHOICE_H + (n.saturating_sub(1)) as f32 * layout::CHOICE_GAP;
    let y0 = layout::CHOICE_CENTER_Y - total / 2.0;
    Area::new(
        layout::CHOICE_X,
        y0 + i as f32 * (layout::CHOICE_H + layout::CHOICE_GAP),
        layout::CHOICE_W,
        layout::CHOICE_H,
    )
}

pub fn menu_item(i: usize) -> Area {
    let m = layout::MENU_ITEM;
    Area::new(m.x, m.y + layout::MENU_STEP * i as f32, m.width, m.height)
}

pub fn backlog_text_rect(row: usize) -> Area {
    Area::new(
        layout::BACKLOG_TEXT_X,
        layout::BACKLOG_TOP + layout::BACKLOG_ROW * row as f32,
        layout::BACKLOG_TEXT_W,
        layout::BACKLOG_ROW,
    )
}

pub fn backlog_speaker_rect(row: usize) -> Area {
    Area::new(
        layout::BACKLOG_SPEAKER_X,
        layout::BACKLOG_TOP + layout::BACKLOG_ROW * row as f32,
        layout::BACKLOG_SPEAKER_W,
        layout::BACKLOG_ROW,
    )
}

/// The scene behind the box: sky, sea and a lighthouse, by time of day.
fn background<'a>(s: Size, bg: Option<Bg>) -> Vec<Element<'a, Message>> {
    let rgb = Color::from_rgb;
    let rgba = Color::from_rgba;
    let none = border(Color::TRANSPARENT, 0.0, 0.0);
    match bg {
        None => backdrop(
            s,
            &[
                (0.0, rgb(0.05, 0.04, 0.16)),
                (0.6, rgb(0.16, 0.08, 0.30)),
                (1.0, rgb(0.03, 0.02, 0.08)),
            ],
            1.57,
            40,
            rgba(1.0, 0.86, 0.52, 0.35),
            11,
        ),
        Some(Bg::Dusk) => {
            let mut l = backdrop(
                s,
                &[
                    (0.0, rgb(0.98, 0.62, 0.40)),
                    (0.45, rgb(0.80, 0.40, 0.52)),
                    (1.0, rgb(0.30, 0.20, 0.45)),
                ],
                std::f32::consts::PI,
                14,
                rgba(1.0, 0.95, 0.85, 0.25),
                21,
            );
            let d = 0.22 * s.height;
            l.push(panel(
                Area::new(0.62 * s.width, 0.28 * s.height, d, d),
                Background::Color(rgba(1.0, 0.88, 0.55, 0.85)),
                border(rgba(1.0, 0.95, 0.8, 0.5), 3.0, d / 2.0),
            ));
            l.push(panel(
                Area::new(0.0, 0.50, 1.0, 0.50).of(s),
                linear(
                    std::f32::consts::PI,
                    &[(0.0, rgb(0.35, 0.30, 0.55)), (1.0, rgb(0.10, 0.12, 0.30))],
                ),
                none,
            ));
            for k in 0..6 {
                let y = 0.53 + 0.035 * k as f32;
                l.push(panel(
                    Area::new(0.15 + 0.07 * k as f32, y, 0.5 - 0.05 * k as f32, 0.006).of(s),
                    Background::Color(rgba(1.0, 0.85, 0.6, 0.25)),
                    none,
                ));
            }
            l
        }
        Some(Bg::Night) => {
            let mut l = backdrop(
                s,
                &[
                    (0.0, rgb(0.02, 0.03, 0.12)),
                    (0.6, rgb(0.06, 0.08, 0.26)),
                    (1.0, rgb(0.10, 0.12, 0.30)),
                ],
                std::f32::consts::PI,
                60,
                rgba(0.9, 0.95, 1.0, 0.5),
                31,
            );
            l.push(panel(
                Area::new(0.0, 0.55, 1.0, 0.45).of(s),
                linear(
                    std::f32::consts::PI,
                    &[(0.0, rgb(0.04, 0.08, 0.20)), (1.0, rgb(0.01, 0.02, 0.06))],
                ),
                none,
            ));
            // The lighthouse on the cape, and its beam.
            l.push(panel(
                Area::new(0.14, 0.22, 0.05, 0.36).of(s),
                Background::Color(rgb(0.85, 0.85, 0.90)),
                none,
            ));
            l.push(panel(
                Area::new(0.14, 0.34, 0.05, 0.05).of(s),
                Background::Color(rgb(0.75, 0.18, 0.20)),
                none,
            ));
            l.push(panel(
                Area::new(0.19, 0.205, 0.40, 0.05).of(s),
                linear(
                    0.0,
                    &[
                        (0.0, rgba(1.0, 0.95, 0.6, 0.55)),
                        (1.0, rgba(1.0, 0.95, 0.6, 0.0)),
                    ],
                ),
                none,
            ));
            let lamp = Area::new(0.145, 0.19, 0.04, 0.04).of(s);
            l.push(panel(
                lamp,
                Background::Color(rgb(1.0, 0.95, 0.6)),
                border(rgb(1.0, 1.0, 0.8), 2.0, lamp.width / 2.0),
            ));
            l
        }
        Some(Bg::Lamp) => {
            let mut l = backdrop(
                s,
                &[
                    (0.0, rgb(0.30, 0.17, 0.08)),
                    (0.5, rgb(0.20, 0.11, 0.06)),
                    (1.0, rgb(0.07, 0.04, 0.03)),
                ],
                2.4,
                24,
                rgba(1.0, 0.75, 0.35, 0.30),
                41,
            );
            // Wooden wall planks and a lamp's glow.
            for k in 0..8 {
                l.push(panel(
                    Area::new(0.125 * k as f32, 0.0, 0.003, 0.60).of(s),
                    Background::Color(rgba(0.0, 0.0, 0.0, 0.25)),
                    none,
                ));
            }
            let glow = Area::new(0.68, 0.10, 0.22, 0.22 * s.width / s.height.max(1.0)).of(s);
            let d = glow.width.min(s.height * 0.4);
            l.push(panel(
                Area::new(glow.x, glow.y, d, d),
                Background::Color(rgba(1.0, 0.80, 0.40, 0.35)),
                border(rgba(1.0, 0.9, 0.6, 0.4), 2.0, d / 2.0),
            ));
            l
        }
    }
}

/// Every text the novel can show, with its reference translation (the
/// `--truth` file): the script, speakers, choices, cards and UI labels.
pub fn truth() -> Vec<serde_json::Value> {
    let mut rows = Vec::new();
    let row = |id: String, kind: &str, text: &str, en: &str, speaker: Option<Speaker>| {
        serde_json::json!({
            "game": "novel", "id": id, "kind": kind, "text": text, "en": en,
            "speaker": speaker.map(|s| s.ja), "speaker_en": speaker.map(|s| s.en),
        })
    };
    let mut speakers: Vec<Speaker> = Vec::new();
    for (i, n) in STORY.iter().enumerate() {
        match n {
            Node::Title {
                ja,
                en,
                sub_ja,
                sub_en,
            } => {
                rows.push(row(format!("card-{i:02}"), "title", ja, en, None));
                rows.push(row(
                    format!("card-{i:02}-sub"),
                    "title",
                    sub_ja,
                    sub_en,
                    None,
                ));
            }
            Node::End { ja, en } => rows.push(row(format!("card-{i:02}"), "title", ja, en, None)),
            Node::Say {
                speaker, ja, en, ..
            } => {
                let mut r = row(
                    format!("line-{i:02}"),
                    "dialogue",
                    &ruby::plain(ja),
                    en,
                    *speaker,
                );
                if ja.contains('{') {
                    r["text_with_furigana"] = serde_json::json!(ruby::with_readings(ja));
                }
                rows.push(r);
                if let Some(sp) = speaker
                    && !speakers.contains(sp)
                {
                    speakers.push(*sp);
                }
            }
            Node::Choice(opts) => {
                for (k, (ja, en, _)) in opts.iter().enumerate() {
                    rows.push(row(format!("choice-{i:02}-{k}"), "choice", ja, en, None));
                }
            }
            Node::Label(_) | Node::Goto(_) => {}
        }
    }
    for sp in speakers {
        rows.push(row(
            format!("speaker:{}", sp.en),
            "speaker",
            sp.ja,
            sp.en,
            None,
        ));
    }
    let ui = story::QUICK_MENU
        .iter()
        .map(|(id, j, e)| (id.to_string(), "ui", *j, *e))
        .chain(
            story::MENU
                .iter()
                .map(|(id, j, e)| (id.to_string(), "menu", *j, *e)),
        )
        .chain(
            [
                ("menu-title", "menu", story::MENU_TITLE),
                ("backlog-title", "ui", story::BACKLOG_TITLE),
                ("backlog-hint", "ui", story::BACKLOG_HINT),
                ("choice-hint", "ui", story::CHOICE_HINT),
                ("auto-badge", "ui", story::AUTO_ON),
                ("toast-saved", "ui", story::TOAST_SAVED),
                ("toast-loaded", "ui", story::TOAST_LOADED),
                ("toast-no-save", "ui", story::TOAST_NO_SAVE),
            ]
            .into_iter()
            .map(|(id, k, (j, e))| (id.to_string(), k, j, e)),
        );
    for (id, kind, j, e) in ui {
        rows.push(row(id, kind, j, e, None));
    }
    rows
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn cfg() -> Config {
        Config {
            cps: 20.0,
            ..Config::default()
        }
    }

    #[test]
    fn title_card_then_typewriter_then_advance() {
        let mut n = Novel::new(cfg(), None);
        assert_eq!(n.screen(), Screen::Title);
        n.advance();
        assert_eq!(n.screen(), Screen::Dialogue);
        let (r, len) = n.revealed();
        assert_eq!(
            (r, len),
            (0, ruby::char_count("夕暮れの港町に、汽笛が長く響いた。"))
        );
        n.step(100.0); // 20 cps → 2 characters
        assert_eq!(n.revealed().0, 2);
        assert!(!n.line_complete());
        // A click mid-typing finishes the line instead of skipping it.
        n.advance();
        assert!(n.line_complete());
        assert_eq!(n.backlog().len(), 1);
        n.advance();
        assert_eq!(n.current_line().unwrap().0, Some(story::AKARI));
    }

    #[test]
    fn typing_completes_on_time() {
        let mut n = Novel::new(cfg(), None);
        n.advance();
        let len = n.revealed().1;
        // len characters at 20 cps take len * 50 ms.
        n.step(len as f64 * 50.0 - 10.0);
        assert!(!n.line_complete());
        n.step(20.0);
        assert!(n.line_complete());
    }

    #[test]
    fn choices_branch_and_merge() {
        for (pick, first) in [(0, "僕はそっと"), (1, "「届けよう"), (2, "「今日はもう")]
        {
            let mut n = Novel::new(Config { cps: 0.0, ..cfg() }, None);
            while n.screen() != Screen::Choice {
                n.advance();
            }
            // The last line stays in the box behind the menu.
            assert_eq!(n.current_line().unwrap().1, "「……どうする？」");
            n.choose(pick);
            assert!(
                ruby::plain(n.current_line().unwrap().1).starts_with(first),
                "pick {pick}"
            );
            while n.current_line().is_some_and(|l| l.3 == Bg::Dusk) {
                n.advance();
            }
            // Every branch reaches the cape.
            assert!(n.current_line().unwrap().1.contains("岬の"));
            assert_eq!(n.choices().len(), 1);
        }
    }

    #[test]
    fn backlog_lists_lines_and_scrolls() {
        let mut n = Novel::new(Config { cps: 0.0, ..cfg() }, None);
        for _ in 0..10 {
            n.advance();
        }
        n.choose(1);
        for _ in 0..6 {
            n.advance();
        }
        let shown = n.backlog().len();
        assert!(shown > layout::BACKLOG_ROWS, "{shown}");
        n.input(Input::Wheel(1.0));
        assert_eq!(n.overlay(), Overlay::Backlog);
        let rows: Vec<_> = n
            .texts()
            .into_iter()
            .filter(|t| t.kind == "backlog")
            .collect();
        assert_eq!(rows.len(), layout::BACKLOG_ROWS);
        // Newest at the bottom.
        let last = *n.backlog().last().unwrap();
        assert_eq!(rows.last().unwrap().id, format!("backlog-{last:02}"));
        n.input(Input::Key(Key::Up));
        let rows2: Vec<_> = n
            .texts()
            .into_iter()
            .filter(|t| t.kind == "backlog")
            .collect();
        assert_ne!(rows2.last().unwrap().id, rows.last().unwrap().id);
        // Advancing does nothing while the backlog is up.
        let pc = n.pc();
        n.advance();
        assert_eq!(n.pc(), pc);
        n.input(Input::Key(Key::Escape));
        assert_eq!(n.overlay(), Overlay::None);
    }

    #[test]
    fn menu_pauses_and_save_load_restore() {
        let mut n = Novel::new(cfg(), None);
        n.advance();
        n.input(Input::Key(Key::Escape));
        assert_eq!(n.overlay(), Overlay::Menu);
        let before = n.revealed().0;
        n.step(1000.0);
        assert_eq!(n.revealed().0, before, "typing waits under the menu");
        // Save (item 2) closes the menu.
        n.input(Input::Key(Key::Down));
        n.input(Input::Key(Key::Down));
        n.input(Input::Key(Key::Enter));
        assert_eq!(n.overlay(), Overlay::None);
        let saved = n.pc();
        n.advance();
        n.advance();
        n.advance();
        assert_ne!(n.pc(), saved);
        n.load();
        assert_eq!(n.pc(), saved);
        assert!(
            n.texts()
                .iter()
                .any(|t| t.id == "toast" && t.text == "ロードしました")
        );
    }

    #[test]
    fn autoplay_is_deterministic_whatever_the_tick_size() {
        let run = |dt: f64| {
            let mut n = Novel::new(
                Config {
                    autoplay: true,
                    tour: true,
                    quit_at_end: true,
                    seed: 5,
                    ..Config::default()
                },
                None,
            );
            let mut overlays = Vec::new();
            for _ in 0..200_000 {
                if n.wants_quit() {
                    break;
                }
                n.step(dt);
                if overlays.last() != Some(&n.overlay()) {
                    overlays.push(n.overlay());
                }
            }
            assert!(n.wants_quit(), "autoplay reaches the end");
            (n.backlog().to_vec(), n.choices().to_vec(), overlays)
        };
        let a = run(16.7);
        let b = run(5.0);
        assert_eq!(a, b);
        assert_eq!(
            a.2,
            [
                Overlay::None,
                Overlay::Backlog,
                Overlay::None,
                Overlay::Menu,
                Overlay::None
            ]
        );
        // Between 25 and 40 lines in a playthrough.
        assert!((25..=40).contains(&a.0.len()), "{}", a.0.len());
    }

    #[test]
    fn clicks_hit_choices_and_quick_menu() {
        let mut n =
            Novel::new(Config { cps: 0.0, ..cfg() }, None).with_size(Size::new(1000.0, 600.0));
        while n.screen() != Screen::Choice {
            n.advance();
        }
        let r = choice_rect(2, 3).of(Size::new(1000.0, 600.0));
        n.input(Input::Moved(Point::new(r.x + 5.0, r.y + 5.0)));
        n.input(Input::Click);
        assert_eq!(n.choices(), &[(10, 2)]);
        let q = quick_rect(0).of(Size::new(1000.0, 600.0));
        n.input(Input::Moved(Point::new(q.x + 2.0, q.y + 2.0)));
        n.input(Input::Click);
        assert!(n.auto());
    }

    #[test]
    fn truth_covers_every_line() {
        let t = truth();
        let lines = t.iter().filter(|r| r["kind"] == "dialogue").count();
        let says = STORY
            .iter()
            .filter(|n| matches!(n, Node::Say { .. }))
            .count();
        assert_eq!(lines, says);
        assert!(t.iter().all(|r| !r["en"].as_str().unwrap().is_empty()));
        assert!(t.iter().any(|r| r["text_with_furigana"].as_str()
            == Some("岬の灯台(とうだい)まで、海沿いの細い道を歩いた。")));
        // Ids are unique.
        let mut ids: Vec<_> = t
            .iter()
            .map(|r| r["id"].as_str().unwrap().to_owned())
            .collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), t.len());
    }
}
