//! The rhythm game: song select, four lanes of falling notes (D F J K),
//! lyrics changing on the beat, judgement words, Japanese counters and a
//! results screen. State, logic and view, shared by `iwr-rhythm` and the
//! headless tests; time comes in through [`Rhythm::step`].

use iced::widget::stack;
use iced::{Background, Color, Element, Point, Size, Subscription, Task};

use crate::common::{
    self, Area, Input, Key, Logger, Rng, TextItem, backdrop, border, chip, label, linear, panel,
    shadow_text, thousands,
};
use crate::songs::{DIFFICULTIES, SONGS, Song};

/// Layout, as fractions of the window.
pub mod layout {
    use crate::common::Area;
    pub const TITLE: Area = Area::new(0.03, 0.03, 0.36, 0.07);
    pub const DIFFICULTY: Area = Area::new(0.40, 0.035, 0.14, 0.06);
    pub const SCORE: Area = Area::new(0.60, 0.03, 0.37, 0.07);
    /// The four lanes together; each is a quarter of it.
    pub const LANES: Area = Area::new(0.32, 0.12, 0.36, 0.60);
    /// The judgement line (y) and the key labels under it.
    pub const JUDGE_Y: f32 = 0.66;
    pub const KEYS_Y: f32 = 0.675;
    pub const KEYS_H: f32 = 0.045;
    pub const COMBO: Area = Area::new(0.72, 0.30, 0.25, 0.10);
    pub const JUDGEMENT: Area = Area::new(0.32, 0.40, 0.36, 0.09);
    pub const LYRIC: Area = Area::new(0.08, 0.76, 0.84, 0.09);
    pub const NEXT_LYRIC: Area = Area::new(0.16, 0.86, 0.68, 0.06);
    pub const PROGRESS: Area = Area::new(0.03, 0.95, 0.94, 0.012);
    // Song select.
    pub const SELECT_TITLE: Area = Area::new(0.05, 0.04, 0.50, 0.08);
    pub const SELECT_HINT: Area = Area::new(0.05, 0.90, 0.90, 0.05);
    pub const CARD_X: f32 = 0.06;
    pub const CARD_W: f32 = 0.58;
    pub const CARD_Y: f32 = 0.16;
    pub const CARD_H: f32 = 0.20;
    pub const CARD_STEP: f32 = 0.235;
    pub const DIFF_X: f32 = 0.68;
    pub const DIFF_W: f32 = 0.27;
    pub const DIFF_Y: f32 = 0.24;
    pub const DIFF_H: f32 = 0.11;
    pub const DIFF_STEP: f32 = 0.15;
    pub const DIFF_HEAD: Area = Area::new(0.68, 0.15, 0.27, 0.06);
    // Results.
    pub const RESULT_TITLE: Area = Area::new(0.05, 0.04, 0.40, 0.09);
    pub const RESULT_SONG: Area = Area::new(0.05, 0.14, 0.60, 0.07);
    pub const STAT_LABEL_X: f32 = 0.10;
    pub const STAT_LABEL_W: f32 = 0.24;
    pub const STAT_VALUE_X: f32 = 0.36;
    pub const STAT_VALUE_W: f32 = 0.22;
    pub const STAT_Y: f32 = 0.25;
    pub const STAT_H: f32 = 0.07;
    pub const STAT_STEP: f32 = 0.085;
    pub const RANK_LABEL: Area = Area::new(0.66, 0.16, 0.28, 0.07);
    pub const RANK: Area = Area::new(0.66, 0.23, 0.28, 0.24);
    pub const CLEAR: Area = Area::new(0.62, 0.52, 0.36, 0.10);
    pub const RESULT_HINT: Area = Area::new(0.05, 0.90, 0.90, 0.05);
}

pub fn text_size(size: Size) -> f32 {
    (size.height * 0.045).min(size.width * 0.03).max(8.0)
}

/// Timing windows (ms either side of the note).
pub const PERFECT_MS: f64 = 45.0;
pub const GREAT_MS: f64 = 90.0;
pub const GOOD_MS: f64 = 135.0;
/// A note takes this long to fall from the top of its lane to the line.
pub const APPROACH_MS: f64 = 1600.0;
/// Silence before the song starts, so the first notes fall in.
pub const LEAD_MS: f64 = 2000.0;
/// How long a judgement word stays up.
pub const JUDGEMENT_MS: f64 = 500.0;
/// Autoplay: time on the song select and results screens.
pub const SELECT_HOLD_MS: f64 = 2500.0;
pub const RESULTS_HOLD_MS: f64 = 4000.0;

pub const KEYS: [char; 4] = ['d', 'f', 'j', 'k'];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Judgement {
    Perfect,
    Great,
    Good,
    Miss,
}

impl Judgement {
    pub const ALL: [Judgement; 4] = [Self::Perfect, Self::Great, Self::Good, Self::Miss];

    /// The judgement for a hit `dt` ms off the note (None: too far to count).
    pub fn of(dt: f64) -> Option<Self> {
        match dt.abs() {
            d if d <= PERFECT_MS => Some(Self::Perfect),
            d if d <= GREAT_MS => Some(Self::Great),
            d if d <= GOOD_MS => Some(Self::Good),
            _ => None,
        }
    }

    /// The word shown: (Japanese, English).
    pub fn word(self) -> (&'static str, &'static str) {
        match self {
            Self::Perfect => ("パーフェクト", "Perfect"),
            Self::Great => ("グレート", "Great"),
            Self::Good => ("グッド", "Good"),
            Self::Miss => ("ミス", "Miss"),
        }
    }

    pub fn base_score(self) -> u64 {
        match self {
            Self::Perfect => 1000,
            Self::Great => 700,
            Self::Good => 300,
            Self::Miss => 0,
        }
    }

