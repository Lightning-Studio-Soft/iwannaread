//! Debug-IPC events for the L3 end-to-end tests.
//!
//! The pipeline reports each stage boundary as a [`DebugEvent`]: frame captured,
//! gate settled, OCR done, first translation token, translation done, overlay
//! presented. Every event carries the pipeline generation it belongs to and a
//! timestamp from [`crate::clock::monotonic_ns`] (`CLOCK_MONOTONIC` in ns on Linux;
//! see that module for what the clock guarantees). The stimulus app stamps the
//! moment it draws a line on the same clock, so the test computes latencies by
//! plain subtraction.
//!
//! # Wire format
//!
//! One JSON object per line (UTF-8, `\n`-terminated), for example:
//!
//! ```text
//! {"generation":3,"t_ns":81234567890123,"stage":"frame_captured","frame":412}
//! {"generation":4,"t_ns":81234701234567,"stage":"gate_settled","frame":420}
//! {"generation":4,"t_ns":81234751234567,"stage":"ocr_done","text":"今日は"}
//! {"generation":4,"t_ns":81235001234567,"stage":"translation_first_token"}
//! {"generation":4,"t_ns":81235201234567,"stage":"translation_done","text":"Today"}
//! {"generation":4,"t_ns":81235211234567,"stage":"overlay_presented"}
//! ```
//!
//! # Turning it on
//!
//! `IWR_DEBUG_EVENTS` names one or more sinks, separated by commas:
//!
//! - `unix:/path/to.sock`: connect to a listening Unix socket (a test's
//!   [`DebugEventListener`]) and stream lines to it, reconnecting if it goes away;
//! - `file:/path/to/events.jsonl`, or a plain path: append lines to a file. A plain
//!   path that already is a socket is treated as `unix:`.
//!
//! The app calls [`init_from_env`] once at startup. When the variable is unset,
//! [`emit`] costs one relaxed atomic load and a branch; nothing is allocated,
//! formatted or timestamped. Use [`emit_with`] when building the [`Stage`]
//! itself costs something (cloning text). When enabled, the caller only takes the
//! timestamp and sends the event to a writer thread, which serialises and
//! writes it, so a slow sink never stalls the pipeline.
//!
//! # Generations
//!
//! `generation` is the [`iwr_core::Generation`] the event belongs to. Capture
//! and the change gate run before a new line exists, so `frame_captured` carries
//! the generation that was current when the frame arrived, and `gate_settled`
//! carries the **new** generation it starts, plus the frame number that
//! settled. From `gate_settled` on, every event of one line shares one
//! generation; [`Timeline`] groups them.

use std::collections::BTreeMap;
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{OnceLock, mpsc};
use std::time::{Duration, Instant};

use iwr_core::Generation;
use serde::{Deserialize, Serialize};

use crate::clock::monotonic_ns;

/// Environment variable that enables the events; see the module docs.
pub const ENV_VAR: &str = "IWR_DEBUG_EVENTS";

/// One pipeline stage boundary.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DebugEvent {
    /// The pipeline generation ([`iwr_core::Generation`]) this event belongs to.
    pub generation: u64,
    /// When the stage finished, in ns on [`crate::clock::CLOCK_NAME`].
    pub t_ns: u64,
    #[serde(flatten)]
    pub stage: Stage,
}

/// The stage that finished, with what a test needs to assert on it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "stage", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Stage {
    /// A frame arrived from the capture backend. `frame` counts frames from 0.
    FrameCaptured { frame: u64 },
    /// The change gate settled on new content in `frame` and started a generation.
    GateSettled { frame: u64 },
    /// OCR finished; `text` is what it read (the self-OCR test asserts on it).
    OcrDone { text: String },
    /// The translator produced its first token.
    TranslationFirstToken,
    /// The translation is complete; `text` is the full translation.
    TranslationDone { text: String },
    /// The overlay presented a frame showing this generation's translation.
    OverlayPresented,
}

/// [`Stage`] without its payload, in pipeline order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StageKind {
    FrameCaptured,
    GateSettled,
    OcrDone,
    TranslationFirstToken,
    TranslationDone,
    OverlayPresented,
}

