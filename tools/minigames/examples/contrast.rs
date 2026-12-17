//! Measure, in a screenshot, the WCAG contrast of drawn text against what is
//! actually around it (`scripts/e2e/overlay-polish.sh`).
//!
//! ```text
//! cargo run -p iwr-minigames --example contrast -- --shot shot.png --rect X,Y,W,H \
//!     --text '#ffffff' [--mask '#e8c66a' ...] [--min 4.5] [--name bar]
//! ```
//!
//! Inside `rect` (screenshot pixels):
//! - ink: pixels within 24 (sum of channel differences) of `--text`, the
//!   colour the overlay reports drawing the text in (and of each `--mask`
//!   colour, such as the speaker's, which are not measured), grown over
//!   the glyphs' own strokes: connected pixels under 3:1 against the text
//!   (a thin stem drawn grey);
//! - background: every pixel more than 4 px from any ink, which leaves out
//!   the glyphs' anti-aliased edges and their 1–2 px outline;
//! - the contrast of the text colour against each background pixel. The
//!   check is on the 1st percentile (the worst background, a few stray
//!   pixels aside).
//!
//! Prints one JSON object; exits 1 when there is too little ink (nothing
//! drawn), too little background (the text colour is the background's), a
//! stroke flood over four times the ink (it leaked into a light background:
//! no outline), or the 1st percentile is below `--min`.

use std::process::ExitCode;

/// Contrast with the text under which a pixel connected to ink is the
/// glyph's own stroke, not background.
const STROKE: f64 = 3.0;

fn hex(s: &str) -> Option<[u8; 3]> {
    let s = s.trim_start_matches('#');
    if s.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(s, 16).ok()?;
    Some([(v >> 16) as u8, (v >> 8) as u8, v as u8])
}

