//! xdg-desktop-portal ScreenCast (ashpd) with frames from PipeWire.
//!
//! Works on any desktop with a ScreenCast portal backend: KDE, GNOME, COSMIC,
//! wlroots (xdpw), and niri (through xdg-desktop-portal-gnome). The user picks
//! a window or a monitor once; with `persist_mode=2` the portal returns a
//! restore token, which is offered on the next start so the picker is skipped
//! while the backend can still match the window (Phase 0 spike: KDE across
//! game relaunches and compositor restarts; GNOME only for windows with a
//! `.desktop` match; COSMIC only while the same window instance lives).
//! The fresh token is saved after **every** `Start`.

use std::os::fd::OwnedFd;
use std::time::{Duration, Instant};

use ashpd::desktop::PersistMode;
use ashpd::desktop::screencast::{CursorMode, Screencast, SelectSourcesOptions, SourceType};
use ashpd::enumflags2::BitFlags;
use futures::StreamExt;
use iwr_core::Rect;

use super::geometry::run;
use super::pw::{PwStats, PwStream, RawFrame, Taken, effective_crop};
use crate::clock::{self, ClockSource};
use crate::frame::{FrameData, intersect};
use crate::geometry::{FrameGeometryTracker, GeometryProvider, WindowQuery, picked_window_query};
use crate::pacing::Pacer;
use crate::{
    CaptureCapabilities, CaptureError, CaptureSource, CaptureTarget, Frame, FrameGeometry, Pacing,
    RestoreTokenStore, SourceKind, WindowInfo,
};

/// Portal settings.
#[derive(Debug, Clone)]
pub struct PortalOptions {
    /// Host app id to register with the portal (`org.freedesktop.host.portal.Registry`),
    /// so restore permissions have an owner. A matching `.desktop` file must
    /// be installed, or registration fails (logged, not fatal).
    pub app_id: Option<String>,
    pub pacing: Pacing,
    /// Offer monitors in the picker too (`types = WINDOW | MONITOR`). Set
    /// false when only a window source will do (in-place overlays).
    pub allow_monitor: bool,
    /// How long `start` waits for the user to answer the picker.
    pub start_timeout: Duration,
    /// How long any other portal call (creating or closing the session,
    /// `SelectSources`, opening the PipeWire remote) may take before `start`
    /// fails. A hung portal must not block `start` or `stop` forever.
    pub call_timeout: Duration,
    /// How often a window's geometry is re-read while its frame size stays
    /// the same.
    pub geometry_interval: Duration,
}

impl Default for PortalOptions {
    fn default() -> Self {
        Self {
            app_id: None,
            pacing: Pacing::default(),
            allow_monitor: true,
            start_timeout: Duration::from_secs(300),
            call_timeout: Duration::from_secs(10),
            geometry_interval: Duration::from_millis(250),
        }
    }
}

/// What happened during `start` and since, for logs and tests.
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct PortalStats {
    pub portal_version: u32,
    pub registered_app_id: Option<String>,
    pub register_error: Option<String>,
    pub restore_token_offered: bool,
    pub restore_token_returned: bool,
    pub token_save_error: Option<String>,
    /// Round trip of the `Start` call (includes the user's picker time).
    pub start_ms: u64,
    pub source_type: Option<String>,
    pub stream_node_id: u32,
    pub stream_size: Option<(i32, i32)>,
    pub stream_position: Option<(i32, i32)>,
    pub stream_id: Option<String>,
    pub frames_delivered: u64,
    pub idle_delivered: u64,
    pub frames_damage_exact: u64,
    pub clock_monotonic: u64,
    pub clock_realtime: u64,
    pub clock_arrival: u64,
    pub geometry_queries: u64,
    pub geometry_error: Option<String>,
    /// The window looked for when the caller named none (a portal pick).
    pub geometry_query: Option<String>,
    pub pipewire: PwStats,
}

/// The portal proxy and session. zbus objects must be dropped inside a tokio
/// runtime (a dropped signal subscription spawns a task), so this closes the
/// session and drops both on the crate's runtime, whatever the exit path.
struct PortalSession(Option<(Screencast, ashpd::desktop::Session<Screencast>)>);