impl StageKind {
    /// Every stage, in pipeline order.
    pub const ALL: [StageKind; 6] = [
        StageKind::FrameCaptured,
        StageKind::GateSettled,
        StageKind::OcrDone,
        StageKind::TranslationFirstToken,
        StageKind::TranslationDone,
        StageKind::OverlayPresented,
    ];

    /// The `stage` value on the wire.
    pub const fn name(self) -> &'static str {
        match self {
            StageKind::FrameCaptured => "frame_captured",
            StageKind::GateSettled => "gate_settled",
            StageKind::OcrDone => "ocr_done",
            StageKind::TranslationFirstToken => "translation_first_token",
            StageKind::TranslationDone => "translation_done",
            StageKind::OverlayPresented => "overlay_presented",
        }
    }
}

impl Stage {
    pub fn kind(&self) -> StageKind {
        match self {
            Stage::FrameCaptured { .. } => StageKind::FrameCaptured,
            Stage::GateSettled { .. } => StageKind::GateSettled,
            Stage::OcrDone { .. } => StageKind::OcrDone,
            Stage::TranslationFirstToken => StageKind::TranslationFirstToken,
            Stage::TranslationDone { .. } => StageKind::TranslationDone,
            Stage::OverlayPresented => StageKind::OverlayPresented,
        }
    }
}

impl DebugEvent {
    /// An event stamped now.
    pub fn now(generation: Generation, stage: Stage) -> Self {
        Self {
            generation: generation.0,
            t_ns: monotonic_ns(),
            stage,
        }
    }

    pub fn kind(&self) -> StageKind {
        self.stage.kind()
    }

    /// The event as one JSON line, including the trailing `\n`.
    pub fn to_json_line(&self) -> Result<String, serde_json::Error> {
        let mut line = serde_json::to_string(self)?;
        line.push('\n');
        Ok(line)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum DebugEventsError {
    #[error("{ENV_VAR}: empty sink in {0:?}")]
    EmptySink(String),
    #[error("{ENV_VAR}: Unix sockets are not supported on this platform ({0})")]
    UnixUnsupported(String),
    #[error("debug events: {0}")]
    Io(#[from] io::Error),
    #[error("debug events already initialised")]
    AlreadyInstalled,
}

/// Where events go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sink {
    /// Append JSON lines to this file (created if missing).
    File(PathBuf),
    /// Connect to this listening Unix socket and stream JSON lines to it.
    Unix(PathBuf),
}

impl Sink {
    /// Parse a comma-separated sink list (the `IWR_DEBUG_EVENTS` syntax).
    pub fn parse_list(spec: &str) -> Result<Vec<Sink>, DebugEventsError> {
        spec.split(',')
            .map(|part| {
                let part = part.trim();
                if part.is_empty() {
                    return Err(DebugEventsError::EmptySink(spec.to_owned()));
                }
                if let Some(path) = part.strip_prefix("unix:") {
                    if !cfg!(unix) {
                        return Err(DebugEventsError::UnixUnsupported(part.to_owned()));
                    }
                    return Ok(Sink::Unix(PathBuf::from(path)));
                }
                if let Some(path) = part.strip_prefix("file:") {
                    return Ok(Sink::File(PathBuf::from(path)));
                }
                let path = PathBuf::from(part);
                if is_socket(&path) {
                    Ok(Sink::Unix(path))
                } else {
                    Ok(Sink::File(path))
                }
            })
            .collect()
    }
}

#[cfg(unix)]
fn is_socket(path: &Path) -> bool {
    use std::os::unix::fs::FileTypeExt;
    std::fs::metadata(path).is_ok_and(|m| m.file_type().is_socket())
}

#[cfg(not(unix))]
fn is_socket(_path: &Path) -> bool {
    false
}

enum Msg {
    Event(DebugEvent),
    Flush(mpsc::Sender<()>),
}

/// Writes events to its sinks from a background thread.
///
/// Most code uses the process-wide emitter through [`emit`]; tests can own one.
#[derive(Debug)]
pub struct DebugEmitter {
    tx: mpsc::Sender<Msg>,
}

impl std::fmt::Debug for Msg {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Msg::Event(e) => write!(f, "Event({e:?})"),
            Msg::Flush(_) => write!(f, "Flush"),
        }
    }
}