    fn color(self) -> Color {
        match self {
            Self::Perfect => Color::from_rgb(0.45, 1.0, 0.95),
            Self::Great => Color::from_rgb(1.0, 0.85, 0.35),
            Self::Good => Color::from_rgb(0.6, 1.0, 0.5),
            Self::Miss => Color::from_rgb(0.75, 0.75, 0.80),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Note {
    /// When it reaches the line, ms from the song's start.
    pub t: f64,
    pub lane: usize,
    pub judged: Option<Judgement>,
    /// Autoplay's plan for it: hit this many ms off (None: let it pass).
    pub plan: Option<f64>,
}

/// The chart for `song` at `difficulty`, the same for the same seed.
pub fn chart(song: &Song, difficulty: usize, seed: u64) -> Vec<Note> {
    let mut rng = Rng::new(seed ^ ((song.bpm as u64) << 8) ^ difficulty as u64);
    let (step, density) = match difficulty {
        0 => (1.0, 0.55),
        1 => (1.0, 0.85),
        _ => (0.5, 0.75),
    };
    let beat = song.beat_ms();
    let end = song.intro_ms() + song.lines.len() as f64 * song.line_ms();
    let mut notes = Vec::new();
    let mut b = 4.0;
    let mut last_lane = 9;
    while b * beat < end {
        if rng.unit() < density {
            let mut lane = rng.below(4);
            if lane == last_lane && rng.unit() < 0.5 {
                lane = (lane + 1 + rng.below(3)) % 4;
            }
            last_lane = lane;
            notes.push(note(b * beat, lane));
            if difficulty == 2 && rng.unit() < 0.12 {
                notes.push(note(b * beat, (lane + 2) % 4));
            }
        }
        b += step;
    }
    // Autoplay's plan: mostly perfect, some great, good and missed notes.
    let mut plan =
        Rng::new(seed.wrapping_mul(31) ^ 0xA5A5 ^ ((song.bpm as u64) << 4) ^ difficulty as u64);
    for n in &mut notes {
        let roll = plan.unit();
        let sign = if plan.unit() < 0.5 { -1.0 } else { 1.0 };
        let within = |lo: f64, hi: f64, r: &mut Rng| lo + (hi - lo) * r.unit();
        n.plan = if roll < 0.85 {
            Some(sign * within(0.0, 30.0, &mut plan))
        } else if roll < 0.94 {
            Some(sign * within(55.0, 80.0, &mut plan))
        } else if roll < 0.98 {
            Some(sign * within(100.0, 125.0, &mut plan))
        } else {
            None
        };
    }
    notes
}

fn note(t: f64, lane: usize) -> Note {
    Note {
        t,
        lane,
        judged: None,
        plan: None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Select,
    Play,
    Results,
}

#[derive(Debug, Clone)]
pub struct Config {
    pub autoplay: bool,
    pub speed: f64,
    pub seed: u64,
    pub song: usize,
    pub difficulty: usize,
    /// Autoplay quits after playing every song once.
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
            song: 0,
            difficulty: 1,
            quit_at_end: false,
            hold_ms: 0.0,
        }
    }
}

/// Counts for the results screen.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Stats {
    pub counts: [u32; 4],
    pub score: u64,
    pub combo: u32,
    pub max_combo: u32,
}

impl Stats {
    pub fn notes(&self) -> u32 {
        self.counts.iter().sum()
    }

    /// Weighted hit rate, 0..=100 (perfect 1, great 0.7, good 0.3).
    pub fn accuracy(&self) -> f64 {
        let n = self.notes().max(1) as f64;
        let c = self.counts.map(f64::from);
        100.0 * (c[0] + 0.7 * c[1] + 0.3 * c[2]) / n
    }

    pub fn rank(&self) -> &'static str {
        match self.accuracy() {
            a if a >= 95.0 => "S",
            a if a >= 85.0 => "A",
            a if a >= 70.0 => "B",
            _ => "C",
        }
    }

    pub fn record(&mut self, j: Judgement) {
        self.counts[j as usize] += 1;
        if j == Judgement::Miss {
            self.combo = 0;
        } else {
            self.combo += 1;
            self.max_combo = self.max_combo.max(self.combo);
        }
        self.score += j.base_score() * (200 + u64::from(self.combo.min(100))) / 200;
    }
}

#[derive(Debug, Clone)]
pub enum Message {
    Input(Input),
    Tick,
}

pub struct Rhythm {
    cfg: Config,
    size: Size,
    cursor: Point,
    log: Logger,
    screen: Screen,
    sel_song: usize,
    sel_diff: usize,
    notes: Vec<Note>,
    /// Game time in the song (negative during the lead-in).
    song_ms: f64,
    /// Time on the select or results screen.
    idle_ms: f64,
    stats: Stats,
    last_judgement: Option<(Judgement, f64)>,
    pressed: [bool; 4],
    played: usize,
    last_tick: Option<std::time::Instant>,
    held: f64,
    quit: bool,
}

impl Rhythm {
    pub fn new(cfg: Config, log: Option<std::fs::File>) -> Self {
        let (s, d) = (cfg.song % SONGS.len(), cfg.difficulty.min(2));
        Self {
            cfg,
            size: Size::new(1280.0, 800.0),
            cursor: Point::ORIGIN,
            log: Logger::new(log),
            screen: Screen::Select,
            sel_song: s,
            sel_diff: d,
            notes: Vec::new(),
            song_ms: 0.0,
            idle_ms: 0.0,
            stats: Stats::default(),
            last_judgement: None,
            pressed: [false; 4],
            played: 0,
            last_tick: None,
            held: 0.0,
            quit: false,
        }
    }

    pub fn with_size(mut self, size: Size) -> Self {
        self.size = size;
        self
    }

    pub fn screen(&self) -> Screen {
        self.screen
    }

    pub fn stats(&self) -> &Stats {
        &self.stats
    }

    pub fn notes(&self) -> &[Note] {
        &self.notes
    }