impl Drop for PortalSession {
    fn drop(&mut self) {
        if let Some((proxy, session)) = self.0.take() {
            let _ = run(async move {
                let _ = tokio::time::timeout(CLOSE_TIMEOUT, session.close()).await;
                drop(session);
                drop(proxy);
            });
        }
    }
}

struct Active {
    // Field order matters: the PipeWire stream stops before the session closes.
    stream: PwStream,
    // Held for its Drop (closes the session).
    _portal: PortalSession,
    kind: SourceKind,
    /// Monitor streams: the portal's position and size (logical).
    stream_logical: Option<Rect>,
    pacer: Pacer,
    last: Option<Frame>,
    /// The last raw buffer's size and crop: `last` may be a crop, so it
    /// cannot tell whether a new buffer changed size or crop.
    last_view: Option<View>,
    sequence: u64,
}

/// Capture through the ScreenCast portal. See the module docs.
pub struct PortalCapture {
    tokens: Box<dyn RestoreTokenStore>,
    options: PortalOptions,
    active: Option<Active>,
    stats: PortalStats,
    geometry: FrameGeometryTracker,
    /// The caller named the window ([`PortalCapture::set_window_query`]).
    /// Otherwise a window stream's geometry is looked for as a
    /// [picked](WindowQuery::picked) window.
    named: bool,
}

/// How long closing a session may take (it also runs from `stop` and `Drop`).
const CLOSE_TIMEOUT: Duration = Duration::from_secs(3);

/// Await a portal call for at most `limit`: a portal that hangs turns into an
/// error instead of blocking the caller forever.
async fn bounded<T>(
    what: &str,
    limit: Duration,
    call: impl std::future::Future<Output = T>,
) -> Result<T, CaptureError> {
    tokio::time::timeout(limit, call).await.map_err(|_| {
        CaptureError::Backend(format!("the portal did not answer {what} within {limit:?}"))
    })
}

fn portal_err(e: ashpd::Error) -> CaptureError {
    match e {
        ashpd::Error::Response(ashpd::desktop::ResponseError::Cancelled) => {
            CaptureError::PermissionDenied
        }
        ashpd::Error::Portal(ashpd::PortalError::Cancelled(_)) => CaptureError::PermissionDenied,
        e => CaptureError::Backend(format!("portal: {e}")),
    }
}

/// Register the host app id (needs a matching .desktop file). Returns
/// (registered id, error).
async fn register(app_id: Option<String>) -> (Option<String>, Option<String>) {
    let Some(id) = app_id else {
        return (None, None);
    };
    match ashpd::AppID::try_from(id.as_str()) {
        Ok(app) => match ashpd::register_host_app(app).await {
            Ok(()) => (Some(id), None),
            Err(e) => (None, Some(e.to_string())),
        },
        Err(e) => (None, Some(e.to_string())),
    }
}

/// SelectSources and Start (the picker, unless the token restores), then the
/// PipeWire remote. The fd is a separate result so the token from a
/// successful Start is saved even if opening the remote fails.
async fn negotiate(
    proxy: &Screencast,
    session: &ashpd::desktop::Session<Screencast>,
    types: BitFlags<SourceType>,
    token: Option<String>,
    timeout: Duration,
    call: Duration,
) -> Result<
    (
        ashpd::desktop::screencast::Streams,
        u64,
        Result<OwnedFd, CaptureError>,
    ),
    CaptureError,
> {
    bounded("SelectSources", call, async {
        proxy
            .select_sources(
                session,
                SelectSourcesOptions::default()
                    .set_cursor_mode(CursorMode::Hidden)
                    .set_sources(types)
                    .set_multiple(false)
                    .set_persist_mode(PersistMode::ExplicitlyRevoked)
                    .set_restore_token(token.as_deref()),
            )
            .await
            .map_err(portal_err)?
            .response()
            .map_err(portal_err)
    })
    .await??;
    // A backend that fails after the picker (niri without a GBM device, in the
    // harness) closes the session and never answers Start.
    let mut closed = bounded("subscribing to session close", call, async {
        session.receive_closed().await.map_err(portal_err)
    })
    .await??;
    let t0 = Instant::now();
    let started = tokio::select! {
        r = tokio::time::timeout(timeout, proxy.start(session, None, Default::default())) => {
            r.map_err(|_| {
                CaptureError::Backend(format!("no answer from the picker within {timeout:?}"))
            })?
        }
        _ = closed.next() => {
            return Err(CaptureError::Stopped(
                "the portal closed the session before Start answered (the backend failed)".into(),
            ));
        }
    };
    drop(closed);
    let streams = started
        .map_err(portal_err)?
        .response()
        .map_err(portal_err)?;
    let ms = t0.elapsed().as_millis() as u64;
    let fd = bounded("opening the PipeWire remote", call, async {
        proxy
            .open_pipe_wire_remote(session, Default::default())
            .await
            .map_err(portal_err)
    })
    .await
    .and_then(|r| r);
    Ok((streams, ms, fd))
}

