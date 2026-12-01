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
    fallback_theme: Option<XCursorTheme>,
    name: String,
    size: u32,
    cache: HashMap<CursorIcon, Option<Rc<CursorFrame>>>,
    fallback: Rc<CursorFrame>,
}

impl CursorTheme {
    /// Resolve the cursor theme from the system settings and load it.
    ///
    /// Precedence: Yimi override, XCURSOR_* environment, GTK settings, KDE
    /// `kcminputrc`, then the Xcursor `default` theme (usually Adwaita).
    pub fn load() -> Self {
        let (requested, name_source) = resolve_name();
        let (size, size_source) = resolve_size();

        let mut name = requested;
        let mut theme = load_theme(&name);
        if theme.is_none() {
            for candidate in ["default", "Adwaita"] {
                if let Some(candidate_theme) = load_theme(candidate) {
                    name = candidate.to_string();
                    theme = Some(candidate_theme);
                    break;
                }
            }
        }
        let theme = theme.unwrap_or_else(|| XCursorTheme::load(&name));
        let fallback_theme = if name != "default" {
            load_theme("default")
        } else {
            None
        };

        tracing::info!(
            theme = %name,
            size,
            name_source,
            size_source,
            "resolved cursor theme"
        );

        let fallback = Rc::new(CursorFrame {
            buffer: fallback_cursor_buffer(),
            hotspot: Point::from((0, 0)),
        });

        let mut cursor = Self {
            theme,
            fallback_theme,
            name,
            size,
            cache: HashMap::new(),
            fallback,
        };
        let default = cursor.cursor(CursorIcon::Default);
        if Rc::ptr_eq(&default, &cursor.fallback) {
            tracing::warn!(
                theme = %cursor.name,
                size = cursor.size,
                "no theme image for default cursor; using built-in fallback"
            );
        }
        cursor
    }

    /// Theme name that was actually loaded; exported to child processes.
    pub fn theme_name(&self) -> &str {
        &self.name
    }

    /// Nominal cursor size in logical pixels.
    pub fn size(&self) -> u32 {
        self.size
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
            let path = self.theme.load_icon(name).or_else(|| {
                self.fallback_theme
                    .as_ref()
                    .and_then(|theme| theme.load_icon(name))
            });
            let Some(path) = path else {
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

fn resolve_name() -> (String, &'static str) {
    if let Some(value) = env_nonempty("YIMI_CURSOR_THEME") {
        return (value, "YIMI_CURSOR_THEME");
    }
    if let Some(value) = env_nonempty("XCURSOR_THEME") {
        return (value, "XCURSOR_THEME");
    }
    if let Some(value) = gtk_cursor_setting("gtk-cursor-theme-name") {
        return (value, "gtk-settings");
    }
    if let Some(value) = kde_cursor_setting("cursorTheme") {
        return (value, "kcminputrc");
    }
    ("default".to_string(), "default")
}

fn resolve_size() -> (u32, &'static str) {
    if let Some(value) = env_nonempty("YIMI_CURSOR_SIZE").and_then(|value| parse_size(&value)) {
        return (value, "YIMI_CURSOR_SIZE");
    }
    if let Some(value) = env_nonempty("XCURSOR_SIZE").and_then(|value| parse_size(&value)) {
        return (value, "XCURSOR_SIZE");
    }
    if let Some(value) =
        gtk_cursor_setting("gtk-cursor-theme-size").and_then(|value| parse_size(&value))
    {
        return (value, "gtk-settings");
    }
    if let Some(value) = kde_cursor_setting("cursorSize").and_then(|value| parse_size(&value)) {
        return (value, "kcminputrc");
    }
    (24, "default")
}

fn env_nonempty(key: &str) -> Option<String> {
    env::var(key).ok().filter(|value| !value.is_empty())
}

fn parse_size(value: &str) -> Option<u32> {
    value.trim().parse::<u32>().ok().filter(|size| *size > 0)
}

fn load_theme(name: &str) -> Option<XCursorTheme> {
    let theme = XCursorTheme::load(name);
    theme.load_icon("default").map(|_| theme)
}

fn gtk_cursor_setting(key: &str) -> Option<String> {
    let config = config_home()?;
    for relative in ["gtk-4.0/settings.ini", "gtk-3.0/settings.ini"] {
        let Ok(text) = fs::read_to_string(config.join(relative)) else {
            continue;
        };
        if let Some(value) = ini_value(&text, "Settings", key) {
            return Some(value);
        }
    }
    None
}

fn kde_cursor_setting(key: &str) -> Option<String> {
    let mut candidates = Vec::new();
    if let Some(config) = config_home() {
        candidates.push(config.join("kcminputrc"));
    }
    candidates.push(PathBuf::from("/etc/xdg/kcminputrc"));
    for path in candidates {
        let Ok(text) = fs::read_to_string(path) else {
            continue;
        };
        if let Some(value) = ini_value(&text, "Mouse", key) {
            return Some(value);
        }
    }
    None
}

fn config_home() -> Option<PathBuf> {
    env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
}

fn ini_value(text: &str, section: &str, key: &str) -> Option<String> {
    let mut current = "";
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(name) = line
            .strip_prefix('[')
            .and_then(|line| line.strip_suffix(']'))
        {
            current = name.trim();
            continue;
        }
        if current != section {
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

    #[test]
    fn ini_values_require_the_right_section() {
        let text =
            "[Settings]\ngtk-cursor-theme-name=breeze_cursors\n[Mouse]\ncursorTheme=Breeze_Light\n";
        assert_eq!(
            ini_value(text, "Settings", "gtk-cursor-theme-name").as_deref(),
            Some("breeze_cursors")
        );
        assert_eq!(
            ini_value(text, "Mouse", "cursorTheme").as_deref(),
            Some("Breeze_Light")
        );
        assert_eq!(ini_value(text, "Mouse", "gtk-cursor-theme-name"), None);
    }
}
