//! Stacking placement rules.
//!
//! Behavior reference: Umbriel stacking. New windows are centered and only
//! shift diagonally when they would completely cover another visible window.
//! Pure functions keep the behavior unit-testable without a Wayland client or
//! renderer.

use smithay::utils::{Logical, Point, Rectangle, Size};

/// Number of cascade slots before the offset wraps back to the center.
pub const CASCADE_INDEX_WRAP: usize = 8;

/// Where a newly mapped window should appear before its first buffer is
/// committed. The real size is unknown at this point, so aim at the output
/// center and let [`stacking_position`] refine the position on the first commit.
pub fn initial_position(output: Rectangle<i32, Logical>) -> Point<i32, Logical> {
    Point::from((
        output.loc.x + output.size.w / 2,
        output.loc.y + output.size.h / 2,
    ))
}

/// Umbriel-style stacking placement.
///
/// The window starts centered. If that rectangle completely covers another
/// window whose upper-left corner is visible, shift diagonally by `step`
/// until it no longer does. The offset clears a title bar (minimum 32 logical
/// pixels) and is clamped to the output. This mirrors the behavior documented
/// for Umbriel's stacking layout without copying its implementation.
pub fn stacking_position(
    output: Rectangle<i32, Logical>,
    window_size: Size<i32, Logical>,
    existing: &[Rectangle<i32, Logical>],
    step: i32,
) -> Point<i32, Logical> {
    let step = step.max(32);
    let max_x = output.loc.x + (output.size.w - window_size.w).max(0);
    let max_y = output.loc.y + (output.size.h - window_size.h).max(0);
    let centered = Point::from((
        output.loc.x + (output.size.w - window_size.w) / 2,
        output.loc.y + (output.size.h - window_size.h) / 2,
    ));

    let mut position = centered;
    for _ in 0..CASCADE_INDEX_WRAP {
        let candidate = Rectangle::new(position, window_size);
        let covered = existing
            .iter()
            .any(|other| upper_left_visible(*other, output) && contains_rect(candidate, *other));
        if !covered {
            return position;
        }

        let next = Point::from((
            (position.x + step).min(max_x),
            (position.y + step).min(max_y),
        ));
        if next == position {
            break;
        }
        position = next;
    }
    position
}

fn upper_left_visible(rect: Rectangle<i32, Logical>, output: Rectangle<i32, Logical>) -> bool {
    rect.loc.x >= output.loc.x
        && rect.loc.y >= output.loc.y
        && rect.loc.x < output.loc.x + output.size.w
        && rect.loc.y < output.loc.y + output.size.h
}

fn contains_rect(outer: Rectangle<i32, Logical>, inner: Rectangle<i32, Logical>) -> bool {
    inner.loc.x >= outer.loc.x
        && inner.loc.y >= outer.loc.y
        && inner.loc.x + inner.size.w <= outer.loc.x + outer.size.w
        && inner.loc.y + inner.size.h <= outer.loc.y + outer.size.h
}

/// Position of a window during a compositor-owned drag.
///
/// The calculation always uses the original press location and the original
/// window location. It never feeds the previous frame's position back in, so
/// rounding cannot accumulate into drift.
pub fn drag_position(
    initial_location: Point<i32, Logical>,
    start_pointer: Point<f64, Logical>,
    current_pointer: Point<f64, Logical>,
) -> Point<i32, Logical> {
    (initial_location.to_f64() + (current_pointer - start_pointer)).to_i32_round()
}

/// Placement shared by pointer edge drops and keyboard layout shortcuts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapRegion {
    Maximized,
    LeftHalf,
    RightHalf,
    TopHalf,
    BottomHalf,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

/// Center a child (dialog) over its parent, clamped to the output.
pub fn center_over(
    parent: Rectangle<i32, Logical>,
    child: Size<i32, Logical>,
    output: Rectangle<i32, Logical>,
) -> Point<i32, Logical> {
    let max_x = output.loc.x + (output.size.w - child.w).max(0);
    let max_y = output.loc.y + (output.size.h - child.h).max(0);
    Point::from((
        (parent.loc.x + (parent.size.w - child.w) / 2).clamp(output.loc.x, max_x),
        (parent.loc.y + (parent.size.h - child.h) / 2).clamp(output.loc.y, max_y),
    ))
}