/// What a raw buffer shows: its size and the crop the frame takes of it.
#[derive(Debug, Clone, Copy, PartialEq)]
struct View {
    size: (u32, u32),
    crop: Option<Rect>,
}

impl View {
    /// The view of a `width`x`height` buffer with the stream's crop, which
    /// is applied only when it is not the whole buffer.
    fn new(width: u32, height: u32, crop: Option<Rect>) -> Self {
        Self {
            size: (width, height),
            crop: effective_crop(width, height, crop),
        }
    }
}

/// Damage of a new raw buffer, in the buffer's own pixels. The first buffer,
/// and one whose size or crop differs from the previous buffer's (the
/// delivered frame's coordinates moved), is all damaged (exact); with no
/// damage metadata the whole buffer is damaged but not exact.
fn buffer_damage(prev: Option<View>, view: View, damage: Option<&[Rect]>) -> (Vec<Rect>, bool) {
    let size = view.size;
    let full = Rect::new(0.0, 0.0, size.0 as f32, size.1 as f32);
    match (damage, prev == Some(view)) {
        (_, false) => (vec![full], true),
        (Some(d), true) => (d.iter().filter_map(|r| intersect(r, &full)).collect(), true),
        (None, true) => (vec![full], false),
    }
}

impl PortalCapture {
    pub fn new(tokens: Box<dyn RestoreTokenStore>, options: PortalOptions) -> Self {
        let geometry = FrameGeometryTracker::new(options.geometry_interval);
        Self {
            tokens,
            options,
            active: None,
            stats: PortalStats::default(),
            geometry,
            named: false,
        }
    }

    pub fn stats(&self) -> PortalStats {
        let mut s = self.stats.clone();
        if let Some(a) = &self.active {
            s.pipewire = a.stream.stats();
        }
        s.geometry_queries = self.geometry.queries;
        s.geometry_error = self.geometry.last_error.clone();
        s
    }

    /// The portal does not say which window the user picked. Tell the
    /// backend (title / app id) so window frames carry
    /// [`Frame::geometry`]; without it only monitor streams do.
    pub fn set_window_query(&mut self, query: Option<WindowQuery>) {
        self.named = query.is_some();
        self.geometry.reset(query);
    }

    /// Use this geometry provider instead of
    /// [`detect_provider`](crate::geometry::detect_provider).
    pub fn set_geometry_provider(&mut self, provider: Option<Box<dyn GeometryProvider>>) {
        self.geometry.set_provider(provider);
    }

