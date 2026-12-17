//! The background resolver behind a capture session's [`Frame::geometry`]
//! (agent-notes/capture.md "Window geometry").
//!
//! Every provider waits for something: a Wayland sync, a D-Bus call, an IPC
//! socket. None of that may happen while a frame is delivered, so each
//! capture session (one [`FrameGeometryTracker`]) runs its provider on a
//! thread of its own:
//!
//! - the thread asks the provider again every `interval` (250 ms by
//!   default), at once when the frame size changes or the query is reset,
//!   and when a provider's event descriptor turns readable (COSMIC's toplevel
//!   events, output changes: [`GeometryProvider::event_fds`]), at most once
//!   per [`MIN_EVENT_GAP`];
//! - only a query reads those descriptors, so the thread watches them only
//!   while it can query (a query and a frame size: not after
//!   [`pause`](FrameGeometryTracker::pause) or `reset(None)`, when COSMIC's
//!   socket, readable after any window changes, would wake it at once
//!   forever), and stops watching them until the next cadence query when an
//!   event's query left them readable (a provider that doesn't read its
//!   own). An idle thread wakes once per [`IDLE_WAIT`];
//! - frame delivery ([`FrameGeometryTracker::geometry_for`]) only reads the
//!   latest answer under a lock the thread holds just to swap it in. It
//!   never waits for the provider;
//! - an answer carries `measured_at`, the monotonic time its query started,
//!   so a frame never claims a fresher geometry than it has;
//! - an answer measured for another frame size (the window was just resized)
//!   is passed on with its origin and scale kept and its size taken from the
//!   frame, still stamped with its old `measured_at`, until the thread has
//!   measured the new size. Not across a fullscreen change, where the origin
//!   moves too: an answer that was fullscreen, or a new size that covers the
//!   answer's output, gives frames no geometry until the new measure
//!   ([`bridges`]);
//! - the setup path may wait, bounded, for the first answer
//!   ([`FrameGeometryTracker::prime_with`]), so a session's first frames
//!   already know where they are.
//!
//! The thread is never joined: dropping the tracker tells it to stop, and a
//! provider stuck in a call only delays its exit, never the caller's.
//!
//! [`Frame::geometry`]: crate::Frame::geometry

use std::io::{Read, Write};
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use iwr_core::Rect;

use super::{GeometryProvider, WindowQuery, detect_provider};
use crate::FrameGeometry;

/// The shortest gap between two queries woken by provider events, so a
/// chatty compositor never makes the thread spin.
pub(crate) const MIN_EVENT_GAP: Duration = Duration::from_millis(16);

/// How long an idle thread (no query, or no frame size yet) sleeps between
/// checks; any change wakes it sooner.
const IDLE_WAIT: Duration = Duration::from_secs(1);

#[derive(Clone)]
struct Measured {
    generation: u64,
    size: (u32, u32),
    geometry: Option<FrameGeometry>,
    /// The answer's output, global logical, when the provider knew it.
    output: Option<Rect>,
}

#[derive(Default)]
struct Shared {
    /// Bumped by every reset: answers to an older query are dropped.
    generation: u64,
    /// The window to find; `frame_size` is the latest frame's size.
    query: Option<WindowQuery>,
    interval: Duration,
    stop: bool,
    result: Option<Measured>,
    queries: u64,
    last_error: Option<String>,
    /// Passes through the thread's loop: a spinning thread shows here.
    loops: u64,
}

struct Link {
    shared: Mutex<Shared>,
    published: Condvar,
}

