//! Compact server decorations. All geometry is in logical pixels; the client
//! content origin remains the Space element location.
use std::collections::HashMap;

use crate::state::{State, WindowMode};
use cairo::{Context, Format, ImageSurface};
use pango::glib::translate::{from_glib_full, ToGlibPtr};
use smithay::{
    backend::renderer::element::memory::MemoryRenderBuffer,
    desktop::{Window, WindowSurfaceType},
    input::pointer::CursorIcon,
    reexports::wayland_protocols::xdg::{
        decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode,
        shell::server::xdg_toplevel::ResizeEdge,
    },
    utils::{Logical, Point, Rectangle, Transform},
};

pub const HEIGHT: i32 = 28;
pub const EDGE: i32 = 6;
const BUTTON_INSET: i32 = 6;

/// Rendering and hit testing must share this origin, including narrow windows.
/// Controls follow the conventional right-side order: minimize, maximize, close.
fn button_start(width: i32) -> i32 {
    (width - BUTTON_INSET - 3 * BUTTON_SIZE).max(0)
}
const BUTTON_SIZE: i32 = 22;

// PangoCairo's tiny bridge keeps shaping/font fallback in Pango, including CJK.
// GTK is not linked into the compositor.
#[link(name = "pangocairo-1.0")]
unsafe extern "C" {
    fn pango_cairo_create_layout(cr: *mut cairo::ffi::cairo_t) -> *mut pango::ffi::PangoLayout;
    fn pango_cairo_show_layout(cr: *mut cairo::ffi::cairo_t, layout: *mut pango::ffi::PangoLayout);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Close,
    Minimize,
    Maximize,
    Title,
    Resize(ResizeEdge),
}

pub fn uses_server_decoration(window: &Window) -> bool {
    window
        .toplevel()
        .is_some_and(|t| match t.current_state().decoration_mode {
            Some(mode) => mode == Mode::ServerSide,
            None => crate::legacy_decoration::uses_server_decoration(t.wl_surface()),
        })
}

pub fn frame_rect(content: Rectangle<i32, Logical>) -> Rectangle<i32, Logical> {
    Rectangle::new(
        (content.loc.x, content.loc.y - HEIGHT).into(),
        (content.size.w, content.size.h + HEIGHT).into(),
    )
}

pub fn content_area(area: Rectangle<i32, Logical>) -> Rectangle<i32, Logical> {
    Rectangle::new(
        (area.loc.x, area.loc.y + HEIGHT).into(),
        (area.size.w, (area.size.h - HEIGHT).max(1)).into(),
    )
}

pub fn hit_test(
    content: Rectangle<i32, Logical>,
    point: Point<f64, Logical>,
    maximized: bool,
) -> Option<Hit> {
    let frame = frame_rect(content);
    let x = point.x - frame.loc.x as f64;
    let y = point.y - frame.loc.y as f64;
    let w = frame.size.w as f64;
    let h = frame.size.h as f64;
    let e = EDGE as f64;
    if !maximized && x >= -e && x < w + e && y >= -e && y < h + e {
        // Outside the content/frame only: do not steal application clicks.
        let left = x < 0.;
        let right = x >= w;
        let top = y < 0.;
        let bottom = y >= h;
        let corner_left = x < e;
        let corner_right = x >= w - e;
        let corner_top = y < e;
        let corner_bottom = y >= h - e;
        let edge = match (left, right, top, bottom) {
            (true, _, _, _) if corner_top => Some(ResizeEdge::TopLeft),
            (true, _, _, _) if corner_bottom => Some(ResizeEdge::BottomLeft),
            (_, true, _, _) if corner_top => Some(ResizeEdge::TopRight),
            (_, true, _, _) if corner_bottom => Some(ResizeEdge::BottomRight),
            (_, _, true, _) if corner_left => Some(ResizeEdge::TopLeft),
            (_, _, true, _) if corner_right => Some(ResizeEdge::TopRight),
            (_, _, _, true) if corner_left => Some(ResizeEdge::BottomLeft),
            (_, _, _, true) if corner_right => Some(ResizeEdge::BottomRight),
            (true, _, _, _) => Some(ResizeEdge::Left),
            (_, true, _, _) => Some(ResizeEdge::Right),
            (_, _, true, _) => Some(ResizeEdge::Top),
            (_, _, _, true) => Some(ResizeEdge::Bottom),
            _ => None,
        };
        if let Some(edge) = edge {
            return Some(Hit::Resize(edge));
        }
    }
    if x < 0. || x >= w || y < 0. || y >= HEIGHT as f64 {
        return None;
    }
    let start = button_start(frame.size.w);
    if (3.0..25.0).contains(&y) && x >= start as f64 && x < (start + 3 * BUTTON_SIZE) as f64 {
        return Some(match (x as i32 - start) / BUTTON_SIZE {
            0 => Hit::Minimize,
            1 => Hit::Maximize,
            _ => Hit::Close,
        });
    }
    Some(Hit::Title)
}