    fn open(&mut self, restore_key: &str, max_fps: u32) -> Result<(), CaptureError> {
        let token = match self.tokens.load(restore_key) {
            Ok(t) => t,
            Err(e) => {
                tracing::warn!(error = %e, "could not load the portal restore token");
                None
            }
        };
        self.stats = PortalStats {
            restore_token_offered: token.is_some(),
            ..PortalStats::default()
        };
        let types: BitFlags<SourceType> = if self.options.allow_monitor {
            SourceType::Window | SourceType::Monitor
        } else {
            SourceType::Window.into()
        };
        let app_id = self.options.app_id.clone();
        let timeout = self.options.start_timeout;
        let call = self.options.call_timeout;
        let (proxy, session, streams, start_ms, reg, fd) = run(async move {
            let reg = bounded("registering the app id", call, register(app_id))
                .await
                .unwrap_or_else(|e| (None, Some(e.to_string())));
            let proxy = bounded("opening the ScreenCast portal", call, async {
                Screencast::new().await.map_err(portal_err)
            })
            .await??;
            let session = bounded("creating the portal session", call, async {
                proxy
                    .create_session(Default::default())
                    .await
                    .map_err(portal_err)
            })
            .await??;
            match negotiate(&proxy, &session, types, token, timeout, call).await {
                Ok((streams, ms, fd)) => Ok((proxy, session, streams, ms, reg, fd)),
                Err(e) => {
                    // Do not leave a half-made session behind.
                    let _ = tokio::time::timeout(CLOSE_TIMEOUT, session.close()).await;
                    Err(e)
                }
            }
        })
        .map_err(CaptureError::Backend)??;
        self.stats.portal_version = proxy.version();
        // From here on, any early return closes the session on the runtime.
        let portal = PortalSession(Some((proxy, session)));
        self.stats.registered_app_id = reg.0;
        self.stats.register_error = reg.1;
        self.stats.start_ms = start_ms;
        // Tokens are single-use: save the fresh one (or forget the old one).
        let fresh = streams.restore_token();
        self.stats.restore_token_returned = fresh.is_some();
        if let Err(e) = self.tokens.save(restore_key, fresh) {
            self.stats.token_save_error = Some(e.to_string());
            tracing::warn!(error = %e, "could not save the portal restore token");
        }
        let Some(stream) = streams.streams().first() else {
            return Err(CaptureError::Backend(
                "the portal returned no stream".into(),
            ));
        };
        let kind = match stream.source_type() {
            Some(SourceType::Monitor) => SourceKind::Output,
            Some(SourceType::Window) => SourceKind::Window,
            // Virtual outputs or unknown: composited, so overlays can appear.
            _ => SourceKind::Output,
        };
        self.stats.source_type = stream.source_type().map(|t| format!("{t:?}"));
        self.stats.stream_node_id = stream.pipe_wire_node_id();
        self.stats.stream_size = stream.size();
        self.stats.stream_position = stream.position();
        self.stats.stream_id = stream.id().map(str::to_string);
        let stream_logical = match (kind, stream.position(), stream.size()) {
            (SourceKind::Output, Some((x, y)), Some((w, h))) => {
                Some(Rect::new(x as f32, y as f32, w as f32, h as f32))
            }
            _ => None,
        };
        let node = stream.pipe_wire_node_id();
        let fd = fd?;
        let pw = PwStream::start(fd, node, max_fps.max(1)).map_err(CaptureError::Backend)?;
        if kind == SourceKind::Window {
            // On the setup path: start the geometry thread and give it a
            // moment for the first answer (frames never wait for it). The
            // portal says nothing of which window was picked (KDE gives not
            // even its size): the node's name and the size come from
            // PipeWire within milliseconds.
            let details = pw.wait_details(Duration::from_secs(1));
            let size = stream
                .size()
                .map(|(w, h)| (w.max(0) as u32, h.max(0) as u32))
                .or(details.size);
            if !self.named {
                let query = picked_window_query(details.node_name.as_deref(), size);
                self.stats.geometry_query = Some(format!("{query:?}"));
                self.geometry.reset(Some(query));
            }
            self.geometry.prime_with(size, Duration::from_secs(1));
        }
        self.active = Some(Active {
            stream: pw,
            _portal: portal,
            kind,
            stream_logical,
            pacer: Pacer::new(Pacing {
                max_fps: max_fps.max(1),
                ..self.options.pacing
            }),
            last: None,
            last_view: None,
            sequence: 0,
        });
        Ok(())
    }

    fn convert(&mut self, raw: RawFrame) -> Option<Frame> {
        let a = self.active.as_mut()?;
        let view = View::new(raw.width, raw.height, raw.crop);
        let prev = a.last_view.replace(view);
        let mono_now = clock::monotonic_now();
        let (timestamp, src) = clock::normalise(raw.pts, mono_now, clock::realtime_now());
        match src {
            ClockSource::Monotonic => self.stats.clock_monotonic += 1,
            ClockSource::Realtime => self.stats.clock_realtime += 1,
            ClockSource::Arrival => self.stats.clock_arrival += 1,
        }
        let (damage, exact) = buffer_damage(prev, view, raw.damage.as_deref());
        let mut frame = Frame {
            width: raw.width,
            height: raw.height,
            stride: raw.width * 4,
            format: raw.format,
            data: FrameData::default(),
            damage,
            damage_exact: exact,
            timestamp,
            sequence: 0,
            source: a.kind,
            geometry: None,
        };
        // The stream thread copied only the crop (`raw.data_rect`): take its
        // pixels as they are and cut the rest of the frame to match.
        let data = raw.data.into();
        if view.crop.is_some() {
            frame = frame.cropped(raw.data_rect, data);
        } else {
            frame.data = data;
        }
        frame.geometry = match a.kind {
            SourceKind::Output => a.stream_logical.map(|r| {
                let mut g =
                    FrameGeometry::covering(r, r, frame.width, frame.height, "portal-stream");
                g.fullscreen = true;
                g
            }),
            SourceKind::Window => self.geometry.geometry_for(frame.width, frame.height),
            // Portal streams are windows or monitors, never external pictures.
            SourceKind::External => None,
        };
        Some(frame)
    }

