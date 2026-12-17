//! Which graphics API draws the overlay.
//!
//! The overlay is a transparent layer-shell surface. A Vulkan surface that can
//! only present opaque would paint all of it black, the game included.
//! NVIDIA's proprietary driver has reported exactly that on Wayland
//! (`supportedCompositeAlpha` = OPAQUE only); its release notes never say it
//! was fixed. So where NVIDIA's driver is present, a hidden Vulkan surface is
//! asked for its alpha modes before the overlay starts. With no transparent
//! one, the overlay draws with OpenGL, whose EGL buffers keep their alpha
//! (`WGPU_BACKEND=gl`, read by the iced fork's compositor). A
//! `WGPU_BACKEND` the user set always wins. (docs/phase2/fedora.md)
//!
//! `IWR_GPU_PROBE=always` probes on any GPU, and `pretend-opaque` also treats
//! the answer as opaque only (tests of the OpenGL fallback); `never` skips it.
//!
//! On an X11 session, and on GNOME where the overlay runs through XWayland,
//! the probe asks a hidden X window of the overlay's own kind (depth 32,
//! TrueColor) instead of a Wayland surface: that is what the overlay
//! presents to there.

use std::ffi::c_void;
use std::ptr::NonNull;

use serde_json::{Value, json};
use wayland_client::protocol::{wl_compositor, wl_registry, wl_surface};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, globals};

/// Whether a surface offering these modes can show the overlay's
/// transparency.
pub fn transparent(modes: &[wgpu::CompositeAlphaMode]) -> bool {
    modes.iter().any(|m| {
        matches!(
            m,
            wgpu::CompositeAlphaMode::PreMultiplied
                | wgpu::CompositeAlphaMode::PostMultiplied
                | wgpu::CompositeAlphaMode::Inherit
        )
    })
}

/// NVIDIA's kernel driver (proprietary or open) is loaded. `/dev/nvidiactl`
/// is there inside the Flatpak too (`--device=all`).
fn nvidia_driver() -> bool {
    std::path::Path::new("/dev/nvidiactl").exists()
        || std::path::Path::new("/sys/module/nvidia").exists()
}

/// Choose the overlay's graphics API before iced reads the environment.
/// Returns what was found, for logs and `iwannaread probe`.
pub fn choose_backend() -> Value {
    let user = std::env::var("WGPU_BACKEND").ok();
    let nvidia = nvidia_driver();
    let mode = std::env::var("IWR_GPU_PROBE").unwrap_or_default();
    let mut report = json!({ "nvidia": nvidia, "user_backend": user });
    let forced = matches!(mode.as_str(), "always" | "pretend-opaque");
    if user.is_some() || mode == "never" || !(nvidia || forced) {
        report["overlay_backend"] = json!(user.unwrap_or_else(|| "default".into()));
        return report;
    }
    let x11 = probe_x11(iwr_surface::detect::detect().backend);
    report["probe_target"] = json!(if x11 { "x11" } else { "wayland" });
    let probed = if x11 {
        vulkan_alpha_modes_x11()
    } else {
        vulkan_alpha_modes()
    };
    match probed {
        Ok((adapter, mut modes)) => {
            if mode == "pretend-opaque" {
                modes.retain(|m| *m == wgpu::CompositeAlphaMode::Opaque);
            }
            let names: Vec<String> = modes.iter().map(|m| format!("{m:?}")).collect();
            report["vulkan_adapter"] = json!(adapter);
            report["vulkan_alpha_modes"] = json!(names);
            if transparent(&modes) {
                report["overlay_backend"] = json!("default");
            } else {
                tracing::warn!(
                    modes = ?names,
                    "Vulkan presents this desktop opaque only; drawing the overlay with OpenGL"
                );
                // SAFETY: called on the main thread before iced, the
                // pipeline or any other thread that reads the environment
                // has started (overlay::run's first step; `probe`).
                unsafe { std::env::set_var("WGPU_BACKEND", "gl") };
                report["overlay_backend"] = json!("gl");
            }
        }
        Err(e) => {
            tracing::warn!(error = %e, "cannot ask Vulkan about transparency; keeping the default");
            report["vulkan_error"] = json!(e);
            report["overlay_backend"] = json!("default");
        }
    }
    report
}

/// Where OCR runs: on the GPU (ONNX Runtime's WebGPU provider) when the
/// setting asks for it, the loaded ONNX Runtime has that provider, and Vulkan
/// sees a GPU. A CPU rasterizer (lavapipe, SwiftShader) does not count; with
/// none, ONNX Runtime would fall back to the CPU itself but crash at exit
/// ([`iwr_vision::engines::EngineOptions::gpu`]). Returns the decision and a
/// report for logs and `iwannaread probe`.
pub fn ocr_on_gpu(wanted: bool) -> (bool, Value) {
    if !wanted {
        return (false, json!({ "gpu": false, "why": "off in settings" }));
    }
    if !iwr_vision::engines::gpu_provider_available() {
        return (
            false,
            json!({ "gpu": false, "why": "this ONNX Runtime has no WebGPU provider" }),
        );
    }
    match vulkan_gpu() {
        Ok(name) => (true, json!({ "gpu": true, "adapter": name })),
        Err(e) => (false, json!({ "gpu": false, "why": e })),
    }
}

