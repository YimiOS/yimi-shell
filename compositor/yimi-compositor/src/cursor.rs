//! Default software cursor for the DRM backend.
//!
//! Smithay's cursor status only gives us a named icon or a client surface.
//! Loading an Xcursor theme would add another dependency, so the fallback for
//! named cursors is a small in-memory arrow. Client surfaces (what GTK/Qt use
//! for most cursor shapes) are rendered directly in `render.rs`.

use smithay::backend::{allocator::Fourcc, renderer::element::memory::MemoryRenderBuffer};

pub const WIDTH: i32 = 13;
pub const HEIGHT: i32 = 19;

/// Arrow outline in cursor-local coordinates (hotspot is `(0, 0)`).
const OUTLINE: [(f64, f64); 7] = [
    (0.0, 0.0),
    (0.0, 16.0),
    (4.0, 12.0),
    (7.0, 18.0),
    (9.0, 17.0),
    (6.0, 11.0),
    (12.5, 11.0),
];

/// Build the fallback arrow as a 13x19 ARGB buffer.
pub fn default_cursor_buffer() -> MemoryRenderBuffer {
    let (data, width, height) = default_cursor_bitmap();
    MemoryRenderBuffer::from_slice(
        &data,
        Fourcc::Argb8888,
        (width, height),
        1,
        smithay::utils::Transform::Normal,
        None,
    )
}

fn default_cursor_bitmap() -> (Vec<u8>, i32, i32) {
    let width = WIDTH as usize;
    let height = HEIGHT as usize;
    let mut mask = vec![false; width * height];
    for y in 0..height {
        for x in 0..width {
            mask[y * width + x] = inside_outline(x as f64 + 0.5, y as f64 + 0.5);
        }
    }

    // The bitmap is opaque white with a one-pixel black outline. Channel order
    // does not matter for grayscale, which keeps this independent of the
    // platform's ARGB byte order.
    let mut data = vec![0u8; width * height * 4];
    for y in 0..height {
        for x in 0..width {
            if !mask[y * width + x] {
                continue;
            }
            let mut edge = false;
            for dy in -1..=1 {
                for dx in -1..=1 {
                    if dx == 0 && dy == 0 {
                        continue;
                    }
                    let nx = x as isize + dx;
                    let ny = y as isize + dy;
                    if nx < 0 || ny < 0 || nx >= width as isize || ny >= height as isize {
                        edge = true;
                        break;
                    }
                    if !mask[ny as usize * width + nx as usize] {
                        edge = true;
                        break;
                    }
                }
                if edge {
                    break;
                }
            }
            let value = if edge { 0 } else { 255 };
            let offset = (y * width + x) * 4;
            data[offset..offset + 4].copy_from_slice(&[value, value, value, 255]);
        }
    }

    (data, WIDTH, HEIGHT)
}

fn inside_outline(x: f64, y: f64) -> bool {
    let mut inside = false;
    let mut j = OUTLINE.len() - 1;
    for (i, &(xi, yi)) in OUTLINE.iter().enumerate() {
        let (xj, yj) = OUTLINE[j];
        if (yi > y) != (yj > y) && x < (xj - xi) * (y - yi) / (yj - yi) + xi {
            inside = !inside;
        }
        j = i;
    }
    inside
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrow_has_opaque_pixels_and_transparent_corners() {
        let (data, width, height) = default_cursor_bitmap();
        assert_eq!(data.len(), (width * height * 4) as usize);
        assert_eq!(data[data.len() - 1], 0);
        let opaque = data.chunks_exact(4).filter(|pixel| pixel[3] == 255).count();
        assert!(opaque > 40, "arrow should be visible, got {opaque} pixels");
    }
}