    fn deliver(&mut self, mut f: Frame, now: Instant) -> Frame {
        if let Some(a) = self.active.as_mut() {
            f.sequence = a.sequence;
            a.sequence += 1;
            a.pacer.on_request(now);
            a.pacer.on_deliver(now);
            // The frame it replaces goes back to the stream thread for a later
            // copy, once the consumer has dropped it too.
            if let Some(old) = a.last.replace(f.clone())
                && !old.data.ptr_eq(&f.data)
            {
                a.stream.recycle(old.data);
            }
        }
        self.stats.frames_delivered += 1;
        if f.damage.is_empty() {
            self.stats.idle_delivered += 1;
        }
        if f.damage_exact && !f.damage.is_empty() {
            self.stats.frames_damage_exact += 1;
        }
        f
    }
}

impl CaptureSource for PortalCapture {
    fn id(&self) -> &'static str {
        "portal"
    }

    fn capabilities(&self) -> CaptureCapabilities {
        let window = self.active.as_ref().map(|a| a.kind == SourceKind::Window);
        CaptureCapabilities {
            window_capture: true,
            needs_user_consent_dialog: true,
            reports_damage: true,
            excludes_overlay: window.unwrap_or(false),
            lists_windows: false,
        }
    }

    fn list_windows(&mut self) -> Result<Vec<WindowInfo>, CaptureError> {
        Err(CaptureError::Unsupported(
            "the portal lists no windows: the user picks one (CaptureTarget::Picked)".into(),
        ))
    }

    fn start(&mut self, target: CaptureTarget, max_fps: u32) -> Result<(), CaptureError> {
        self.stop();
        let CaptureTarget::Picked { restore_key } = target else {
            return Err(CaptureError::Unsupported(
                "the portal captures what the user picks: use CaptureTarget::Picked".into(),
            ));
        };
        let fps = if max_fps > 0 {
            max_fps
        } else {
            self.options.pacing.max_fps
        };
        self.open(&restore_key, fps)
    }

    fn next_frame(&mut self, timeout: Duration) -> Result<Option<Frame>, CaptureError> {
        if self.active.is_none() {
            return Err(CaptureError::Backend("next_frame before start".into()));
        }
        let deadline = Instant::now() + timeout;
        loop {
            let now = Instant::now();
            let (gap_end, idle_at) = {
                let a = self
                    .active
                    .as_ref()
                    .ok_or_else(|| CaptureError::Backend("capture stopped".into()))?;
                (a.pacer.next_request_at(now), a.pacer.idle_due_at())
            };
            if idle_at.is_some_and(|t| now >= t)
                && let Some(mut f) = self.active.as_ref().and_then(|a| a.last.clone())
            {
                f.damage.clear();
                if f.source == SourceKind::Window {
                    f.geometry = self.geometry.geometry_for(f.width, f.height).or(f.geometry);
                }
                return Ok(Some(self.deliver(f, now)));
            }
            if now >= deadline {
                return Ok(None);
            }
            let mut wake = deadline;
            if let Some(t) = idle_at {
                wake = wake.min(t);
            }
            if now < gap_end {
                // Rate cap: buffers arriving meanwhile merge in the slot
                // (newest pixels, union of damage).
                std::thread::sleep(wake.min(gap_end).saturating_duration_since(now));
                continue;
            }
            let taken = match self.active.as_ref() {
                Some(a) => a.stream.take(wake.saturating_duration_since(now)),
                None => Taken::Nothing,
            };
            match taken {
                Taken::Frame(raw) => {
                    if let Some(f) = self.convert(raw) {
                        return Ok(Some(self.deliver(f, Instant::now())));
                    }
                }
                Taken::Ended(e) => return Err(CaptureError::Stopped(e)),
                Taken::Nothing => {}
            }
        }
    }

    fn stop(&mut self) {
        // No frames, no measuring: the geometry thread idles until the next start.
        self.geometry.pause();
        if let Some(a) = self.active.take() {
            self.stats.pipewire = a.stream.stats();
            drop(a);
        }
    }

    fn source_kind(&self) -> Option<SourceKind> {
        self.active.as_ref().map(|a| a.kind)
    }
}