pub fn resize_cursor(edge: ResizeEdge) -> CursorIcon {
    match edge {
        ResizeEdge::Top | ResizeEdge::Bottom => CursorIcon::NsResize,
        ResizeEdge::Left | ResizeEdge::Right => CursorIcon::EwResize,
        ResizeEdge::TopLeft | ResizeEdge::BottomRight => CursorIcon::NwseResize,
        _ => CursorIcon::NeswResize,
    }
}

#[derive(Clone, PartialEq, Eq)]
struct HeaderKey {
    width: i32,
    scale: i32,
    title: String,
    active: bool,
    hovered: bool,
}
#[derive(Default)]
pub struct HeaderCache {
    entries: HashMap<u64, (HeaderKey, MemoryRenderBuffer)>,
}
#[derive(Clone)]
pub struct HeaderFrame {
    pub window: Window,
    pub location: Point<i32, Logical>,
    pub buffer: MemoryRenderBuffer,
}

impl HeaderCache {
    fn buffer(
        &mut self,
        id: u64,
        key: HeaderKey,
    ) -> Result<MemoryRenderBuffer, Box<dyn std::error::Error>> {
        if let Some((old, buffer)) = self.entries.get(&id) {
            if old == &key {
                return Ok(buffer.clone());
            }
        }
        let mut surface = draw_header(&key)?;
        surface.flush();
        let buffer = MemoryRenderBuffer::from_slice(
            &surface.data()?,
            drm_fourcc::DrmFourcc::Argb8888,
            (key.width * key.scale, HEIGHT * key.scale),
            key.scale,
            Transform::Normal,
            None,
        );
        self.entries.insert(id, (key, buffer.clone()));
        Ok(buffer)
    }
}