impl DebugEmitter {
    /// Open every sink and start the writer thread. Files are opened now (an
    /// error is returned if that fails); Unix sockets are connected lazily and
    /// re-connected if the reader goes away.
    pub fn open(sinks: Vec<Sink>) -> Result<Self, DebugEventsError> {
        let mut writers = Vec::with_capacity(sinks.len());
        for sink in sinks {
            writers.push(SinkWriter::new(sink)?);
        }
        let (tx, rx) = mpsc::channel::<Msg>();
        std::thread::Builder::new()
            .name("iwr-debug-events".into())
            .spawn(move || writer_loop(rx, writers))?;
        Ok(Self { tx })
    }

    /// Parse an `IWR_DEBUG_EVENTS` value and open it.
    pub fn from_spec(spec: &str) -> Result<Self, DebugEventsError> {
        Self::open(Sink::parse_list(spec)?)
    }

    /// Record `stage` for `generation`, stamped now.
    pub fn emit(&self, generation: Generation, stage: Stage) {
        self.send(DebugEvent::now(generation, stage));
    }

    /// Record an event whose timestamp was taken earlier.
    pub fn send(&self, event: DebugEvent) {
        // The writer thread only stops when every sender is gone.
        let _ = self.tx.send(Msg::Event(event));
    }

    /// Wait until everything sent so far has been written and flushed (or the
    /// timeout passes). Returns false on timeout.
    pub fn flush(&self, timeout: Duration) -> bool {
        let (done_tx, done_rx) = mpsc::channel();
        if self.tx.send(Msg::Flush(done_tx)).is_err() {
            return false;
        }
        done_rx.recv_timeout(timeout).is_ok()
    }
}

/// Events kept while a Unix sink is disconnected; older ones are dropped.
const MAX_BACKLOG: usize = 65_536;

struct SinkWriter {
    sink: Sink,
    file: Option<io::BufWriter<std::fs::File>>,
    #[cfg(unix)]
    stream: Option<io::BufWriter<std::os::unix::net::UnixStream>>,
    /// Lines waiting for a Unix socket reader.
    backlog: std::collections::VecDeque<String>,
    dropped: u64,
    #[cfg(unix)]
    next_connect: Instant,
}

impl SinkWriter {
    fn new(sink: Sink) -> Result<Self, DebugEventsError> {
        let file = match &sink {
            Sink::File(path) => Some(io::BufWriter::new(
                std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(path)?,
            )),
            Sink::Unix(_) => None,
        };
        Ok(Self {
            sink,
            file,
            #[cfg(unix)]
            stream: None,
            backlog: Default::default(),
            dropped: 0,
            #[cfg(unix)]
            next_connect: Instant::now(),
        })
    }

    fn write(&mut self, line: &str) {
        if let Some(file) = &mut self.file {
            if let Err(err) = file.write_all(line.as_bytes()) {
                tracing::warn!(%err, sink = ?self.sink, "debug events: write failed");
            }
            return;
        }
        if self.backlog.len() >= MAX_BACKLOG {
            self.backlog.pop_front();
            self.dropped += 1;
        }
        self.backlog.push_back(line.to_owned());
    }

    fn flush(&mut self) {
        if let Some(file) = &mut self.file {
            if let Err(err) = file.flush() {
                tracing::warn!(%err, sink = ?self.sink, "debug events: flush failed");
            }
        } else {
            // Unix-socket sinks exist on Unix only.
            #[cfg(unix)]
            self.flush_unix();
        }
    }