impl Drop for PortalCapture {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_hung_portal_call_times_out() {
        let t0 = Instant::now();
        let r = bounded(
            "SelectSources",
            Duration::from_millis(50),
            std::future::pending::<()>(),
        )
        .await;
        assert!(matches!(r, Err(CaptureError::Backend(m)) if m.contains("SelectSources")));
        assert!(t0.elapsed() < Duration::from_secs(5));
    }

    #[tokio::test]
    async fn a_prompt_portal_call_passes_through() {
        let r = bounded("x", Duration::from_secs(5), async { 7 }).await;
        assert!(matches!(r, Ok(7)));
    }

    #[test]
    fn same_size_buffer_keeps_the_compositors_damage() {
        // A cropped session: the delivered frame is smaller than the raw
        // buffer, but `prev_size` is the raw size, so damage survives.
        let d = [Rect::new(10.0, 10.0, 20.0, 20.0)];
        let (damage, exact) = buffer_damage(
            Some(view(1920, 1080, None)),
            view(1920, 1080, None),
            Some(&d),
        );
        assert_eq!(damage, d.to_vec());
        assert!(exact);
    }

    #[test]
    fn first_and_resized_buffers_are_fully_damaged() {
        let d = [Rect::new(10.0, 10.0, 20.0, 20.0)];
        let full = vec![Rect::new(0.0, 0.0, 1920.0, 1080.0)];
        assert_eq!(
            buffer_damage(None, view(1920, 1080, None), Some(&d)),
            (full.clone(), true)
        );
        assert_eq!(
            buffer_damage(
                Some(view(1280, 720, None)),
                view(1920, 1080, None),
                Some(&d)
            ),
            (full, true)
        );
    }

    fn view(w: u32, h: u32, crop: Option<Rect>) -> View {
        View::new(w, h, crop)
    }

    #[test]
    fn a_moved_or_resized_crop_is_fully_damaged() {
        // The window moves inside a same-size monitor buffer: the old damage
        // is in coordinates the new crop no longer has.
        let d = [Rect::new(10.0, 10.0, 20.0, 20.0)];
        let full = vec![Rect::new(0.0, 0.0, 1920.0, 1080.0)];
        let at = |x: f32, w: f32| view(1920, 1080, Some(Rect::new(x, 40.0, w, 600.0)));
        assert_eq!(
            buffer_damage(Some(at(100.0, 800.0)), at(300.0, 800.0), Some(&d)),
            (full.clone(), true)
        );
        assert_eq!(
            buffer_damage(Some(at(100.0, 800.0)), at(100.0, 900.0), Some(&d)),
            (full.clone(), true)
        );
        assert_eq!(
            buffer_damage(Some(view(1920, 1080, None)), at(100.0, 800.0), Some(&d)),
            (full, true)
        );
        // An unchanged crop keeps the compositor's damage.
        assert_eq!(
            buffer_damage(Some(at(100.0, 800.0)), at(100.0, 800.0), Some(&d)),
            (d.to_vec(), true)
        );
        // A crop of the whole buffer is no crop at all.
        assert_eq!(
            view(1920, 1080, Some(Rect::new(0.0, 0.0, 1920.0, 1080.0))),
            view(1920, 1080, None)
        );
    }

    #[test]
    fn missing_damage_is_full_but_not_exact() {
        let (damage, exact) = buffer_damage(Some(view(64, 64, None)), view(64, 64, None), None);
        assert_eq!(damage, vec![Rect::new(0.0, 0.0, 64.0, 64.0)]);
        assert!(!exact);
    }
}