    pub fn song(&self) -> &'static Song {
        &SONGS[self.sel_song]
    }

    pub fn song_ms(&self) -> f64 {
        self.song_ms
    }

    pub fn selection(&self) -> (usize, usize) {
        (self.sel_song, self.sel_diff)
    }

    pub fn wants_quit(&self) -> bool {
        self.quit
    }

    /// The lyric sung now and the next one (indices into the song's lines).
    pub fn lyric(&self) -> (Option<usize>, Option<usize>) {
        let s = self.song();
        match s.line_at(self.song_ms.max(0.0)) {
            Some(i) => (Some(i), (i + 1 < s.lines.len()).then_some(i + 1)),
            None if self.song_ms < s.intro_ms() => (None, Some(0)),
            None => (None, None),
        }
    }

    /// Start the selected song.
    pub fn start(&mut self) {
        self.notes = chart(self.song(), self.sel_diff, self.cfg.seed);
        self.song_ms = -LEAD_MS;
        self.stats = Stats::default();
        self.last_judgement = None;
        self.screen = Screen::Play;
        let s = self.song();
        self.log.event(serde_json::json!({
            "event": "song_start", "song": s.id, "title": s.title, "difficulty": DIFFICULTIES[self.sel_diff].1,
            "notes": self.notes.len(), "length_ms": s.length_ms(),
        }));
    }

    fn finish(&mut self) {
        self.screen = Screen::Results;
        self.idle_ms = 0.0;
        self.played += 1;
        let st = &self.stats;
        let v = serde_json::json!({
            "event": "results", "song": self.song().id, "counts": st.counts, "score": st.score,
            "max_combo": st.max_combo, "accuracy": st.accuracy(), "rank": st.rank(),
        });
        self.log.event(v);
    }

    fn back_to_select(&mut self) {
        self.screen = Screen::Select;
        self.idle_ms = 0.0;
        self.pressed = [false; 4];
    }

    /// A hit in `lane` at song time `t`: judges the closest open note in
    /// reach. Returns the judgement, or None if nothing was in reach.
    pub fn hit_at(&mut self, lane: usize, t: f64) -> Option<Judgement> {
        let i = self
            .notes
            .iter()
            .enumerate()
            .filter(|(_, n)| n.lane == lane && n.judged.is_none() && (t - n.t).abs() <= GOOD_MS)
            .min_by(|a, b| (t - a.1.t).abs().total_cmp(&(t - b.1.t).abs()))
            .map(|(i, _)| i)?;
        let dt = t - self.notes[i].t;
        let j = Judgement::of(dt)?;
        self.judge(i, j, Some(dt));
        Some(j)
    }

    fn judge(&mut self, i: usize, j: Judgement, dt: Option<f64>) {
        self.notes[i].judged = Some(j);
        self.stats.record(j);
        self.last_judgement = Some((j, self.song_ms));
        let st = &self.stats;
        let v = serde_json::json!({
            "event": "judgement", "lane": self.notes[i].lane, "judgement": j.word().1, "dt_ms": dt,
            "combo": st.combo, "score": st.score,
        });
        self.log.event(v);
    }

    /// Advance game time by `ms` (already multiplied by the speed).
    pub fn step(&mut self, ms: f64) {
        if self.cfg.autoplay && self.held < self.cfg.hold_ms {
            self.held += ms;
            return;
        }
        match self.screen {
            Screen::Select => {
                self.idle_ms += ms;
                if self.cfg.autoplay && self.idle_ms >= SELECT_HOLD_MS {
                    self.start();
                }
            }
            Screen::Results => {
                self.idle_ms += ms;
                if self.cfg.autoplay && self.idle_ms >= RESULTS_HOLD_MS {
                    if self.cfg.quit_at_end && self.played >= SONGS.len() {
                        self.quit = true;
                    } else {
                        self.sel_song = (self.sel_song + 1) % SONGS.len();
                        self.back_to_select();
                    }
                }
            }
            Screen::Play => {
                self.song_ms += ms;
                let now = self.song_ms;
                if self.cfg.autoplay {
                    // Hit each planned note at its planned offset, in time order,
                    // so the result does not depend on the tick size.
                    let mut due: Vec<(f64, usize)> = self
                        .notes
                        .iter()
                        .enumerate()
                        .filter_map(|(i, n)| match (n.judged, n.plan) {
                            (None, Some(off)) if n.t + off <= now => Some((n.t + off, i)),
                            _ => None,
                        })
                        .collect();
                    due.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
                    for (at, i) in due {
                        // Misses of earlier notes come first.
                        self.expire(at);
                        if self.notes[i].judged.is_none() {
                            let dt = at - self.notes[i].t;
                            if let Some(j) = Judgement::of(dt) {
                                self.judge(i, j, Some(dt));
                            }
                        }
                    }
                }
                self.expire(now);
                if let Some((_, at)) = self.last_judgement
                    && now - at > JUDGEMENT_MS
                {
                    self.last_judgement = None;
                }
                if now >= self.song().length_ms() {
                    self.finish();
                }
            }
        }
    }

    /// Notes more than [`GOOD_MS`] past the line at `now` are misses, oldest first.
    fn expire(&mut self, now: f64) {
        let mut late: Vec<usize> = (0..self.notes.len())
            .filter(|&i| self.notes[i].judged.is_none() && now - self.notes[i].t > GOOD_MS)
            .collect();
        late.sort_by(|a, b| self.notes[*a].t.total_cmp(&self.notes[*b].t).then(a.cmp(b)));
        for i in late {
            self.judge(i, Judgement::Miss, None);
        }
    }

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
            Input::Wheel(_) => {}
            Input::RightClick => {
                self.log
                    .event(serde_json::json!({"event": "input", "kind": "right_click"}));
                if self.screen == Screen::Play {
                    self.back_to_select();
                }
            }
            Input::Click => {
                let p = self.cursor;
                self.log.event(
                    serde_json::json!({"event": "input", "kind": "click", "x": p.x, "y": p.y}),
                );
                self.click(p);
            }
            Input::KeyUp(k) => {
                if let Key::Char(c) = k
                    && let Some(l) = KEYS.iter().position(|x| *x == c)
                {
                    self.pressed[l] = false;
                }
            }
            Input::Key(k) => {
                self.log
                    .event(serde_json::json!({"event": "input", "kind": "key", "key": k.name()}));
                self.key(k);
            }
        }
    }

    /// Song time now, between ticks (the binary's key presses use it).
    fn now_ms(&self) -> f64 {
        let since = self
            .last_tick
            .map_or(0.0, |t| t.elapsed().as_secs_f64() * 1000.0)
            .min(100.0);
        self.song_ms + since * self.cfg.speed
    }

    fn press(&mut self, lane: usize) {
        self.pressed[lane] = true;
        let t = self.now_ms();
        self.hit_at(lane, t);
    }

    fn key(&mut self, k: Key) {
        match self.screen {
            Screen::Select => match k {
                Key::Up => self.sel_song = (self.sel_song + SONGS.len() - 1) % SONGS.len(),
                Key::Down => self.sel_song = (self.sel_song + 1) % SONGS.len(),
                Key::Left => self.sel_diff = self.sel_diff.saturating_sub(1),
                Key::Right => self.sel_diff = (self.sel_diff + 1).min(2),
                Key::Enter | Key::Space => self.start(),
                Key::Escape => self.quit = true,
                _ => {}
            },
            Screen::Play => match k {
                Key::Char(c) => {
                    if let Some(l) = KEYS.iter().position(|x| *x == c) {
                        self.press(l);
                    }
                }
                Key::Escape => self.back_to_select(),
                _ => {}
            },
            Screen::Results => {
                if matches!(k, Key::Enter | Key::Space | Key::Escape) {
                    self.back_to_select();
                }
            }
        }
    }

    fn click(&mut self, p: Point) {
        let s = self.size;
        match self.screen {
            Screen::Select => {
                if let Some(i) = (0..SONGS.len()).find(|&i| card_rect(i).of(s).contains(p)) {
                    if self.sel_song == i {
                        self.start();
                    } else {
                        self.sel_song = i;
                    }
                } else if let Some(d) = (0..3).find(|&d| diff_rect(d).of(s).contains(p)) {
                    self.sel_diff = d;
                }
            }
            Screen::Play => {
                let l = layout::LANES.of(s);
                if l.contains(p) {
                    let lane = (((p.x - l.x) / (l.width / 4.0)) as usize).min(3);
                    self.press(lane);
                    self.pressed[lane] = false;
                }
            }
            Screen::Results => self.back_to_select(),
        }
    }

    pub fn update(&mut self, m: Message) -> Task<Message> {
        match m {
            Message::Input(i) => self.input(i),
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

    pub fn sync_log(&mut self) {
        if !self.log.enabled() {
            return;
        }
        let name = match self.screen {
            Screen::Select => "song_select",
            Screen::Play => "play",
            Screen::Results => "results",
        };
        let t = self.texts();
        self.log.sync(name, t);
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let input = common::input_events().map(Message::Input);
        if self.screen == Screen::Play || self.cfg.autoplay {
            Subscription::batch([
                input,
                Subscription::run_with(60u32, common::ticks).map(|()| Message::Tick),
            ])
        } else {
            input
        }
    }

    /// Every text on screen with its rect in window-logical pixels.
    pub fn texts(&self) -> Vec<TextItem> {
        let s = self.size;
        let mut out = Vec::new();
        let song = self.song();
        match self.screen {
            Screen::Select => {
                out.push(TextItem::new(
                    "select-title",
                    "ui",
                    SELECT_TITLE.0,
                    SELECT_TITLE.1,
                    layout::SELECT_TITLE.of(s),
                ));
                out.push(TextItem::new(
                    "select-hint",
                    "ui",
                    SELECT_HINT.0,
                    SELECT_HINT.1,
                    layout::SELECT_HINT.of(s),
                ));
                out.push(TextItem::new(
                    "diff-head",
                    "ui",
                    DIFF_HEAD.0,
                    DIFF_HEAD.1,
                    layout::DIFF_HEAD.of(s),
                ));
                for (i, sg) in SONGS.iter().enumerate() {
                    let c = card_rect(i);
                    out.push(TextItem::new(
                        format!("song-{}", sg.id),
                        "song_title",
                        sg.title,
                        sg.title_en,
                        card_title(c).of(s),
                    ));
                    out.push(TextItem::new(
                        format!("artist-{}", sg.id),
                        "ui",
                        &format!("{}{}", ARTIST.0, sg.artist),
                        &format!("{}{}", ARTIST.1, sg.artist_en),
                        card_artist(c).of(s),
                    ));
                    out.push(TextItem::new(
                        format!("bpm-{}", sg.id),
                        "ui",
                        &format!("BPM {}", sg.bpm),
                        &format!("BPM {}", sg.bpm),
                        card_bpm(c).of(s),
                    ));
                }
                for (d, (ja, en)) in DIFFICULTIES.iter().enumerate() {
                    let lv = song.levels[d];
                    out.push(TextItem::new(
                        format!("diff-{d}"),
                        "menu",
                        &format!("{ja}　Lv.{lv}"),
                        &format!("{en} Lv.{lv}"),
                        diff_rect(d).of(s),
                    ));
                }
            }
            Screen::Play => {
                out.push(TextItem::new(
                    format!("title-{}", song.id),
                    "song_title",
                    song.title,
                    song.title_en,
                    layout::TITLE.of(s),
                ));
                let (dj, de) = DIFFICULTIES[self.sel_diff];
                out.push(TextItem::new(
                    "difficulty",
                    "ui",
                    dj,
                    de,
                    layout::DIFFICULTY.of(s),
                ));
                out.push(TextItem::new(
                    "score",
                    "counter",
                    &format!("{}　{}", SCORE.0, thousands(self.stats.score)),
                    &format!("{} {}", SCORE.1, thousands(self.stats.score)),
                    layout::SCORE.of(s),
                ));
                if self.stats.combo >= 2 {
                    out.push(TextItem::new(
                        "combo",
                        "counter",
                        &format!("{}　{}", COMBO.0, self.stats.combo),
                        &format!("{} {}", COMBO.1, self.stats.combo),
                        layout::COMBO.of(s),
                    ));
                }
                if let Some((j, _)) = self.last_judgement {
                    let (ja, en) = j.word();
                    out.push(TextItem::new(
                        "judgement",
                        "judgement",
                        ja,
                        en,
                        layout::JUDGEMENT.of(s),
                    ));
                }
                let (cur, next) = self.lyric();
                if let Some(i) = cur {
                    let (ja, en) = song.lines[i];
                    out.push(TextItem::new(
                        format!("lyric-{}-{i:02}", song.id),
                        "lyric",
                        ja,
                        en,
                        layout::LYRIC.of(s),
                    ));
                }
                if let Some(i) = next {
                    let (ja, en) = song.lines[i];
                    out.push(TextItem::new(
                        format!("next-{}-{i:02}", song.id),
                        "lyric_next",
                        ja,
                        en,
                        layout::NEXT_LYRIC.of(s),
                    ));
                }
                for (l, k) in KEYS.iter().enumerate() {
                    let t = k.to_ascii_uppercase().to_string();
                    out.push(TextItem::new(
                        format!("key-{k}"),
                        "ui",
                        &t,
                        &t,
                        key_rect(l).of(s),
                    ));
                }
            }
            Screen::Results => {
                let st = &self.stats;
                out.push(TextItem::new(
                    "result-title",
                    "ui",
                    RESULT_TITLE.0,
                    RESULT_TITLE.1,
                    layout::RESULT_TITLE.of(s),
                ));
                out.push(TextItem::new(
                    format!("result-song-{}", song.id),
                    "song_title",
                    song.title,
                    song.title_en,
                    layout::RESULT_SONG.of(s),
                ));
                let rows = result_rows(st);
                for (k, (ja, en, value)) in rows.iter().enumerate() {
                    out.push(TextItem::new(
                        format!("stat-{k}"),
                        "stat_label",
                        ja,
                        en,
                        stat_label_rect(k).of(s),
                    ));
                    out.push(TextItem::new(
                        format!("stat-{k}-value"),
                        "stat_value",
                        value,
                        value,
                        stat_value_rect(k).of(s),
                    ));
                }
                out.push(TextItem::new(
                    "rank-label",
                    "stat_label",
                    RANK.0,
                    RANK.1,
                    layout::RANK_LABEL.of(s),
                ));
                out.push(TextItem::new(
                    "rank",
                    "stat_value",
                    st.rank(),
                    st.rank(),
                    layout::RANK.of(s),
                ));
                let (cj, ce) = if st.accuracy() >= 70.0 { CLEAR } else { FAILED };
                out.push(TextItem::new("clear", "ui", cj, ce, layout::CLEAR.of(s)));
                out.push(TextItem::new(
                    "result-hint",
                    "ui",
                    RESULT_HINT.0,
                    RESULT_HINT.1,
                    layout::RESULT_HINT.of(s),
                ));
            }
        }
        out
    }

    pub fn view(&self) -> Element<'_, Message> {
        let s = self.size;
        let ts = text_size(s);
        let rgb = Color::from_rgb;
        let rgba = Color::from_rgba;
        let mut layers: Vec<Element<'_, Message>> = backdrop(
            s,
            &[
                (0.0, rgb(0.10, 0.02, 0.22)),
                (0.5, rgb(0.30, 0.06, 0.40)),
                (1.0, rgb(0.02, 0.10, 0.28)),
            ],
            2.0,
            36,
            rgba(0.95, 0.55, 1.0, 0.30),
            7 + self.sel_song as u64,
        );
        let none = border(Color::TRANSPARENT, 0.0, 0.0);
        let pink = rgb(1.0, 0.45, 0.75);
        let cyan = rgb(0.45, 1.0, 0.95);
        let texts = self.texts();
        let find = |id: &str| texts.iter().find(|t| t.id == id);
        match self.screen {
            Screen::Select => {
                if let Some(t) = find("select-title") {
                    layers.extend(shadow_text(
                        t.rect,
                        &t.text,
                        ts * 1.3,
                        Color::WHITE,
                        common::bold(),
                    ));
                }
                for i in 0..SONGS.len() {
                    let sel = i == self.sel_song;
                    let c = card_rect(i).of(s);
                    layers.push(panel(
                        c,
                        if sel {
                            linear(
                                0.0,
                                &[
                                    (0.0, rgba(0.95, 0.35, 0.65, 0.92)),
                                    (1.0, rgba(0.45, 0.20, 0.75, 0.92)),
                                ],
                            )
                        } else {
                            Background::Color(rgba(0.05, 0.03, 0.15, 0.75))
                        },
                        border(
                            if sel {
                                Color::WHITE
                            } else {
                                rgba(1.0, 1.0, 1.0, 0.3)
                            },
                            2.0,
                            c.height * 0.2,
                        ),
                    ));
                }
                for t in &texts {
                    let el = match t.kind {
                        "song_title" => {
                            label(t.rect, &t.text, ts * 1.05, Color::WHITE, common::bold())
                        }
                        "ui" if t.id.starts_with("artist-") || t.id.starts_with("bpm-") => label(
                            t.rect,
                            &t.text,
                            ts * 0.6,
                            rgb(0.92, 0.88, 1.0),
                            common::regular(),
                        ),
                        "ui" if t.id == "select-hint" => label(
                            t.rect,
                            &t.text,
                            ts * 0.55,
                            rgb(0.85, 0.85, 0.95),
                            common::regular(),
                        ),
                        "ui" if t.id == "diff-head" => {
                            label(t.rect, &t.text, ts * 0.65, cyan, common::bold())
                        }
                        _ => continue,
                    };
                    layers.push(el);
                }
                for d in 0..3 {
                    let Some(t) = find(&format!("diff-{d}")) else {
                        continue;
                    };
                    let sel = d == self.sel_diff;
                    let fills = [
                        rgb(0.25, 0.70, 0.45),
                        rgb(0.95, 0.65, 0.20),
                        rgb(0.85, 0.20, 0.35),
                    ];
                    layers.push(chip(
                        t.rect,
                        &t.text,
                        ts * 0.75,
                        Color::WHITE,
                        Some(Background::Color(if sel {
                            fills[d]
                        } else {
                            Color {
                                a: 0.35,
                                ..fills[d]
                            }
                        })),
                        border(
                            if sel {
                                Color::WHITE
                            } else {
                                rgba(1.0, 1.0, 1.0, 0.3)
                            },
                            2.0,
                            t.rect.height * 0.3,
                        ),
                        common::bold(),
                    ));
                }
            }
            Screen::Play => {
                // Lanes, the judgement line and the falling notes.
                let l = layout::LANES.of(s);
                let lw = l.width / 4.0;
                for lane in 0..4 {
                    let x = l.x + lw * lane as f32;
                    let lit = self.pressed[lane];
                    layers.push(panel(
                        Area::new(x, l.y, lw, l.height),
                        linear(
                            std::f32::consts::PI,
                            &[
                                (0.0, rgba(0.0, 0.0, 0.0, 0.15)),
                                (
                                    1.0,
                                    if lit {
                                        rgba(1.0, 0.6, 0.9, 0.45)
                                    } else {
                                        rgba(0.05, 0.02, 0.12, 0.7)
                                    },
                                ),
                            ],
                        ),
                        border(rgba(1.0, 1.0, 1.0, 0.22), 1.0, 0.0),
                    ));
                }
                let jy = layout::JUDGE_Y * s.height;
                layers.push(panel(
                    Area::new(l.x - 6.0, jy - 3.0, l.width + 12.0, 6.0),
                    Background::Color(rgb(1.0, 0.95, 1.0)),
                    border(pink, 2.0, 3.0),
                ));
                let nh = (s.height * 0.022).max(4.0);
                for n in &self.notes {
                    if n.judged.is_some() {
                        continue;
                    }
                    let ahead = n.t - self.song_ms;
                    if !(-GOOD_MS..=APPROACH_MS).contains(&ahead) {
                        continue;
                    }
                    let y = jy - (ahead / APPROACH_MS) as f32 * (jy - l.y);
                    let x = l.x + lw * n.lane as f32 + lw * 0.08;
                    let c = if n.lane == 0 || n.lane == 3 {
                        cyan
                    } else {
                        pink
                    };
                    layers.push(panel(
                        Area::new(x, y - nh / 2.0, lw * 0.84, nh),
                        linear(1.57, &[(0.0, Color::WHITE), (1.0, c)]),
                        border(Color::WHITE, 1.5, nh / 2.0),
                    ));
                }
                for t in &texts {
                    let el: Vec<Element<'_, Message>> = match t.kind {
                        "song_title" => vec![chip(
                            t.rect,
                            &t.text,
                            ts * 0.8,
                            Color::WHITE,
                            Some(linear(
                                0.0,
                                &[(0.0, rgb(0.78, 0.12, 0.52)), (1.0, rgb(0.45, 0.10, 0.60))],
                            )),
                            border(Color::WHITE, 1.5, t.rect.height * 0.5),
                            common::bold(),
                        )],
                        "ui" if t.id == "difficulty" => vec![chip(
                            t.rect,
                            &t.text,
                            ts * 0.55,
                            Color::WHITE,
                            Some(Background::Color(rgba(0.0, 0.0, 0.0, 0.4))),
                            border(cyan, 1.5, t.rect.height * 0.5),
                            common::regular(),
                        )],
                        "counter" if t.id == "score" => shadow_text(
                            t.rect,
                            &t.text,
                            ts * 0.85,
                            rgb(1.0, 0.92, 0.35),
                            common::bold(),
                        ),
                        "counter" => {
                            shadow_text(t.rect, &t.text, ts * 1.05, Color::WHITE, common::bold())
                        }
                        "judgement" => {
                            let j = self.last_judgement.map_or(Judgement::Miss, |j| j.0);
                            vec![chip(
                                t.rect,
                                &t.text,
                                ts * 1.25,
                                j.color(),
                                Some(Background::Color(rgba(0.02, 0.0, 0.08, 0.55))),
                                none,
                                common::bold(),
                            )]
                        }
                        "lyric" => vec![chip(
                            t.rect,
                            &t.text,
                            ts * 1.1,
                            Color::WHITE,
                            Some(Background::Color(rgba(0.06, 0.04, 0.12, 0.85))),
                            border(rgba(1.0, 0.45, 0.75, 0.8), 2.0, 10.0),
                            common::bold(),
                        )],
                        "lyric_next" => vec![chip(
                            t.rect,
                            &t.text,
                            ts * 0.72,
                            rgb(0.80, 0.78, 0.95),
                            Some(Background::Color(rgba(0.06, 0.04, 0.12, 0.70))),
                            border(Color::TRANSPARENT, 0.0, 8.0),
                            common::regular(),
                        )],
                        "ui" if t.id.starts_with("key-") => vec![chip(
                            t.rect,
                            &t.text,
                            ts * 0.6,
                            Color::WHITE,
                            Some(Background::Color(rgba(1.0, 1.0, 1.0, 0.12))),
                            border(rgba(1.0, 1.0, 1.0, 0.5), 1.5, t.rect.height * 0.5),
                            common::bold(),
                        )],
                        _ => continue,
                    };
                    layers.extend(el);
                }
                let p = layout::PROGRESS.of(s);
                let frac = (self.song_ms / self.song().length_ms()).clamp(0.0, 1.0) as f32;
                layers.push(panel(
                    p,
                    Background::Color(rgba(1.0, 1.0, 1.0, 0.15)),
                    border(Color::TRANSPARENT, 0.0, p.height),
                ));
                layers.push(panel(
                    Area::new(p.x, p.y, p.width * frac, p.height),
                    linear(0.0, &[(0.0, cyan), (1.0, pink)]),
                    border(Color::TRANSPARENT, 0.0, p.height),
                ));
            }
            Screen::Results => {
                layers.push(panel(
                    Area::new(0.04, 0.22, 0.56, 0.64).of(s),
                    Background::Color(rgba(0.03, 0.02, 0.10, 0.75)),
                    border(rgba(1.0, 1.0, 1.0, 0.3), 1.5, 14.0),
                ));
                for t in &texts {
                    let el: Vec<Element<'_, Message>> = match (t.kind, t.id.as_str()) {
                        (_, "result-title") => {
                            shadow_text(t.rect, &t.text, ts * 1.4, Color::WHITE, common::bold())
                        }
                        ("song_title", _) => {
                            vec![label(t.rect, &t.text, ts * 0.9, cyan, common::bold())]
                        }
                        ("stat_label", "rank-label") => vec![chip(
                            t.rect,
                            &t.text,
                            ts * 0.8,
                            rgb(0.9, 0.9, 1.0),
                            None,
                            none,
                            common::bold(),
                        )],
                        ("stat_value", "rank") => shadow_text(
                            t.rect,
                            &t.text,
                            s.height * 0.20,
                            rgb(1.0, 0.85, 0.30),
                            common::bold(),
                        ),
                        ("stat_label", _) => vec![label(
                            t.rect,
                            &t.text,
                            ts * 0.75,
                            rgb(0.9, 0.9, 1.0),
                            common::regular(),
                        )],
                        ("stat_value", _) => vec![label(
                            t.rect,
                            &t.text,
                            ts * 0.85,
                            Color::WHITE,
                            common::bold(),
                        )],
                        (_, "clear") => vec![chip(
                            t.rect,
                            &t.text,
                            ts * 1.1,
                            Color::WHITE,
                            Some(linear(0.0, &[(0.0, pink), (1.0, rgb(0.55, 0.25, 0.95))])),
                            border(Color::WHITE, 2.0, t.rect.height * 0.5),
                            common::bold(),
                        )],
                        (_, "result-hint") => vec![label(
                            t.rect,
                            &t.text,
                            ts * 0.55,
                            rgb(0.85, 0.85, 0.95),
                            common::regular(),
                        )],
                        _ => continue,
                    };
                    layers.extend(el);
                }
            }
        }
        stack(layers).into()
    }
}