    #[cfg(unix)]
    fn flush_unix(&mut self) {
        use std::os::unix::net::UnixStream;
        let Sink::Unix(path) = &self.sink else { return };
        if self.backlog.is_empty() {
            return;
        }
        if self.stream.is_none() {
            if Instant::now() < self.next_connect {
                return;
            }
            match UnixStream::connect(path) {
                Ok(s) => {
                    if self.dropped > 0 {
                        tracing::warn!(dropped = self.dropped, "debug events: backlog overflowed");
                    }
                    self.stream = Some(io::BufWriter::new(s));
                }
                Err(_) => {
                    self.next_connect = Instant::now() + Duration::from_millis(100);
                    return;
                }
            }
        }
        let Some(stream) = &mut self.stream else {
            return;
        };
        while let Some(line) = self.backlog.front() {
            if stream.write_all(line.as_bytes()).is_err() {
                self.stream = None;
                return;
            }
            self.backlog.pop_front();
        }
        if stream.flush().is_err() {
            self.stream = None;
        }
    }

    fn pending(&self) -> bool {
        !self.backlog.is_empty()
    }
}

fn writer_loop(rx: mpsc::Receiver<Msg>, mut writers: Vec<SinkWriter>) {
    loop {
        // Block for the first message, or poll while a socket is still waiting.
        let waiting = writers.iter().any(SinkWriter::pending);
        let first = if waiting {
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(m) => Some(m),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        } else {
            match rx.recv() {
                Ok(m) => Some(m),
                Err(_) => break,
            }
        };
        let mut acks = Vec::new();
        // Drain whatever else is queued, then write and flush once.
        for msg in first.into_iter().chain(rx.try_iter()) {
            match msg {
                Msg::Event(event) => match event.to_json_line() {
                    Ok(line) => writers.iter_mut().for_each(|w| w.write(&line)),
                    Err(err) => tracing::warn!(%err, "debug events: serialise failed"),
                },
                Msg::Flush(ack) => acks.push(ack),
            }
        }
        writers.iter_mut().for_each(SinkWriter::flush);
        for ack in acks {
            // A flush is acknowledged once nothing is left in a backlog, or
            // after a best effort when a socket has no reader.
            if !writers.iter().any(SinkWriter::pending) {
                let _ = ack.send(());
            } else {
                retry_flush(&mut writers, ack);
            }
        }
    }
    writers.iter_mut().for_each(SinkWriter::flush);
}

fn retry_flush(writers: &mut [SinkWriter], ack: mpsc::Sender<()>) {
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline && writers.iter().any(SinkWriter::pending) {
        std::thread::sleep(Duration::from_millis(20));
        writers.iter_mut().for_each(SinkWriter::flush);
    }
    if !writers.iter().any(SinkWriter::pending) {
        let _ = ack.send(());
    }
}

static ENABLED: AtomicBool = AtomicBool::new(false);
static GLOBAL: OnceLock<DebugEmitter> = OnceLock::new();

/// Install the process-wide emitter from `IWR_DEBUG_EVENTS`. Returns whether
/// events are enabled. Call once at startup; later calls return the same answer.
pub fn init_from_env() -> Result<bool, DebugEventsError> {
    if GLOBAL.get().is_some() {
        return Ok(true);
    }
    match std::env::var(ENV_VAR) {
        Ok(spec) if !spec.trim().is_empty() => {
            install(DebugEmitter::from_spec(&spec)?)?;
            Ok(true)
        }
        _ => Ok(false),
    }
}

/// Install `emitter` as the process-wide emitter used by [`emit`].
pub fn install(emitter: DebugEmitter) -> Result<(), DebugEventsError> {
    GLOBAL
        .set(emitter)
        .map_err(|_| DebugEventsError::AlreadyInstalled)?;
    ENABLED.store(true, Ordering::Release);
    Ok(())
}

/// Whether the process-wide emitter is installed. One relaxed atomic load.
#[inline]
pub fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

/// Record `stage` for `generation` on the process-wide emitter, stamped now.
/// A no-op (one atomic load) when events are disabled.
#[inline]
pub fn emit(generation: Generation, stage: Stage) {
    if enabled() {
        emit_slow(DebugEvent::now(generation, stage));
    }
}