/// The first GPU Vulkan lists, by name and driver.
fn vulkan_gpu() -> Result<String, String> {
    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN,
        ..Default::default()
    });
    let adapters = futures::executor::block_on(instance.enumerate_adapters(wgpu::Backends::VULKAN));
    let infos: Vec<wgpu::AdapterInfo> = adapters.iter().map(|a| a.get_info()).collect();
    infos
        .iter()
        .find(|i| {
            matches!(
                i.device_type,
                wgpu::DeviceType::DiscreteGpu
                    | wgpu::DeviceType::IntegratedGpu
                    | wgpu::DeviceType::VirtualGpu
            )
        })
        .map(|i| format!("{} ({})", i.name, i.driver))
        .ok_or_else(|| {
            if infos.is_empty() {
                "Vulkan lists no device".to_owned()
            } else {
                let names: Vec<String> = infos.iter().map(|i| i.name.clone()).collect();
                format!("Vulkan lists no GPU, only {}", names.join(", "))
            }
        })
}

struct Probe;

impl Dispatch<wl_registry::WlRegistry, globals::GlobalListContents> for Probe {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &globals::GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_compositor::WlCompositor, ()> for Probe {
    fn event(
        _: &mut Self,
        _: &wl_compositor::WlCompositor,
        _: wl_compositor::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_surface::WlSurface, ()> for Probe {
    fn event(
        _: &mut Self,
        _: &wl_surface::WlSurface,
        _: wl_surface::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

/// The alpha modes a Vulkan surface on this Wayland desktop offers, from a
/// surface that is never given a role, so nothing ever shows.
fn vulkan_alpha_modes() -> Result<(String, Vec<wgpu::CompositeAlphaMode>), String> {
    let conn = Connection::connect_to_env().map_err(|e| format!("wayland: {e}"))?;
    let (globals, queue) =
        globals::registry_queue_init::<Probe>(&conn).map_err(|e| format!("wayland: {e}"))?;
    let qh = queue.handle();
    let compositor: wl_compositor::WlCompositor = globals
        .bind(&qh, 1..=4, ())
        .map_err(|e| format!("wl_compositor: {e}"))?;
    let surface = compositor.create_surface(&qh, ());
    conn.flush().map_err(|e| format!("wayland: {e}"))?;

    let display = NonNull::new(conn.backend().display_ptr().cast::<c_void>())
        .ok_or("no wl_display pointer")?;
    let window =
        NonNull::new(surface.id().as_ptr().cast::<c_void>()).ok_or("no wl_surface pointer")?;
    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN,
        ..Default::default()
    });
    let target = wgpu::SurfaceTargetUnsafe::RawHandle {
        raw_display_handle: wgpu::rwh::RawDisplayHandle::Wayland(
            wgpu::rwh::WaylandDisplayHandle::new(display),
        ),
        raw_window_handle: wgpu::rwh::RawWindowHandle::Wayland(
            wgpu::rwh::WaylandWindowHandle::new(window),
        ),
    };
    // SAFETY: the display and the surface are alive until the end of this
    // function, after the wgpu surface (declared later) is dropped.
    let wsurface = unsafe { instance.create_surface_unsafe(target) }
        .map_err(|e| format!("vulkan surface: {e}"))?;
    let adapter =
        futures::executor::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: Some(&wsurface),
            force_fallback_adapter: false,
        }))
        .map_err(|e| format!("no Vulkan adapter for this surface: {e}"))?;
    let info = adapter.get_info();
    let modes = wsurface.get_capabilities(&adapter).alpha_modes;
    drop(wsurface);
    surface.destroy();
    let _ = conn.flush();
    Ok((format!("{} ({})", info.name, info.driver), modes))
}

/// Whether the overlay will present through X11 (an X11 session, or GNOME
/// through XWayland), so the probe must ask an X window.
fn probe_x11(backend: Option<iwr_surface::Backend>) -> bool {
    backend == Some(iwr_surface::Backend::X11)
}

/// The first depth-32 TrueColor visual, the one the X11 overlay backend
/// draws on (`third_party/iced_layershell/src/x11`).
fn argb_visual(depths: &[x11rb::protocol::xproto::Depth]) -> Option<u32> {
    depths
        .iter()
        .filter(|d| d.depth == 32)
        .flat_map(|d| d.visuals.iter())
        .find(|v| v.class == x11rb::protocol::xproto::VisualClass::TRUE_COLOR)
        .map(|v| v.visual_id)
}

