//! Panel placement math on any floats, NaN and infinities included: no
//! panics, and finite inputs keep their documented invariants.
#![no_main]
use arbitrary::Arbitrary;
use iwr_core::{Point, Rect, Size};
use iwr_surface::placement::{
    Handle, Output, attach_bar_avoiding, clamp_to_outputs, copy_panel_rect, fit_aspect,
    fit_to_output, map_rect, resize, rounded_region, selection, snap, subtitle_rect_avoiding,
};
use libfuzzer_sys::fuzz_target;

#[derive(Debug, Arbitrary)]
struct Input {
    a: [f32; 4],
    b: [f32; 4],
    c: [f32; 4],
    out: [f32; 4],
    n: u8,
}

fn r(v: [f32; 4]) -> Rect {
    Rect::new(v[0], v[1], v[2], v[3])
}

fuzz_target!(|i: Input| {
    let (a, b, c, o) = (r(i.a), r(i.b), r(i.c), r(i.out));
    let outputs = [Output::new("A", o)];
    let _ = snap(a, &o, &[b, c], 10.0);
    let _ = clamp_to_outputs(a, &outputs);
    let _ = resize(
        a,
        Handle::BottomRight,
        b.x,
        b.y,
        Size::new(c.width, c.height),
    );
    let _ = fit_aspect(Size::new(a.width, a.height), &b);
    let _ = map_rect(&a, &b, &c);
    let _ = copy_panel_rect(&a, &outputs, &[b]);
    let _ = attach_bar_avoiding(&a, Size::new(b.width, b.height), &o, 6.0, &[c]);
    let _ = subtitle_rect_avoiding(&o, a.height, &[b]);
    let _ = rounded_region(&a, b.x, u32::from(i.n % 8));
    let finite = |v: &[f32; 4]| v.iter().all(|x| x.is_finite() && x.abs() < 1.0e6);
    if finite(&i.out) && o.width > 1.0 && o.height > 1.0 && finite(&i.a) && finite(&i.b) {
        // A hundredth of a pixel, or a few f32 steps where those are coarser
        // (0.06 px apart at 800 000): `right()` re-adds a rounded width.
        let biggest = (i.out.iter().chain(&i.a).chain(&i.b)).fold(0.0f32, |m, x| m.max(x.abs()));
        let tol = (biggest * 4.0 * f32::EPSILON).max(1e-2);
        let s = selection(Point::new(a.x, a.y), Point::new(b.x, b.y), &o);
        assert!(s.width >= 0.0 && s.height >= 0.0);
        assert!(s.x >= o.x && s.right() <= o.right() + tol, "{s:?} in {o:?}");
        assert!(
            s.y >= o.y && s.bottom() <= o.bottom() + tol,
            "{s:?} in {o:?}"
        );
        if a.width > 0.0 && a.height > 0.0 {
            let f = fit_to_output(a, &o, i.n % 2 == 0);
            assert!(f.x >= o.x - tol && f.y >= o.y - tol, "{f:?} in {o:?}");
            assert!(
                f.width <= o.width + tol && f.height <= o.height + tol,
                "{f:?} in {o:?}"
            );
        }
    }
});
