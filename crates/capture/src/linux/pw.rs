//! A PipeWire video stream on its own thread, for the portal backend.
//!
//! The portal hands out a PipeWire remote fd and a node id. This thread
//! connects to the node, negotiates 32-bit RGB in shared memory (no dmabuf),
//! asks for the header, damage and crop metadata, and copies each buffer into
//! a one-frame slot. When the consumer is slower than the producer the slot
//! keeps the newest pixels and the union of the damage, so no change is lost.

use std::cell::RefCell;
use std::os::fd::OwnedFd;
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Duration;

use iwr_core::Rect;
use pipewire as pw;
use pw::spa;
use pw::spa::pod::{ChoiceValue, Object, Pod, Property, PropertyFlags, Value};
use pw::spa::sys as spa_sys;
use pw::spa::utils::{Choice, ChoiceEnum, ChoiceFlags, Fraction, Id, Rectangle, SpaTypes};

use crate::PixelFormat;
use crate::frame::{FrameData, FramePool, PixelRect, Transform};

/// A buffer copied out of the stream, before pacing and conversion.
#[derive(Debug, Clone)]
pub struct RawFrame {
    /// The buffer's size, which `damage` and `crop` refer to.
    pub width: u32,
    pub height: u32,
    pub format: PixelFormat,
    /// The pixels of `data_rect`, tightly packed (stride `data_rect.width * 4`),
    /// in a buffer from the stream's pool.
    pub data: Vec<u8>,
    /// The part of the buffer `data` holds: the stream's crop
    /// ([`effective_crop`]) when there is one, else the whole buffer. Only
    /// that part is copied out of the PipeWire buffer.
    pub data_rect: PixelRect,
    /// From `SPA_META_VideoDamage`, in buffer pixels. `None`: the producer
    /// sent no damage (or the buffer carried no valid region), so the change
    /// is unknown.
    pub damage: Option<Vec<Rect>>,
    /// From `SPA_META_VideoCrop`: the valid part of the buffer.
    pub crop: Option<Rect>,
    /// `SPA_META_Header.pts`, nanoseconds (clock unknown until normalised).
    pub pts: Option<Duration>,
    /// Buffers merged into this one because the consumer was slower.
    pub merged: u32,
}

/// What the stream thread saw, for logs and tests.
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct PwStats {
    pub format: Option<String>,
    pub size: Option<(u32, u32)>,
    pub buffers: u64,
    pub buffers_empty: u64,
    pub buffers_with_damage_meta: u64,
    pub buffers_with_damage_regions: u64,
    pub buffers_with_crop: u64,
    pub buffers_with_pts: u64,
    pub buffers_merged: u64,
    pub data_types: Vec<String>,
    pub state: String,
    /// The `node.name` of the node the stream reads, from the remote's
    /// registry. KWin names a window's node `kwin-screencast-<desktop file
    /// name>`: the only hint the KDE portal gives of which window was picked.
    pub node_name: Option<String>,
    /// The node's `media.name`, for the logs.
    pub node_media_name: Option<String>,
}

#[derive(Default)]
struct Slot {
    frame: Option<RawFrame>,
    error: Option<String>,
    ended: bool,
    stats: PwStats,
    /// Buffers for the copies out of the stream, handed back by the
    /// consumer ([`PwStream::recycle`]) and by merges.
    pool: FramePool,
}

/// The crop a frame takes of a `width`x`height` buffer: the stream's
/// `SPA_META_VideoCrop`, unless it is the size of the whole buffer.
pub fn effective_crop(width: u32, height: u32, crop: Option<Rect>) -> Option<Rect> {
    crop.filter(|c| (c.width as u32, c.height as u32) != (width, height))
}