fn draw_header(key: &HeaderKey) -> Result<ImageSurface, Box<dyn std::error::Error>> {
    let surface = ImageSurface::create(Format::ARgb32, key.width * key.scale, HEIGHT * key.scale)?;
    let cr = Context::new(&surface)?;
    cr.scale(key.scale as f64, key.scale as f64);
    let w = key.width as f64;
    let radius = 8.0_f64.min(w / 2.);
    cr.new_path();
    cr.move_to(0., HEIGHT as f64);
    cr.line_to(0., radius);
    cr.arc(
        radius,
        radius,
        radius,
        std::f64::consts::PI,
        1.5 * std::f64::consts::PI,
    );
    cr.arc(
        w - radius,
        radius,
        radius,
        1.5 * std::f64::consts::PI,
        2. * std::f64::consts::PI,
    );
    cr.line_to(w, HEIGHT as f64);
    cr.close_path();
    let bg = if key.active { 0.145 } else { 0.12 };
    cr.set_source_rgb(bg, bg, bg);
    cr.fill()?;
    cr.set_source_rgba(1., 1., 1., 0.07);
    cr.rectangle(0., (HEIGHT - 1) as f64, w, 1.);
    cr.fill()?;
    let colors = [(1., 0.74, 0.18), (0.16, 0.79, 0.26), (1., 0.37, 0.34)];
    for (i, (r, g, b)) in colors.into_iter().enumerate() {
        let cx = (button_start(key.width) + BUTTON_SIZE * i as i32 + BUTTON_SIZE / 2) as f64;
        if cx + 6. > w {
            break;
        }
        cr.set_source_rgb(
            if key.active || key.hovered { r } else { 0.35 },
            if key.active || key.hovered { g } else { 0.35 },
            if key.active || key.hovered { b } else { 0.35 },
        );
        cr.arc(cx, 14., 6., 0., std::f64::consts::TAU);
        cr.fill()?;
        if key.hovered {
            cr.set_source_rgba(0., 0., 0., 0.65);
            cr.set_line_width(1.1);
            match i {
                2 => {
                    cr.move_to(cx - 2.5, 11.5);
                    cr.line_to(cx + 2.5, 16.5);
                    cr.move_to(cx + 2.5, 11.5);
                    cr.line_to(cx - 2.5, 16.5);
                }
                0 => {
                    cr.move_to(cx - 3., 14.);
                    cr.line_to(cx + 3., 14.);
                }
                _ => {
                    cr.rectangle(cx - 2.5, 11.5, 5., 5.);
                }
            }
            cr.stroke()?;
        }
    }
    if key.width > 180 {
        // SAFETY: Cairo context and Pango layout stay alive for the entire draw;
        // create_layout transfers one owned GObject reference to Layout.
        let layout: pango::Layout =
            unsafe { from_glib_full(pango_cairo_create_layout(cr.to_raw_none())) };
        let mut font = pango::FontDescription::from_string("Sans");
        font.set_absolute_size(12. * pango::SCALE as f64);
        font.set_weight(pango::Weight::Medium);
        layout.set_font_description(Some(&font));
        layout.set_text(&key.title);
        layout.set_single_paragraph_mode(true);
        layout.set_ellipsize(pango::EllipsizeMode::End);
        layout.set_alignment(pango::Alignment::Center);
        layout.set_width((key.width - 168) * pango::SCALE);
        let (_, height) = layout.pixel_size();
        cr.move_to(84., ((HEIGHT - height) / 2) as f64);
        let fg = if key.active { 0.88 } else { 0.55 };
        cr.set_source_rgb(fg, fg, fg);
        // SAFETY: both pointers are borrowed from live Rust-owned objects.
        unsafe {
            pango_cairo_show_layout(cr.to_raw_none(), layout.to_glib_none().0);
        }
    }
    drop(cr);
    Ok(surface)
}

