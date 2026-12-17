//! Pixel-probe assertions on a screenshot: is the magenta probe outline exactly
//! on the game's yellow dialogue-box border?
//!
//!   check-outline --image shot.png --rect x,y,w,h [--thickness 2]
//!                 [--crop crop.png] [--thumb thumb.png]
//!
//! Passes when (1) every pixel of the 2 px ring at `rect` is magenta, (2) no
//! yellow border pixel is visible anywhere (an off-by-one would leave a yellow
//! line), (3) the pixel just inside the ring is the box's navy fill and the
//! pixel just outside is neither magenta nor yellow. Prints JSON; exit 1 on fail.
use image::{GenericImageView, Rgb, RgbImage};
use s5_geometry::{Args, MAGENTA, NAVY, Rect, YELLOW, near};

fn opt_json<T: std::fmt::Debug>(o: Option<T>) -> String {
    o.map_or("null".into(), |v| format!("{v:?}"))
}

fn main() {
    let args = Args::from_env();
    let path = args.get("--image").expect("--image");
    let rect = Rect::parse(&args.get("--rect").expect("--rect")).unwrap();
    let t = args.get("--thickness").map_or(2, |v| v.parse().unwrap());
    let img = image::open(&path).expect("open image").to_rgb8();
    let (iw, ih) = (img.width() as i32, img.height() as i32);
    let px = |x: i32, y: i32| -> Option<[u8; 3]> {
        (x >= 0 && y >= 0 && x < iw && y < ih).then(|| img.get_pixel(x as u32, y as u32).0)
    };

    let (mut ring, mut ring_magenta) = (0, 0);
    for y in rect.y..rect.y + rect.h {
        for x in rect.x..rect.x + rect.w {
            if rect.in_ring(x, y, t) {
                ring += 1;
                if px(x, y).is_some_and(|p| near(p, MAGENTA, 24)) {
                    ring_magenta += 1;
                }
            }
        }
    }
    let mut yellow = Vec::new();
    for (x, y, p) in img.enumerate_pixels() {
        if near(p.0, YELLOW, 40) {
            yellow.push((x, y));
        }
    }
    let inside = px(rect.x + t + 1, rect.y + t + 1);
    let outside = px(rect.x - 2, rect.y - 2);
    let inside_ok = inside.is_some_and(|p| near(p, NAVY, 24));
    let outside_ok = outside.is_some_and(|p| !near(p, MAGENTA, 40) && !near(p, YELLOW, 40));
    let pass = ring > 0 && ring == ring_magenta && yellow.is_empty() && inside_ok && outside_ok;
    println!(
        "{{\"image\":\"{path}\",\"rect\":[{},{},{},{}],\"ring_pixels\":{ring},\"ring_magenta\":{ring_magenta},\"yellow_pixels\":{},\"first_yellow\":{},\"inside\":{},\"inside_is_navy\":{inside_ok},\"outside\":{},\"outside_ok\":{outside_ok},\"pass\":{pass}}}",
        rect.x,
        rect.y,
        rect.w,
        rect.h,
        yellow.len(),
        opt_json(yellow.first().map(|p| [p.0, p.1])),
        opt_json(inside),
        opt_json(outside)
    );

    // Evidence images: a 1:1 crop around the box, and a small full-frame thumbnail.
    if let Some(out) = args.get("--crop") {
        let m = 24;
        let x0 = (rect.x - m).clamp(0, iw - 1) as u32;
        let y0 = (rect.y - m).clamp(0, ih - 1) as u32;
        let x1 = (rect.x + rect.w + m).clamp(1, iw) as u32;
        let y1 = (rect.y + rect.h + m).clamp(1, ih) as u32;
        img.view(x0, y0, x1 - x0, y1 - y0)
            .to_image()
            .save(&out)
            .expect("save crop");
    }
    // 8x nearest-neighbour zoom of the top-left corner: shows a 1 px offset clearly.
    if let Some(out) = args.get("--zoom") {
        let (x0, y0) = (
            (rect.x - 8).clamp(0, iw - 24) as u32,
            (rect.y - 8).clamp(0, ih - 24) as u32,
        );
        let corner = img.view(x0, y0, 24, 24).to_image();
        image::imageops::resize(&corner, 192, 192, image::imageops::FilterType::Nearest)
            .save(&out)
            .expect("save zoom");
    }
    if let Some(out) = args.get("--thumb") {
        let tw = 640u32;
        let th = (img.height() * tw / img.width()).max(1);
        let thumb: RgbImage =
            image::imageops::resize(&img, tw, th, image::imageops::FilterType::Triangle);
        let _ = Rgb([0u8; 3]);
        thumb.save(&out).expect("save thumb");
    }
    std::process::exit(if pass { 0 } else { 1 });
}