pub struct Shared {
    slot: Mutex<Slot>,
    cond: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Slot> {
        self.slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// What the consumer can take from the slot.
pub enum Taken {
    Frame(RawFrame),
    Nothing,
    Ended(String),
}

pub struct PwStream {
    shared: Arc<Shared>,
    quit: pw::channel::Sender<()>,
    thread: Option<JoinHandle<()>>,
}

impl PwStream {
    /// Connect to `node_id` on the remote `fd`. Returns once the stream is
    /// connected (frames follow asynchronously).
    pub fn start(fd: OwnedFd, node_id: u32, max_fps: u32) -> Result<Self, String> {
        let shared = Arc::new(Shared {
            slot: Mutex::new(Slot::default()),
            cond: Condvar::new(),
        });
        let (quit_tx, quit_rx) = pw::channel::channel::<()>();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<(), String>>();
        let sh = shared.clone();
        let thread = std::thread::Builder::new()
            .name("iwr-pipewire".into())
            .spawn(move || {
                if let Err(e) = run(fd, node_id, max_fps, sh.clone(), quit_rx, &ready_tx) {
                    let _ = ready_tx.send(Err(e.clone()));
                    let mut s = sh.lock();
                    s.error = Some(e);
                    s.ended = true;
                    sh.cond.notify_all();
                }
            })
            .map_err(|e| format!("spawning the PipeWire thread: {e}"))?;
        match ready_rx.recv_timeout(Duration::from_secs(10)) {
            Ok(Ok(())) => Ok(Self {
                shared,
                quit: quit_tx,
                thread: Some(thread),
            }),
            Ok(Err(e)) => {
                let _ = thread.join();
                Err(e)
            }
            Err(_) => {
                let _ = quit_tx.send(());
                Err("the PipeWire stream did not connect within 10 s".into())
            }
        }
    }

    /// Wait up to `timeout` for a buffer; take it if one is there.
    pub fn take(&self, timeout: Duration) -> Taken {
        let mut s = self.shared.lock();
        if s.frame.is_none() && !s.ended && !timeout.is_zero() {
            s = self
                .shared
                .cond
                .wait_timeout_while(s, timeout, |s| s.frame.is_none() && !s.ended)
                .map(|(g, _)| g)
                .unwrap_or_else(|e| e.into_inner().0);
        }
        if let Some(f) = s.frame.take() {
            return Taken::Frame(f);
        }
        if s.ended {
            return Taken::Ended(
                s.error
                    .clone()
                    .unwrap_or_else(|| "the PipeWire stream ended".into()),
            );
        }
        Taken::Nothing
    }

    pub fn stats(&self) -> PwStats {
        self.shared.lock().stats.clone()
    }

    /// Wait up to `timeout` for the target node's name and the stream's
    /// size (both come within milliseconds of connecting), and return what
    /// is known by then. For the stream's start only, never per frame.
    pub fn wait_details(&self, timeout: Duration) -> PwStats {
        let s = self.shared.lock();
        let s = self
            .shared
            .cond
            .wait_timeout_while(s, timeout, |s| {
                (s.stats.node_name.is_none() || s.stats.size.is_none()) && !s.ended
            })
            .map(|(g, _)| g)
            .unwrap_or_else(|e| e.into_inner().0);
        s.stats.clone()
    }

    /// Give a delivered frame's pixels back for the next copy: reused once
    /// nothing else shares them.
    pub fn recycle(&self, data: FrameData) {
        self.shared.lock().pool.recycle(data);
    }
}

impl Drop for PwStream {
    fn drop(&mut self) {
        let _ = self.quit.send(());
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

struct UserData {
    format: spa::param::video::VideoInfoRaw,
    shared: Arc<Shared>,
}

fn serialize(value: Value) -> Result<Vec<u8>, String> {
    spa::pod::serialize::PodSerializer::serialize(std::io::Cursor::new(Vec::new()), &value)
        .map(|(c, _)| c.into_inner())
        .map_err(|e| format!("pod serialisation: {e:?}"))
}

fn prop(key: u32, value: Value) -> Property {
    Property {
        key,
        flags: PropertyFlags::empty(),
        value,
    }
}

fn enum_format(max_fps: u32) -> Value {
    use spa::param::format::{FormatProperties, MediaSubtype, MediaType};
    use spa::param::video::VideoFormat;
    let formats = vec![
        Id(VideoFormat::BGRx.as_raw()),
        Id(VideoFormat::BGRA.as_raw()),
        Id(VideoFormat::RGBx.as_raw()),
        Id(VideoFormat::RGBA.as_raw()),
    ];
    Value::Object(Object {
        type_: SpaTypes::ObjectParamFormat.as_raw(),
        id: spa_sys::SPA_PARAM_EnumFormat,
        properties: vec![
            prop(
                FormatProperties::MediaType.as_raw(),
                Value::Id(Id(MediaType::Video.as_raw())),
            ),
            prop(
                FormatProperties::MediaSubtype.as_raw(),
                Value::Id(Id(MediaSubtype::Raw.as_raw())),
            ),
            prop(
                FormatProperties::VideoFormat.as_raw(),
                Value::Choice(ChoiceValue::Id(Choice(
                    ChoiceFlags::empty(),
                    ChoiceEnum::Enum {
                        default: formats[0],
                        alternatives: formats,
                    },
                ))),
            ),
            prop(
                FormatProperties::VideoSize.as_raw(),
                Value::Choice(ChoiceValue::Rectangle(Choice(
                    ChoiceFlags::empty(),
                    ChoiceEnum::Range {
                        default: Rectangle {
                            width: 1280,
                            height: 800,
                        },
                        min: Rectangle {
                            width: 1,
                            height: 1,
                        },
                        max: Rectangle {
                            width: 16384,
                            height: 16384,
                        },
                    },
                ))),
            ),
            prop(
                FormatProperties::VideoFramerate.as_raw(),
                Value::Choice(ChoiceValue::Fraction(Choice(
                    ChoiceFlags::empty(),
                    ChoiceEnum::Range {
                        default: Fraction {
                            num: max_fps.max(1),
                            denom: 1,
                        },
                        min: Fraction { num: 0, denom: 1 },
                        max: Fraction { num: 360, denom: 1 },
                    },
                ))),
            ),
        ],
    })
}

fn region_size() -> i32 {
    std::mem::size_of::<spa_sys::spa_meta_region>() as i32
}

fn meta_param(kind: u32, size: Value) -> Value {
    Value::Object(Object {
        type_: SpaTypes::ObjectParamMeta.as_raw(),
        id: spa_sys::SPA_PARAM_Meta,
        properties: vec![
            prop(spa_sys::SPA_PARAM_META_type, Value::Id(Id(kind))),
            prop(spa_sys::SPA_PARAM_META_size, size),
        ],
    })
}

/// Buffers in shared memory, plus header, damage and crop metadata.
fn buffer_params() -> Result<Vec<Vec<u8>>, String> {
    let shm = (1 << spa_sys::SPA_DATA_MemPtr) | (1 << spa_sys::SPA_DATA_MemFd);
    let buffers = Value::Object(Object {
        type_: SpaTypes::ObjectParamBuffers.as_raw(),
        id: spa_sys::SPA_PARAM_Buffers,
        properties: vec![
            prop(
                spa_sys::SPA_PARAM_BUFFERS_buffers,
                Value::Choice(ChoiceValue::Int(Choice(
                    ChoiceFlags::empty(),
                    ChoiceEnum::Range {
                        default: 4,
                        min: 2,
                        max: 16,
                    },
                ))),
            ),
            prop(
                spa_sys::SPA_PARAM_BUFFERS_dataType,
                Value::Choice(ChoiceValue::Int(Choice(
                    ChoiceFlags::empty(),
                    ChoiceEnum::Flags {
                        default: shm,
                        flags: vec![],
                    },
                ))),
            ),
        ],
    });
    let header = meta_param(
        spa_sys::SPA_META_Header,
        Value::Int(std::mem::size_of::<spa_sys::spa_meta_header>() as i32),
    );
    let damage = meta_param(
        spa_sys::SPA_META_VideoDamage,
        Value::Choice(ChoiceValue::Int(Choice(
            ChoiceFlags::empty(),
            ChoiceEnum::Range {
                default: region_size() * 16,
                min: region_size(),
                max: region_size() * 16,
            },
        ))),
    );
    let crop = meta_param(spa_sys::SPA_META_VideoCrop, Value::Int(region_size()));
    [buffers, header, damage, crop]
        .into_iter()
        .map(serialize)
        .collect()
}

fn pixel_format(f: spa::param::video::VideoFormat) -> Option<PixelFormat> {
    use spa::param::video::VideoFormat as V;
    match f {
        V::BGRx => Some(PixelFormat::Bgrx8),
        V::BGRA => Some(PixelFormat::Bgra8),
        V::RGBx => Some(PixelFormat::Rgbx8),
        V::RGBA => Some(PixelFormat::Rgba8),
        _ => None,
    }
}

fn region_rect(r: &spa_sys::spa_meta_region) -> Option<Rect> {
    let (w, h) = (r.region.size.width, r.region.size.height);
    (w > 0 && h > 0).then(|| {
        Rect::new(
            r.region.position.x as f32,
            r.region.position.y as f32,
            w as f32,
            h as f32,
        )
    })
}

/// Copy the buffer at the head of the stream's queue into the slot.
fn on_process(stream: &pw::stream::Stream, ud: &mut UserData) {
    // SAFETY: dequeue_raw_buffer returns a buffer owned by the stream until we
    // queue it back below, or null when none is ready.
    let pwb = unsafe { stream.dequeue_raw_buffer() };
    if pwb.is_null() {
        return;
    }
    let shared = &ud.shared;
    // SAFETY: pwb is a valid pw_buffer until queue_raw_buffer; its spa_buffer,
    // metas and datas arrays are valid for that long, and MAP_BUFFERS mapped
    // the data of shared-memory buffers.
    let copied = unsafe { copy_buffer(pwb, &ud.format, &mut |n| shared.lock().pool.take(n)) };
    // SAFETY: returning the buffer we dequeued above.
    unsafe { stream.queue_raw_buffer(pwb) };
    let mut s = shared.lock();
    s.stats.buffers += 1;
    let Some((frame, info)) = copied else {
        s.stats.buffers_empty += 1;
        return;
    };
    if info.damage_meta {
        s.stats.buffers_with_damage_meta += 1;
    }
    if frame.damage.as_ref().is_some_and(|d| !d.is_empty()) {
        s.stats.buffers_with_damage_regions += 1;
    }
    if frame.crop.is_some() {
        s.stats.buffers_with_crop += 1;
    }
    if frame.pts.is_some() {
        s.stats.buffers_with_pts += 1;
    }
    if !s.stats.data_types.contains(&info.data_type) {
        s.stats.data_types.push(info.data_type.clone());
    }
    let merged = match s.frame.take() {
        Some(old) if old.width == frame.width && old.height == frame.height => {
            s.stats.buffers_merged += 1;
            s.pool.give_vec(old.data);
            let damage = match (old.damage, frame.damage) {
                (Some(mut a), Some(b)) => {
                    a.extend(b);
                    Some(a)
                }
                _ => None,
            };
            RawFrame {
                damage,
                merged: old.merged + 1,
                ..frame
            }
        }
        // A size change: the new frame is complete on its own.
        Some(old) => {
            s.pool.give_vec(old.data);
            frame
        }
        None => frame,
    };
    s.frame = Some(merged);
    shared.cond.notify_all();
}

struct CopyInfo {
    damage_meta: bool,
    data_type: String,
}

/// Copy the buffer (only the stream's crop, when it has one) into a buffer
/// from `take`, which is called once, with the byte count, after every check.
///
/// # Safety
/// `pwb` must be a dequeued, not yet requeued buffer of a stream connected
/// with `MAP_BUFFERS`.
unsafe fn copy_buffer(
    pwb: *mut pw::sys::pw_buffer,
    format: &spa::param::video::VideoInfoRaw,
    take: &mut dyn FnMut(usize) -> Vec<u8>,
) -> Option<(RawFrame, CopyInfo)> {
    // SAFETY: per the function contract.
    let buf = unsafe { (*pwb).buffer };
    if buf.is_null() {
        return None;
    }
    // SAFETY: buf is valid (contract).
    let (n_metas, metas, n_datas, datas) =
        unsafe { ((*buf).n_metas, (*buf).metas, (*buf).n_datas, (*buf).datas) };
    let mut damage: Option<Vec<Rect>> = None;
    let mut damage_meta = false;
    let mut crop = None;
    let mut pts = None;
    let mut corrupted = false;
    for i in 0..n_metas as usize {
        // SAFETY: metas has n_metas entries.
        let m = unsafe { &*metas.add(i) };
        if m.data.is_null() {
            continue;
        }
        match m.type_ {
            spa_sys::SPA_META_Header
                if m.size as usize >= std::mem::size_of::<spa_sys::spa_meta_header>() =>
            {
                // SAFETY: the meta is a spa_meta_header of at least its size.
                let h = unsafe { &*(m.data as *const spa_sys::spa_meta_header) };
                if h.flags & spa_sys::SPA_META_HEADER_FLAG_CORRUPTED != 0 {
                    corrupted = true;
                }
                if h.pts > 0 {
                    pts = Some(Duration::from_nanos(h.pts as u64));
                }
            }
            spa_sys::SPA_META_VideoDamage => {
                damage_meta = true;
                let n = m.size as usize / std::mem::size_of::<spa_sys::spa_meta_region>();
                let regions = m.data as *const spa_sys::spa_meta_region;
                let mut v = vec![];
                for j in 0..n {
                    // SAFETY: the meta holds n regions.
                    let r = unsafe { &*regions.add(j) };
                    match region_rect(r) {
                        Some(rect) => v.push(rect),
                        None => break, // an invalid entry ends the array
                    }
                }
                // No valid region at all: the producer did not say what
                // changed, so treat it as unknown.
                damage = (!v.is_empty()).then_some(v);
            }
            spa_sys::SPA_META_VideoCrop
                if m.size as usize >= std::mem::size_of::<spa_sys::spa_meta_region>() =>
            {
                // SAFETY: the meta is one spa_meta_region.
                crop = region_rect(unsafe { &*(m.data as *const spa_sys::spa_meta_region) });
            }
            _ => {}
        }
    }
    if corrupted || n_datas == 0 || datas.is_null() {
        return None;
    }
    // SAFETY: datas has n_datas >= 1 entries.
    let d = unsafe { &*datas };
    if d.chunk.is_null() || d.data.is_null() {
        return None;
    }
    // SAFETY: chunk points to this data's chunk.
    let chunk = unsafe { &*d.chunk };
    let pf = pixel_format(format.format())?;
    let (w, h) = (format.size().width, format.size().height);
    if chunk.size == 0 || w == 0 || h == 0 {
        return None;
    }
    let stride = if chunk.stride > 0 {
        chunk.stride as u32
    } else {
        w * 4
    };
    let offset = chunk.offset as usize % (d.maxsize.max(1) as usize);
    let need = offset + (stride as usize) * (h as usize - 1) + (w as usize) * 4;
    if need > d.maxsize as usize || stride < w * 4 {
        return None;
    }
    // SAFETY: data is mapped and maxsize bytes long; we read within it.
    let src =
        unsafe { std::slice::from_raw_parts((d.data as *const u8).add(offset), need - offset) };
    // Only the stream's crop is copied, straight into a pooled buffer.
    let data_rect = match effective_crop(w, h, crop) {
        Some(c) => PixelRect::clamp(c, w, h),
        None => PixelRect::whole(w, h),
    };
    let mut data = take(data_rect.byte_len());
    Transform::Normal.apply_region_into(src, w, h, stride, data_rect, &mut data);
    let data_type = match d.type_ {
        spa_sys::SPA_DATA_MemPtr => "MemPtr",
        spa_sys::SPA_DATA_MemFd => "MemFd",
        spa_sys::SPA_DATA_DmaBuf => "DmaBuf",
        _ => "other",
    }
    .to_string();
    Some((
        RawFrame {
            width: w,
            height: h,
            format: pf,
            data,
            data_rect,
            damage,
            crop,
            pts,
            merged: 0,
        },
        CopyInfo {
            damage_meta,
            data_type,
        },
    ))
}

fn run(
    fd: OwnedFd,
    node_id: u32,
    max_fps: u32,
    shared: Arc<Shared>,
    quit: pw::channel::Receiver<()>,
    ready: &std::sync::mpsc::Sender<Result<(), String>>,
) -> Result<(), String> {
    pw::init();
    let mainloop =
        pw::main_loop::MainLoopRc::new(None).map_err(|e| format!("pw main loop: {e}"))?;
    let context =
        pw::context::ContextRc::new(&mainloop, None).map_err(|e| format!("pw context: {e}"))?;
    let core = context
        .connect_fd_rc(fd, None)
        .map_err(|e| format!("connecting to the portal's PipeWire remote: {e}"))?;
    // The target node's name. KWin names its stream (`media.name`), which
    // only the node's own info carries, so the node is bound; the registry's
    // global gives `node.name` (the compositor's process) at once.
    let registry = core
        .get_registry_rc()
        .map_err(|e| format!("pw registry: {e}"))?;
    let weak = registry.downgrade();
    let names = shared.clone();
    let bound: Rc<RefCell<Option<(pw::node::Node, pw::node::NodeListener)>>> = Rc::default();
    let keep = bound.clone();
    let _registry_listener = registry
        .add_listener_local()
        .global(move |g| {
            if g.id != node_id || keep.borrow().is_some() {
                return;
            }
            let global_name = g.props.and_then(|p| p.get("node.name")).map(str::to_string);
            let Some(node) = weak
                .upgrade()
                .and_then(|r| r.bind::<pw::node::Node, _>(g).ok())
            else {
                let mut s = names.lock();
                s.stats.node_name = global_name;
                names.cond.notify_all();
                return;
            };
            let info_names = names.clone();
            let listener = node
                .add_listener_local()
                .info(move |info| {
                    let props = info.props();
                    let get = |k: &str| props.and_then(|p| p.get(k)).map(str::to_string);
                    let name = get("media.name")
                        .filter(|n| n.starts_with("kwin-screencast-"))
                        .or_else(|| get("node.name"));
                    let mut s = info_names.lock();
                    if name.is_some() {
                        s.stats.node_name = name;
                    }
                    s.stats.node_media_name = get("media.name");
                    info_names.cond.notify_all();
                })
                .register();
            *keep.borrow_mut() = Some((node, listener));
        })
        .register();
    let stream = pw::stream::StreamRc::new(
        core,
        "iwannaread-capture",
        pw::properties::properties! {
            *pw::keys::MEDIA_TYPE => "Video",
            *pw::keys::MEDIA_CATEGORY => "Capture",
            *pw::keys::MEDIA_ROLE => "Screen",
        },
    )
    .map_err(|e| format!("pw stream: {e}"))?;
    let ud = UserData {
        format: Default::default(),
        shared: shared.clone(),
    };
    let _listener = stream
        .add_local_listener_with_user_data(ud)
        .state_changed(|_, ud, _old, new| {
            let mut s = ud.shared.lock();
            s.stats.state = format!("{new:?}");
            if let pw::stream::StreamState::Error(e) = &new {
                s.error = Some(format!("PipeWire stream error: {e}"));
                s.ended = true;
            }
            if matches!(new, pw::stream::StreamState::Unconnected) {
                s.ended = true;
            }
            ud.shared.cond.notify_all();
        })
        .param_changed(|stream, ud, id, param| {
            let Some(param) = param else { return };
            if id != spa::param::ParamType::Format.as_raw() {
                return;
            }
            if ud.format.parse(param).is_err() {
                return;
            }
            {
                let mut s = ud.shared.lock();
                s.stats.format = Some(format!("{:?}", ud.format.format()));
                s.stats.size = Some((ud.format.size().width, ud.format.size().height));
                ud.shared.cond.notify_all();
            }
            if let Ok(bytes) = buffer_params() {
                let mut pods: Vec<&Pod> = bytes.iter().filter_map(|b| Pod::from_bytes(b)).collect();
                let _ = stream.update_params(&mut pods);
            }
        })
        .process(on_process)
        .register()
        .map_err(|e| format!("pw listener: {e}"))?;
    let fmt = serialize(enum_format(max_fps))?;
    let pod = Pod::from_bytes(&fmt).ok_or("bad format pod")?;
    stream
        .connect(
            spa::utils::Direction::Input,
            Some(node_id),
            pw::stream::StreamFlags::AUTOCONNECT | pw::stream::StreamFlags::MAP_BUFFERS,
            &mut [pod],
        )
        .map_err(|e| format!("connecting the stream to node {node_id}: {e}"))?;
    let ml = mainloop.clone();
    let _quit = quit.attach(mainloop.loop_(), move |()| ml.quit());
    let _ = ready.send(Ok(()));
    mainloop.run();
    let _ = stream.disconnect();
    let mut s = shared.lock();
    s.ended = true;
    shared.cond.notify_all();
    Ok(())
}

/// `copy_buffer` reads PipeWire's C structs through raw pointers. These tests
/// build those structs in Rust memory, so `cargo miri test` can check every
/// read stays in bounds, aligned and within its borrow (the L0 "Miri on
/// unsafe" item):
///
/// ```text
/// nix develop .#nightly -c cargo miri test -p iwr-capture copy_buffer
/// ```
///
/// The fake buffer is only ever touched through one raw pointer, like the
/// real one: a `&mut` to the whole struct would invalidate the pointers inside
/// it (Miri's Stacked Borrows caught exactly that in a first version).
#[cfg(test)]
mod copy_buffer_tests {
    use std::ptr::addr_of_mut;

    use super::*;

    /// A fake dequeued buffer: one data plane and up to three metas.
    struct Fake {
        pixels: Vec<u8>,
        chunk: spa_sys::spa_chunk,
        data: spa_sys::spa_data,
        header: spa_sys::spa_meta_header,
        regions: [spa_sys::spa_meta_region; 3],
        crop: spa_sys::spa_meta_region,
        metas: [spa_sys::spa_meta; 3],
        buffer: spa_sys::spa_buffer,
        pw: pw::sys::pw_buffer,
    }

    /// Plain C structs only: all-zero is a valid (empty) value for each.
    fn z<T>() -> T {
        // SAFETY: only used for the bindgen C structs above, which are plain
        // integers and raw pointers.
        unsafe { std::mem::zeroed() }
    }

    fn region(x: i32, y: i32, w: u32, h: u32) -> spa_sys::spa_meta_region {
        spa_sys::spa_meta_region {
            region: spa_sys::spa_region {
                position: spa_sys::spa_point { x, y },
                size: spa_sys::spa_rectangle {
                    width: w,
                    height: h,
                },
            },
        }
    }

    /// A fake buffer of `pixels` laid out with `stride` from `offset`, with
    /// `maxsize` bytes mapped, wired up through raw pointers only. Free it
    /// with [`free`].
    fn fake(pixels: Vec<u8>, offset: u32, stride: i32, maxsize: u32) -> *mut Fake {
        let f = Box::into_raw(Box::new(Fake {
            pixels,
            chunk: z(),
            data: z(),
            header: z(),
            regions: [region(0, 0, 0, 0); 3],
            crop: region(0, 0, 0, 0),
            metas: [z(), z(), z()],
            buffer: z(),
            pw: z(),
        }));
        // SAFETY: f is a fresh, exclusively owned allocation.
        unsafe {
            (*f).chunk.offset = offset;
            (*f).chunk.stride = stride;
            (*f).chunk.size = maxsize - offset;
            (*f).data.type_ = spa_sys::SPA_DATA_MemPtr;
            (*f).data.maxsize = maxsize;
            (*f).data.data = (*f).pixels.as_mut_ptr().cast();
            (*f).data.chunk = addr_of_mut!((*f).chunk);
            (*f).buffer.n_datas = 1;
            (*f).buffer.datas = addr_of_mut!((*f).data);
            (*f).buffer.metas = addr_of_mut!((*f).metas).cast();
            (*f).pw.buffer = addr_of_mut!((*f).buffer);
        }
        f
    }

    /// Add a meta pointing at `data` (`size` bytes) to the buffer.
    ///
    /// # Safety
    /// `f` comes from [`fake`] and has room for another meta.
    unsafe fn add_meta(f: *mut Fake, type_: u32, data: *mut std::ffi::c_void, size: usize) {
        // SAFETY: per the contract.
        unsafe {
            let n = (*f).buffer.n_metas as usize;
            (*f).metas[n] = spa_sys::spa_meta {
                type_,
                size: size as u32,
                data,
            };
            (*f).buffer.n_metas += 1;
        }
    }

    /// # Safety
    /// `f` comes from [`fake`] and is not used afterwards.
    unsafe fn free(f: *mut Fake) {
        // SAFETY: per the contract.
        drop(unsafe { Box::from_raw(f) });
    }

    fn format(w: u32, h: u32) -> spa::param::video::VideoInfoRaw {
        let mut info = spa::param::video::VideoInfoRaw::new();
        info.set_format(spa::param::video::VideoFormat::BGRA);
        info.set_size(Rectangle {
            width: w,
            height: h,
        });
        info
    }

    /// `copy_buffer` with fresh buffers.
    ///
    /// # Safety
    /// As for `copy_buffer`.
    unsafe fn copy(
        pwb: *mut pw::sys::pw_buffer,
        format: &spa::param::video::VideoInfoRaw,
    ) -> Option<(RawFrame, CopyInfo)> {
        // SAFETY: per the contract.
        unsafe { copy_buffer(pwb, format, &mut |n| vec![0; n]) }
    }

    /// A `w`x`h` image laid out with `stride` from `offset` (padding 0xEE),
    /// pixel (x, y) = [x, y, 7, 255].
    fn padded(w: u32, h: u32, stride: usize, offset: usize) -> Vec<u8> {
        let mut px = vec![0xEEu8; offset + stride * h as usize];
        for y in 0..h as usize {
            for x in 0..w as usize {
                px[offset + y * stride + x * 4..][..4].copy_from_slice(&[x as u8, y as u8, 7, 255]);
            }
        }
        px
    }

    /// The pixels of `r` in a [`padded`] image, tightly packed.
    fn packed(r: PixelRect) -> Vec<u8> {
        (r.y..r.y + r.height)
            .flat_map(|y| (r.x..r.x + r.width).flat_map(move |x| [x as u8, y as u8, 7, 255]))
            .collect()
    }

    #[test]
    fn copies_padded_rows_without_their_padding() {
        // Odd sizes, a padded stride and bytes before the image.
        for (w, h, stride, offset) in [
            (4u32, 2u32, 20usize, 8usize),
            (37, 23, 160, 12),
            (1, 1, 4, 0),
        ] {
            let px = padded(w, h, stride, offset);
            let maxsize = px.len() as u32;
            let f = fake(px, offset as u32, stride as i32, maxsize);
            // SAFETY: f comes from fake() and is freed once.
            let (frame, _) = unsafe {
                let out = copy(addr_of_mut!((*f).pw), &format(w, h));
                free(f);
                out.unwrap()
            };
            let whole = PixelRect::whole(w, h);
            assert_eq!((frame.width, frame.height, frame.data_rect), (w, h, whole));
            assert_eq!(frame.data, packed(whole), "{w}x{h} stride {stride}");
        }
    }

    #[test]
    fn copies_only_the_crop_into_the_buffer_it_is_given() {
        let (w, h, stride, offset) = (37u32, 23u32, 164usize, 4usize);
        let px = padded(w, h, stride, offset);
        let maxsize = px.len() as u32;
        let f = fake(px, offset as u32, stride as i32, maxsize);
        let mut asked = vec![];
        let mut given = std::ptr::null();
        // SAFETY: f comes from fake() and is freed once.
        let (frame, _) = unsafe {
            (*f).crop = region(5, 3, 11, 7);
            add_meta(
                f,
                spa_sys::SPA_META_VideoCrop,
                addr_of_mut!((*f).crop).cast(),
                std::mem::size_of::<spa_sys::spa_meta_region>(),
            );
            let out = copy_buffer(addr_of_mut!((*f).pw), &format(w, h), &mut |n| {
                asked.push(n);
                let v = vec![0xAB; n];
                given = v.as_ptr();
                v
            });
            free(f);
            out.unwrap()
        };
        let crop = PixelRect {
            x: 5,
            y: 3,
            width: 11,
            height: 7,
        };
        assert_eq!(asked, vec![11 * 7 * 4], "one buffer, the crop's size");
        assert_eq!(frame.data.as_ptr(), given, "copied straight into it");
        assert_eq!((frame.width, frame.height, frame.data_rect), (w, h, crop));
        assert_eq!(frame.data, packed(crop));
        assert_eq!(frame.crop, Some(Rect::new(5.0, 3.0, 11.0, 7.0)));
    }

    #[test]
    fn a_stride_shorter_than_a_row_is_refused() {
        let f = fake(vec![0u8; 64], 0, 12, 64);
        // SAFETY: f comes from fake() and is freed once.
        let out = unsafe {
            let out = copy(addr_of_mut!((*f).pw), &format(4, 2));
            free(f);
            out
        };
        assert!(out.is_none());
    }

    #[test]
    fn reads_every_meta() {
        // 4x2 BGRA, stride 20 (4 bytes of padding), 8 bytes before the image.
        let (w, h, stride, offset) = (4u32, 2u32, 20usize, 8usize);
        let mut px = vec![0xEEu8; offset + stride * h as usize];
        for y in 0..h as usize {
            for x in 0..(w * 4) as usize {
                px[offset + y * stride + x] = (y * 16 + x) as u8;
            }
        }
        let maxsize = px.len() as u32;
        let f = fake(px, offset as u32, stride as i32, maxsize);
        // SAFETY: f comes from fake() and is freed once, at the end.
        let (frame, info) = unsafe {
            (*f).header.pts = 42_000;
            // Two damage regions, then an invalid one that ends the array.
            (*f).regions = [region(0, 0, 2, 1), region(2, 1, 2, 1), region(0, 0, 0, 0)];
            (*f).crop = region(1, 0, 3, 2);
            let region_size = std::mem::size_of::<spa_sys::spa_meta_region>();
            add_meta(
                f,
                spa_sys::SPA_META_Header,
                addr_of_mut!((*f).header).cast(),
                std::mem::size_of::<spa_sys::spa_meta_header>(),
            );
            add_meta(
                f,
                spa_sys::SPA_META_VideoDamage,
                addr_of_mut!((*f).regions).cast(),
                3 * region_size,
            );
            add_meta(
                f,
                spa_sys::SPA_META_VideoCrop,
                addr_of_mut!((*f).crop).cast(),
                region_size,
            );
            let out = copy(addr_of_mut!((*f).pw), &format(w, h));
            free(f);
            out.unwrap()
        };
        assert_eq!((frame.width, frame.height), (4, 2));
        // Only the crop (x 1..4, both rows) is copied, without the padding.
        let want: Vec<u8> = (0..2)
            .flat_map(|y| (4..16).map(move |x| (y * 16 + x) as u8))
            .collect();
        assert_eq!(frame.data, want, "the crop, rows without padding");
        assert_eq!(
            frame.damage,
            Some(vec![
                Rect::new(0.0, 0.0, 2.0, 1.0),
                Rect::new(2.0, 1.0, 2.0, 1.0)
            ])
        );
        assert_eq!(frame.crop, Some(Rect::new(1.0, 0.0, 3.0, 2.0)));
        assert_eq!(frame.pts, Some(Duration::from_nanos(42_000)));
        assert!(info.damage_meta);
        assert_eq!(info.data_type, "MemPtr");
    }

    #[test]
    fn refuses_reads_past_the_mapping() {
        // The chunk claims a 4x4 image but only 3 rows are mapped.
        let f = fake(vec![0u8; 16 * 3], 0, 16, 48);
        // SAFETY: f comes from fake() and is freed once.
        let out = unsafe {
            let out = copy(addr_of_mut!((*f).pw), &format(4, 4));
            free(f);
            out
        };
        assert!(out.is_none());
    }

    #[test]
    fn corrupted_or_empty_buffers_are_skipped() {
        let f = fake(vec![0u8; 32], 0, 16, 32);
        let g = fake(vec![0u8; 32], 0, 16, 32);
        // SAFETY: f and g come from fake() and are freed once.
        let (corrupted, empty) = unsafe {
            (*f).header.flags = spa_sys::SPA_META_HEADER_FLAG_CORRUPTED;
            add_meta(
                f,
                spa_sys::SPA_META_Header,
                addr_of_mut!((*f).header).cast(),
                std::mem::size_of::<spa_sys::spa_meta_header>(),
            );
            (*g).buffer.n_datas = 0;
            let out = (
                copy(addr_of_mut!((*f).pw), &format(4, 2)).is_none(),
                copy(addr_of_mut!((*g).pw), &format(4, 2)).is_none(),
            );
            free(f);
            free(g);
            out
        };
        assert!(corrupted && empty);
    }

    #[test]
    fn damage_without_a_valid_region_means_unknown() {
        let f = fake(vec![0u8; 32], 0, 16, 32);
        // SAFETY: f comes from fake() and is freed once.
        let (frame, info) = unsafe {
            add_meta(
                f,
                spa_sys::SPA_META_VideoDamage,
                addr_of_mut!((*f).regions).cast(),
                std::mem::size_of::<spa_sys::spa_meta_region>(),
            );
            let out = copy(addr_of_mut!((*f).pw), &format(4, 2));
            free(f);
            out.unwrap()
        };
        assert_eq!(frame.damage, None);
        assert!(info.damage_meta);
    }
}