/// Like [`emit`], but builds the stage only when events are enabled. The
/// timestamp is taken before `stage` runs.
#[inline]
pub fn emit_with(generation: Generation, stage: impl FnOnce() -> Stage) {
    if enabled() {
        let t_ns = monotonic_ns();
        emit_slow(DebugEvent {
            generation: generation.0,
            t_ns,
            stage: stage(),
        });
    }
}

#[cold]
fn emit_slow(event: DebugEvent) {
    if let Some(emitter) = GLOBAL.get() {
        emitter.send(event);
    }
}

/// Flush the process-wide emitter (call before exiting). True when everything
/// was written, or when events are disabled.
pub fn flush(timeout: Duration) -> bool {
    GLOBAL.get().is_none_or(|e| e.flush(timeout))
}

/// Parse a JSON-lines file of events. Unparseable lines are errors.
pub fn read_jsonl(path: &Path) -> io::Result<Vec<DebugEvent>> {
    let file = std::fs::File::open(path)?;
    let mut out = Vec::new();
    for (n, line) in BufReader::new(file).lines().enumerate() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        out.push(serde_json::from_str(&line).map_err(|err| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{}:{}: {err}", path.display(), n + 1),
            )
        })?);
    }
    Ok(out)
}

/// Received events with a cursor, shared by the socket and file readers.
#[derive(Debug, Default)]
struct Inbox {
    events: Vec<DebugEvent>,
    cursor: usize,
}

impl Inbox {
    /// The first event at or after the cursor matching `pred`; moves the cursor past it.
    fn take_match(&mut self, pred: &mut impl FnMut(&DebugEvent) -> bool) -> Option<DebugEvent> {
        let idx = self.events[self.cursor..].iter().position(&mut *pred)?;
        let found = self.events[self.cursor + idx].clone();
        self.cursor += idx + 1;
        Some(found)
    }
}

/// A Unix socket the app's `unix:` sink connects to. Tests bind it before
/// starting the app, then wait for events.
#[cfg(unix)]
#[derive(Debug)]
pub struct DebugEventListener {
    path: PathBuf,
    rx: mpsc::Receiver<Result<DebugEvent, String>>,
    inbox: Inbox,
    errors: Vec<String>,
    stop: std::sync::Arc<AtomicBool>,
}

