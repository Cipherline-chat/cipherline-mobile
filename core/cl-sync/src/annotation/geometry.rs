//! Pure coordinate mapping for drawing on a video tile — a port of desktop
//! `apps/desktop/src/utils/annotationGeometry.ts`.
//!
//! Every annotation point is stored and transmitted NORMALIZED to the video's intrinsic frame:
//! x, y in [0, 1] over videoWidth × videoHeight. Each client maps it through its own view box and
//! fit (letterbox for contain, crop for cover), so a stroke lands on the same pixel of the
//! *content* on every screen whatever the tile size, density or fullscreen state.

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

impl Point {
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fit {
    /// Whole frame visible, letterboxed (desktop `object-fit: contain`).
    Contain,
    /// Box fully covered, frame cropped (desktop `object-fit: cover`).
    Cover,
}

/// Where, within the view box, the frame is actually painted (view px).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ContentRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// The rectangle the frame occupies inside a `box_w × box_h` view for the given fit, centred.
/// `None` until the video has a size (0×0) or the box has collapsed — never draw on nothing.
pub fn content_rect(box_w: f64, box_h: f64, intrinsic_w: f64, intrinsic_h: f64, fit: Fit) -> Option<ContentRect> {
    if !(intrinsic_w > 0.0) || !(intrinsic_h > 0.0) || !(box_w > 0.0) || !(box_h > 0.0) {
        return None;
    }
    let sx = box_w / intrinsic_w;
    let sy = box_h / intrinsic_h;
    let scale = match fit {
        Fit::Contain => sx.min(sy),
        Fit::Cover => sx.max(sy),
    };
    let width = intrinsic_w * scale;
    let height = intrinsic_h * scale;
    Some(ContentRect { x: (box_w - width) / 2.0, y: (box_h - height) / 2.0, width, height })
}

/// View px → normalized frame coords. May fall outside [0,1] in a letterbox bar.
pub fn to_normalized(pt: Point, rect: &ContentRect) -> Point {
    Point { x: (pt.x - rect.x) / rect.width, y: (pt.y - rect.y) / rect.height }
}

/// Normalized frame coords → view px.
pub fn to_element(norm: Point, rect: &ContentRect) -> Point {
    Point { x: rect.x + norm.x * rect.width, y: rect.y + norm.y * rect.height }
}

pub fn is_inside_content(norm: Point) -> bool {
    norm.x >= 0.0 && norm.x <= 1.0 && norm.y >= 0.0 && norm.y <= 1.0
}

/// Clamp into the frame: a hand drifting into the bar keeps the line on the frame edge.
pub fn clamp_unit(norm: Point) -> Point {
    Point { x: norm.x.clamp(0.0, 1.0), y: norm.y.clamp(0.0, 1.0) }
}

/// Wire-safety: both coords finite and inside the unit square.
pub fn is_valid_wire_point(p: Point) -> bool {
    p.x.is_finite() && p.y.is_finite() && is_inside_content(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HD: (f64, f64) = (1920.0, 1080.0);
    fn close(a: f64, b: f64, places: i32) -> bool {
        (a - b).abs() < 0.5 * 10f64.powi(-places)
    }

    #[test]
    fn letterboxes_top_bottom_when_box_is_taller() {
        let r = content_rect(800.0, 800.0, HD.0, HD.1, Fit::Contain).unwrap();
        assert_eq!(r.width, 800.0);
        assert!(close(r.height, 450.0, 6));
        assert_eq!(r.x, 0.0);
        assert!(close(r.y, 175.0, 6));
    }

    #[test]
    fn letterboxes_left_right_when_box_is_wider() {
        let r = content_rect(1600.0, 450.0, HD.0, HD.1, Fit::Contain).unwrap();
        assert_eq!(r.height, 450.0);
        assert!(close(r.width, 800.0, 6));
        assert!(close(r.x, 400.0, 6));
        assert_eq!(r.y, 0.0);
    }

    #[test]
    fn fills_exactly_when_aspects_match() {
        assert_eq!(content_rect(960.0, 540.0, HD.0, HD.1, Fit::Contain), Some(ContentRect { x: 0.0, y: 0.0, width: 960.0, height: 540.0 }));
    }

    #[test]
    fn portrait_frame_in_landscape_box() {
        let r = content_rect(1600.0, 900.0, 1080.0, 1920.0, Fit::Contain).unwrap();
        assert_eq!(r.height, 900.0);
        assert!(close(r.width, 506.25, 6));
        assert!(close(r.x, (1600.0 - 506.25) / 2.0, 6));
    }

    #[test]
    fn cover_overflows_on_the_axis_that_would_letterbox() {
        let r = content_rect(800.0, 800.0, HD.0, HD.1, Fit::Cover).unwrap();
        assert_eq!(r.height, 800.0);
        assert!(close(r.width, 1422.22, 1));
        assert!(r.x < 0.0);
        assert_eq!(r.y, 0.0);
    }

    #[test]
    fn none_before_metadata_or_for_a_collapsed_box() {
        assert!(content_rect(800.0, 450.0, 0.0, 0.0, Fit::Contain).is_none());
        assert!(content_rect(0.0, 450.0, HD.0, HD.1, Fit::Contain).is_none());
        assert!(content_rect(800.0, 450.0, f64::NAN, 1.0, Fit::Contain).is_none());
    }

    #[test]
    fn centre_maps_to_the_centre_at_every_size() {
        for (w, h) in [(320.0, 180.0), (800.0, 800.0), (1600.0, 450.0), (390.0, 844.0)] {
            for fit in [Fit::Contain, Fit::Cover] {
                let r = content_rect(w, h, HD.0, HD.1, fit).unwrap();
                let el = to_element(Point::new(0.5, 0.5), &r);
                assert!(close(el.x, w / 2.0, 6) && close(el.y, h / 2.0, 6));
            }
        }
    }

    #[test]
    fn same_intrinsic_pixel_at_every_size_the_cross_client_property() {
        let n = Point::new(0.3, 0.7);
        let mut px = None;
        for (w, h) in [(320.0, 180.0), (800.0, 800.0), (1600.0, 450.0), (390.0, 844.0)] {
            for fit in [Fit::Contain, Fit::Cover] {
                let r = content_rect(w, h, HD.0, HD.1, fit).unwrap();
                let el = to_element(n, &r);
                let back = to_normalized(el, &r);
                let q = (back.x * HD.0, back.y * HD.1);
                let p0 = *px.get_or_insert(q);
                assert!(close(q.0, p0.0, 6) && close(q.1, p0.1, 6));
            }
        }
    }

    #[test]
    fn round_trips_element_normalized_without_drift() {
        let r = content_rect(1234.0, 567.0, 1280.0, 720.0, Fit::Contain).unwrap();
        for p in [Point::new(0.0, 0.0), Point::new(1.0, 1.0), Point::new(0.123, 0.987)] {
            let back = to_normalized(to_element(p, &r), &r);
            assert!(close(back.x, p.x, 9) && close(back.y, p.y, 9));
        }
    }

    #[test]
    fn letterbox_point_is_outside_and_clamp_pins_it() {
        let r = content_rect(800.0, 800.0, HD.0, HD.1, Fit::Contain).unwrap();
        let n = to_normalized(Point::new(400.0, 50.0), &r);
        assert!(n.y < 0.0);
        assert!(!is_inside_content(n));
        assert!(is_inside_content(to_normalized(Point::new(400.0, 400.0), &r)));
        assert_eq!(clamp_unit(Point::new(1.4, -0.2)), Point::new(1.0, 0.0));
        assert_eq!(clamp_unit(Point::new(0.5, 0.5)), Point::new(0.5, 0.5));
    }

    #[test]
    fn wire_point_validity() {
        for (p, ok) in [
            (Point::new(0.0, 0.0), true),
            (Point::new(1.0, 1.0), true),
            (Point::new(0.5, 0.5), true),
            (Point::new(-0.0001, 0.5), false),
            (Point::new(0.5, 1.0001), false),
            (Point::new(f64::NAN, 0.5), false),
            (Point::new(f64::INFINITY, 0.5), false),
        ] {
            assert_eq!(is_valid_wire_point(p), ok, "{p:?}");
        }
    }
}
