//! Shared bits for the S5 geometry spike: the test "game" scene, rectangles and
//! colours. The probe overlay draws magenta exactly where the game draws its
//! yellow dialogue-box border, so a correct geometry source hides every yellow
//! pixel and an off-by-one leaves a yellow line next to the magenta.

/// Dialogue box in window (client-area) coordinates, for any window size.
pub const DIALOG: Rect = Rect {
    x: 40,
    y: 340,
    w: 720,
    h: 120,
};
/// Border width of the dialogue box, and of the probe's outline.
pub const BORDER: i32 = 2;

pub const YELLOW: [u8; 3] = [0xff, 0xd7, 0x00];
pub const NAVY: [u8; 3] = [0x1a, 0x2a, 0x6c];
pub const MAGENTA: [u8; 3] = [0xff, 0x00, 0xff];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    /// Parse "x,y,w,h".
    pub fn parse(s: &str) -> Result<Rect, String> {
        let v: Vec<i32> = s
            .split(',')
            .map(|p| {
                p.trim()
                    .parse::<i32>()
                    .map_err(|e| format!("bad rect {s:?}: {e}"))
            })
            .collect::<Result<_, _>>()?;
        match v[..] {
            [x, y, w, h] => Ok(Rect { x, y, w, h }),
            _ => Err(format!("rect needs x,y,w,h, got {s:?}")),
        }
    }
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }
    /// True for pixels in the `t`-wide ring just inside the rectangle edge.
    pub fn in_ring(&self, x: i32, y: i32, t: i32) -> bool {
        self.contains(x, y)
            && !(x >= self.x + t
                && y >= self.y + t
                && x < self.x + self.w - t
                && y < self.y + self.h - t)
    }
    pub fn offset(&self, dx: i32, dy: i32) -> Rect {
        Rect {
            x: self.x + dx,
            y: self.y + dy,
            ..*self
        }
    }
}

/// The small square the game repaints when animating (for damage tests).
pub fn indicator_rect() -> Rect {
    Rect {
        x: DIALOG.x + DIALOG.w - 34,
        y: DIALOG.y + DIALOG.h - 30,
        w: 20,
        h: 20,
    }
}

fn argb(c: [u8; 3]) -> u32 {
    0xff00_0000 | (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32
}

/// Fake "glyph runs" inside the dialogue box: (row y offset, x offset, width).
const TEXT_RUNS: &[(i32, i32, i32)] = &[
    (22, 24, 38),
    (22, 70, 24),
    (22, 102, 56),
    (22, 166, 30),
    (22, 204, 72),
    (22, 284, 40),
    (52, 24, 64),
    (52, 96, 28),
    (52, 132, 90),
    (52, 230, 46),
    (52, 284, 120),
    (52, 412, 36),
    (82, 24, 48),
    (82, 80, 80),
    (82, 168, 22),
    (82, 198, 60),
];

/// One pixel of the game scene as 0xAARRGGBB. `tick` animates the indicator.
pub fn game_pixel(x: i32, y: i32, w: i32, h: i32, tick: u32) -> u32 {
    let d = DIALOG;
    let ind = indicator_rect();
    if ind.contains(x, y) {
        return if tick.is_multiple_of(2) {
            0xffffffff
        } else {
            0xff00c8c8
        };
    }
    if d.in_ring(x, y, BORDER) {
        return argb(YELLOW);
    }
    if d.contains(x, y) {
        let (lx, ly) = (x - d.x, y - d.y);
        for &(ry, rx, rw) in TEXT_RUNS {
            if ly >= ry && ly < ry + 14 && lx >= rx && lx < rx + rw {
                return 0xffeeeeee;
            }
        }
        return argb(NAVY);
    }
    // Name tag above the box.
    if x >= d.x && x < d.x + 150 && y >= d.y - 34 && y < d.y - 4 {
        return 0xff6a1f3a;
    }
    // Textured background (NCC template matching needs texture): smooth gradient,
    // 40 px tiles and a few diagonal stripes. No magenta and no yellow anywhere.
    let w = w.max(1);
    let h = h.max(1);
    let tile = ((x / 40) + (y / 40)) % 2;
    let r = 30 + (x * 90 / w) + tile * 18;
    let g = 50 + (y * 90 / h) + tile * 10;
    let stripe = ((x + 2 * y) / 23) % 7 == 0;
    let b = 80 + ((x / 40 * 37 + y / 40 * 53) % 60) + if stripe { 50 } else { 0 };
    0xff00_0000
        | (r.clamp(0, 255) as u32) << 16
        | (g.clamp(0, 255) as u32) << 8
        | b.clamp(0, 255) as u32
}

pub fn render_game(w: i32, h: i32, tick: u32) -> Vec<u32> {
    let mut v = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        for x in 0..w {
            v.push(game_pixel(x, y, w, h, tick));
        }
    }
    v
}