pub const SELECT_TITLE: (&str, &str) = ("楽曲選択", "Song Select");
pub const SELECT_HINT: (&str, &str) = (
    "↑↓：曲を選ぶ　←→：難易度　Enter：スタート",
    "Up/Down: choose a song   Left/Right: difficulty   Enter: start",
);
pub const DIFF_HEAD: (&str, &str) = ("難易度", "Difficulty");
pub const ARTIST: (&str, &str) = ("うた：", "Vocals: ");
pub const SCORE: (&str, &str) = ("スコア", "Score");
pub const COMBO: (&str, &str) = ("コンボ", "Combo");
pub const RESULT_TITLE: (&str, &str) = ("リザルト", "Results");
pub const RANK: (&str, &str) = ("ランク", "Rank");
pub const CLEAR: (&str, &str) = ("クリア！", "Clear!");
pub const FAILED: (&str, &str) = ("もう一度挑戦！", "Try again!");
pub const RESULT_HINT: (&str, &str) = ("Enterで曲選択へ", "Press Enter for song select");
pub const MAX_COMBO: (&str, &str) = ("最大コンボ", "Max Combo");
pub const ACCURACY: (&str, &str) = ("達成率", "Accuracy");

/// The results screen's rows: (label, English, value).
pub fn result_rows(st: &Stats) -> Vec<(&'static str, &'static str, String)> {
    let mut rows: Vec<_> = Judgement::ALL
        .iter()
        .map(|j| {
            let (ja, en) = j.word();
            (ja, en, st.counts[*j as usize].to_string())
        })
        .collect();
    rows.push((MAX_COMBO.0, MAX_COMBO.1, st.max_combo.to_string()));
    rows.push((ACCURACY.0, ACCURACY.1, format!("{:.1}%", st.accuracy())));
    rows.push((SCORE.0, SCORE.1, thousands(st.score)));
    rows
}

