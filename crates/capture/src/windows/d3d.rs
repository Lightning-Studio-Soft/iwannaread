//! Direct3D 11 helpers shared by the WGC and DXGI sources: a device, and
//! reading part of a GPU texture into CPU memory through a staging texture
//! that is kept while the size stays the same.

use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BOX, D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ,
    D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::IDXGIAdapter;

use crate::{CaptureError, PixelRect};

pub(crate) fn err(what: &str, e: windows::core::Error) -> CaptureError {
    CaptureError::Backend(format!("{what}: {e} ({:#010x})", e.code().0))
}

/// A hardware device, on `adapter` when given (desktop duplication needs
/// the adapter that owns the output).
pub(crate) fn device(
    adapter: Option<&IDXGIAdapter>,
) -> Result<(ID3D11Device, ID3D11DeviceContext), CaptureError> {
    let mut dev = None;
    let mut ctx = None;
    let driver = if adapter.is_some() {
        D3D_DRIVER_TYPE_UNKNOWN
    } else {
        D3D_DRIVER_TYPE_HARDWARE
    };
    // SAFETY: valid out-pointers; the adapter, if any, is a live COM object.
    unsafe {
        D3D11CreateDevice(
            adapter,
            driver,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut dev),
            None,
            Some(&mut ctx),
        )
    }
    .map_err(|e| err("D3D11CreateDevice", e))?;
    match (dev, ctx) {
        (Some(d), Some(c)) => Ok((d, c)),
        _ => Err(CaptureError::Backend(
            "D3D11CreateDevice gave no device".into(),
        )),
    }
}

/// A CPU-readable copy target, recreated only when the size or format changes.
#[derive(Default)]
pub(crate) struct Staging {
    tex: Option<(ID3D11Texture2D, u32, u32, i32)>,
}

impl Staging {
    /// Copy `region` of `src` (BGRA8) into `out`, `region.width * 4` bytes a
    /// row. Only the region crosses to the CPU.
    pub(crate) fn read(
        &mut self,
        dev: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
        src: &ID3D11Texture2D,
        region: PixelRect,
        out: &mut [u8],
    ) -> Result<(), CaptureError> {
        let row = region.width as usize * 4;
        if out.len() < row * region.height as usize {
            return Err(CaptureError::Backend(
                "the frame buffer is too short".into(),
            ));
        }
        self.read_rows(dev, ctx, src, region, 4, |y, r| {
            out[y * row..(y + 1) * row].copy_from_slice(r);
        })
    }

    /// Hand each row of `region` of `src`, `region.width * bpp` bytes, to
    /// `each` with its index (FP16 desktops have 8 bytes a pixel and are
    /// converted row by row). Only the region crosses to the CPU.
    pub(crate) fn read_rows(
        &mut self,
        dev: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
        src: &ID3D11Texture2D,
        region: PixelRect,
        bpp: usize,
        mut each: impl FnMut(usize, &[u8]),
    ) -> Result<(), CaptureError> {
        let mut d = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: `src` is live; GetDesc fills `d`.
        unsafe { src.GetDesc(&mut d) };
        let (w, h) = (region.width, region.height);
        if region.x + w > d.Width || region.y + h > d.Height || w == 0 || h == 0 {
            return Err(CaptureError::Backend(format!(
                "crop {region:?} outside the {}x{} texture",
                d.Width, d.Height
            )));
        }
        let fmt = d.Format.0;
        let fits = matches!(&self.tex, Some((_, tw, th, tf)) if *tw == w && *th == h && *tf == fmt);
        if !fits {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: w,
                Height: h,
                MipLevels: 1,
                ArraySize: 1,
                Format: d.Format,
                SampleDesc: d.SampleDesc,
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
            };
            let mut t = None;
            // SAFETY: a valid description and out-pointer.
            unsafe { dev.CreateTexture2D(&desc, None, Some(&mut t)) }
                .map_err(|e| err("CreateTexture2D (staging)", e))?;
            let t = t.ok_or_else(|| CaptureError::Backend("no staging texture".into()))?;
            self.tex = Some((t, w, h, fmt));
        }
        let Some((staging, ..)) = &self.tex else {
            return Err(CaptureError::Backend("no staging texture".into()));
        };
        let bx = D3D11_BOX {
            left: region.x,
            top: region.y,
            front: 0,
            right: region.x + w,
            bottom: region.y + h,
            back: 1,
        };
        let mut m = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: both textures belong to `dev`, have the same format, and the
        // box lies inside `src` (checked above) and fits `staging`.
        unsafe {
            ctx.CopySubresourceRegion(staging, 0, 0, 0, 0, src, 0, Some(&bx));
            ctx.Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut m))
        }
        .map_err(|e| err("Map", e))?;
        let row = w as usize * bpp;
        let pitch = m.RowPitch as usize;
        if pitch < row {
            // SAFETY: mapped above.
            unsafe { ctx.Unmap(staging, 0) };
            return Err(CaptureError::Backend("staging rows are too short".into()));
        }
        // SAFETY: Map gave `pitch * h` readable bytes at pData until Unmap.
        let src_bytes = unsafe {
            std::slice::from_raw_parts(m.pData as *const u8, pitch * (h as usize - 1) + row)
        };
        for y in 0..h as usize {
            each(y, &src_bytes[y * pitch..y * pitch + row]);
        }
        // SAFETY: mapped above.
        unsafe { ctx.Unmap(staging, 0) };
        Ok(())
    }
}