/// Pointer snap zones are deliberately narrow and independent of output size.
/// Keyboard half/quarter shortcuts remain available, but dragging only selects
/// left/right halves or top-edge maximize. There is no bottom drop zone.
pub fn snap_region(
    pointer: Point<f64, Logical>,
    output: Rectangle<i32, Logical>,
) -> Option<SnapRegion> {
    const EDGE: f64 = 8.0;
    let x = pointer.x - output.loc.x as f64;
    let y = pointer.y - output.loc.y as f64;
    let w = output.size.w as f64;
    let h = output.size.h as f64;
    // Do not snap onto this output while the pointer is outside its bounds.
    if x < 0. || y < 0. || x >= w || y >= h {
        return None;
    }
    // Top wins at corners: reaching the top always fills the usable area.
    if y < EDGE {
        Some(SnapRegion::Maximized)
    } else if x < EDGE {
        Some(SnapRegion::LeftHalf)
    } else if x >= w - EDGE {
        Some(SnapRegion::RightHalf)
    } else {
        None
    }
}

/// Compute the target rectangle for a drop zone inside the usable area.
pub fn snap_geometry(area: Rectangle<i32, Logical>, region: SnapRegion) -> Rectangle<i32, Logical> {
    let half_w = (area.size.w / 2).max(1);
    let half_h = (area.size.h / 2).max(1);
    let (loc, size) = match region {
        SnapRegion::Maximized => (area.loc, (area.size.w, area.size.h)),
        SnapRegion::LeftHalf => (area.loc, (half_w, area.size.h)),
        SnapRegion::RightHalf => (
            Point::from((area.loc.x + half_w, area.loc.y)),
            (area.size.w - half_w, area.size.h),
        ),
        SnapRegion::TopHalf => (area.loc, (area.size.w, half_h)),
        SnapRegion::BottomHalf => (
            Point::from((area.loc.x, area.loc.y + half_h)),
            (area.size.w, area.size.h - half_h),
        ),
        SnapRegion::TopLeft => (area.loc, (half_w, half_h)),
        SnapRegion::TopRight => (
            Point::from((area.loc.x + half_w, area.loc.y)),
            (area.size.w - half_w, half_h),
        ),
        SnapRegion::BottomLeft => (
            Point::from((area.loc.x, area.loc.y + half_h)),
            (half_w, area.size.h - half_h),
        ),
        SnapRegion::BottomRight => (
            Point::from((area.loc.x + half_w, area.loc.y + half_h)),
            (area.size.w - half_w, area.size.h - half_h),
        ),
    };
    Rectangle::new(loc, Size::from(size))
}

/// xdg-shell uses zero to mean an unconstrained axis. Keep explicit client
/// minima, including values below our fallback; invalid maxima never lower it.
#[derive(Debug, Clone, Copy)]
pub struct SizeLimits {
    pub min: Size<i32, Logical>,
    pub max: Size<i32, Logical>,
}

impl SizeLimits {
    pub fn clamp(self, size: Size<i32, Logical>) -> Size<i32, Logical> {
        let axis = |value: i32, min: i32, max: i32| {
            let min = if min > 0 {
                min
            } else if max > 0 {
                // An explicit small maximum also bounds the fallback minimum.
                max.min(64)
            } else {
                64
            };
            let max = if max > 0 { max.max(min) } else { i32::MAX };
            value.clamp(min, max)
        };
        (
            axis(size.w, self.min.w, self.max.w),
            axis(size.h, self.min.h, self.max.h),
        )
            .into()
    }
}

/// Interactive resize geometry for a floating window.
///
/// `edges` are booleans for left/right/top/bottom; the caller passes the
/// xdg-shell ResizeEdge bits. The opposite edge stays fixed, and the result is
/// clamped to a minimum size so a client can never be configured to 0x0.
pub fn resize_geometry(
    initial: Rectangle<i32, Logical>,
    delta: Point<f64, Logical>,
    left: bool,
    right: bool,
    top: bool,
    bottom: bool,
    limits: SizeLimits,
) -> (Point<i32, Logical>, Size<i32, Logical>) {
    let dx = delta.x.round() as i32;
    let dy = delta.y.round() as i32;

    let mut x = initial.loc.x;
    let mut y = initial.loc.y;
    let mut w = initial.size.w;
    let mut h = initial.size.h;

    if left {
        x += dx;
        w -= dx;
    }
    if right {
        w += dx;
    }
    if top {
        y += dy;
        h -= dy;
    }
    if bottom {
        h += dy;
    }

    let size = limits.clamp((w.max(0), h.max(0)).into());
    w = size.w;
    h = size.h;

    // Keep the edge opposite the drag anchored when clamping.
    if left {
        x = initial.loc.x + initial.size.w - w;
    }
    if top {
        y = initial.loc.y + initial.size.h - h;
    }

    (Point::from((x, y)), Size::from((w, h)))
}