/// The alpha modes a Vulkan surface on a hidden (never mapped) depth-32 X
/// window offers: what the X11 overlay would get.
fn vulkan_alpha_modes_x11() -> Result<(String, Vec<wgpu::CompositeAlphaMode>), String> {
    use x11rb::connection::Connection as _;
    use x11rb::protocol::xproto::{
        ColormapAlloc, ConnectionExt as _, CreateWindowAux, WindowClass,
    };
    let (conn, screen) =
        x11rb::xcb_ffi::XCBConnection::connect(None).map_err(|e| format!("x11: {e}"))?;
    let s = conn
        .setup()
        .roots
        .get(screen)
        .ok_or("x11: no such screen")?;
    let root = s.root;
    let visual = argb_visual(&s.allowed_depths).ok_or("x11: no 32-bit TrueColor visual")?;
    let colormap = conn.generate_id().map_err(|e| format!("x11: {e}"))?;
    let window = conn.generate_id().map_err(|e| format!("x11: {e}"))?;
    conn.create_colormap(ColormapAlloc::NONE, colormap, root, visual)
        .map_err(|e| format!("x11: {e}"))?;
    conn.create_window(
        32,
        window,
        root,
        0,
        0,
        1,
        1,
        0,
        WindowClass::INPUT_OUTPUT,
        visual,
        &CreateWindowAux::new()
            .background_pixel(0)
            .border_pixel(0)
            .colormap(colormap),
    )
    .map_err(|e| format!("x11: {e}"))?;
    conn.flush().map_err(|e| format!("x11: {e}"))?;
    let result = (|| {
        let display = NonNull::new(conn.get_raw_xcb_connection()).ok_or("no xcb connection")?;
        let mut handle =
            wgpu::rwh::XcbWindowHandle::new(std::num::NonZeroU32::new(window).ok_or("no window")?);
        handle.visual_id = std::num::NonZeroU32::new(visual);
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN,
            ..Default::default()
        });
        let target = wgpu::SurfaceTargetUnsafe::RawHandle {
            raw_display_handle: wgpu::rwh::RawDisplayHandle::Xcb(wgpu::rwh::XcbDisplayHandle::new(
                Some(display),
                screen as i32,
            )),
            raw_window_handle: wgpu::rwh::RawWindowHandle::Xcb(handle),
        };
        // SAFETY: the connection and the window live until after this
        // closure, which drops the wgpu surface.
        let wsurface = unsafe { instance.create_surface_unsafe(target) }
            .map_err(|e| format!("vulkan surface: {e}"))?;
        let adapter =
            futures::executor::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: Some(&wsurface),
                force_fallback_adapter: false,
            }))
            .map_err(|e| format!("no Vulkan adapter for this surface: {e}"))?;
        let info = adapter.get_info();
        let modes = wsurface.get_capabilities(&adapter).alpha_modes;
        Ok::<_, String>((format!("{} ({})", info.name, info.driver), modes))
    })();
    let _ = conn.destroy_window(window);
    let _ = conn.free_colormap(colormap);
    let _ = conn.flush();
    result
}

#[cfg(test)]
mod tests {
    use super::transparent;
    use wgpu::CompositeAlphaMode as M;

    /// The overlay on X11 (also GNOME through XWayland) is probed on an X
    /// window, on layer-shell on a Wayland surface.
    #[test]
    fn the_probe_asks_the_windowing_system_the_overlay_uses() {
        use iwr_surface::Backend;
        assert!(super::probe_x11(Some(Backend::X11)));
        assert!(!super::probe_x11(Some(Backend::WaylandLayerShell)));
        assert!(!super::probe_x11(None));
    }

    /// The probe's window is the overlay's kind: depth 32, TrueColor.
    #[test]
    fn the_probe_window_takes_the_argb_visual() {
        use x11rb::protocol::xproto::{Depth, VisualClass, Visualtype};
        let visual = |id, class| Visualtype {
            visual_id: id,
            class,
            bits_per_rgb_value: 8,
            colormap_entries: 256,
            red_mask: 0xff0000,
            green_mask: 0xff00,
            blue_mask: 0xff,
        };
        let depths = [
            Depth {
                depth: 24,
                visuals: vec![visual(0x21, VisualClass::TRUE_COLOR)],
            },
            Depth {
                depth: 32,
                visuals: vec![
                    visual(0x40, VisualClass::DIRECT_COLOR),
                    visual(0x41, VisualClass::TRUE_COLOR),
                ],
            },
        ];
        assert_eq!(super::argb_visual(&depths), Some(0x41));
        assert_eq!(super::argb_visual(&depths[..1]), None);
    }

    /// Opaque-only surfaces (NVIDIA's reported Wayland WSI) get OpenGL.
    #[test]
    fn only_a_transparent_mode_keeps_vulkan() {
        assert!(!transparent(&[M::Opaque]));
        assert!(!transparent(&[]));
        assert!(transparent(&[M::Opaque, M::PreMultiplied]));
        assert!(transparent(&[M::Inherit]));
        assert!(transparent(&[M::PostMultiplied]));
    }
}
