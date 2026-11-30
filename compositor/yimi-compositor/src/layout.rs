//! Floating placement rules (M0/M1).
//!
//! The cascade stays deliberately simple: every new window is centered on the
//! output and then offset by a fixed step from the previous window. Keeping
//! this a pure function makes the behavior unit-testable without a Wayland
//! client or a renderer.

use smithay::utils::{Logical, Point, Rectangle, Size};

/// Number of cascade slots before the offset wraps back to the center.
pub const CASCADE_INDEX_WRAP: usize = 8;

/// Where a newly mapped window should appear before its first buffer is
/// committed. The real size is unknown at this point, so aim at the output
/// center and let [`cascade_position`] refine the position on the first commit.
pub fn initial_position(output: Rectangle<i32, Logical>) -> Point<i32, Logical> {
    Point::from((
        output.loc.x + output.size.w / 2,
        output.loc.y + output.size.h / 2,
    ))
}

/// Center a window on `output`, then apply a cascade offset.
///
/// The result is always fully inside `output` when the window is not larger than
/// the output. Windows larger than the output are pinned to its top-left corner
/// so their title bar remains reachable.
pub fn cascade_position(
    output: Rectangle<i32, Logical>,
    window_size: Size<i32, Logical>,
    index: usize,
    step: i32,
) -> Point<i32, Logical> {
    let step = step.max(0);
    let offset = (index % CASCADE_INDEX_WRAP) as i32 * step;

    let max_x = output.loc.x + (output.size.w - window_size.w).max(0);
    let max_y = output.loc.y + (output.size.h - window_size.h).max(0);

    let centered_x = output.loc.x + (output.size.w - window_size.w) / 2;
    let centered_y = output.loc.y + (output.size.h - window_size.h) / 2;

    Point::from((
        (centered_x + offset).clamp(output.loc.x, max_x),
        (centered_y + offset).clamp(output.loc.y, max_y),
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
    fn first_window_is_centered() {
        let size = Size::from((600, 400));
        assert_eq!(
            cascade_position(output(), size, 0, 32),
            Point::from(((1280 - 600) / 2, (800 - 400) / 2))
        );
    }

    #[test]
    fn cascade_offsets_do_not_escape_the_output() {
        let size = Size::from((900, 600));
        for index in 0..64 {
            let pos = cascade_position(output(), size, index, 32);
            assert!(pos.x >= 0 && pos.y >= 0, "index {index} escaped: {pos:?}");
            assert!(
                pos.x + size.w <= 1280,
                "index {index} overflowed x: {pos:?}"
            );
            assert!(pos.y + size.h <= 800, "index {index} overflowed y: {pos:?}");
        }
    }

    #[test]
    fn cascade_wraps_after_eight_slots() {
        let size = Size::from((400, 300));
        assert_eq!(
            cascade_position(output(), size, 8, 32),
            cascade_position(output(), size, 0, 32)
        );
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
    fn oversized_window_is_pinned_to_origin() {
        let size = Size::from((2000, 1200));
        assert_eq!(cascade_position(output(), size, 3, 32), Point::from((0, 0)));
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
}