/// Geometric navigation is independent from focus history and stacking order.
#[derive(Debug, Clone, Copy)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

/// Select a visible window in the requested center half-plane. Prefer windows
/// whose perpendicular spans overlap (the same row/column), then nearest edge,
/// then perpendicular center distance. Input order breaks ties, allowing the
/// caller to prefer the topmost window without exposing window ids here.
/// No candidate means no wrap and no unexpected focus on another workspace.
pub fn directional_index(
    source: Rectangle<i32, Logical>,
    candidates: &[Rectangle<i32, Logical>],
    direction: Direction,
) -> Option<usize> {
    let axes = |rect: Rectangle<i32, Logical>| {
        let (primary, cross, length, cross_length) = match direction {
            Direction::Left | Direction::Right => {
                (rect.loc.x, rect.loc.y, rect.size.w, rect.size.h)
            }
            Direction::Up | Direction::Down => (rect.loc.y, rect.loc.x, rect.size.h, rect.size.w),
        };
        (
            f64::from(primary),
            f64::from(cross),
            f64::from(length),
            f64::from(cross_length),
        )
    };
    let (p, c, len, cross_len) = axes(source);
    let center = p + len / 2.;
    let cross_center = c + cross_len / 2.;
    let sign = match direction {
        Direction::Left | Direction::Up => -1.,
        Direction::Right | Direction::Down => 1.,
    };
    candidates
        .iter()
        .enumerate()
        .filter_map(|(index, rect)| {
            let (other_p, other_c, other_len, other_cross_len) = axes(*rect);
            let forward = sign * (other_p + other_len / 2. - center);
            if forward <= 0. || rect.size.w <= 0 || rect.size.h <= 0 {
                return None;
            }
            let aligned = other_c < c + cross_len && other_c + other_cross_len > c;
            let gap = if sign > 0. {
                other_p - (p + len)
            } else {
                p - (other_p + other_len)
            }
            .max(0.);
            let cross_distance = (other_c + other_cross_len / 2. - cross_center).abs();
            Some((index, (!aligned, gap, cross_distance, forward)))
        })
        .min_by(|a, b| {
            a.1.partial_cmp(&b.1)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.0.cmp(&b.0))
        })
        .map(|(index, _)| index)
}