impl State {
    pub fn decorated(&self, window: &Window) -> bool {
        uses_server_decoration(window)
            && self
                .managed(window)
                .is_some_and(|e| e.mode != WindowMode::Fullscreen)
    }
    pub fn window_work_area(
        &self,
        window: &Window,
        area: Rectangle<i32, Logical>,
    ) -> Rectangle<i32, Logical> {
        if self.decorated(window) {
            content_area(area)
        } else {
            area
        }
    }
    pub fn header_frames(&mut self) -> Vec<HeaderFrame> {
        let visible: Vec<_> = self.space.elements().cloned().collect();
        let ids: Vec<_> = self.windows.iter().map(|entry| entry.id).collect();
        self.header_cache.entries.retain(|id, _| ids.contains(id));
        let mut frames = Vec::new();
        let scale = (self.output.current_scale().fractional_scale().ceil() as i32).max(1);
        for window in visible {
            if !self.decorated(&window) {
                continue;
            }
            let Some(location) = self.space.element_location(&window) else {
                continue;
            };
            let Some(entry) = self.managed(&window) else {
                continue;
            };
            let width = window.geometry().size.w;
            if width <= 0 {
                continue;
            }
            let key = HeaderKey {
                width,
                scale,
                title: entry.title.clone(),
                active: self.focused.as_ref() == Some(&window),
                hovered: self.decoration_hover.is_some_and(|(id, hit)| {
                    id == entry.id && matches!(hit, Hit::Close | Hit::Minimize | Hit::Maximize)
                }),
            };
            let id = entry.id;
            if !self.header_cache.entries.contains_key(&id) {
                tracing::info!(id, width, height = HEIGHT, "server title bar ready");
            }
            match self.header_cache.buffer(id, key) {
                Ok(buffer) => frames.push(HeaderFrame {
                    window,
                    location: (location.x, location.y - HEIGHT).into(),
                    buffer,
                }),
                Err(err) => tracing::warn!(?err, "failed to rasterize server title bar"),
            }
        }
        frames
    }
    pub fn decoration_under(&self, position: Point<f64, Logical>) -> Option<(Window, Hit)> {
        if self.layer_top_under(position).is_some() {
            return None;
        }
        for window in self.space.elements().rev() {
            let Some(location) = self.space.element_location(window) else {
                continue;
            };
            let content = Rectangle::new(location, window.geometry().size);
            let root = location - window.geometry().loc;
            if window
                .surface_under(position - root.to_f64(), WindowSurfaceType::POPUP)
                .is_some()
            {
                return None;
            }
            if self.decorated(window) {
                let maximized = self
                    .managed(window)
                    .is_some_and(|e| e.mode == WindowMode::Maximized);
                if let Some(hit) = hit_test(content, position, maximized) {
                    return Some((window.clone(), hit));
                }
            }
            if window
                .surface_under(position - root.to_f64(), WindowSurfaceType::ALL)
                .is_some()
            {
                return None;
            }
        }
        None
    }
}

impl State {
    /// Handle compositor chrome without forwarding its press/release to clients.
    pub fn decoration_button(
        &mut self,
        position: Point<f64, Logical>,
        pressed: bool,
        time: u32,
    ) -> bool {
        use crate::state::{MoveState, ResizeState};
        if !pressed {
            let Some((id, expected)) = self.decoration_press.take() else {
                return false;
            };
            let released = self.decoration_under(position);
            // Record both ends of a click: mismatched target/window means the
            // user dragged away, so cancellation is intentional, not a no-op.
            tracing::info!(id, ?expected, ?position, released = ?released.as_ref().map(|(_, hit)| hit), "title bar button released");
            if let Some((window, hit)) = released {
                if hit == expected && self.managed(&window).is_some_and(|e| e.id == id) {
                    match hit {
                        Hit::Close => {
                            if let Some(top) = window.toplevel() {
                                top.send_close();
                            }
                        }
                        Hit::Minimize => self.minimize_window(&window),
                        Hit::Maximize => {
                            let maximize = self
                                .managed(&window)
                                .is_some_and(|e| e.mode != WindowMode::Maximized);
                            self.set_maximized(&window, maximize);
                        }
                        _ => {}
                    }
                }
            }
            self.request_redraw();
            return true;
        }
        let Some((window, hit)) = self.decoration_under(position) else {
            return false;
        };
        let grabbed = self.seat.get_pointer().is_some_and(|p| p.is_grabbed());
        let exclusive_layer = self.exclusive_keyboard_layer().is_some();
        if grabbed || exclusive_layer {
            // A popup/client drag or modal Shell overlay owns this click.
            // Keep the reason in session logs for hardware-session diagnosis.
            tracing::info!(
                ?hit,
                ?position,
                grabbed,
                exclusive_layer,
                "title bar press blocked by input owner"
            );
            return false;
        }
        let Some(entry) = self.managed(&window).cloned() else {
            return false;
        };
        tracing::info!(id = entry.id, ?hit, ?position, "title bar control pressed");
        self.focus_window(&window);
        self.space.raise_element(&window, true);
        self.press = None;
        match hit {
            Hit::Title => {
                let double_click = self.last_title_click.is_some_and(|(id, last, point)| {
                    id == entry.id
                        && time.wrapping_sub(last) <= 400
                        && (point.x - position.x).abs() <= 4.
                        && (point.y - position.y).abs() <= 4.
                });
                self.last_title_click = if double_click {
                    None
                } else {
                    Some((entry.id, time, position))
                };
                if double_click {
                    self.set_maximized(&window, entry.mode != WindowMode::Maximized);
                    self.decoration_press = Some((entry.id, Hit::Title));
                } else {
                    let location = self
                        .space
                        .element_location(&window)
                        .unwrap_or(entry.location);
                    self.moving = Some(MoveState {
                        window,
                        start_pointer: position,
                        initial_location: location,
                        button: crate::input::BTN_LEFT,
                        compositor_owned: true,
                    });
                }
            }
            Hit::Resize(edges) => {
                let location = self
                    .space
                    .element_location(&window)
                    .unwrap_or(entry.location);
                self.resizing = Some(ResizeState {
                    window: window.clone(),
                    start_pointer: position,
                    initial: Rectangle::new(location, window.geometry().size),
                    edges,
                    button: crate::input::BTN_LEFT,
                    compositor_owned: true,
                });
                if let Some(top) = window.toplevel() {
                    top.with_pending_state(|s| s.states.set(smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::State::Resizing));
                    top.send_configure();
                }
            }
            _ => {
                self.last_title_click = None;
                self.decoration_press = Some((entry.id, hit));
            }
        }
        self.request_redraw();
        true
    }