impl Link {
    fn lock(&self) -> MutexGuard<'_, Shared> {
        // A panic while holding the lock leaves plain data behind: use it.
        self.shared.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Keeps a capture session's [`FrameGeometry`] current from a background
/// thread (module docs).
pub(crate) struct FrameGeometryTracker {
    link: Arc<Link>,
    /// Write end of the running thread's wake-up socket.
    wake: Option<UnixStream>,
    /// The provider for the next thread ([`set_provider`](Self::set_provider)).
    provider: Option<Box<dyn GeometryProvider>>,
    /// Build [`detect_provider`] on the thread when no provider was set.
    auto: bool,
    /// The last provider error, copied at each [`geometry_for`](Self::geometry_for).
    pub last_error: Option<String>,
    /// Provider queries made so far, copied likewise.
    pub queries: u64,
}

impl FrameGeometryTracker {
    pub fn new(interval: Duration) -> Self {
        Self {
            link: Arc::new(Link {
                shared: Mutex::new(Shared {
                    interval,
                    ..Shared::default()
                }),
                published: Condvar::new(),
            }),
            wake: None,
            provider: None,
            auto: true,
            last_error: None,
            queries: 0,
        }
    }

    /// Use this provider (`None`: no geometry at all) instead of
    /// [`detect_provider`]. Stops the running thread; the next
    /// [`prime`](Self::prime) starts one with it.
    pub fn set_provider(&mut self, provider: Option<Box<dyn GeometryProvider>>) {
        self.stop_thread();
        self.provider = provider;
        self.auto = false;
        let mut s = self.link.lock();
        s.generation += 1;
        s.result = None;
    }

    /// How often the window is measured again while nothing changes.
    pub fn set_interval(&mut self, interval: Duration) {
        self.link.lock().interval = interval;
        self.kick();
    }

    /// A new window to find (`None`: stop measuring). Earlier answers are
    /// dropped.
    pub fn reset(&mut self, query: Option<WindowQuery>) {
        {
            let mut s = self.link.lock();
            s.generation += 1;
            s.query = query.map(|q| WindowQuery {
                frame_size: None,
                ..q
            });
            s.result = None;
            s.last_error = None;
        }
        self.last_error = None;
        self.kick();
    }

    /// The capture stopped: keep the query, stop measuring until the next
    /// frame size ([`prime_with`](Self::prime_with) or a frame) arrives.
    pub fn pause(&mut self) {
        {
            let mut s = self.link.lock();
            s.generation += 1;
            s.result = None;
            if let Some(q) = s.query.as_mut() {
                q.frame_size = None;
            }
        }
        // The thread goes idle now, not at its next timeout.
        self.kick();
    }

    /// Start the thread (it builds the provider), so the first frame does
    /// not wait for that. Does nothing without a query or a provider.
    pub fn prime(&mut self) {
        if self.wake.is_some() || self.link.lock().query.is_none() {
            return;
        }
        if !self.auto && self.provider.is_none() {
            return;
        }
        let Ok((ours, theirs)) = UnixStream::pair() else {
            tracing::warn!("no socket pair for the geometry thread: no window geometry");
            return;
        };
        if ours.set_nonblocking(true).is_err() || theirs.set_nonblocking(true).is_err() {
            tracing::warn!("geometry wake-up socket: no window geometry");
            return;
        }
        let link = Arc::clone(&self.link);
        let provider = self.provider.take();
        let auto = self.auto;
        let spawned = std::thread::Builder::new()
            .name("iwr-geometry".into())
            .spawn(move || run(&link, theirs, provider, auto));
        match spawned {
            Ok(_) => self.wake = Some(ours),
            Err(e) => tracing::warn!(error = %e, "no geometry thread: no window geometry"),
        }
    }

    /// [`prime`](Self::prime), measuring for frames of `size` (when known),
    /// and wait up to `wait` for the first answer. For setup paths only.
    pub fn prime_with(&mut self, size: Option<(u32, u32)>, wait: Duration) {
        if let Some(size) = size
            && let Some(q) = self.link.lock().query.as_mut()
        {
            q.frame_size = Some(size);
        }
        self.prime();
        if self.wake.is_none() || size.is_none() {
            return;
        }
        self.kick();
        let deadline = Instant::now() + wait;
        let mut s = self.link.lock();
        loop {
            let generation = s.generation;
            if s.query.is_none()
                || s.result
                    .as_ref()
                    .is_some_and(|r| r.generation == generation)
            {
                return;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return;
            }
            s = match self.link.published.wait_timeout(s, left) {
                Ok((s, _)) => s,
                Err(e) => e.into_inner().0,
            };
        }
    }