/// Next index in a focus ring. `current` is `None` when a layer surface (or
/// nothing) owns keyboard focus, in which case the most recent window wins.
pub fn cycle_index(len: usize, current: Option<usize>, backward: bool) -> Option<usize> {
    if len == 0 {
        return None;
    }
    let Some(current) = current else {
        return Some(0);
    };
    if backward {
        Some((current + len - 1) % len)
    } else {
        Some((current + 1) % len)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn output() -> Rectangle<i32, Logical> {
        Rectangle::new((0, 0).into(), (1280, 800).into())
    }

    #[test]
    fn directional_focus_prefers_same_row_over_near_diagonal() {
        let source = Rectangle::new((100, 100).into(), (100, 100).into());
        let candidates = [
            Rectangle::new((220, 0).into(), (100, 80).into()),
            Rectangle::new((400, 130).into(), (100, 100).into()),
            Rectangle::new((-100, 120).into(), (100, 100).into()),
        ];
        assert_eq!(
            directional_index(source, &candidates, Direction::Right),
            Some(1)
        );
        assert_eq!(
            directional_index(source, &candidates, Direction::Left),
            Some(2)
        );
        assert_eq!(
            directional_index(source, &candidates, Direction::Down),
            Some(2)
        );
    }

    #[test]
    fn directional_focus_handles_overlap_ties_and_no_wrap() {
        let source = Rectangle::new((100, 100).into(), (100, 100).into());
        let overlapping = Rectangle::new((130, 110).into(), (100, 100).into());
        assert_eq!(directional_index(source, &[source], Direction::Right), None);
        assert_eq!(
            directional_index(source, &[overlapping, overlapping], Direction::Right),
            Some(0)
        );
        assert_eq!(
            directional_index(source, &[overlapping], Direction::Left),
            None
        );
        assert_eq!(directional_index(source, &[], Direction::Up), None);
        let above = Rectangle::new((110, -100).into(), (100, 100).into());
        assert_eq!(directional_index(source, &[above], Direction::Up), Some(0));
        assert_eq!(directional_index(source, &[above], Direction::Down), None);
        let empty = Rectangle::new((300, 100).into(), (0, 100).into());
        assert_eq!(directional_index(source, &[empty], Direction::Right), None);
    }

    #[test]
    fn focus_ring_wraps_in_both_directions() {
        assert_eq!(cycle_index(0, None, false), None);
        assert_eq!(cycle_index(3, None, false), Some(0));
        assert_eq!(cycle_index(3, Some(2), false), Some(0));
        assert_eq!(cycle_index(3, Some(0), true), Some(2));
        assert_eq!(cycle_index(1, Some(0), false), Some(0));
    }

    #[test]
    fn drag_does_not_accumulate_rounding_drift() {
        let initial = Point::from((100, 80));
        let start = Point::from((300.0, 200.0));
        let mut last = initial;
        for step in 1..=200 {
            let current = Point::from((300.0 + step as f64 * 0.37, 200.0 + step as f64 * 0.23));
            last = drag_position(initial, start, current);
        }
        let expected = Point::from((
            100 + (200.0 * 0.37f64).round() as i32,
            80 + (200.0 * 0.23f64).round() as i32,
        ));
        assert_eq!(last, expected);
    }

    #[test]
    fn stacking_centers_when_nothing_is_covered() {
        let size = Size::from((400, 300));
        assert_eq!(
            stacking_position(output(), size, &[], 32),
            Point::from(((1280 - 400) / 2, (800 - 300) / 2))
        );
    }

    #[test]
    fn stacking_offsets_when_window_is_completely_covered() {
        let size = Size::from((400, 300));
        let center = Point::from(((1280 - 400) / 2, (800 - 300) / 2));
        let existing = [Rectangle::new(center, size)];
        assert_eq!(
            stacking_position(output(), size, &existing, 32),
            Point::from((center.x + 32, center.y + 32))
        );
    }

    #[test]
    fn stacking_stays_centered_when_existing_is_not_covered() {
        let size = Size::from((400, 300));
        let existing = [Rectangle::new((0, 0).into(), size)];
        assert_eq!(
            stacking_position(output(), size, &existing, 32),
            Point::from(((1280 - 400) / 2, (800 - 300) / 2))
        );
    }

    #[test]
    fn stacking_stays_inside_output_at_edges() {
        let size = Size::from((900, 600));
        let existing = [Rectangle::new((0, 0).into(), size)];
        let pos = stacking_position(output(), size, &existing, 32);
        assert!(pos.x >= 0 && pos.y >= 0);
        assert!(pos.x + size.w <= 1280 && pos.y + size.h <= 800);
    }

    #[test]
    fn resize_honors_client_limits_and_keeps_opposite_edges_anchored() {
        let initial = Rectangle::new((100, 80).into(), (400, 300).into());
        let limits = SizeLimits {
            min: (200, 150).into(),
            max: (500, 350).into(),
        };
        let (location, size) = resize_geometry(
            initial,
            (-800., -800.).into(),
            true,
            false,
            true,
            false,
            limits,
        );
        assert_eq!(size, (500, 350).into());
        assert_eq!(location, (0, 30).into());
        let (location, size) = resize_geometry(
            initial,
            (800., 800.).into(),
            true,
            false,
            true,
            false,
            limits,
        );
        assert_eq!(size, (200, 150).into());
        assert_eq!(location, (300, 230).into());
    }

    #[test]
    fn size_limits_support_fixed_dimensions_and_unbounded_axes() {
        let fixed = SizeLimits {
            min: (40, 30).into(),
            max: (40, 30).into(),
        };
        assert_eq!(fixed.clamp((2000, 2000).into()), (40, 30).into());
        let one_axis = SizeLimits {
            min: (0, 120).into(),
            max: (0, 300).into(),
        };
        assert_eq!(one_axis.clamp((2000, 800).into()), (2000, 300).into());
        assert_eq!(one_axis.clamp((0, 1).into()), (64, 120).into());
        let small_max = SizeLimits {
            min: (0, 0).into(),
            max: (32, 24).into(),
        };
        assert_eq!(small_max.clamp((200, 200).into()), (32, 24).into());
        let inconsistent = SizeLimits {
            min: (200, 120).into(),
            max: (100, 60).into(),
        };
        assert_eq!(inconsistent.clamp((150, 80).into()), (200, 120).into());
    }

    #[test]
    fn resize_right_and_bottom_grows() {
        let initial = Rectangle::new((100, 100).into(), (400, 300).into());
        let (loc, size) = resize_geometry(
            initial,
            (50.0, 25.0).into(),
            false,
            true,
            false,
            true,
            SizeLimits {
                min: (64, 64).into(),
                max: (0, 0).into(),
            },
        );
        assert_eq!(loc, (100, 100).into());
        assert_eq!(size, (450, 325).into());
    }

    #[test]
    fn resize_left_keeps_right_edge() {
        let initial = Rectangle::new((100, 100).into(), (400, 300).into());
        let (loc, size) = resize_geometry(
            initial,
            (50.0, 0.0).into(),
            true,
            false,
            false,
            false,
            SizeLimits {
                min: (64, 64).into(),
                max: (0, 0).into(),
            },
        );
        assert_eq!(loc, (150, 100).into());
        assert_eq!(size, (350, 300).into());
        assert_eq!(loc.x + size.w, 500);
    }

    #[test]
    fn resize_clamps_to_minimum_size() {
        let initial = Rectangle::new((100, 100).into(), (100, 100).into());
        let (loc, size) = resize_geometry(
            initial,
            (500.0, 500.0).into(),
            true,
            false,
            true,
            false,
            SizeLimits {
                min: (64, 64).into(),
                max: (0, 0).into(),
            },
        );
        assert_eq!(size, (64, 64).into());
        assert_eq!(loc, (136, 136).into());
    }

    #[test]
    fn pointer_snap_requires_narrow_edges_and_has_no_bottom_zone() {
        let out = output();
        assert_eq!(
            snap_region((5.0, 400.0).into(), out),
            Some(SnapRegion::LeftHalf)
        );
        assert_eq!(
            snap_region((1275.0, 400.0).into(), out),
            Some(SnapRegion::RightHalf)
        );
        assert_eq!(
            snap_region((640.0, 5.0).into(), out),
            Some(SnapRegion::Maximized)
        );
        assert_eq!(snap_region((640.0, 795.0).into(), out), None);
        assert_eq!(
            snap_region((5.0, 5.0).into(), out),
            Some(SnapRegion::Maximized)
        );
        for point in [
            (8., 400.),
            (1271., 400.),
            (640., 8.),
            (150., 100.),
            (-1., 100.),
        ] {
            assert_eq!(snap_region(point.into(), out), None);
        }
        let shifted = Rectangle::new((100, 50).into(), (1280, 800).into());
        assert_eq!(
            snap_region((740., 55.).into(), shifted),
            Some(SnapRegion::Maximized)
        );
        assert_eq!(snap_region((740., 150.).into(), shifted), None);
        assert_eq!(snap_region((640.0, 400.0).into(), out), None);
    }

    #[test]
    fn snap_geometry_makes_halves_and_quarters() {
        let out = output();
        assert_eq!(
            snap_geometry(out, SnapRegion::LeftHalf),
            Rectangle::new((0, 0).into(), (640, 800).into())
        );
        assert_eq!(
            snap_geometry(out, SnapRegion::TopRight),
            Rectangle::new((640, 0).into(), (640, 400).into())
        );
    }

    #[test]
    fn dialog_is_centered_over_parent() {
        let parent = Rectangle::new((300, 200).into(), (500, 400).into());
        assert_eq!(
            center_over(parent, (200, 100).into(), output()),
            Point::from((450, 350))
        );
    }

    #[test]
    fn dialog_center_is_clamped_to_output() {
        let parent = Rectangle::new((1200, 700).into(), (200, 100).into());
        assert_eq!(
            center_over(parent, (300, 200).into(), output()),
            Point::from((980, 600))
        );
    }
}
