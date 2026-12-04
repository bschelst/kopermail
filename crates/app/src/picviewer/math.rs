// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The sums of the picture viewer: fit, zoom steps, zoom around the mouse, pan limits
//! and quarter turns. All in screen px, the picture centre is the origin.

/// smallest and biggest zoom, 5% and 800%
pub(crate) const MIN_ZOOM: f32 = 0.05;
pub(crate) const MAX_ZOOM: f32 = 8.0;

/// the zoom steps of the buttons and of + and -
const STEPS: &[f32] = &[
    0.05, 0.1, 0.15, 0.25, 0.33, 0.5, 0.67, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0, 4.0, 6.0, 8.0,
];

/// one wheel notch zooms this much
pub(crate) const WHEEL_FACTOR: f32 = 1.15;

pub(crate) fn clamp_zoom(z: f32) -> f32 {
    if z.is_finite() {
        z.clamp(MIN_ZOOM, MAX_ZOOM)
    } else {
        1.0
    }
}

/// the zoom that shows all of the picture in the view, never bigger than 100%
pub(crate) fn fit_zoom(img: (f32, f32), view: (f32, f32)) -> f32 {
    let (iw, ih) = img;
    let (vw, vh) = view;
    if iw <= 0. || ih <= 0. || vw <= 0. || vh <= 0. {
        return 1.0;
    }
    clamp_zoom((vw / iw).min(vh / ih).min(1.0))
}

/// the next step up, a little over the current one so 99.9% goes to 100%
pub(crate) fn zoom_in(z: f32) -> f32 {
    STEPS
        .iter()
        .copied()
        .find(|s| *s > z * 1.01)
        .unwrap_or(MAX_ZOOM)
}

pub(crate) fn zoom_out(z: f32) -> f32 {
    STEPS
        .iter()
        .rev()
        .copied()
        .find(|s| *s < z * 0.99)
        .unwrap_or(MIN_ZOOM)
}

/// the wheel: `up` notches zoom in, negative ones out. can be a fraction (touchpad)
pub(crate) fn wheel_zoom(z: f32, up: f32) -> f32 {
    if !up.is_finite() || up == 0. {
        return z;
    }
    clamp_zoom(z * WHEEL_FACTOR.powf(up.clamp(-10., 10.)))
}

/// the pan after a zoom from `old` to `new` so the point under the mouse stays put.
/// `at` is the mouse relative to the view centre
pub(crate) fn zoom_around(pan: (f32, f32), at: (f32, f32), old: f32, new: f32) -> (f32, f32) {
    if old <= 0. || !old.is_finite() || !new.is_finite() {
        return pan;
    }
    let k = new / old;
    (at.0 - (at.0 - pan.0) * k, at.1 - (at.1 - pan.1) * k)
}

/// keeps the picture in view: smaller than the view it sits in the middle, bigger
/// it can move until its edge reaches the edge of the view
pub(crate) fn clamp_pan(pan: (f32, f32), shown: (f32, f32), view: (f32, f32)) -> (f32, f32) {
    let axis = |p: f32, s: f32, v: f32| {
        if !p.is_finite() || s <= v {
            0.
        } else {
            let room = (s - v) / 2.;
            p.clamp(-room, room)
        }
    };
    (axis(pan.0, shown.0, view.0), axis(pan.1, shown.1, view.1))
}

/// quarter turns clockwise, 0..4
pub(crate) fn turn_right(q: u8) -> u8 {
    (q + 1) % 4
}

pub(crate) fn turn_left(q: u8) -> u8 {
    (q + 3) % 4
}

/// width and height after `q` quarter turns
pub(crate) fn turned(size: (f32, f32), q: u8) -> (f32, f32) {
    if q % 2 == 1 { (size.1, size.0) } else { size }
}

