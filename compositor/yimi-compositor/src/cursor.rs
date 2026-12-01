//! System cursor themes for the DRM backend.
//!
//! Client cursor surfaces are rendered directly by `render.rs`. Named cursors
//! (`CursorIcon`) are loaded from the user's Xcursor theme so the compositor
//! uses the same pointer style as the rest of the desktop. A small built-in
//! arrow is kept as the last-resort fallback.

use std::{collections::HashMap, env, fs, path::PathBuf, rc::Rc};

use smithay::{
    backend::{allocator::Fourcc, renderer::element::memory::MemoryRenderBuffer},
    input::pointer::CursorIcon,
    utils::{Logical, Point, Transform},
};
use xcursor::{parser::parse_xcursor, CursorTheme as XCursorTheme};

/// One resolved cursor image and its hotspot.
pub struct CursorFrame {
    pub buffer: MemoryRenderBuffer,
    pub hotspot: Point<i32, Logical>,
}

/// Cursor theme lookup with a per-icon cache.
pub struct CursorTheme {
    theme: XCursorTheme,
    size: u32,
    cache: HashMap<CursorIcon, Option<Rc<CursorFrame>>>,
    fallback: Rc<CursorFrame>,
}

impl CursorTheme {
    /// Load `XCURSOR_THEME` / `XCURSOR_SIZE`, then the GTK settings, then the
    /// Xcursor `default` theme (which usually inherits Adwaita).
    pub fn load() -> Self {
        let size = env::var("XCURSOR_SIZE")
            .ok()
            .and_then(|value| value.parse::<u32>().ok())
            .or_else(|| {
                gtk_cursor_setting("gtk-cursor-theme-size")
                    .and_then(|value| value.parse::<u32>().ok())
            })
            .filter(|size| *size > 0)
            .unwrap_or(24);

        let name = env::var("XCURSOR_THEME")
            .ok()
            .filter(|name| !name.is_empty())
            .or_else(|| gtk_cursor_setting("gtk-cursor-theme-name"))
            .unwrap_or_else(|| "default".to_string());

        tracing::info!(theme = %name, size, "loaded cursor theme");
        let fallback = Rc::new(CursorFrame {
            buffer: fallback_cursor_buffer(),
            hotspot: Point::from((0, 0)),
        });

        let mut cursor = Self {
            theme: XCursorTheme::load(&name),
            size,
            cache: HashMap::new(),
            fallback,
        };
        let default = cursor.cursor(CursorIcon::Default);
        if Rc::ptr_eq(&default, &cursor.fallback) {
            tracing::warn!(theme = %name, size, "no theme image for default cursor; using fallback");
        }
        cursor
    }

    /// Resolve an icon, preferring the theme and falling back to the built-in
    /// arrow. Results are cached, including misses.
    pub fn cursor(&mut self, icon: CursorIcon) -> Rc<CursorFrame> {
        if let Some(cached) = self.cache.get(&icon).cloned() {
            return cached.unwrap_or_else(|| Rc::clone(&self.fallback));
        }

        let loaded = self.load_icon(icon).map(Rc::new);
        self.cache.insert(icon, loaded.clone());
        loaded.unwrap_or_else(|| Rc::clone(&self.fallback))
    }

    fn load_icon(&self, icon: CursorIcon) -> Option<CursorFrame> {
        let names = std::iter::once(icon.name()).chain(icon.alt_names().iter().copied());
        for name in names {
            let Some(path) = self.theme.load_icon(name) else {
                continue;
            };
            let Ok(bytes) = fs::read(&path) else {
                continue;
            };
            let Some(images) = parse_xcursor(&bytes) else {
                continue;
            };
            let Some(image) = images
                .into_iter()
                .min_by_key(|image| (i64::from(image.size) - i64::from(self.size)).abs())
            else {
                continue;
            };

            // Xcursor stores RGBA bytes; `Abgr8888` is the Smithay fourcc that
            // maps to GL_RGBA, so the channels stay in the expected order.
            let buffer = MemoryRenderBuffer::from_slice(
                &image.pixels_rgba,
                Fourcc::Abgr8888,
                (image.width as i32, image.height as i32),
                1,
                Transform::Normal,
                None,
            );
            tracing::debug!(
                icon = icon.name(),
                path = %path.display(),
                size = image.size,
                width = image.width,
                height = image.height,
                "loaded cursor icon"
            );
            return Some(CursorFrame {
                buffer,
                hotspot: Point::from((image.xhot as i32, image.yhot as i32)),
            });
        }
        None
    }
}

fn gtk_cursor_setting(key: &str) -> Option<String> {
    let config = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;

    for relative in ["gtk-4.0/settings.ini", "gtk-3.0/settings.ini"] {
        let Ok(text) = fs::read_to_string(config.join(relative)) else {
            continue;
        };
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with('#') {
                continue;
            }
            if let Some((name, value)) = line.split_once('=') {
                if name.trim() == key {
                    let value = value.trim();
                    if !value.is_empty() {
                        return Some(value.to_string());
                    }
                }
            }
        }
    }
    None
}

const FALLBACK_WIDTH: i32 = 13;
const FALLBACK_HEIGHT: i32 = 19;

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

/// Build the last-resort arrow as a 13x19 RGBA buffer.
fn fallback_cursor_buffer() -> MemoryRenderBuffer {
    let (data, width, height) = fallback_cursor_bitmap();
    MemoryRenderBuffer::from_slice(
        &data,
        Fourcc::Abgr8888,
        (width, height),
        1,
        Transform::Normal,
        None,
    )
}

fn fallback_cursor_bitmap() -> (Vec<u8>, i32, i32) {
    let width = FALLBACK_WIDTH as usize;
    let height = FALLBACK_HEIGHT as usize;
    let mut mask = vec![false; width * height];
    for y in 0..height {
        for x in 0..width {
            mask[y * width + x] = inside_outline(x as f64 + 0.5, y as f64 + 0.5);
        }
    }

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

    (data, FALLBACK_WIDTH, FALLBACK_HEIGHT)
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
        let (data, width, height) = fallback_cursor_bitmap();
        assert_eq!(data.len(), (width * height * 4) as usize);
        assert_eq!(data[data.len() - 1], 0);
        let opaque = data.chunks_exact(4).filter(|pixel| pixel[3] == 255).count();
        assert!(opaque > 40, "arrow should be visible, got {opaque} pixels");
    }
}