    pub fn update_decoration_hover(&mut self, position: Point<f64, Logical>) -> bool {
        let hit = self.decoration_under(position);
        let hovered = hit
            .as_ref()
            .and_then(|(window, hit)| self.managed(window).map(|e| (e.id, *hit)));
        let previous = self.decoration_hover;
        if hovered != previous {
            self.decoration_hover = hovered;
            self.request_redraw();
        }
        if let Some((_, hit)) = hit {
            self.cursor_status = smithay::input::pointer::CursorImageStatus::Named(match hit {
                Hit::Resize(edge) => resize_cursor(edge),
                _ => CursorIcon::Default,
            });
            true
        } else {
            if previous.is_some() {
                self.cursor_status = smithay::input::pointer::CursorImageStatus::default_named();
            }
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn header_hitboxes_and_content_are_separate() {
        let content = Rectangle::new((100, 100).into(), (480, 280).into());
        assert_eq!(
            hit_test(content, (563., 86.).into(), false),
            Some(Hit::Close)
        );
        assert_eq!(
            hit_test(content, (519., 86.).into(), false),
            Some(Hit::Minimize)
        );
        assert_eq!(
            hit_test(content, (541., 86.).into(), false),
            Some(Hit::Maximize)
        );
        assert_eq!(
            hit_test(content, (340., 86.).into(), false),
            Some(Hit::Title)
        );
        assert_eq!(hit_test(content, (340., 110.).into(), false), None);
        assert_eq!(
            hit_test(content, (98., 70.).into(), false),
            Some(Hit::Resize(ResizeEdge::TopLeft))
        );
        assert_eq!(hit_test(content, (98., 200.).into(), true), None);
        assert_eq!(content_area(frame_rect(content)), content);
    }
    #[test]
    fn title_raster_includes_cjk_and_has_compact_height() {
        let key = HeaderKey {
            width: 480,
            scale: 1,
            title: "文件管理器 — Files".into(),
            active: true,
            hovered: true,
        };
        let mut surface = draw_header(&key).unwrap();
        assert_eq!(surface.height(), 28);
        assert_eq!(surface.width(), 480);
        if let Ok(path) = std::env::var("YIMI_TITLEBAR_PREVIEW") {
            surface
                .write_to_png(&mut std::fs::File::create(path).unwrap())
                .unwrap();
        }
        let pixels = surface.data().unwrap();
        assert_eq!(pixels[3], 0); // Rounded corner is transparent.
        assert!(pixels.iter().any(|byte| *byte != 0));
    }
}

#[cfg(test)]
#[path = "decoration_tests.rs"]
mod interaction_tests;