    /// The geometry for a frame of `width`×`height` pixels, from the latest
    /// answer. Never waits for the provider (module docs).
    pub fn geometry_for(&mut self, width: u32, height: u32) -> Option<FrameGeometry> {
        let size = (width, height);
        let (result, kick) = {
            let mut s = self.link.lock();
            self.queries = s.queries;
            self.last_error.clone_from(&s.last_error);
            let generation = s.generation;
            let q = s.query.as_mut()?;
            let kick = q.frame_size != Some(size);
            q.frame_size = Some(size);
            let result = s
                .result
                .as_ref()
                .filter(|r| r.generation == generation)
                .cloned();
            (result, kick)
        };
        if kick {
            self.kick();
        }
        let m = result?;
        let g = m.geometry?;
        if m.size == size {
            Some(g)
        } else if bridges(&g, m.output, width, height) {
            Some(resized(&g, width, height))
        } else {
            None
        }
    }

    fn kick(&self) {
        if let Some(mut w) = self.wake.as_ref() {
            // A full socket already holds a wake-up.
            let _ = w.write(&[1]);
        }
    }

    fn stop_thread(&mut self) {
        if let Some(mut w) = self.wake.take() {
            self.link.lock().stop = true;
            let _ = w.write(&[1]);
            // The next thread gets a fresh link: the old one may still be
            // finishing a provider call and must not publish into it.
            let interval = self.link.lock().interval;
            let query = self.link.lock().query.clone();
            self.link = Arc::new(Link {
                shared: Mutex::new(Shared {
                    interval,
                    query,
                    ..Shared::default()
                }),
                published: Condvar::new(),
            });
        }
    }
}

impl Drop for FrameGeometryTracker {
    fn drop(&mut self) {
        self.stop_thread();
    }
}

/// Whether an answer measured at another size may stand in for a frame of
/// `width`×`height` until the new measure. Only a plain resize keeps the
/// origin: leaving fullscreen moves the window off its output's corner and
/// entering it moves the window onto it, so a fullscreen answer, or a new
/// size covering the answer's output, is never carried over (module docs).
fn bridges(g: &FrameGeometry, output: Option<Rect>, width: u32, height: u32) -> bool {
    if g.fullscreen {
        return false;
    }
    let (sx, sy) = (g.scale_x.max(1e-3), g.scale_y.max(1e-3));
    let (lw, lh) = (width as f32 / sx, height as f32 / sy);
    output.is_none_or(|o| lw + 0.5 < o.width || lh + 0.5 < o.height)
}

/// An answer measured at another size, for a frame of `width`×`height`:
/// same origin, same scale, the frame's size (module docs).
fn resized(g: &FrameGeometry, width: u32, height: u32) -> FrameGeometry {
    let (sx, sy) = (g.scale_x.max(1e-3), g.scale_y.max(1e-3));
    let (lw, lh) = (width as f32 / sx, height as f32 / sy);
    let (dw, dh) = (lw - g.logical.width, lh - g.logical.height);
    let mut r = g.clone();
    r.logical = Rect::new(g.logical.x, g.logical.y, lw, lh);
    r.content = Rect::new(
        g.content.x,
        g.content.y,
        (g.content.width + dw).max(0.0),
        (g.content.height + dh).max(0.0),
    );
    r.fullscreen = false;
    r
}

/// The thread: measure when due, publish, wait.
fn run(
    link: &Link,
    mut wake: UnixStream,
    mut provider: Option<Box<dyn GeometryProvider>>,
    auto: bool,
) {
    let mut done: Option<(u64, (u32, u32))> = None;
    let mut last: Option<Instant> = None;
    let mut event = false;
    // The provider's descriptors were left readable by an event's query:
    // ignored until the next cadence (or changed-size) query.
    let mut muted = false;
    loop {
        let (generation, query, interval) = {
            let mut s = link.lock();
            s.loops += 1;
            if s.stop {
                return;
            }
            (s.generation, s.query.clone(), s.interval)
        };
        let size = query.as_ref().and_then(|q| q.frame_size);
        let due = match (size, last) {
            (None, _) => None,
            (Some(sz), _) if done != Some((generation, sz)) => Some(Due::Changed),
            (Some(_), None) => Some(Due::Changed),
            (Some(_), Some(t)) if t.elapsed() >= interval => Some(Due::Cadence),
            (Some(_), Some(_)) if event => Some(Due::Event),
            (Some(_), Some(_)) => None,
        };
        if let Some(why) = due
            && let (Some(q), Some((w, h))) = (query.as_ref(), size)
        {
            if provider.is_none() && auto {
                provider = Some(Box::new(detect_provider()));
            }
            let started = Instant::now();
            let measured_at = crate::clock::monotonic_now();
            let (geometry, output, error) = match provider.as_mut().map(|p| p.window_geometry(q)) {
                Some(Ok(g)) => (
                    g.as_ref().map(|g| {
                        let mut fg = g.frame_geometry(w, h);
                        fg.measured_at = measured_at;
                        fg
                    }),
                    g.and_then(|g| g.output_rect),
                    None,
                ),
                Some(Err(e)) => (None, None, Some(e.to_string())),
                None => (None, None, None),
            };
            {
                let mut s = link.lock();
                s.queries += 1;
                if s.generation == generation {
                    s.result = Some(Measured {
                        generation,
                        size: (w, h),
                        geometry,
                        output,
                    });
                    if error.is_some() {
                        s.last_error = error;
                    }
                }
            }
            link.published.notify_all();
            done = Some((generation, (w, h)));
            last = Some(started);
            muted = why == Due::Event && wait(&mut wake, provider.as_deref(), Duration::ZERO);
        }
        // Watch the provider only while it can be queried: nothing reads
        // its descriptors otherwise (module docs).
        let (timeout, watched) = match (size, last) {
            (Some(_), Some(t)) => (
                interval.saturating_sub(t.elapsed()),
                provider.as_deref().filter(|_| !muted),
            ),
            _ => (IDLE_WAIT, None),
        };
        event = wait(&mut wake, watched, timeout);
        if event && let Some(t) = last {
            std::thread::sleep(MIN_EVENT_GAP.saturating_sub(t.elapsed()));
        }
    }
}

/// Why the thread queries.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Due {
    /// A new query or frame size, or the first query.
    Changed,
    /// The interval elapsed.
    Cadence,
    /// A provider's descriptor turned readable.
    Event,
}