fn luminance(c: [u8; 3]) -> f64 {
    let lin = |v: u8| {
        let v = f64::from(v) / 255.0;
        if v <= 0.03928 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(c[0]) + 0.7152 * lin(c[1]) + 0.0722 * lin(c[2])
}

fn contrast(a: [u8; 3], b: [u8; 3]) -> f64 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut shot = None;
    let mut rect = None;
    let mut text = None;
    let mut masks = Vec::new();
    let mut min = 4.5;
    let mut name = String::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let v = it.next().cloned().unwrap_or_default();
        match a.as_str() {
            "--shot" => shot = Some(v),
            "--rect" => {
                let n: Vec<i64> = v
                    .split(',')
                    .filter_map(|x| x.trim().parse::<f64>().ok())
                    .map(|x| x.round() as i64)
                    .collect();
                rect = (n.len() == 4).then(|| (n[0], n[1], n[2], n[3]));
            }
            "--text" => text = hex(&v),
            "--mask" => masks.extend(hex(&v)),
            "--min" => min = v.parse().unwrap_or(4.5),
            "--name" => name = v,
            other => {
                eprintln!("unknown argument {other}");
                return ExitCode::from(2);
            }
        }
    }
    let (Some(shot), Some((rx, ry, rw, rh)), Some(text)) = (shot, rect, text) else {
        eprintln!(
            "usage: contrast --shot PNG --rect X,Y,W,H --text #rrggbb [--mask #rrggbb] [--min 4.5]"
        );
        return ExitCode::from(2);
    };
    let img = match image::open(&shot) {
        Ok(i) => i.to_rgb8(),
        Err(e) => {
            eprintln!("{shot}: {e}");
            return ExitCode::from(2);
        }
    };
    let x0 = rx.clamp(0, i64::from(img.width())) as u32;
    let y0 = ry.clamp(0, i64::from(img.height())) as u32;
    let x1 = (rx + rw).clamp(0, i64::from(img.width())) as u32;
    let y1 = (ry + rh).clamp(0, i64::from(img.height())) as u32;
    let (w, h) = (
        (x1.saturating_sub(x0)) as usize,
        (y1.saturating_sub(y0)) as usize,
    );
    let near = |p: [u8; 3], c: [u8; 3]| {
        (0..3)
            .map(|k| (i32::from(p[k]) - i32::from(c[k])).abs())
            .sum::<i32>()
            <= 24
    };
    let px = |x: usize, y: usize| img.get_pixel(x0 + x as u32, y0 + y as u32).0;
    let mut ink = vec![false; w * h];
    let mut text_px = 0u64;
    for y in 0..h {
        for x in 0..w {
            let p = px(x, y);
            let t = near(p, text);
            text_px += u64::from(t);
            ink[y * w + x] = t || masks.iter().any(|&m| near(p, m));
        }
    }
    // A thin stroke at a fractional position never reaches the text colour:
    // the 2 px stem of "[" is drawn as 171 and 211 grey under white text,
    // and was measured as a light background (a p1 of 2.65 under 18:1
    // text, docs/phase2/overlay-polish.md "Session 3"). Ink also takes in
    // what is connected (8 neighbours) to ink through pixels as light, or
    // as dark, as the text (contrast against it under 3:1): the glyph's own
    // body. The outline drawn around every glyph stops the flood, so a
    // light background next to the text is still measured.
    let mut stroke_px = 0u64;
    let mut stack: Vec<usize> = (0..w * h).filter(|&i| ink[i]).collect();
    while let Some(i) = stack.pop() {
        let (x, y) = ((i % w) as i64, (i / w) as i64);
        for (dx, dy) in [
            (-1, -1),
            (0, -1),
            (1, -1),
            (-1, 0),
            (1, 0),
            (-1, 1),
            (0, 1),
            (1, 1),
        ] {
            let (nx, ny) = (x + dx, y + dy);
            if nx < 0 || ny < 0 || nx >= w as i64 || ny >= h as i64 {
                continue;
            }
            let j = ny as usize * w + nx as usize;
            if !ink[j] && contrast(text, px(nx as usize, ny as usize)) < STROKE {
                ink[j] = true;
                stroke_px += 1;
                stack.push(j);
            }
        }
    }
    // Everything within 4 px of ink is the glyphs' edge or outline.
    const R: usize = 4;
    let mut rows = vec![false; w * h];
    for y in 0..h {
        for x in 0..w {
            let lo = x.saturating_sub(R);
            let hi = (x + R).min(w.saturating_sub(1));
            rows[y * w + x] = (lo..=hi).any(|i| ink[y * w + i]);
        }
    }
    let mut contrasts = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let lo = y.saturating_sub(R);
            let hi = (y + R).min(h.saturating_sub(1));
            if !(lo..=hi).any(|j| rows[j * w + x]) {
                contrasts.push(contrast(text, px(x, y)));
            }
        }
    }
    contrasts.sort_by(f64::total_cmp);
    let pct = |q: f64| {
        contrasts
            .get(((contrasts.len() as f64 - 1.0) * q).round() as usize)
            .copied()
            .unwrap_or(0.0)
    };
    let area = (w * h).max(1) as f64;
    let bg_fraction = contrasts.len() as f64 / area;
    let (p1, median, min_seen) = (pct(0.01), pct(0.5), pct(0.0));
    // A flood far larger than the ink went into the background: no outline.
    let flooded = stroke_px > 4 * text_px;
    let pass = text_px >= 30 && bg_fraction >= 0.2 && !flooded && p1 >= min;
    println!(
        "{}",
        serde_json::json!({
            "name": name, "shot": shot, "rect": [rx, ry, rw, rh],
            "text": format!("#{:02x}{:02x}{:02x}", text[0], text[1], text[2]),
            "text_pixels": text_px, "stroke_pixels": stroke_px,
            "background_pixels": contrasts.len(),
            "background_fraction": (bg_fraction * 1000.0).round() / 1000.0,
            "contrast_p1": (p1 * 100.0).round() / 100.0,
            "contrast_median": (median * 100.0).round() / 100.0,
            "contrast_min": (min_seen * 100.0).round() / 100.0,
            "min": min, "pass": pass,
        })
    );
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
