//! Native Wayland "game": an xdg_toplevel showing the test scene (textured
//! background, dialogue box with a yellow border at a fixed window offset).
//!
//!   wl-game [--size 800x500] [--fullscreen] [--title iwr-game] [--app-id iwr-game]
//!           [--animate-fps N] [--dump first-frame.png]
//!
//! Prints one JSON line per configure. With --animate-fps it repaints only the
//! 20x20 indicator square and damages only that rectangle.
use s5_geometry::{Args, indicator_rect, render_game, save_argb_png};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    delegate_registry,
    output::{OutputHandler, OutputState},
    reexports::{
        calloop::{
            EventLoop,
            timer::{TimeoutAction, Timer},
        },
        calloop_wayland_source::WaylandSource,
    },
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    shell::{
        WaylandSurface,
        xdg::{
            XdgShell,
            window::{Window, WindowConfigure, WindowDecorations, WindowHandler},
        },
    },
    shm::{Shm, ShmHandler, slot::SlotPool},
};
use std::time::Duration;
use wayland_client::{
    Connection, QueueHandle,
    globals::registry_queue_init,
    protocol::{wl_output, wl_shm, wl_surface},
};

struct Game {
    registry: RegistryState,
    outputs: OutputState,
    shm: Shm,
    pool: SlotPool,
    window: Window,
    size: (i32, i32),
    default_size: (i32, i32),
    configured: bool,
    tick: u32,
    dump: Option<String>,
}

impl Game {
    fn draw(&mut self, damage_indicator_only: bool) {
        let (w, h) = self.size;
        let px = render_game(w, h, self.tick);
        if let Some(path) = self.dump.take() {
            save_argb_png(&path, w as u32, h as u32, &px).expect("dump");
        }
        let (buffer, canvas) = self
            .pool
            .create_buffer(w, h, w * 4, wl_shm::Format::Xrgb8888)
            .expect("create buffer");
        for (i, p) in px.iter().enumerate() {
            canvas[i * 4..i * 4 + 4].copy_from_slice(&p.to_le_bytes());
        }
        let surface = self.window.wl_surface();
        if damage_indicator_only {
            let r = indicator_rect();
            surface.damage_buffer(r.x, r.y, r.w, r.h);
        } else {
            surface.damage_buffer(0, 0, w, h);
        }
        buffer.attach_to(surface).expect("attach");
        self.window.commit();
    }
}

impl CompositorHandler for Game {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: i32,
    ) {
    }
    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: wl_output::Transform,
    ) {
    }
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {}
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

impl OutputHandler for Game {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl WindowHandler for Game {
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &Window) {
        std::process::exit(0);
    }
    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &Window,
        c: WindowConfigure,
        _: u32,
    ) {
        let w = c.new_size.0.map_or(self.default_size.0, |v| v.get() as i32);
        let h = c.new_size.1.map_or(self.default_size.1, |v| v.get() as i32);
        println!(
            "{{\"event\":\"configure\",\"w\":{w},\"h\":{h},\"decoration\":\"{:?}\",\"fullscreen\":{},\"maximized\":{},\"tiled\":{}}}",
            c.decoration_mode,
            c.is_fullscreen(),
            c.is_maximized(),
            c.is_tiled()
        );
        self.size = (w, h);
        self.configured = true;
        self.draw(false);
    }
}

impl ShmHandler for Game {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

delegate_registry!(Game);
impl ProvidesRegistryState for Game {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState];
}
smithay_client_toolkit::delegate_dispatch2!(Game);

fn main() {
    s5_geometry::require_nested_session();
    let args = Args::from_env();
    let size = args.get("--size").unwrap_or_else(|| "800x500".into());
    let (w, h) = size.split_once('x').expect("--size WxH");
    let default_size = (w.parse::<i32>().unwrap(), h.parse::<i32>().unwrap());

    let conn = Connection::connect_to_env().expect("no Wayland display");
    let (globals, queue) = registry_queue_init(&conn).unwrap();
    let qh = queue.handle();
    let mut event_loop: EventLoop<Game> = EventLoop::try_new().unwrap();
    WaylandSource::new(conn.clone(), queue)
        .insert(event_loop.handle())
        .unwrap();

    let compositor = CompositorState::bind(&globals, &qh).expect("wl_compositor");
    let xdg = XdgShell::bind(&globals, &qh).expect("xdg_wm_base");
    let shm = Shm::bind(&globals, &qh).expect("wl_shm");
    let surface = compositor.create_surface(&qh);
    let window = xdg.create_window(surface, WindowDecorations::RequestServer, &qh);
    window.set_title(args.get("--title").unwrap_or_else(|| "iwr-game".into()));
    window.set_app_id(args.get("--app-id").unwrap_or_else(|| "iwr-game".into()));
    window.set_min_size(Some((default_size.0 as u32, default_size.1 as u32)));
    if args.flag("--fullscreen") {
        window.set_fullscreen(None);
    }
    window.commit();

    let pool = SlotPool::new((default_size.0 * default_size.1 * 4) as usize, &shm).expect("pool");
    let mut game = Game {
        registry: RegistryState::new(&globals),
        outputs: OutputState::new(&globals, &qh),
        shm,
        pool,
        window,
        size: default_size,
        default_size,
        configured: false,
        tick: 0,
        dump: args.get("--dump"),
    };

    if let Some(fps) = args.get("--animate-fps").map(|f| f.parse::<u64>().unwrap()) {
        let period = Duration::from_micros(1_000_000 / fps.max(1));
        event_loop
            .handle()
            .insert_source(
                Timer::from_duration(period),
                move |_, _, game: &mut Game| {
                    if game.configured {
                        game.tick += 1;
                        game.draw(true);
                    }
                    TimeoutAction::ToDuration(period)
                },
            )
            .unwrap();
    }
    loop {
        event_loop.dispatch(None, &mut game).expect("dispatch");
    }
}