/// Wait until woken, a provider's event descriptor is readable, or
/// `timeout`. True when a provider had news.
fn wait(wake: &mut UnixStream, provider: Option<&dyn GeometryProvider>, timeout: Duration) -> bool {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    let (woken, news) = {
        let theirs = provider.map(|p| p.event_fds()).unwrap_or_default();
        let mut fds = Vec::with_capacity(theirs.len() + 1);
        fds.push(PollFd::from_borrowed_fd(wake.as_fd(), PollFlags::IN));
        fds.extend(
            theirs
                .iter()
                .map(|fd| PollFd::from_borrowed_fd(*fd, PollFlags::IN)),
        );
        let ts = Timespec {
            tv_sec: timeout.as_secs() as i64,
            tv_nsec: i64::from(timeout.subsec_nanos()),
        };
        if poll(&mut fds, Some(&ts)).is_err() {
            return false;
        }
        (
            !fds[0].revents().is_empty(),
            fds[1..].iter().any(|f| !f.revents().is_empty()),
        )
    };
    if woken {
        // Drain: stops at WouldBlock, or at EOF once the tracker is gone
        // (its `stop` flag says so).
        let mut buf = [0u8; 64];
        while matches!(wake.read(&mut buf), Ok(n) if n > 0) {}
    }
    news
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::{GeometryError, WindowGeometry};
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Answers at once, counting its queries, with a rectangle sized from
    /// the frame.
    struct Counting(Arc<AtomicUsize>);
    impl GeometryProvider for Counting {
        fn id(&self) -> &'static str {
            "counting"
        }
        fn window_geometry(
            &mut self,
            q: &WindowQuery,
        ) -> Result<Option<WindowGeometry>, GeometryError> {
            self.0.fetch_add(1, Ordering::SeqCst);
            let (w, h) = q.frame_size.unwrap_or((0, 0));
            Ok(Some(WindowGeometry {
                rect: Rect::new(100.0, 50.0, w as f32 / 2.0, h as f32 / 2.0),
                decorated: None,
                output: Some("OUT-1".into()),
                output_rect: Some(Rect::new(0.0, 0.0, 1920.0, 1080.0)),
                fullscreen: false,
                source: "counting",
            }))
        }
    }

    fn tracker(interval: Duration) -> (FrameGeometryTracker, Arc<AtomicUsize>) {
        let n = Arc::new(AtomicUsize::new(0));
        let mut t = FrameGeometryTracker::new(interval);
        t.set_provider(Some(Box::new(Counting(Arc::clone(&n)))));
        t.reset(Some(WindowQuery::by_title("game")));
        (t, n)
    }

    #[test]
    fn the_setup_path_waits_for_the_first_answer_and_frames_read_it() {
        let (mut t, n) = tracker(Duration::from_secs(60));
        t.prime_with(Some((1600, 1200)), Duration::from_secs(5));
        let g = t.geometry_for(1600, 1200).unwrap();
        assert_eq!(g.content, Rect::new(100.0, 50.0, 800.0, 600.0));
        assert_eq!((g.scale_x, g.scale_y), (2.0, 2.0));
        // Many frames, one query (the interval is long).
        for _ in 0..100 {
            t.geometry_for(1600, 1200);
        }
        assert_eq!(n.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_resize_is_measured_again_and_bridged_meanwhile() {
        let (mut t, n) = tracker(Duration::from_secs(60));
        t.prime_with(Some((1600, 1200)), Duration::from_secs(5));
        let old = t.geometry_for(1600, 1200).unwrap();
        // The first frame at the new size: the old answer, kept at its
        // origin and scale, stamped as old as it is.
        let bridged = t.geometry_for(2000, 1200).unwrap();
        if n.load(Ordering::SeqCst) == 1 {
            assert_eq!(bridged.logical, Rect::new(100.0, 50.0, 1000.0, 600.0));
            assert_eq!(bridged.measured_at, old.measured_at);
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        while n.load(Ordering::SeqCst) < 2 {
            assert!(Instant::now() < deadline, "the new size was never measured");
            std::thread::sleep(Duration::from_millis(5));
        }
        std::thread::sleep(Duration::from_millis(20));
        let g = t.geometry_for(2000, 1200).unwrap();
        assert_eq!(g.content, Rect::new(100.0, 50.0, 1000.0, 600.0));
        assert!(g.measured_at > old.measured_at);
    }

    #[test]
    fn the_cadence_measures_again_while_nothing_changes() {
        let (mut t, n) = tracker(Duration::from_millis(30));
        t.prime_with(Some((800, 600)), Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(400));
        assert!(
            n.load(Ordering::SeqCst) >= 4,
            "{}",
            n.load(Ordering::SeqCst)
        );
        let g = t.geometry_for(800, 600).unwrap();
        assert!(
            crate::clock::monotonic_now().saturating_sub(g.measured_at)
                < Duration::from_millis(200)
        );
    }

    #[test]
    fn a_reset_drops_the_old_answer_and_none_stops() {
        let (mut t, _) = tracker(Duration::from_secs(60));
        t.prime_with(Some((800, 600)), Duration::from_secs(5));
        assert!(t.geometry_for(800, 600).is_some());
        t.reset(Some(WindowQuery::by_title("other")));
        // Never the other window's answer.
        let g = t.geometry_for(800, 600);
        assert!(g.is_none() || g.is_some_and(|g| g.provider == "counting"));
        t.reset(None);
        assert_eq!(t.geometry_for(800, 600), None);
    }

    #[test]
    fn no_provider_means_no_geometry_and_no_thread() {
        let mut t = FrameGeometryTracker::new(Duration::from_millis(250));
        t.set_provider(None);
        t.reset(Some(WindowQuery::by_title("game")));
        t.prime_with(Some((800, 600)), Duration::from_millis(100));
        assert!(t.wake.is_none());
        assert_eq!(t.geometry_for(800, 600), None);
    }

    /// Answers like [`Counting`] but never reads its event socket, which
    /// stays readable: COSMIC's socket after a change to any window, while
    /// nothing queries (or a provider that doesn't read its own).
    struct Chatty {
        answers: Counting,
        readable: UnixStream,
        _peer: UnixStream,
    }
    impl GeometryProvider for Chatty {
        fn id(&self) -> &'static str {
            "counting"
        }
        fn window_geometry(
            &mut self,
            q: &WindowQuery,
        ) -> Result<Option<WindowGeometry>, GeometryError> {
            self.answers.window_geometry(q)
        }
        fn event_fds(&self) -> Vec<std::os::fd::BorrowedFd<'_>> {
            vec![self.readable.as_fd()]
        }
    }

    /// Passes through the thread's loop during `d`.
    fn loops_during(t: &FrameGeometryTracker, d: Duration) -> u64 {
        let before = t.link.lock().loops;
        std::thread::sleep(d);
        t.link.lock().loops - before
    }

    #[test]
    fn a_readable_provider_socket_never_makes_the_thread_spin() {
        let (readable, mut peer) = UnixStream::pair().unwrap();
        peer.write_all(b"x").unwrap();
        let n = Arc::new(AtomicUsize::new(0));
        let mut t = FrameGeometryTracker::new(Duration::from_secs(60));
        t.set_provider(Some(Box::new(Chatty {
            answers: Counting(Arc::clone(&n)),
            readable,
            _peer: peer,
        })));
        t.reset(Some(WindowQuery::by_title("game")));
        t.prime_with(Some((800, 600)), Duration::from_secs(5));
        assert!(t.geometry_for(800, 600).is_some());
        let spin = Duration::from_millis(300);
        // Capturing: the event's query left the socket readable, so it is
        // ignored until the cadence (60 s here), not queried at 60 Hz.
        let asked = n.load(Ordering::SeqCst);
        let capturing = loops_during(&t, spin);
        let queries = n.load(Ordering::SeqCst) - asked;
        // Paused: stop() on a source kept alive.
        t.pause();
        let paused = loops_during(&t, spin);
        // No query: a window-capturing source restarted on an output.
        t.prime_with(Some((800, 600)), Duration::from_secs(5));
        t.reset(None);
        let no_query = loops_during(&t, spin);
        assert!(
            capturing <= 5 && queries <= 2 && paused <= 5 && no_query <= 5,
            "loops in {spin:?}: capturing {capturing} ({queries} queries), \
             paused {paused}, no query {no_query}"
        );
        // Still answers once capturing again.
        t.reset(Some(WindowQuery::by_title("game")));
        t.prime_with(Some((800, 600)), Duration::from_secs(5));
        assert!(t.geometry_for(800, 600).is_some());
    }

    /// A game on a 1920×1080 output: fullscreen when its frame is the
    /// output's size, else a window at 200,150. A query for any other size
    /// than the first waits while the test holds `gate`, so the test sees
    /// the frames between a state change and its measure.
    struct Stateful {
        queries: Arc<AtomicUsize>,
        gate: Arc<Mutex<()>>,
        first: Option<(u32, u32)>,
    }
    impl GeometryProvider for Stateful {
        fn id(&self) -> &'static str {
            "stateful"
        }
        fn window_geometry(
            &mut self,
            q: &WindowQuery,
        ) -> Result<Option<WindowGeometry>, GeometryError> {
            let (w, h) = q.frame_size.unwrap_or((0, 0));
            if *self.first.get_or_insert((w, h)) != (w, h) {
                drop(self.gate.lock().unwrap_or_else(|e| e.into_inner()));
            }
            self.queries.fetch_add(1, Ordering::SeqCst);
            let fullscreen = (w, h) == (1920, 1080);
            let rect = if fullscreen {
                Rect::new(0.0, 0.0, 1920.0, 1080.0)
            } else {
                Rect::new(200.0, 150.0, w as f32, h as f32)
            };
            Ok(Some(WindowGeometry {
                rect,
                decorated: None,
                output: Some("OUT-1".into()),
                output_rect: Some(Rect::new(0.0, 0.0, 1920.0, 1080.0)),
                fullscreen,
                source: "stateful",
            }))
        }
    }

    /// Primes at `from`, then shows frames of `to` while the provider is
    /// held: returns what those frames carried, then what they carry once
    /// `to` is measured.
    fn across(from: (u32, u32), to: (u32, u32)) -> (Option<FrameGeometry>, FrameGeometry) {
        let queries = Arc::new(AtomicUsize::new(0));
        let gate = Arc::new(Mutex::new(()));
        let mut t = FrameGeometryTracker::new(Duration::from_secs(60));
        t.set_provider(Some(Box::new(Stateful {
            queries: Arc::clone(&queries),
            gate: Arc::clone(&gate),
            first: None,
        })));
        t.reset(Some(WindowQuery::by_title("game")));
        t.prime_with(Some(from), Duration::from_secs(5));
        assert!(t.geometry_for(from.0, from.1).is_some());
        let held = gate.lock().unwrap();
        let between = t.geometry_for(to.0, to.1);
        for _ in 0..10 {
            assert_eq!(t.geometry_for(to.0, to.1), between);
        }
        assert_eq!(queries.load(Ordering::SeqCst), 1);
        drop(held);
        let deadline = Instant::now() + Duration::from_secs(5);
        while queries.load(Ordering::SeqCst) < 2 {
            assert!(Instant::now() < deadline, "the new size was never measured");
            std::thread::sleep(Duration::from_millis(5));
        }
        std::thread::sleep(Duration::from_millis(20));
        (between, t.geometry_for(to.0, to.1).unwrap())
    }

    #[test]
    fn leaving_fullscreen_never_carries_the_fullscreen_place_to_the_window() {
        let (between, after) = across((1920, 1080), (1120, 665));
        // The old code passed the fullscreen answer on: 1120×665 at 0,0.
        assert_eq!(between, None, "a frame claimed the old fullscreen place");
        assert_eq!(after.logical, Rect::new(200.0, 150.0, 1120.0, 665.0));
        assert!(!after.fullscreen);
    }

    #[test]
    fn entering_fullscreen_never_carries_the_windows_place_to_it() {
        let (between, after) = across((1120, 665), (1920, 1080));
        // The old code kept the window's origin: 1920×1080 at 200,150.
        assert_eq!(between, None, "a frame claimed the old window's place");
        assert_eq!(after.logical, Rect::new(0.0, 0.0, 1920.0, 1080.0));
        assert!(after.fullscreen);
    }

    #[test]
    fn a_plain_resize_is_still_bridged_at_the_old_origin() {
        let (between, after) = across((1120, 665), (1280, 720));
        let between = between.expect("a resize keeps its origin meanwhile");
        assert_eq!(between.logical, Rect::new(200.0, 150.0, 1280.0, 720.0));
        assert!(between.measured_at < after.measured_at);
        assert_eq!(after.logical, Rect::new(200.0, 150.0, 1280.0, 720.0));
    }
}