pub fn card_rect(i: usize) -> Area {
    Area::new(
        layout::CARD_X,
        layout::CARD_Y + layout::CARD_STEP * i as f32,
        layout::CARD_W,
        layout::CARD_H,
    )
}
fn card_title(c: Area) -> Area {
    Area::new(c.x + 0.03, c.y + 0.015, c.width - 0.06, 0.09)
}
fn card_artist(c: Area) -> Area {
    Area::new(c.x + 0.03, c.y + 0.12, 0.30, 0.06)
}
fn card_bpm(c: Area) -> Area {
    Area::new(c.x + 0.36, c.y + 0.12, 0.18, 0.06)
}
pub fn diff_rect(d: usize) -> Area {
    Area::new(
        layout::DIFF_X,
        layout::DIFF_Y + layout::DIFF_STEP * d as f32,
        layout::DIFF_W,
        layout::DIFF_H,
    )
}
pub fn key_rect(lane: usize) -> Area {
    let l = layout::LANES;
    let w = l.width / 4.0;
    Area::new(
        l.x + w * lane as f32 + w * 0.2,
        layout::KEYS_Y,
        w * 0.6,
        layout::KEYS_H,
    )
}
pub fn stat_label_rect(k: usize) -> Area {
    Area::new(
        layout::STAT_LABEL_X,
        layout::STAT_Y + layout::STAT_STEP * k as f32,
        layout::STAT_LABEL_W,
        layout::STAT_H,
    )
}
pub fn stat_value_rect(k: usize) -> Area {
    Area::new(
        layout::STAT_VALUE_X,
        layout::STAT_Y + layout::STAT_STEP * k as f32,
        layout::STAT_VALUE_W,
        layout::STAT_H,
    )
}

