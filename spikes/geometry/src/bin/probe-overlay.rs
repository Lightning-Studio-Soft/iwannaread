//! Probe overlay: one full-output, transparent, click-through layer-shell surface
//! on the `overlay` layer that draws magenta rectangles at given output-local
//! logical coordinates. Prints `PROBE_READY <w>x<h>` once the compositor has
//! shown the first frame.
//!
//!   probe-overlay [--outline x,y,w,h]... [--fill x,y,w,h]... [--thickness 2]
use s5_geometry::{Args, MAGENTA, Rect};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, FrameCallbackData, Region},
    delegate_registry,
    output::{OutputHandler, OutputState},
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    shell::{
        WaylandSurface,
        wlr_layer::{
            Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
            LayerSurfaceConfigure,
        },
    },
    shm::{Shm, ShmHandler, slot::SlotPool},
};
use std::io::Write;
use wayland_client::{
    Connection, QueueHandle,
    globals::registry_queue_init,
    protocol::{wl_output, wl_shm, wl_surface},
};

struct Probe {
    registry: RegistryState,
    outputs: OutputState,
    shm: Shm,
    pool: SlotPool,
    layer: LayerSurface,
    outlines: Vec<Rect>,
    fills: Vec<Rect>,
    thickness: i32,
    size: (u32, u32),
    drawn: bool,
    announced: bool,
}

impl Probe {
    fn draw(&mut self, qh: &QueueHandle<Self>) {
        let (w, h) = self.size;
        let stride = w as i32 * 4;
        let (buffer, canvas) = self
            .pool
            .create_buffer(w as i32, h as i32, stride, wl_shm::Format::Argb8888)
            .expect("create buffer");
        canvas.fill(0);
        let mag = 0xff00_0000u32
            | (MAGENTA[0] as u32) << 16
            | (MAGENTA[1] as u32) << 8
            | MAGENTA[2] as u32;
        let mut put = |x: i32, y: i32| {
            if x >= 0 && y >= 0 && (x as u32) < w && (y as u32) < h {
                let i = ((y as u32 * w + x as u32) * 4) as usize;
                canvas[i..i + 4].copy_from_slice(&mag.to_le_bytes());
            }
        };
        for r in &self.fills {
            for y in r.y..r.y + r.h {
                for x in r.x..r.x + r.w {
                    put(x, y);
                }
            }
        }
        for r in &self.outlines {
            for y in r.y..r.y + r.h {
                for x in r.x..r.x + r.w {
                    if r.in_ring(x, y, self.thickness) {
                        put(x, y);
                    }
                }
            }
        }
        let surface = self.layer.wl_surface();
        surface.damage_buffer(0, 0, w as i32, h as i32);
        surface.frame(qh, FrameCallbackData(surface.clone()));
        buffer.attach_to(surface).expect("attach");
        self.layer.commit();
        self.drawn = true;
    }
}

impl CompositorHandler for Probe {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        f: i32,
    ) {
        eprintln!("probe: scale factor {f} (drawing at logical size; buffer scale stays 1)");
    }
    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: wl_output::Transform,
    ) {
    }
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {
        if !self.announced {
            self.announced = true;
            println!("PROBE_READY {}x{}", self.size.0, self.size.1);
            std::io::stdout().flush().ok();
        }
    }
    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
}

impl OutputHandler for Probe {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl LayerShellHandler for Probe {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &LayerSurface) {
        std::process::exit(0);
    }
    fn configure(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        _: &LayerSurface,
        c: LayerSurfaceConfigure,
        _: u32,
    ) {
        let size = (c.new_size.0.max(1), c.new_size.1.max(1));
        if !self.drawn || size != self.size {
            self.size = size;
            eprintln!("probe: configured {}x{}", size.0, size.1);
            self.draw(qh);
        }
    }
}

impl ShmHandler for Probe {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

delegate_registry!(Probe);
impl ProvidesRegistryState for Probe {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState];
}
smithay_client_toolkit::delegate_dispatch2!(Probe);

fn main() {
    s5_geometry::require_nested_session();
    let args = Args::from_env();
    let parse = |k: &str| {
        args.all(k)
            .iter()
            .map(|s| Rect::parse(s).unwrap())
            .collect::<Vec<_>>()
    };
    let outlines = parse("--outline");
    let fills = parse("--fill");
    let thickness = args.get("--thickness").map_or(2, |t| t.parse().unwrap());

    let conn = Connection::connect_to_env().expect("no Wayland display");
    let (globals, mut queue) = registry_queue_init(&conn).unwrap();
    let qh = queue.handle();
    let compositor = CompositorState::bind(&globals, &qh).expect("wl_compositor");
    let layer_shell = LayerShell::bind(&globals, &qh).expect("zwlr_layer_shell_v1 missing");
    let shm = Shm::bind(&globals, &qh).expect("wl_shm");

    let surface = compositor.create_surface(&qh);
    // Click-through: an empty input region.
    let region = Region::new(&compositor).expect("region");
    surface.set_input_region(Some(region.wl_region()));
    let layer =
        layer_shell.create_layer_surface(&qh, surface, Layer::Overlay, Some("iwr-probe"), None);
    layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
    layer.set_exclusive_zone(-1);
    layer.set_keyboard_interactivity(KeyboardInteractivity::None);
    layer.set_size(0, 0);
    layer.commit();

    let pool = SlotPool::new(1920 * 1080 * 4, &shm).expect("pool");
    let mut probe = Probe {
        registry: RegistryState::new(&globals),
        outputs: OutputState::new(&globals, &qh),
        shm,
        pool,
        layer,
        outlines,
        fills,
        thickness,
        size: (0, 0),
        drawn: false,
        announced: false,
    };
    loop {
        queue
            .blocking_dispatch(&mut probe)
            .expect("wayland dispatch");
    }
}
