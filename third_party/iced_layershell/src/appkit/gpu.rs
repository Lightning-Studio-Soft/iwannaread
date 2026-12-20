//! iced_wgpu on Metal through each panel's `CAMetalLayer` (iwannaread patch
//! 0007, from spike S8).
//!
//! `SurfaceTargetUnsafe::CoreAnimationLayer` takes the layer the backend
//! made: wgpu-hal checks it is a `CAMetalLayer`, and `configure` sets its
//! device, pixel format, `drawableSize` and, for
//! `CompositeAlphaMode::PostMultiplied`, `opaque = false`. Metal offers only
//! `Opaque` and `PostMultiplied`; Core Animation composes a layer's contents
//! as premultiplied, which is what iced's pipelines write
//! (`PREMULTIPLIED_ALPHA_BLENDING` over a transparent clear), so
//! `PostMultiplied` is the transparent mode (S8). The layer's
//! `contentsScale` is the backend's job (`sys::metal_layer`): wgpu-hal
//! tracks it only for a layer it made itself. iced_wgpu's own compositor
//! makes its surfaces from window handles, so the backend makes its own
//! instance and builds the program's renderer from an [`Engine`] on it, as
//! the Win32 backend does.

use std::any::{Any, TypeId};
use std::ffi::c_void;

use iced_core::{Color, Font, Pixels};
use iced_graphics::{Shell, Viewport};
use iced_wgpu::{Engine, wgpu};

/// The renderer iced builds when both wgpu and tiny-skia are on (the app's).
type Fallback = iced_renderer::fallback::Renderer<iced_wgpu::Renderer, iced_tiny_skia::Renderer>;

/// The alpha mode that leaves the layer transparent.
const ALPHA: wgpu::CompositeAlphaMode = wgpu::CompositeAlphaMode::PostMultiplied;

/// The shared device; one surface per panel.
pub struct Gpu {
    instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    engine: Engine,
    format: wgpu::TextureFormat,
    pub info: String,
}

/// # Safety
/// `layer` is a live `CAMetalLayer` that outlives the surface.
unsafe fn surface_for(
    instance: &wgpu::Instance,
    layer: *mut c_void,
) -> Result<wgpu::Surface<'static>, String> {
    // SAFETY: the caller keeps the layer alive.
    unsafe { instance.create_surface_unsafe(wgpu::SurfaceTargetUnsafe::CoreAnimationLayer(layer)) }
        .map_err(|e| format!("create_surface: {e}"))
}