#[cfg(unix)]
impl DebugEventListener {
    /// Bind `path` (removing a stale socket file) and start accepting. Every
    /// connection is read on its own thread, so an app restart just reconnects.
    pub fn bind(path: &Path) -> io::Result<Self> {
        use std::os::unix::net::UnixListener;
        if is_socket(path) {
            std::fs::remove_file(path)?;
        }
        let listener = UnixListener::bind(path)?;
        let (tx, rx) = mpsc::channel();
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        std::thread::Builder::new()
            .name("iwr-debug-listener".into())
            .spawn(move || {
                for stream in listener.incoming() {
                    if stopped.load(Ordering::Acquire) {
                        break;
                    }
                    let Ok(stream) = stream else { continue };
                    let tx = tx.clone();
                    let spawned = std::thread::Builder::new()
                        .name("iwr-debug-conn".into())
                        .spawn(move || {
                            for line in BufReader::new(stream).lines() {
                                let Ok(line) = line else { break };
                                if line.trim().is_empty() {
                                    continue;
                                }
                                let parsed = serde_json::from_str::<DebugEvent>(&line)
                                    .map_err(|e| format!("{e}: {line}"));
                                if tx.send(parsed).is_err() {
                                    return;
                                }
                            }
                        });
                    if spawned.is_err() {
                        break;
                    }
                }
            })?;
        Ok(Self {
            path: path.to_owned(),
            rx,
            inbox: Inbox::default(),
            errors: Vec::new(),
            stop,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The `IWR_DEBUG_EVENTS` value that makes an app send here.
    pub fn env_value(&self) -> String {
        format!("unix:{}", self.path.display())
    }

    fn pull(&mut self, timeout: Option<Duration>) {
        let first = match timeout {
            Some(t) => self.rx.recv_timeout(t).ok(),
            None => None,
        };
        for item in first.into_iter().chain(self.rx.try_iter()) {
            match item {
                Ok(event) => self.inbox.events.push(event),
                Err(err) => self.errors.push(err),
            }
        }
    }

    /// Wait up to `timeout` for the next event matching `pred` (events that
    /// arrived earlier but were not yet returned count too).
    pub fn wait_for(
        &mut self,
        timeout: Duration,
        mut pred: impl FnMut(&DebugEvent) -> bool,
    ) -> Option<DebugEvent> {
        let deadline = Instant::now() + timeout;
        loop {
            self.pull(None);
            if let Some(found) = self.inbox.take_match(&mut pred) {
                return Some(found);
            }
            let left = deadline.checked_duration_since(Instant::now())?;
            self.pull(Some(left.min(Duration::from_millis(50))));
        }
    }

    /// Every event received so far, in arrival order.
    pub fn events(&mut self) -> &[DebugEvent] {
        self.pull(None);
        &self.inbox.events
    }

    /// Lines that were not valid events.
    pub fn errors(&mut self) -> &[String] {
        self.pull(None);
        &self.errors
    }
}

#[cfg(unix)]
impl Drop for DebugEventListener {
    fn drop(&mut self) {
        // Wake the accept loop so its thread ends, then free the path.
        self.stop.store(true, Ordering::Release);
        let _ = std::os::unix::net::UnixStream::connect(&self.path);
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Follows a `file:` sink as the app appends to it.
#[derive(Debug)]
pub struct DebugEventFileTail {
    path: PathBuf,
    offset: u64,
    partial: String,
    inbox: Inbox,
}

impl DebugEventFileTail {
    /// Start reading `path` from the beginning (it may not exist yet).
    pub fn open(path: &Path) -> Self {
        Self {
            path: path.to_owned(),
            offset: 0,
            partial: String::new(),
            inbox: Inbox::default(),
        }
    }

    fn pull(&mut self) -> io::Result<()> {
        use std::io::{Read, Seek, SeekFrom};
        let mut file = match std::fs::File::open(&self.path) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
        };
        file.seek(SeekFrom::Start(self.offset))?;
        let mut buf = String::new();
        let n = file.read_to_string(&mut buf)?;
        self.offset += n as u64;
        self.partial.push_str(&buf);
        while let Some(end) = self.partial.find('\n') {
            let line: String = self.partial.drain(..=end).collect();
            if line.trim().is_empty() {
                continue;
            }
            let event = serde_json::from_str(line.trim_end())
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
            self.inbox.events.push(event);
        }
        Ok(())
    }

    /// Wait up to `timeout` for the next event matching `pred`.
    pub fn wait_for(
        &mut self,
        timeout: Duration,
        mut pred: impl FnMut(&DebugEvent) -> bool,
    ) -> io::Result<Option<DebugEvent>> {
        let deadline = Instant::now() + timeout;
        loop {
            self.pull()?;
            if let Some(found) = self.inbox.take_match(&mut pred) {
                return Ok(Some(found));
            }
            if Instant::now() >= deadline {
                return Ok(None);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Every event read so far.
    pub fn events(&mut self) -> io::Result<&[DebugEvent]> {
        self.pull()?;
        Ok(&self.inbox.events)
    }
}

/// Stage timestamps grouped by generation, for latency arithmetic.
///
/// Keeps the **first** timestamp of each stage in each generation.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Timeline {
    generations: BTreeMap<u64, BTreeMap<StageKind, u64>>,
}

impl Timeline {
    pub fn from_events<'a>(events: impl IntoIterator<Item = &'a DebugEvent>) -> Self {
        let mut generations: BTreeMap<u64, BTreeMap<StageKind, u64>> = BTreeMap::new();
        for e in events {
            generations
                .entry(e.generation)
                .or_default()
                .entry(e.kind())
                .or_insert(e.t_ns);
        }
        Self { generations }
    }

    /// When `stage` first happened in `generation`.
    pub fn at(&self, generation: u64, stage: StageKind) -> Option<u64> {
        self.generations.get(&generation)?.get(&stage).copied()
    }

    /// Nanoseconds from `from` to `to` within `generation`, if both happened
    /// and `to` is not earlier.
    pub fn latency_ns(&self, generation: u64, from: StageKind, to: StageKind) -> Option<u64> {
        self.at(generation, to)?
            .checked_sub(self.at(generation, from)?)
    }

    /// Generations that have at least one event, ascending.
    pub fn generations(&self) -> impl Iterator<Item = u64> + '_ {
        self.generations.keys().copied()
    }

    /// The stages seen in `generation`, in pipeline order, with timestamps.
    pub fn stages(&self, generation: u64) -> Vec<(StageKind, u64)> {
        self.generations
            .get(&generation)
            .map(|m| m.iter().map(|(k, t)| (*k, *t)).collect())
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("iwr-dbg-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn wire_format_is_flat_json() {
        let e = DebugEvent {
            generation: 4,
            t_ns: 123,
            stage: Stage::OcrDone {
                text: "今日は".into(),
            },
        };
        assert_eq!(
            e.to_json_line().unwrap(),
            "{\"generation\":4,\"t_ns\":123,\"stage\":\"ocr_done\",\"text\":\"今日は\"}\n"
        );
        let unit = DebugEvent {
            generation: 4,
            t_ns: 9,
            stage: Stage::TranslationFirstToken,
        };
        assert_eq!(
            serde_json::to_string(&unit).unwrap(),
            r#"{"generation":4,"t_ns":9,"stage":"translation_first_token"}"#
        );
        for e in [e, unit] {
            let back: DebugEvent = serde_json::from_str(e.to_json_line().unwrap().trim()).unwrap();
            assert_eq!(back, e);
        }
    }

    #[test]
    fn stage_kind_names_match_the_wire() {
        let all = [
            Stage::FrameCaptured { frame: 1 },
            Stage::GateSettled { frame: 1 },
            Stage::OcrDone { text: "a".into() },
            Stage::TranslationFirstToken,
            Stage::TranslationDone { text: "b".into() },
            Stage::OverlayPresented,
        ];
        for (stage, kind) in all.iter().zip(StageKind::ALL) {
            assert_eq!(stage.kind(), kind);
            let v = serde_json::to_value(stage).unwrap();
            assert_eq!(v["stage"], kind.name());
            assert_eq!(serde_json::to_value(kind).unwrap(), kind.name());
        }
    }

    #[test]
    fn parses_sink_lists() {
        let list = "file:/a/b.jsonl, /c/d.jsonl,unix:/e/f.sock";
        #[cfg(unix)]
        assert_eq!(
            Sink::parse_list(list).unwrap(),
            vec![
                Sink::File("/a/b.jsonl".into()),
                Sink::File("/c/d.jsonl".into()),
                Sink::Unix("/e/f.sock".into()),
            ]
        );
        // Unix-socket sinks do not exist elsewhere: the list is refused, and
        // says which entry.
        #[cfg(not(unix))]
        assert!(
            matches!(Sink::parse_list(list), Err(DebugEventsError::UnixUnsupported(s)) if s == "unix:/e/f.sock")
        );
        assert_eq!(
            Sink::parse_list("file:/a/b.jsonl, /c/d.jsonl").unwrap(),
            vec![
                Sink::File("/a/b.jsonl".into()),
                Sink::File("/c/d.jsonl".into()),
            ]
        );
        assert!(Sink::parse_list("a,,b").is_err());
    }

    #[test]
    fn file_sink_round_trip_and_tail() {
        let dir = temp_dir("file");
        let path = dir.join("events.jsonl");
        let emitter = DebugEmitter::from_spec(&format!("file:{}", path.display())).unwrap();
        let mut tail = DebugEventFileTail::open(&path);
        emitter.emit(Generation(1), Stage::FrameCaptured { frame: 0 });
        emitter.emit(Generation(2), Stage::GateSettled { frame: 3 });
        emitter.emit(Generation(2), Stage::OverlayPresented);
        assert!(emitter.flush(Duration::from_secs(2)));
        let got = tail
            .wait_for(Duration::from_secs(2), |e| {
                e.kind() == StageKind::OverlayPresented
            })
            .unwrap()
            .unwrap();
        assert_eq!(got.generation, 2);
        let all = read_jsonl(&path).unwrap();
        assert_eq!(all.len(), 3);
        assert!(all.windows(2).all(|w| w[0].t_ns <= w[1].t_ns));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[cfg(unix)]
    #[test]
    fn unix_sink_reaches_listener_and_survives_reader_restart() {
        let dir = temp_dir("unix");
        let path = dir.join("ev.sock");
        // The emitter starts before anyone listens: events wait in its backlog.
        let emitter = DebugEmitter::open(vec![Sink::Unix(path.clone())]).unwrap();
        emitter.emit(Generation(1), Stage::FrameCaptured { frame: 7 });
        let mut listener = DebugEventListener::bind(&path).unwrap();
        assert_eq!(listener.env_value(), format!("unix:{}", path.display()));
        let got = listener
            .wait_for(Duration::from_secs(3), |e| {
                e.kind() == StageKind::FrameCaptured
            })
            .expect("backlogged event delivered once the socket exists");
        assert_eq!(got.stage, Stage::FrameCaptured { frame: 7 });

        for g in 2..=4 {
            emitter.emit(Generation(g), Stage::TranslationFirstToken);
        }
        assert!(emitter.flush(Duration::from_secs(3)));
        // wait_for returns events in order, each at most once.
        for g in 2..=4 {
            let e = listener
                .wait_for(Duration::from_secs(3), |e| {
                    e.kind() == StageKind::TranslationFirstToken
                })
                .unwrap();
            assert_eq!(e.generation, g);
        }
        assert!(
            listener
                .wait_for(Duration::from_millis(100), |e| e.kind()
                    == StageKind::TranslationFirstToken)
                .is_none()
        );
        assert!(listener.errors().is_empty());
        drop(listener);

        // A new reader on the same path gets later events.
        let mut listener = DebugEventListener::bind(&path).unwrap();
        // The first write after the old reader vanished may be lost with it
        // (the kernel accepted it), so keep emitting until one arrives.
        let mut got = None;
        for _ in 0..50 {
            emitter.emit(Generation(9), Stage::OverlayPresented);
            emitter.flush(Duration::from_millis(500));
            got = listener.wait_for(Duration::from_millis(100), |e| e.generation == 9);
            if got.is_some() {
                break;
            }
        }
        assert!(got.is_some(), "re-bound listener never got an event");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn timeline_computes_latencies_per_generation() {
        let ev = |g, t, stage| DebugEvent {
            generation: g,
            t_ns: t,
            stage,
        };
        let events = vec![
            ev(1, 100, Stage::FrameCaptured { frame: 0 }),
            ev(2, 250, Stage::GateSettled { frame: 2 }),
            ev(2, 300, Stage::OcrDone { text: "x".into() }),
            ev(2, 700, Stage::TranslationFirstToken),
            ev(2, 900, Stage::TranslationDone { text: "y".into() }),
            ev(2, 950, Stage::OverlayPresented),
            ev(2, 990, Stage::OverlayPresented), // a later present: the first counts
        ];
        let t = Timeline::from_events(&events);
        assert_eq!(t.generations().collect::<Vec<_>>(), vec![1, 2]);
        assert_eq!(
            t.latency_ns(2, StageKind::GateSettled, StageKind::OverlayPresented),
            Some(700)
        );
        assert_eq!(
            t.latency_ns(2, StageKind::OcrDone, StageKind::TranslationFirstToken),
            Some(400)
        );
        assert_eq!(
            t.latency_ns(1, StageKind::FrameCaptured, StageKind::OcrDone),
            None
        );
        assert_eq!(t.stages(2).len(), 5);
    }

    #[test]
    fn disabled_global_emit_is_a_no_op() {
        // This test binary never installs a global emitter.
        assert!(!enabled());
        let mut built = false;
        emit_with(Generation(1), || {
            built = true;
            Stage::OverlayPresented
        });
        emit(Generation(1), Stage::OverlayPresented);
        assert!(!built, "the stage closure must not run when disabled");
        assert!(flush(Duration::from_millis(10)));
    }
}
