//! iced_wgpu on DirectComposition (iwannaread patch 0006, from spike S7).
//!
//! `Dx12SwapchainKind::DxgiFromVisual` makes wgpu-hal create, for each HWND,
//! a DirectComposition target and visual and a swap chain made with
//! `CreateSwapChainForComposition`. That surface offers
//! `CompositeAlphaMode::PreMultiplied`; a swap chain made from the HWND
//! offers only opaque. iced_wgpu's own compositor makes its instance with the
//! default (HWND) presentation, so the backend makes its own instance and
//! builds the program's renderer from an [`Engine`] on it. No fork patch.

use std::any::{Any, TypeId};
use std::num::NonZeroIsize;

use iced_core::{Color, Font, Pixels};
use iced_graphics::{Shell, Viewport};
use iced_wgpu::{Engine, wgpu};
use raw_window_handle::{
    RawDisplayHandle, RawWindowHandle, Win32WindowHandle, WindowsDisplayHandle,
};
use windows_sys::Win32::Foundation::HWND;

/// The renderer iced builds when both wgpu and tiny-skia are on (the app's).
type Fallback = iced_renderer::fallback::Renderer<iced_wgpu::Renderer, iced_tiny_skia::Renderer>;

/// The shared device; one surface per window.
pub struct Gpu {
    instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    engine: Engine,
    format: wgpu::TextureFormat,
    pub info: String,
}

fn surface_for(instance: &wgpu::Instance, hwnd: HWND) -> Result<wgpu::Surface<'static>, String> {
    let raw = NonZeroIsize::new(hwnd as isize).ok_or("null HWND")?;
    let mut wh = Win32WindowHandle::new(raw);
    wh.hinstance = NonZeroIsize::new(super::sys::hinstance() as isize);
    // SAFETY: the backend drops each surface before destroying its window.
    unsafe {
        instance.create_surface_unsafe(wgpu::SurfaceTargetUnsafe::RawHandle {
            raw_display_handle: RawDisplayHandle::Windows(WindowsDisplayHandle::new()),
            raw_window_handle: RawWindowHandle::Win32(wh),
        })
    }
    .map_err(|e| format!("create_surface: {e}"))
}

impl Gpu {
    /// The device, chosen for the first window's surface, which it returns.
    /// Fails if that surface cannot be premultiplied-alpha transparent: the
    /// overlay would paint the game black (the rule that keeps tiny-skia out).
    pub fn new(
        hwnd: HWND,
        settings: &iced_graphics::Settings,
        shell: Shell,
    ) -> Result<(Self, wgpu::Surface<'static>), String> {
        let backends = wgpu::Backends::from_env().unwrap_or(wgpu::Backends::DX12);
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends,
            flags: wgpu::InstanceFlags::default(),
            memory_budget_thresholds: wgpu::MemoryBudgetThresholds::default(),
            backend_options: wgpu::BackendOptions {
                dx12: wgpu::Dx12BackendOptions {
                    presentation_system: wgpu::Dx12SwapchainKind::DxgiFromVisual,
                    ..wgpu::Dx12BackendOptions::default()
                },
                ..wgpu::BackendOptions::default()
            },
        });
        let surface = surface_for(&instance, hwnd)?;
        let adapter =
            futures::executor::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference:
                    wgpu::PowerPreference::from_env().unwrap_or(wgpu::PowerPreference::None),
                force_fallback_adapter: false,
                compatible_surface: Some(&surface),
            }))
            .map_err(|e| format!("request_adapter: {e}"))?;
        let caps = surface.get_capabilities(&adapter);
        let format = surface_formats(iced_graphics::color::GAMMA_CORRECTION)
            .into_iter()
            .find(|f| caps.formats.contains(f))
            .ok_or_else(|| format!("no 8-bit surface format: {:?}", caps.formats))?;
        if !caps
            .alpha_modes
            .contains(&wgpu::CompositeAlphaMode::PreMultiplied)
        {
            return Err(format!(
                "the surface does not offer premultiplied alpha: {:?}",
                caps.alpha_modes
            ));
        }
        let (device, queue) =
            futures::executor::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
                label: Some("iced_layershell win32"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits {
                    max_bind_groups: 2,
                    max_non_sampler_bindings: 2048,
                    ..wgpu::Limits::default()
                },
                memory_hints: wgpu::MemoryHints::MemoryUsage,
                trace: wgpu::Trace::Off,
                experimental_features: wgpu::ExperimentalFeatures::disabled(),
            }))
            .map_err(|e| format!("request_device: {e}"))?;
        let a = adapter.get_info();
        let info = format!(
            "{:?} {} ({:?}), {format:?}, premultiplied alpha, DxgiFromVisual",
            a.backend, a.name, a.device_type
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

    pub fn surface(&self, hwnd: HWND) -> Result<wgpu::Surface<'static>, String> {
        surface_for(&self.instance, hwnd)
    }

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
                alpha_mode: wgpu::CompositeAlphaMode::PreMultiplied,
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
/// again: every dark colour comes out washed out. DirectComposition takes the
/// swap chain's values as sRGB either way.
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

/// Draw what the renderer holds into the window's swap chain.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_surface_format_matches_how_the_pipelines_write_colours() {
        use wgpu::TextureFormat as F;
        // web-colors: the pipelines write encoded values, so no sRGB format.
        assert_eq!(surface_formats(false), [F::Bgra8Unorm, F::Rgba8Unorm]);
        // gamma-correct pipelines write linear values: the format encodes.
        assert_eq!(
            surface_formats(true),
            [F::Bgra8UnormSrgb, F::Rgba8UnormSrgb]
        );
        // This build uses iced's defaults, so the choice is the first one.
        assert!(!iced_graphics::color::GAMMA_CORRECTION);
        assert!(
            !surface_formats(iced_graphics::color::GAMMA_CORRECTION)
                .iter()
                .any(|f| f.is_srgb())
        );
    }
}