/// "125%"
pub(crate) fn percent(z: f32) -> String {
    format!("{}%", (z * 100.).round() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_never_blows_up_a_small_picture() {
        assert_eq!(fit_zoom((100., 50.), (800., 600.)), 1.0);
        assert!((fit_zoom((1600., 600.), (800., 600.)) - 0.5).abs() < 1e-6);
        assert!((fit_zoom((800., 1200.), (800., 600.)) - 0.5).abs() < 1e-6);
        assert_eq!(fit_zoom((0., 10.), (800., 600.)), 1.0);
        assert_eq!(fit_zoom((10., 10.), (0., 0.)), 1.0);
        // a huge one stops at the smallest zoom
        assert_eq!(fit_zoom((1_000_000., 10.), (100., 100.)), MIN_ZOOM);
    }

    #[test]
    fn steps_go_up_and_down_and_stop() {
        assert_eq!(zoom_in(1.0), 1.25);
        assert_eq!(zoom_out(1.0), 0.75);
        assert_eq!(zoom_in(0.999), 1.25);
        assert_eq!(zoom_in(0.9), 1.0);
        assert_eq!(zoom_out(0.9), 0.75);
        assert_eq!(zoom_in(MAX_ZOOM), MAX_ZOOM);
        assert_eq!(zoom_out(MIN_ZOOM), MIN_ZOOM);
    }

    #[test]
    fn wheel_up_zooms_in_and_is_clamped() {
        assert!(wheel_zoom(1.0, 1.) > 1.0);
        assert!(wheel_zoom(1.0, -1.) < 1.0);
        assert_eq!(wheel_zoom(1.0, 0.), 1.0);
        assert_eq!(wheel_zoom(1.0, f32::NAN), 1.0);
        assert_eq!(wheel_zoom(MAX_ZOOM, 5.), MAX_ZOOM);
        assert_eq!(wheel_zoom(MIN_ZOOM, -5.), MIN_ZOOM);
    }

    #[test]
    fn the_point_under_the_mouse_stays() {
        // picture point under the mouse before: (at - pan) / old
        let (pan, at, old, new) = ((10., -20.), (100., 50.), 1.0, 2.0);
        let before = ((at.0 - pan.0) / old, (at.1 - pan.1) / old);
        let p2 = zoom_around(pan, at, old, new);
        let after = ((at.0 - p2.0) / new, (at.1 - p2.1) / new);
        assert!((before.0 - after.0).abs() < 1e-4 && (before.1 - after.1).abs() < 1e-4);
        // zoom on the centre keeps a centred picture centred
        assert_eq!(zoom_around((0., 0.), (0., 0.), 1.0, 3.0), (0., 0.));
        assert_eq!(zoom_around((5., 5.), (1., 1.), 0.0, 3.0), (5., 5.));
    }

    #[test]
    fn pan_keeps_the_picture_in_view() {
        // smaller than the view: centred
        assert_eq!(clamp_pan((50., 50.), (100., 100.), (800., 600.)), (0., 0.));
        // bigger: up to the edge
        assert_eq!(clamp_pan((500., -500.), (1000., 1000.), (800., 600.)), (100., -200.));
        assert_eq!(clamp_pan((20., 30.), (1000., 1000.), (800., 600.)), (20., 30.));
        assert_eq!(clamp_pan((f32::NAN, 0.), (1000., 1000.), (800., 600.)), (0., 0.));
    }

    #[test]
    fn quarter_turns_wrap_and_swap_the_sides() {
        assert_eq!(turn_right(3), 0);
        assert_eq!(turn_left(0), 3);
        assert_eq!(turn_left(turn_right(1)), 1);
        assert_eq!(turned((4., 3.), 1), (3., 4.));
        assert_eq!(turned((4., 3.), 2), (4., 3.));
        assert_eq!(turned((4., 3.), 3), (3., 4.));
    }

    #[test]
    fn percent_is_rounded() {
        assert_eq!(percent(1.0), "100%");
        assert_eq!(percent(0.666), "67%");
        assert_eq!(percent(0.05), "5%");
    }
}
