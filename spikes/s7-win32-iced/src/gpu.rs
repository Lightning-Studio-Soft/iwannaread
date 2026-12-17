//! wgpu DX12 on a DirectComposition visual, and iced drawing into it.
//!
//! `Dx12SwapchainKind::DxgiFromVisual` makes wgpu-hal create, for the HWND, a
//! DirectComposition device, a target (`CreateTargetForHwnd`) and one visual,
//! and a swap chain with `CreateSwapChainForComposition` set as the visual's
//! content (wgpu-hal `dx12::dcomp`, `Surface::configure`). That surface
//! offers `CompositeAlphaMode::PreMultiplied` (`DXGI_ALPHA_MODE_PREMULTIPLIED`),
//! which a swap chain made from the HWND does not (Opaque only). No fork patch
//! is needed: wgpu 28 (playtron-os/wgpu 1b9a82c3) has it.

use std::num::NonZeroIsize;

use iced_runtime::user_interface::{Cache, UserInterface};
use iced_wgpu::graphics::{Shell, Viewport};
use iced_wgpu::{Engine, Renderer, wgpu};
use iced_widget::core::{Color, Font, Pixels, Size, Theme, mouse, renderer};
use iwr_w32_overlay::json_str;
use raw_window_handle::{
    RawDisplayHandle, RawWindowHandle, Win32WindowHandle, WindowsDisplayHandle,
};
use windows_sys::Win32::Foundation::{HINSTANCE, HWND};

use crate::ui::Scene;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// An sRGB view (iced's default: colours blended in linear light).
    Srgb,
    /// A UNORM view.
    Unorm,
}

pub struct Gpu {
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    config: wgpu::SurfaceConfiguration,
    renderer: Renderer,
    cache: Option<Cache>,
    info: String,
}

impl Gpu {
    pub fn new(
        hwnd: HWND,
        hinst: HINSTANCE,
        width: u32,
        height: u32,
        format: Format,
        power: &str,
    ) -> Result<Self, String> {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::DX12,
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
        let mut wh = Win32WindowHandle::new(NonZeroIsize::new(hwnd as isize).ok_or("null HWND")?);
        wh.hinstance = NonZeroIsize::new(hinst as isize);
        // SAFETY: the HWND outlives the surface: both live until the process
        // exits (the window is destroyed only on quit, after which nothing draws).
        let surface = unsafe {
            instance.create_surface_unsafe(wgpu::SurfaceTargetUnsafe::RawHandle {
                raw_display_handle: RawDisplayHandle::Windows(WindowsDisplayHandle::new()),
                raw_window_handle: RawWindowHandle::Win32(wh),
            })
        }
        .map_err(|e| format!("create_surface: {e}"))?;
        let power_preference = match power {
            "low" => wgpu::PowerPreference::LowPower,
            "high" => wgpu::PowerPreference::HighPerformance,
            _ => wgpu::PowerPreference::None,
        };
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference,
            force_fallback_adapter: false,
            compatible_surface: Some(&surface),
        }))
        .map_err(|e| format!("request_adapter: {e}"))?;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("iwr-s7"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::default(),
            memory_hints: wgpu::MemoryHints::MemoryUsage,
            trace: wgpu::Trace::Off,
            experimental_features: wgpu::ExperimentalFeatures::disabled(),
        }))
        .map_err(|e| format!("request_device: {e}"))?;
        let caps = surface.get_capabilities(&adapter);
        let want = match format {
            Format::Srgb => wgpu::TextureFormat::Bgra8UnormSrgb,
            Format::Unorm => wgpu::TextureFormat::Bgra8Unorm,
        };
        if !caps.formats.contains(&want) {
            return Err(format!(
                "surface does not offer {want:?}: {:?}",
                caps.formats
            ));
        }
        let alpha = wgpu::CompositeAlphaMode::PreMultiplied;
        if !caps.alpha_modes.contains(&alpha) {
            return Err(format!(
                "surface does not offer premultiplied alpha: {:?}",
                caps.alpha_modes
            ));
        }
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format: want,
            width: width.max(1),
            height: height.max(1),
            present_mode: wgpu::PresentMode::Fifo,
            desired_maximum_frame_latency: 2,
            alpha_mode: alpha,
            view_formats: vec![],
        };
        surface.configure(&device, &config);
        let a = adapter.get_info();
        let info = format!(
            "{{\"backend\":\"{:?}\",\"adapter\":{},\"device_type\":\"{:?}\",\"driver\":{},\"swapchain\":\"DxgiFromVisual\",\"format\":\"{:?}\",\"alpha_mode\":\"{:?}\",\"present_mode\":\"{:?}\",\"offered_alpha_modes\":{},\"power\":{}}}",
            a.backend,
            json_str(&a.name),
            a.device_type,
            json_str(&a.driver_info),
            config.format,
            config.alpha_mode,
            config.present_mode,
            json_str(&format!("{:?}", caps.alpha_modes)),
            json_str(power)
        );
        let engine = Engine::new(
            &adapter,
            device.clone(),
            queue,
            want,
            None,
            Shell::headless(),
        );
        let renderer = Renderer::new(engine, Font::default(), Pixels(16.0));
        Ok(Self {
            surface,
            device,
            config,
            renderer,
            cache: None,
            info,
        })
    }

    pub fn info(&self) -> &str {
        &self.info
    }

    pub fn size(&self) -> (u32, u32) {
        (self.config.width, self.config.height)
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        let (w, h) = (width.max(1), height.max(1));
        if (w, h) != self.size() {
            self.config.width = w;
            self.config.height = h;
            self.surface.configure(&self.device, &self.config);
        }
    }

    /// Lays the scene out with iced at its scale and presents one frame,
    /// cleared to transparent.
    pub fn draw(&mut self, scene: &Scene) -> Result<(), String> {
        let frame = match self.surface.get_current_texture() {
            Ok(f) => f,
            Err(e) => {
                // Lost or outdated: configure again and retry once.
                self.surface.configure(&self.device, &self.config);
                self.surface
                    .get_current_texture()
                    .map_err(|e2| format!("get_current_texture: {e}, then {e2}"))?
            }
        };
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let viewport = Viewport::with_physical_size(
            Size::new(self.config.width, self.config.height),
            scene.scale(),
        );
        let mut ui = UserInterface::build(
            scene.view(),
            viewport.logical_size(),
            self.cache.take().unwrap_or_default(),
            &mut self.renderer,
        );
        ui.draw(
            &mut self.renderer,
            &Theme::Dark,
            &renderer::Style {
                text_color: Color::WHITE,
            },
            mouse::Cursor::Unavailable,
        );
        self.cache = Some(ui.into_cache());
        self.renderer.present(
            Some(Color::TRANSPARENT),
            self.config.format,
            &view,
            &viewport,
        );
        frame.present();
        Ok(())
    }
}