impl Gpu {
    /// The device, chosen for the first panel's layer, and that layer's
    /// surface. Fails if the surface cannot be transparent: the overlay would
    /// paint the game black (the rule that keeps tiny-skia out).
    ///
    /// # Safety
    /// `layer` is a live `CAMetalLayer` that outlives the surface.
    pub unsafe fn new(
        layer: *mut c_void,
        settings: &iced_graphics::Settings,
        shell: Shell,
    ) -> Result<(Self, wgpu::Surface<'static>), String> {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::METAL,
            flags: wgpu::InstanceFlags::default(),
            memory_budget_thresholds: wgpu::MemoryBudgetThresholds::default(),
            backend_options: wgpu::BackendOptions::default(),
        });
        // SAFETY: the caller keeps the layer alive.
        let surface = unsafe { surface_for(&instance, layer)? };
        let adapter =
            futures::executor::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference:
                    wgpu::PowerPreference::from_env().unwrap_or(wgpu::PowerPreference::LowPower),
                force_fallback_adapter: false,
                compatible_surface: Some(&surface),
            }))
            .map_err(|e| format!("request_adapter: {e}"))?;
        let caps = surface.get_capabilities(&adapter);
        let format = surface_formats(iced_graphics::color::GAMMA_CORRECTION)
            .into_iter()
            .find(|f| caps.formats.contains(f))
            .ok_or_else(|| format!("no 8-bit surface format: {:?}", caps.formats))?;
        if !caps.alpha_modes.contains(&ALPHA) {
            return Err(format!(
                "the surface cannot be transparent ({ALPHA:?}): {:?}",
                caps.alpha_modes
            ));
        }
        let (device, queue) =
            futures::executor::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
                label: Some("iced_layershell appkit"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::default(),
                memory_hints: wgpu::MemoryHints::MemoryUsage,
                trace: wgpu::Trace::Off,
                experimental_features: wgpu::ExperimentalFeatures::disabled(),
            }))
            .map_err(|e| format!("request_device: {e}"))?;
        let a = adapter.get_info();
        let info = format!(
            "{:?} {} ({:?}), {format:?}, {ALPHA:?}, offered {:?}",
            a.backend, a.name, a.device_type, caps.alpha_modes
        );
        let engine = Engine::new(
            &adapter,
            device.clone(),
            queue,
            format,
            settings.antialiasing,
            shell,
        );
        Ok((
            Self {
                instance,
                adapter,
                device,
                engine,
                format,
                info,
            },
            surface,
        ))
    }

    /// # Safety
    /// `layer` is a live `CAMetalLayer` that outlives the surface.
    pub unsafe fn surface(&self, layer: *mut c_void) -> Result<wgpu::Surface<'static>, String> {
        // SAFETY: as the caller promised.
        unsafe { surface_for(&self.instance, layer) }
    }

    /// Size the surface in device pixels (wgpu sets the layer's
    /// `drawableSize`).
    pub fn configure(&self, surface: &wgpu::Surface<'static>, width: u32, height: u32) {
        let mut usage = wgpu::TextureUsages::RENDER_ATTACHMENT;
        if surface
            .get_capabilities(&self.adapter)
            .usages
            .contains(wgpu::TextureUsages::COPY_SRC)
        {
            usage |= wgpu::TextureUsages::COPY_SRC;
        }
        surface.configure(
            &self.device,
            &wgpu::SurfaceConfiguration {
                usage,
                format: self.format,
                width: width.max(1),
                height: height.max(1),
                present_mode: wgpu::PresentMode::Fifo,
                desired_maximum_frame_latency: 2,
                alpha_mode: ALPHA,
                view_formats: vec![],
            },
        );
    }

    /// A renderer of the program's type on this device; `None` when the
    /// program uses a renderer that is not iced_wgpu's.
    pub fn renderer<R: 'static>(&self, font: Font, size: Pixels) -> Option<R> {
        let r = iced_wgpu::Renderer::new(self.engine.clone(), font, size);
        let boxed: Box<dyn Any> = if TypeId::of::<R>() == TypeId::of::<Fallback>() {
            Box::new(Fallback::Primary(r))
        } else {
            Box::new(r)
        };
        boxed.downcast::<R>().ok().map(|b| *b)
    }
}

/// The surface formats to try, as iced_wgpu's own compositor picks them.
/// Without gamma correction (iced's `web-colors`, a default feature) the
/// pipelines write sRGB-encoded colours, and an sRGB format would encode them
/// again: every dark colour comes out washed out. The layer's colour space is
/// sRGB either way (`sys::metal_layer`).
fn surface_formats(gamma_correction: bool) -> [wgpu::TextureFormat; 2] {
    use wgpu::TextureFormat as F;
    if gamma_correction {
        [F::Bgra8UnormSrgb, F::Rgba8UnormSrgb]
    } else {
        [F::Bgra8Unorm, F::Rgba8Unorm]
    }
}

/// The iced_wgpu renderer inside the program's renderer.
pub fn wgpu_renderer<R: 'static>(r: &mut R) -> Option<&mut iced_wgpu::Renderer> {
    let any = r as &mut dyn Any;
    if any.is::<Fallback>() {
        return match any.downcast_mut::<Fallback>() {
            Some(Fallback::Primary(w)) => Some(w),
            _ => None,
        };
    }
    any.downcast_mut::<iced_wgpu::Renderer>()
}

/// Draw what the renderer holds into the panel's layer.
pub fn present<R: 'static>(
    renderer: &mut R,
    surface: &mut wgpu::Surface<'static>,
    viewport: &Viewport,
    background: Color,
) -> Result<(), String> {
    let r = wgpu_renderer(renderer).ok_or("not an iced_wgpu renderer")?;
    iced_wgpu::window::compositor::present(r, surface, viewport, background, || {})
        .map_err(|e| format!("{e:?}"))
}