/// Every text the rhythm game can show, with its reference translation.
pub fn truth() -> Vec<serde_json::Value> {
    let row = |id: String, kind: &str, text: &str, en: &str| serde_json::json!({"game": "rhythm", "id": id, "kind": kind, "text": text, "en": en});
    let mut rows = Vec::new();
    for sg in SONGS {
        rows.push(row(
            format!("song-{}", sg.id),
            "song_title",
            sg.title,
            sg.title_en,
        ));
        rows.push(row(
            format!("artist-{}", sg.id),
            "ui",
            &format!("{}{}", ARTIST.0, sg.artist),
            &format!("{}{}", ARTIST.1, sg.artist_en),
        ));
        for (i, (ja, en)) in sg.lines.iter().enumerate() {
            rows.push(row(format!("lyric-{}-{i:02}", sg.id), "lyric", ja, en));
        }
    }
    for (d, (ja, en)) in DIFFICULTIES.iter().enumerate() {
        rows.push(row(format!("difficulty-{d}"), "menu", ja, en));
    }
    for j in Judgement::ALL {
        let (ja, en) = j.word();
        rows.push(row(
            format!("judgement-{}", en.to_lowercase()),
            "judgement",
            ja,
            en,
        ));
    }
    for (id, (ja, en)) in [
        ("select-title", SELECT_TITLE),
        ("select-hint", SELECT_HINT),
        ("diff-head", DIFF_HEAD),
        ("score", SCORE),
        ("combo", COMBO),
        ("result-title", RESULT_TITLE),
        ("rank-label", RANK),
        ("clear", CLEAR),
        ("failed", FAILED),
        ("result-hint", RESULT_HINT),
        ("max-combo", MAX_COMBO),
        ("accuracy", ACCURACY),
    ] {
        rows.push(row(id.to_owned(), "ui", ja, en));
    }
    rows
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn judgement_windows() {
        assert_eq!(Judgement::of(0.0), Some(Judgement::Perfect));
        assert_eq!(Judgement::of(-45.0), Some(Judgement::Perfect));
        assert_eq!(Judgement::of(60.0), Some(Judgement::Great));
        assert_eq!(Judgement::of(-130.0), Some(Judgement::Good));
        assert_eq!(Judgement::of(136.0), None);
    }

    #[test]
    fn scoring_and_combo() {
        let mut st = Stats::default();
        st.record(Judgement::Perfect); // combo 1: 1000 * 201 / 200
        assert_eq!(st.score, 1005);
        st.record(Judgement::Good); // combo 2: 300 * 202 / 200
        assert_eq!(st.score, 1005 + 303);
        st.record(Judgement::Miss);
        assert_eq!((st.combo, st.max_combo), (0, 2));
        assert_eq!(st.counts, [1, 0, 1, 1]);
        assert!((st.accuracy() - 100.0 * 1.3 / 3.0).abs() < 1e-9);
        assert_eq!(st.rank(), "C");
    }

    #[test]
    fn hits_judge_the_nearest_note_and_misses_expire() {
        let mut r = Rhythm::new(Config::default(), None);
        r.start();
        let n0 = r.notes()[0];
        // Too early: nothing in reach.
        assert_eq!(r.hit_at(n0.lane, n0.t - 500.0), None);
        assert_eq!(r.hit_at(n0.lane, n0.t + 70.0), Some(Judgement::Great));
        assert_eq!(r.stats().counts[1], 1);
        // Let the song run past the second note: it becomes a miss.
        let n1 = r.notes()[1];
        r.step(n1.t + GOOD_MS + 1.0 - r.song_ms());
        assert_eq!(r.notes()[1].judged, Some(Judgement::Miss));
        assert_eq!(r.stats().combo, 0);
    }

    #[test]
    fn lyrics_change_on_the_beat() {
        let mut r = Rhythm::new(Config::default(), None);
        r.start();
        let s = r.song();
        assert_eq!(r.lyric(), (None, Some(0)));
        r.step(LEAD_MS + s.intro_ms());
        assert_eq!(r.lyric(), (Some(0), Some(1)));
        r.step(s.line_ms() - 1.0);
        assert_eq!(r.lyric().0, Some(0));
        r.step(2.0);
        assert_eq!(r.lyric(), (Some(1), Some(2)));
        let ids: Vec<String> = r
            .texts()
            .into_iter()
            .filter(|t| t.kind.starts_with("lyric"))
            .map(|t| t.id)
            .collect();
        assert_eq!(ids, ["lyric-stardust-01", "next-stardust-02"]);
    }

    #[test]
    fn charts_are_seeded() {
        let s = &SONGS[0];
        assert_eq!(chart(s, 2, 3), chart(s, 2, 3));
        assert_ne!(chart(s, 2, 3), chart(s, 2, 4));
        let (e, n, h) = (
            chart(s, 0, 1).len(),
            chart(s, 1, 1).len(),
            chart(s, 2, 1).len(),
        );
        assert!(e < n && n < h, "{e} {n} {h}");
    }

    #[test]
    fn autoplay_is_deterministic_and_plays_every_song() {
        let run = |dt: f64| {
            let mut r = Rhythm::new(
                Config {
                    autoplay: true,
                    quit_at_end: true,
                    seed: 42,
                    ..Config::default()
                },
                None,
            );
            let mut results = Vec::new();
            let mut was = r.screen();
            for _ in 0..1_000_000 {
                if r.wants_quit() {
                    break;
                }
                r.step(dt);
                if r.screen() == Screen::Results && was != Screen::Results {
                    results.push((r.song().id, r.stats().clone()));
                }
                was = r.screen();
            }
            assert!(r.wants_quit());
            results
        };
        let a = run(16.7);
        let b = run(3.0);
        assert_eq!(a, b);
        assert_eq!(
            a.iter().map(|x| x.0).collect::<Vec<_>>(),
            ["stardust", "neon", "hidamari"]
        );
        for (_, st) in &a {
            // Mostly perfect, a few of each other kind; every note judged.
            assert!(st.counts[0] > st.notes() * 3 / 4, "{st:?}");
            assert!(st.counts[1] > 0 && st.counts[2] > 0, "{st:?}");
        }
        assert!(
            a.iter().map(|(_, st)| st.counts[3]).sum::<u32>() > 0,
            "some misses"
        );
    }

    #[test]
    fn keyboard_drives_select_and_lanes() {
        let mut r = Rhythm::new(Config::default(), None);
        r.input(Input::Key(Key::Down));
        r.input(Input::Key(Key::Right));
        assert_eq!(r.selection(), (1, 2));
        r.input(Input::Key(Key::Enter));
        assert_eq!(r.screen(), Screen::Play);
        let n0 = r.notes()[0];
        r.step(LEAD_MS + n0.t);
        r.input(Input::Key(Key::Char(KEYS[n0.lane])));
        assert_eq!(r.stats().counts[0], 1, "a key on the beat is a perfect");
        r.input(Input::Key(Key::Escape));
        assert_eq!(r.screen(), Screen::Select);
    }

    #[test]
    fn truth_has_every_lyric() {
        let t = truth();
        let lyrics = t.iter().filter(|r| r["kind"] == "lyric").count();
        assert_eq!(lyrics, SONGS.iter().map(|s| s.lines.len()).sum::<usize>());
        assert!(t.iter().all(|r| !r["en"].as_str().unwrap().is_empty()));
    }
}
