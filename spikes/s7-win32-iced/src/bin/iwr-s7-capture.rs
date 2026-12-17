//! iwr-s7-capture: what the two modern Windows capture paths see of a monitor,
//! to test `WDA_EXCLUDEFROMCAPTURE` beyond GDI (docs/spikes/S7-win32-iced.md,
//! "PresentMon and capture exclusion"). One JSON line on stdout per call.
//!
//! ```text
//! iwr-s7-capture.exe wgc|dxgi MONITOR X,Y [X,Y...] [--crop X Y W H FILE.bmp]
//! ```
//!
//! - `wgc`: Windows.Graphics.Capture of the whole monitor
//!   (`IGraphicsCaptureItemInterop::CreateForMonitor`, a free-threaded frame
//!   pool, no cursor, no border where Windows allows it), the first frame.
//! - `dxgi`: DXGI desktop duplication (`IDXGIOutput1::DuplicateOutput` on the
//!   adapter that owns the monitor), the first frame that holds an image.
//!
//! MONITOR is an `EnumDisplayMonitors` index. Points and the crop are in
//! virtual-screen physical pixels (the process is Per-Monitor V2 aware, as
//! `iwr-w32-probe` is). The frame stays in memory: only the listed pixels are
//! printed, and only the crop is written, so a caller that checked the crop with
//! `iwr-w32-probe covered` keeps nothing but the test's own windows.

#[cfg(not(windows))]
fn main() {
    eprintln!("iwr-s7-capture is a Windows program");
    std::process::exit(2);
}

#[cfg(windows)]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match cap::run(&args) {
        Ok(s) => println!("{s}"),
        Err(e) => {
            println!("{{\"error\":{}}}", iwr_w32_overlay::json_str(&e));
            std::process::exit(1);
        }
    }
}

#[cfg(windows)]
mod cap {
    use std::io::Write;
    use std::time::{Duration, Instant};