/// Save 0xAARRGGBB pixels as an RGB PNG.
pub fn save_argb_png(path: &str, w: u32, h: u32, px: &[u32]) -> Result<(), String> {
    let mut img = image::RgbImage::new(w, h);
    for (i, p) in px.iter().enumerate() {
        let (x, y) = (i as u32 % w, i as u32 / w);
        img.put_pixel(
            x,
            y,
            image::Rgb([(p >> 16) as u8, (p >> 8) as u8, *p as u8]),
        );
    }
    img.save(path).map_err(|e| e.to_string())
}

pub fn near(a: [u8; 3], b: [u8; 3], tol: i32) -> bool {
    (0..3).all(|i| (a[i] as i32 - b[i] as i32).abs() <= tol)
}

/// Minimal argument helper: `--key value` pairs and bare `--flag`s.
pub struct Args(pub Vec<String>);

impl Args {
    pub fn from_env() -> Args {
        Args(std::env::args().skip(1).collect())
    }
    pub fn get(&self, key: &str) -> Option<String> {
        self.0
            .iter()
            .position(|a| a == key)
            .and_then(|i| self.0.get(i + 1).cloned())
    }
    pub fn all(&self, key: &str) -> Vec<String> {
        self.0
            .windows(2)
            .filter(|w| w[0] == key)
            .map(|w| w[1].clone())
            .collect()
    }
    pub fn flag(&self, key: &str) -> bool {
        self.0.iter().any(|a| a == key)
    }
}

/// The KDE test VM (scripts/vm/kde, hostname iwr-kde), opted into with
/// `IWR_PROBE_IN_KDE_VM=1`: its own Plasma session is the one under test.
fn in_kde_vm() -> bool {
    std::env::var_os("IWR_PROBE_IN_KDE_VM").is_some()
        && std::fs::read_to_string("/etc/hostname").is_ok_and(|h| h.trim() == "iwr-kde")
}

/// Refuse to talk to the live desktop. Every test client must run inside an
/// isolated session started by scripts/nested/session.sh (runtime dir
/// /tmp/claude-1000/iwr-rt<N>), never against /run/user/<uid>, except in
/// the KDE test VM ([`in_kde_vm`]).
pub fn require_nested_session() {
    if in_kde_vm() {
        return;
    }
    let rt = std::env::var("XDG_RUNTIME_DIR").unwrap_or_default();
    if !rt.contains("/iwr-rt") {
        eprintln!(
            "refusing to run: XDG_RUNTIME_DIR={rt:?} is not an isolated test session (source <state>/env first)"
        );
        std::process::exit(3);
    }
}

/// As [`require_nested_session`], plus an X display that is not the live :0.
pub fn require_nested_x_display() {
    require_nested_session();
    if in_kde_vm() {
        return;
    }
    let d = std::env::var("DISPLAY").unwrap_or_default();
    if d.is_empty() || d == ":0" || d.starts_with(":0.") {
        eprintln!("refusing to run: DISPLAY={d:?} is not a nested XWayland display");
        std::process::exit(3);
    }
}