    use iwr_w32_overlay::win::{Monitor, monitors};
    use iwr_w32_overlay::{json_str, parse_ints};
    use windows::Graphics::Capture::{Direct3D11CaptureFramePool, GraphicsCaptureItem};
    use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
    use windows::Graphics::DirectX::DirectXPixelFormat;
    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN};
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ,
        D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
        D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
    };
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO, IDXGIAdapter,
        IDXGIDevice, IDXGIFactory1, IDXGIOutput1, IDXGIResource,
    };
    use windows::Win32::Graphics::Gdi::HMONITOR;
    use windows::Win32::System::WinRT::Direct3D11::{
        CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
    };
    use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
    use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
    use windows::core::Interface;
    use windows_sys::Win32::UI::HiDpi::{
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
    };

    /// A captured monitor: BGRA rows, `pitch` bytes apart, origin at the
    /// monitor's top-left in virtual-screen coordinates.
    struct Image {
        origin: (i32, i32),
        w: i32,
        h: i32,
        pitch: usize,
        bgra: Vec<u8>,
        info: String,
    }

    impl Image {
        fn rgb(&self, x: i32, y: i32) -> Option<[u8; 3]> {
            let (lx, ly) = (x - self.origin.0, y - self.origin.1);
            if lx < 0 || ly < 0 || lx >= self.w || ly >= self.h {
                return None;
            }
            let i = ly as usize * self.pitch + lx as usize * 4;
            let p = self.bgra.get(i..i + 4)?;
            Some([p[2], p[1], p[0]])
        }
    }

    fn e(what: &str, err: windows::core::Error) -> String {
        format!("{what}: {err} ({:#010x})", err.code().0)
    }

    fn device(
        adapter: Option<&IDXGIAdapter>,
    ) -> Result<(ID3D11Device, ID3D11DeviceContext), String> {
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
        .map_err(|x| e("D3D11CreateDevice", x))?;
        Ok((
            dev.ok_or("no D3D11 device")?,
            ctx.ok_or("no D3D11 context")?,
        ))
    }

    /// Copies a GPU texture into CPU memory through a staging texture.
    fn read_back(
        dev: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
        tex: &ID3D11Texture2D,
    ) -> Result<(i32, i32, usize, Vec<u8>, u32), String> {
        let mut d = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: `tex` is live; GetDesc fills `d`.
        unsafe { tex.GetDesc(&mut d) };
        let fmt = d.Format.0 as u32;
        d.Usage = D3D11_USAGE_STAGING;
        d.BindFlags = 0;
        d.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        d.MiscFlags = 0;
        d.MipLevels = 1;
        d.ArraySize = 1;
        let mut staging = None;
        // SAFETY: a valid description and out-pointer.
        unsafe { dev.CreateTexture2D(&d, None, Some(&mut staging)) }
            .map_err(|x| e("CreateTexture2D", x))?;
        let staging = staging.ok_or("no staging texture")?;
        let mut m = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: both textures belong to `dev`, have the same size and format.
        unsafe {
            ctx.CopyResource(&staging, tex);
            ctx.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut m))
        }
        .map_err(|x| e("Map", x))?;
        let pitch = m.RowPitch as usize;
        let len = pitch * d.Height as usize;
        // SAFETY: Map gave `len` readable bytes at pData until Unmap.
        let bytes = unsafe { std::slice::from_raw_parts(m.pData as *const u8, len) }.to_vec();
        // SAFETY: mapped above.
        unsafe { ctx.Unmap(&staging, 0) };
        Ok((d.Width as i32, d.Height as i32, pitch, bytes, fmt))
    }

    fn wgc(mon: &Monitor) -> Result<Image, String> {
        // SAFETY: plain WinRT initialisation for this thread.
        let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
        let interop = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
            .map_err(|x| e("IGraphicsCaptureItemInterop", x))?;
        // SAFETY: a live monitor handle from EnumDisplayMonitors.
        let item: GraphicsCaptureItem = unsafe { interop.CreateForMonitor(HMONITOR(mon.handle)) }
            .map_err(|x| e("CreateForMonitor", x))?;
        let (dev, ctx) = device(None)?;
        let dxgi: IDXGIDevice = dev.cast().map_err(|x| e("IDXGIDevice", x))?;
        // SAFETY: a live DXGI device.
        let insp = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi) }
            .map_err(|x| e("CreateDirect3D11DeviceFromDXGIDevice", x))?;
        let d3d: IDirect3DDevice = insp.cast().map_err(|x| e("IDirect3DDevice", x))?;
        let size = item.Size().map_err(|x| e("item.Size", x))?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &d3d,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            2,
            size,
        )
        .map_err(|x| e("CreateFreeThreaded", x))?;
        let session = pool
            .CreateCaptureSession(&item)
            .map_err(|x| e("CreateCaptureSession", x))?;
        let cursor_off = session.SetIsCursorCaptureEnabled(false).is_ok();
        // Windows 11 lets an unpackaged program drop the yellow border; a
        // refusal only means the border shows for the half second this runs.
        let border_off = session.SetIsBorderRequired(false).is_ok();
        let t0 = Instant::now();
        session.StartCapture().map_err(|x| e("StartCapture", x))?;
        let frame = loop {
            match pool.TryGetNextFrame() {
                Ok(f) => break f,
                Err(_) if t0.elapsed() < Duration::from_secs(3) => {
                    std::thread::sleep(Duration::from_millis(10))
                }
                Err(x) => return Err(e("no WGC frame within 3 s", x)),
            }
        };
        let first_ms = t0.elapsed().as_secs_f64() * 1000.0;
        let surface = frame.Surface().map_err(|x| e("frame.Surface", x))?;
        let access: IDirect3DDxgiInterfaceAccess = surface
            .cast()
            .map_err(|x| e("IDirect3DDxgiInterfaceAccess", x))?;
        // SAFETY: the surface is a live D3D11 texture.
        let tex: ID3D11Texture2D =
            unsafe { access.GetInterface() }.map_err(|x| e("GetInterface", x))?;
        let (w, h, pitch, bgra, fmt) = read_back(&dev, &ctx, &tex)?;
        let _ = session.Close();
        let _ = frame.Close();
        let _ = pool.Close();
        Ok(Image {
            origin: (mon.rect.left, mon.rect.top),
            w,
            h,
            pitch,
            bgra,
            info: format!(
                "\"item_size\":[{},{}],\"first_frame_ms\":{first_ms:.1},\"cursor_off\":{cursor_off},\"border_off\":{border_off},\"dxgi_format\":{fmt}",
                size.Width, size.Height
            ),
        })
    }

    fn dxgi(mon: &Monitor) -> Result<Image, String> {
        // SAFETY: plain factory creation.
        let factory: IDXGIFactory1 =
            unsafe { CreateDXGIFactory1() }.map_err(|x| e("CreateDXGIFactory1", x))?;
        let mut found = None;
        let mut a = 0;
        // SAFETY: enumeration ends with an error (DXGI_ERROR_NOT_FOUND).
        while let Ok(adapter) = unsafe { factory.EnumAdapters1(a) } {
            let mut o = 0;
            // SAFETY: as above.
            while let Ok(output) = unsafe { adapter.EnumOutputs(o) } {
                // SAFETY: a live output.
                if let Ok(desc) = unsafe { output.GetDesc() } {
                    let n = desc
                        .DeviceName
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(desc.DeviceName.len());
                    if String::from_utf16_lossy(&desc.DeviceName[..n]) == mon.device {
                        // SAFETY: a live adapter.
                        let ad = unsafe { adapter.GetDesc1() }.ok();
                        let name = ad
                            .map(|d| {
                                let n = d
                                    .Description
                                    .iter()
                                    .position(|&c| c == 0)
                                    .unwrap_or(d.Description.len());
                                String::from_utf16_lossy(&d.Description[..n])
                            })
                            .unwrap_or_default();
                        found = Some((
                            adapter.clone(),
                            output,
                            name,
                            desc.DesktopCoordinates,
                            desc.Rotation.0,
                        ));
                    }
                }
                o += 1;
            }
            a += 1;
        }
        let (adapter, output, adapter_name, coords, rotation) =
            found.ok_or_else(|| format!("no DXGI output is {}", mon.device))?;
        let (dev, ctx) = device(Some(&adapter.cast().map_err(|x| e("IDXGIAdapter", x))?))?;
        let out1: IDXGIOutput1 = output.cast().map_err(|x| e("IDXGIOutput1", x))?;
        // SAFETY: a device on the adapter that owns this output.
        let dup = unsafe { out1.DuplicateOutput(&dev) }.map_err(|x| e("DuplicateOutput", x))?;
        let t0 = Instant::now();
        let mut tries = 0;
        let (w, h, pitch, bgra, fmt) = loop {
            let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut res: Option<IDXGIResource> = None;
            tries += 1;
            // SAFETY: valid out-pointers.
            match unsafe { dup.AcquireNextFrame(500, &mut info, &mut res) } {
                Ok(()) => {
                    let got = if info.LastPresentTime != 0 {
                        match res.as_ref().map(|r| r.cast::<ID3D11Texture2D>()) {
                            Some(Ok(tex)) => Some(read_back(&dev, &ctx, &tex)),
                            _ => None,
                        }
                    } else {
                        None
                    };
                    // SAFETY: a frame was acquired above.
                    let _ = unsafe { dup.ReleaseFrame() };
                    if let Some(r) = got {
                        break r?;
                    }
                }
                Err(x)
                    if x.code() == DXGI_ERROR_WAIT_TIMEOUT
                        && t0.elapsed() < Duration::from_secs(3) => {}
                Err(x) => return Err(e("AcquireNextFrame", x)),
            }
            if t0.elapsed() > Duration::from_secs(3) {
                return Err("no DXGI duplication frame with an image within 3 s".into());
            }
        };
        let first_ms = t0.elapsed().as_secs_f64() * 1000.0;
        Ok(Image {
            origin: (coords.left, coords.top),
            w,
            h,
            pitch,
            bgra,
            info: format!(
                "\"adapter\":{},\"desktop\":[{},{},{},{}],\"rotation\":{rotation},\"acquires\":{tries},\"first_frame_ms\":{first_ms:.1},\"dxgi_format\":{fmt},\"bgra8\":{}",
                json_str(&adapter_name),
                coords.left,
                coords.top,
                coords.right - coords.left,
                coords.bottom - coords.top,
                fmt == DXGI_FORMAT_B8G8R8A8_UNORM.0 as u32
            ),
        })
    }

    fn write_bmp(path: &str, img: &Image, r: &[i32]) -> Result<(), String> {
        let (x0, y0, w, h) = (r[0], r[1], r[2], r[3]);
        if w <= 0 || h <= 0 {
            return Err("empty crop".into());
        }
        let mut body = Vec::with_capacity((w * h * 4) as usize);
        for y in y0..y0 + h {
            for x in x0..x0 + w {
                let p = img.rgb(x, y).ok_or("the crop leaves the monitor")?;
                body.extend_from_slice(&[p[2], p[1], p[0], 0xff]);
            }
        }
        let mut hdr = Vec::with_capacity(54);
        hdr.extend_from_slice(b"BM");
        hdr.extend_from_slice(&(54 + body.len() as u32).to_le_bytes());
        hdr.extend_from_slice(&0u32.to_le_bytes());
        hdr.extend_from_slice(&54u32.to_le_bytes());
        hdr.extend_from_slice(&40u32.to_le_bytes());
        hdr.extend_from_slice(&w.to_le_bytes());
        hdr.extend_from_slice(&(-h).to_le_bytes());
        hdr.extend_from_slice(&1u16.to_le_bytes());
        hdr.extend_from_slice(&32u16.to_le_bytes());
        hdr.extend_from_slice(&[0u8; 24]);
        let mut f = std::fs::File::create(path).map_err(|x| format!("{path}: {x}"))?;
        f.write_all(&hdr)
            .and_then(|()| f.write_all(&body))
            .map_err(|x| format!("{path}: {x}"))
    }

    pub fn run(args: &[String]) -> Result<String, String> {
        const USAGE: &str =
            "usage: iwr-s7-capture wgc|dxgi MONITOR X,Y [X,Y...] [--crop X Y W H FILE.bmp]";
        // SAFETY: called once, before any window or monitor query.
        unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        let method = args.first().ok_or(USAGE)?.as_str();
        let idx: usize = args.get(1).and_then(|s| s.parse().ok()).ok_or(USAGE)?;
        let mons = monitors();
        let mon = mons.get(idx).ok_or_else(|| format!("no monitor {idx}"))?;
        let mut points = Vec::new();
        let mut crop = None;
        let mut i = 2;
        while i < args.len() {
            if args[i] == "--crop" {
                let r: Vec<i32> = args
                    .get(i + 1..i + 5)
                    .ok_or(USAGE)?
                    .iter()
                    .map(|s| s.parse().map_err(|_| USAGE))
                    .collect::<Result<_, _>>()?;
                crop = Some((r, args.get(i + 5).ok_or(USAGE)?.clone()));
                i += 6;
            } else {
                points.push(parse_ints(&args[i]).filter(|v| v.len() == 2).ok_or(USAGE)?);
                i += 1;
            }
        }
        let t0 = Instant::now();
        let img = match method {
            "wgc" => wgc(mon)?,
            "dxgi" => dxgi(mon)?,
            _ => return Err(USAGE.into()),
        };
        let total_ms = t0.elapsed().as_secs_f64() * 1000.0;
        let px: Vec<String> = points
            .iter()
            .map(|p| match img.rgb(p[0], p[1]) {
                Some(c) => format!(
                    "{{\"pt\":[{},{}],\"rgb\":[{},{},{}]}}",
                    p[0], p[1], c[0], c[1], c[2]
                ),
                None => format!("{{\"pt\":[{},{}],\"rgb\":null}}", p[0], p[1]),
            })
            .collect();
        let written = match crop {
            Some((r, path)) => {
                write_bmp(&path, &img, &r)?;
                json_str(&path)
            }
            None => "null".into(),
        };
        Ok(format!(
            "{{\"method\":\"{method}\",\"monitor\":{},\"size\":[{},{}],{},\"total_ms\":{total_ms:.1},\"pixels\":[{}],\"crop\":{written}}}",
            json_str(&mon.device),
            img.w,
            img.h,
            img.info,
            px.join(",")
        ))
    }
}
