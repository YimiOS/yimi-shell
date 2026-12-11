//! Frame presentation for both backends.
//!
//! Rendering goes through `OutputDamageTracker` for winit and `DrmCompositor`
//! for DRM; both skip the expensive path when nothing changed. The element
//! assembly (space + focus border + drop-zone preview) is shared so the two
//! backends cannot drift visually.

use std::time::Instant;

use smithay::{
    backend::renderer::{
        damage::OutputDamageTracker,
        element::{
            memory::MemoryRenderBufferRenderElement,
            solid::{SolidColorBuffer, SolidColorRenderElement},
            surface::{render_elements_from_surface_tree, WaylandSurfaceRenderElement},
            AsRenderElements, Kind,
        },
        gles::{GlesRenderer, GlesTexture},
        Bind, Color32F, ExportMem, ImportAll, ImportMem, Offscreen, TextureMapping,
    },
    desktop::{layer_map_for_output, utils::send_frames_surface_tree, PopupManager, Space, Window},
    input::pointer::{CursorImageStatus, CursorImageSurfaceData},
    output::Output,
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{IsAlive, Logical, Physical, Point, Rectangle, Scale, Size},
    wayland::input_method::PopupSurface,
    wayland::{compositor::with_states, seat::WaylandFocus, shell::wlr_layer::Layer},
};

smithay::backend::renderer::element::render_elements! {
    pub YimiRenderElements<'a, R> where R: ImportAll + ImportMem;
    Space=SceneElements<R>,
    Custom=&'a SolidColorRenderElement,
    Surface=WaylandSurfaceRenderElement<R>,
    Arrow=MemoryRenderBufferRenderElement<R>,
}

use crate::{
    cursor::CursorTheme,
    drm::DrmData,
    state::{BackendData, SnapPreview, State, WindowMode, WinitData},
};

smithay::backend::renderer::element::render_elements! {
    pub SceneElements<R> where R: ImportAll + ImportMem;
    Surface=WaylandSurfaceRenderElement<R>,
    Header=MemoryRenderBufferRenderElement<R>,
}
type YimiSpaceElement = SceneElements<GlesRenderer>;

const CLEAR_COLOR: Color32F = Color32F::new(0.08, 0.09, 0.11, 1.0);
const BORDER_COLOR: Color32F = Color32F::new(0.0, 0.32, 0.85, 0.75);
const BORDER_THICKNESS: i32 = 2;

/// Result of one presentation attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderOutcome {
    /// A frame was submitted.
    Presented,
    /// Nothing changed, or the backend is inactive.
    Idle,
    /// The backend is still waiting for the previous frame's vblank. The
    /// caller should keep `redraw_needed` set and try again after the event.
    Deferred,
}

/// Draw one frame if anything changed.
pub fn render(state: &mut State) -> Result<RenderOutcome, Box<dyn std::error::Error>> {
    let border_rect = focused_border_rect(state);
    let headers = state.header_frames();

    // Split the state so the backend data can be borrowed mutably while the
    // space/output/preview are borrowed immutably.
    let State {
        backend_data,
        space,
        output,
        start_time,
        snap_preview,
        cursor_status,
        cursor_location,
        cursor_theme,
        ime_popups,
        dnd_icon,
        dnd_icon_offset,
        ..
    } = state;

    match backend_data {
        #[cfg(test)]
        BackendData::HeadlessTest => Ok(RenderOutcome::Idle),
        BackendData::Winit(winit) => render_winit(
            winit,
            space,
            output,
            start_time,
            snap_preview,
            border_rect,
            ime_popups,
            &headers,
            dnd_icon.as_ref(),
            *dnd_icon_offset,
            *cursor_location,
        ),
        BackendData::Drm(drm) => render_drm(
            drm,
            space,
            output,
            start_time,
            snap_preview,
            border_rect,
            cursor_status,
            *cursor_location,
            cursor_theme,
            ime_popups,
            &headers,
            dnd_icon.as_ref(),
            *dnd_icon_offset,
        ),
    }
}

#[allow(clippy::too_many_arguments)]
fn render_winit(
    winit: &mut WinitData,
    space: &Space<Window>,
    output: &Output,
    start_time: &Instant,
    preview: &Option<SnapPreview>,
    border_rect: Option<Rectangle<i32, Logical>>,
    ime_popups: &[PopupSurface],
    headers: &[crate::decoration::HeaderFrame],
    dnd_icon: Option<&WlSurface>,
    dnd_offset: Point<i32, Logical>,
    cursor_location: Point<f64, Logical>,
) -> Result<RenderOutcome, Box<dyn std::error::Error>> {
    let age = winit.backend.buffer_age().unwrap_or(0);
    let border_buffers = border_rect.map(border_buffers).unwrap_or_default();

    let (renderer, mut framebuffer) = winit.backend.bind()?;
    let (space_elements, solids) = frame_parts(
        renderer,
        space,
        output,
        preview,
        border_rect,
        &border_buffers,
        headers,
    )?;
    let ime = ime_elements(renderer, ime_popups);
    let mut elements: Vec<YimiRenderElements<'_, GlesRenderer>> =
        Vec::with_capacity(space_elements.len() + solids.len() + ime.len());
    elements.extend(
        dnd_elements(renderer, output, dnd_icon, cursor_location, dnd_offset)
            .into_iter()
            .map(YimiRenderElements::Surface),
    );
    elements.extend(ime.into_iter().map(YimiRenderElements::Surface));
    elements.extend(assemble(space_elements, &solids));
    let damage = {
        let result = winit.damage_tracker.render_output(
            renderer,
            &mut framebuffer,
            age,
            &elements,
            CLEAR_COLOR,
        )?;
        result.damage.cloned()
    };
    // Opt-in nested validation capture. No readback runs unless an explicitly
    // configured request file exists; it never captures the host desktop.
    if let Some(path) = std::env::var_os("YIMI_CAPTURE_FRAME") {
        let path = std::path::PathBuf::from(path);
        if path.is_file() {
            let capture = (|| -> Result<(), Box<dyn std::error::Error>> {
                let size = output.current_mode().ok_or("output has no mode")?.size;
                let mapping = renderer.copy_framebuffer(
                    &framebuffer,
                    Rectangle::from_size((size.w, size.h).into()),
                    drm_fourcc::DrmFourcc::Argb8888,
                )?;
                let bytes = renderer.map_texture(&mapping)?;
                let stride = size.w as usize * 4;
                let mut pixels = bytes.to_vec();
                if mapping.flipped() {
                    for (dst, src) in pixels
                        .chunks_exact_mut(stride)
                        .zip(bytes.chunks_exact(stride).rev())
                    {
                        dst.copy_from_slice(src);
                    }
                }
                let image = cairo::ImageSurface::create_for_data(
                    pixels,
                    cairo::Format::ARgb32,
                    size.w,
                    size.h,
                    size.w * 4,
                )?;
                image.write_to_png(&mut std::fs::File::create(path.with_extension("png"))?)?;
                std::fs::remove_file(&path)?;
                Ok(())
            })();
            if let Err(err) = capture {
                tracing::warn!(?err, "nested frame capture failed");
            }
        }
    }
    drop(framebuffer);

    // Even an unchanged frame must release callbacks requested by clients.
    send_frame_callbacks(space, output, *start_time, ime_popups, dnd_icon);
    let Some(damage) = damage else {
        return Ok(RenderOutcome::Idle);
    };

    // Let clients know they can draw their next frame before we block in submit.
    winit.backend.submit(Some(&damage))?;
    Ok(RenderOutcome::Presented)
}

#[allow(clippy::too_many_arguments)]
fn render_drm(
    drm: &mut DrmData,
    space: &Space<Window>,
    output: &Output,
    start_time: &Instant,
    preview: &Option<SnapPreview>,
    border_rect: Option<Rectangle<i32, Logical>>,
    cursor_status: &CursorImageStatus,
    cursor_location: Point<f64, Logical>,
    cursor_theme: &mut CursorTheme,
    ime_popups: &[PopupSurface],
    headers: &[crate::decoration::HeaderFrame],
    dnd_icon: Option<&WlSurface>,
    dnd_offset: Point<i32, Logical>,
) -> Result<RenderOutcome, Box<dyn std::error::Error>> {
    if !drm.active {
        return Ok(RenderOutcome::Idle);
    }
    if drm.frame_pending {
        return Ok(RenderOutcome::Deferred);
    }

    let border_buffers = border_rect.map(border_buffers).unwrap_or_default();
    let DrmData {
        output: drm_output,
        renderer,
        ..
    } = drm;

    let (space_elements, solids) = frame_parts(
        renderer,
        space,
        output,
        preview,
        border_rect,
        &border_buffers,
        headers,
    )?;
    let cursor = cursor_element(renderer, cursor_status, cursor_location, cursor_theme);
    let ime = ime_elements(renderer, ime_popups);
    // `DrmCompositor` expects front-to-back order. Cursor, IME popup, chrome,
    // then windows/layer surfaces.
    let mut elements = Vec::with_capacity(space_elements.len() + solids.len() + ime.len() + 1);
    match cursor {
        Some(CursorElement::Surface(element)) => {
            elements.push(YimiRenderElements::Surface(element));
        }
        Some(CursorElement::Default(element)) => {
            elements.push(YimiRenderElements::Arrow(element));
        }
        None => {}
    }
    elements.extend(
        dnd_elements(renderer, output, dnd_icon, cursor_location, dnd_offset)
            .into_iter()
            .map(YimiRenderElements::Surface),
    );
    elements.extend(ime.into_iter().map(YimiRenderElements::Surface));
    elements.extend(assemble(space_elements, &solids));

    let empty = {
        let result = drm_output
            .render_frame(
                renderer,
                &elements,
                CLEAR_COLOR,
                DrmData::render_frame_flags(),
            )
            .map_err(|err| std::io::Error::other(format!("DRM render failed: {err:?}")))?;
        result.is_empty
    };
    send_frame_callbacks(space, output, *start_time, ime_popups, dnd_icon);
    if empty {
        return Ok(RenderOutcome::Idle);
    }

    drm_output
        .queue_frame(())
        .map_err(|err| std::io::Error::other(format!("DRM queue_frame failed: {err:?}")))?;
    drm.frame_pending = true;
    Ok(RenderOutcome::Presented)
}

fn focused_border_rect(state: &State) -> Option<Rectangle<i32, Logical>> {
    if !state.focus_border_enabled {
        return None;
    }
    let window = state.focused.as_ref()?;
    let entry = state.managed(window)?;
    if entry.mode == WindowMode::Fullscreen || entry.minimized {
        return None;
    }
    let location = state.space.element_location(window)?;
    let geometry = window.geometry();
    Some(focus_border_geometry(location, geometry))
}

fn focus_border_geometry(
    location: Point<i32, Logical>,
    geometry: Rectangle<i32, Logical>,
) -> Rectangle<i32, Logical> {
    // Space maps an element's geometry origin, not its root wl_surface origin.
    // Its renderer already subtracts geometry.loc from the surface position;
    // adding that offset here a second time shifts the ring into the window.
    let content = Rectangle::new(location, geometry.size);
    // Draw the 2px ring just outside the content instead of on top of it.
    Rectangle::new(
        Point::from((
            content.loc.x - BORDER_THICKNESS,
            content.loc.y - BORDER_THICKNESS,
        )),
        Size::from((
            content.size.w + 2 * BORDER_THICKNESS,
            content.size.h + 2 * BORDER_THICKNESS,
        )),
    )
}

fn border_buffers(rect: Rectangle<i32, Logical>) -> Vec<SolidColorBuffer> {
    let w = rect.size.w.max(1);
    let h = rect.size.h.max(1);
    let inner = (BORDER_THICKNESS, (h - 2 * BORDER_THICKNESS).max(1));
    vec![
        SolidColorBuffer::new((w, BORDER_THICKNESS), BORDER_COLOR),
        SolidColorBuffer::new((w, BORDER_THICKNESS), BORDER_COLOR),
        SolidColorBuffer::new(inner, BORDER_COLOR),
        SolidColorBuffer::new(inner, BORDER_COLOR),
    ]
}

fn frame_parts(
    renderer: &mut GlesRenderer,
    space: &Space<Window>,
    output: &Output,
    preview: &Option<SnapPreview>,
    border_rect: Option<Rectangle<i32, Logical>>,
    border_buffers: &[SolidColorBuffer],
    headers: &[crate::decoration::HeaderFrame],
) -> Result<(Vec<YimiSpaceElement>, Vec<SolidColorRenderElement>), Box<dyn std::error::Error>> {
    let scale = Scale::from(output.current_scale().fractional_scale());
    let mut space_elements = Vec::new();
    let map = layer_map_for_output(output);
    let render_layers = |renderer: &mut GlesRenderer, upper: bool| {
        map.layers()
            .rev()
            .filter(|layer| matches!(layer.layer(), Layer::Top | Layer::Overlay) == upper)
            .filter_map(|layer| map.layer_geometry(layer).map(|geo| (layer, geo)))
            .flat_map(|(layer, geo)| {
                layer.render_elements::<WaylandSurfaceRenderElement<GlesRenderer>>(
                    renderer,
                    geo.loc.to_physical_precise_round(scale),
                    scale,
                    1.0,
                )
            })
            .map(SceneElements::Surface)
            .collect::<Vec<_>>()
    };
    space_elements.extend(render_layers(renderer, true));
    for window in space.elements().rev() {
        let Some(content_origin) = space.element_location(window) else {
            continue;
        };
        let root_origin = content_origin - window.geometry().loc;
        let Some(surface) = window.wl_surface() else {
            continue;
        };
        // Popup trees are above their own header; a higher window covers the
        // complete lower window, including its header.
        for (popup, offset) in PopupManager::popups_for_surface(&surface) {
            let location = root_origin + window.geometry().loc + offset - popup.geometry().loc;
            space_elements.extend(
                render_elements_from_surface_tree::<_, WaylandSurfaceRenderElement<GlesRenderer>>(
                    renderer,
                    popup.wl_surface(),
                    location.to_physical_precise_round(scale),
                    scale,
                    1.0,
                    Kind::Unspecified,
                )
                .into_iter()
                .map(SceneElements::Surface),
            );
        }
        if let Some(header) = headers.iter().find(|header| &header.window == window) {
            let element = MemoryRenderBufferRenderElement::from_buffer(
                renderer,
                header.location.to_f64().to_physical(scale),
                &header.buffer,
                None,
                None,
                None,
                Kind::Unspecified,
            )?;
            space_elements.push(SceneElements::Header(element));
        }
        space_elements.extend(
            render_elements_from_surface_tree::<_, WaylandSurfaceRenderElement<GlesRenderer>>(
                renderer,
                &surface,
                root_origin.to_physical_precise_round(scale),
                scale,
                1.0,
                Kind::Unspecified,
            )
            .into_iter()
            .map(SceneElements::Surface),
        );
    }
    space_elements.extend(render_layers(renderer, false));

    let mut solids = Vec::new();
    if let Some(preview) = preview.as_ref() {
        solids.push(SolidColorRenderElement::from_buffer(
            &preview.buffer,
            (preview.location.x, preview.location.y),
            1.0,
            1.0,
            Kind::Unspecified,
        ));
    }

    if let Some(rect) = border_rect {
        if border_buffers.len() == 4 {
            solids.push(SolidColorRenderElement::from_buffer(
                &border_buffers[0],
                (rect.loc.x, rect.loc.y),
                1.0,
                1.0,
                Kind::Unspecified,
            ));
            solids.push(SolidColorRenderElement::from_buffer(
                &border_buffers[1],
                (rect.loc.x, rect.loc.y + rect.size.h - BORDER_THICKNESS),
                1.0,
                1.0,
                Kind::Unspecified,
            ));
            solids.push(SolidColorRenderElement::from_buffer(
                &border_buffers[2],
                (rect.loc.x, rect.loc.y + BORDER_THICKNESS),
                1.0,
                1.0,
                Kind::Unspecified,
            ));
            solids.push(SolidColorRenderElement::from_buffer(
                &border_buffers[3],
                (
                    rect.loc.x + rect.size.w - BORDER_THICKNESS,
                    rect.loc.y + BORDER_THICKNESS,
                ),
                1.0,
                1.0,
                Kind::Unspecified,
            ));
        }
    }

    Ok((space_elements, solids))
}

fn assemble<'a>(
    space_elements: Vec<YimiSpaceElement>,
    solids: &'a [SolidColorRenderElement],
) -> Vec<YimiRenderElements<'a, GlesRenderer>> {
    // Front-to-back: chrome (border/preview) is above windows; windows and
    // layer surfaces keep the order returned by `space_render_elements`.
    let mut elements = Vec::with_capacity(space_elements.len() + solids.len());
    elements.extend(solids.iter().map(YimiRenderElements::Custom));
    elements.extend(space_elements.into_iter().map(YimiRenderElements::Space));
    elements
}

/// A drag icon follows the pointer but never participates in hit testing.
/// Render its full subsurface tree using the same logical/output scale as windows.
pub(crate) fn dnd_elements(
    renderer: &mut GlesRenderer,
    output: &Output,
    icon: Option<&WlSurface>,
    pointer: Point<f64, Logical>,
    offset: Point<i32, Logical>,
) -> Vec<WaylandSurfaceRenderElement<GlesRenderer>> {
    let Some(icon) = icon.filter(|icon| icon.alive()) else {
        return Vec::new();
    };
    let scale = Scale::from(output.current_scale().fractional_scale());
    render_elements_from_surface_tree(
        renderer,
        icon,
        (pointer + offset.to_f64()).to_physical_precise_round(scale),
        scale,
        1.0,
        Kind::Unspecified,
    )
}

/// Render the input method candidate/preedit popup above application windows.
/// fcitx5 uses `zwp_input_popup_surface_v2`, positioned relative to the parent
/// window returned by `InputMethodHandler::parent_geometry`.
fn ime_elements(
    renderer: &mut GlesRenderer,
    popups: &[PopupSurface],
) -> Vec<WaylandSurfaceRenderElement<GlesRenderer>> {
    let mut elements = Vec::new();
    for popup in popups {
        if !popup.alive() {
            continue;
        }
        let base = popup
            .get_parent()
            .map(|parent| parent.location.loc)
            .unwrap_or_default();
        let location = base + popup.location();
        let surface = popup.wl_surface();
        let element = with_states(surface, |states| {
            WaylandSurfaceRenderElement::from_surface(
                renderer,
                surface,
                states,
                Point::<f64, Physical>::from((f64::from(location.x), f64::from(location.y))),
                1.0,
                Kind::Unspecified,
            )
        });
        match element {
            Ok(Some(element)) => elements.push(element),
            Ok(None) => {}
            Err(err) => tracing::warn!(?err, "failed to import input method popup; skipping"),
        }
    }
    elements
}

pub(crate) fn send_frame_callbacks(
    space: &Space<Window>,
    output: &Output,
    start_time: Instant,
    ime_popups: &[PopupSurface],
    dnd_icon: Option<&WlSurface>,
) {
    let time = start_time.elapsed();
    for window in space.elements().cloned().collect::<Vec<_>>() {
        window.send_frame(output, time, None, |_, _| Some(output.clone()));
    }
    for layer in layer_map_for_output(output).layers() {
        layer.send_frame(output, time, None, |_, _| Some(output.clone()));
    }
    if let Some(icon) = dnd_icon {
        send_frames_surface_tree(icon, output, time, None, |_, _| Some(output.clone()));
    }
    for popup in ime_popups {
        send_frames_surface_tree(popup.wl_surface(), output, time, None, |_, _| {
            Some(output.clone())
        });
    }
}

enum CursorElement {
    Surface(WaylandSurfaceRenderElement<GlesRenderer>),
    Default(MemoryRenderBufferRenderElement<GlesRenderer>),
}

fn cursor_element(
    renderer: &mut GlesRenderer,
    status: &CursorImageStatus,
    location: Point<f64, Logical>,
    cursor_theme: &mut CursorTheme,
) -> Option<CursorElement> {
    match status {
        CursorImageStatus::Hidden => None,
        CursorImageStatus::Named(icon) => {
            let frame = cursor_theme.cursor(*icon);
            let origin = Point::<f64, Physical>::from((
                location.x - f64::from(frame.hotspot.x),
                location.y - f64::from(frame.hotspot.y),
            ));
            match MemoryRenderBufferRenderElement::from_buffer(
                renderer,
                origin,
                &frame.buffer,
                None,
                None,
                None,
                Kind::Unspecified,
            ) {
                Ok(element) => Some(CursorElement::Default(element)),
                Err(err) => {
                    tracing::warn!(?err, "failed to import cursor image; skipping cursor");
                    None
                }
            }
        }
        CursorImageStatus::Surface(surface) => {
            let hotspot = with_states(surface, |states| {
                states
                    .data_map
                    .get::<CursorImageSurfaceData>()
                    .and_then(|data| data.lock().ok().map(|data| data.hotspot))
            })
            .unwrap_or_default();
            let origin = Point::<f64, Physical>::from((
                location.x - f64::from(hotspot.x),
                location.y - f64::from(hotspot.y),
            ));
            let element = with_states(surface, |states| {
                WaylandSurfaceRenderElement::from_surface(
                    renderer,
                    surface,
                    states,
                    origin,
                    1.0,
                    Kind::Unspecified,
                )
            });
            match element {
                Ok(Some(element)) => Some(CursorElement::Surface(element)),
                Ok(None) => None,
                Err(err) => {
                    tracing::warn!(?err, "failed to import cursor surface; skipping cursor");
                    None
                }
            }
        }
    }
}

/// Explicit, same-user IPC capture. Render the same scene into an offscreen
/// target so DRM direct scanout/overlay planes are included without touching
/// the presented buffers, switching the VT, or continuously reading pixels.
pub fn capture(
    state: &mut State,
    show_pointer: bool,
) -> Result<std::path::PathBuf, Box<dyn std::error::Error>> {
    use std::{fs::OpenOptions, os::unix::fs::OpenOptionsExt, time::SystemTime};
    let border_rect = focused_border_rect(state);
    let headers = state.header_frames();
    let State {
        backend_data,
        space,
        output,
        snap_preview,
        cursor_status,
        cursor_location,
        cursor_theme,
        ime_popups,
        dnd_icon,
        dnd_icon_offset,
        ..
    } = state;
    let renderer = match backend_data {
        BackendData::Drm(drm) if drm.active => &mut drm.renderer,
        BackendData::Winit(winit) => winit.backend.renderer(),
        _ => return Err("capture requires an active graphics backend".into()),
    };
    let size = output.current_mode().ok_or("output has no mode")?.size;
    let borders = border_rect.map(border_buffers).unwrap_or_default();
    let (scene, solids) = frame_parts(
        renderer,
        space,
        output,
        snap_preview,
        border_rect,
        &borders,
        &headers,
    )?;
    let mut elements = Vec::new();
    if show_pointer {
        match cursor_element(renderer, cursor_status, *cursor_location, cursor_theme) {
            Some(CursorElement::Surface(element)) => {
                elements.push(YimiRenderElements::Surface(element))
            }
            Some(CursorElement::Default(element)) => {
                elements.push(YimiRenderElements::Arrow(element))
            }
            None => {}
        }
    }
    elements.extend(
        dnd_elements(
            renderer,
            output,
            dnd_icon.as_ref(),
            *cursor_location,
            *dnd_icon_offset,
        )
        .into_iter()
        .map(YimiRenderElements::Surface),
    );
    elements.extend(
        ime_elements(renderer, ime_popups)
            .into_iter()
            .map(YimiRenderElements::Surface),
    );
    elements.extend(assemble(scene, &solids));
    let mut texture: GlesTexture =
        renderer.create_buffer(drm_fourcc::DrmFourcc::Argb8888, (size.w, size.h).into())?;
    let mut framebuffer = renderer.bind(&mut texture)?;
    // A texture target uses OpenGL's bottom-left origin, independently of the
    // physical output's transform. Winit uses Flipped180 for its EGL surface,
    // while DRM reports Normal; inheriting that difference inverted DRM PNGs.
    // Render into a fixed GL-oriented target, then normalize the readback below.
    let mut tracker = OutputDamageTracker::new(
        size,
        output.current_scale().fractional_scale(),
        smithay::utils::Transform::Flipped180,
    );
    tracker.render_output(renderer, &mut framebuffer, 0, &elements, CLEAR_COLOR)?;
    let mapping = renderer.copy_framebuffer(
        &framebuffer,
        Rectangle::from_size((size.w, size.h).into()),
        drm_fourcc::DrmFourcc::Argb8888,
    )?;
    let bytes = renderer.map_texture(&mapping)?;
    let stride = size.w as usize * 4;
    let mut pixels = bytes.to_vec();
    if mapping.flipped() {
        for (dst, src) in pixels
            .chunks_exact_mut(stride)
            .zip(bytes.chunks_exact(stride).rev())
        {
            dst.copy_from_slice(src);
        }
    }
    let image = cairo::ImageSurface::create_for_data(
        pixels,
        cairo::Format::ARgb32,
        size.w,
        size.h,
        size.w * 4,
    )?;
    // No caller-supplied path: private, non-overwriting output in the session's
    // runtime directory. A screenshot request cannot overwrite arbitrary files.
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").ok_or("XDG_RUNTIME_DIR is missing")?;
    let stamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)?
        .as_nanos();
    let path = std::path::PathBuf::from(runtime).join(format!("yimi-screenshot-{stamp}.png"));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)?;
    image.write_to_png(&mut file)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn focus_border_uses_space_location_despite_csd_surface_offset() {
        let location = Point::from((80, 36));
        let expected = Rectangle::new((78, 34).into(), (804, 604).into());
        for offset in [(0, 0), (64, 56), (-12, -8)] {
            assert_eq!(
                focus_border_geometry(location, Rectangle::new(offset.into(), (800, 600).into())),
                expected
            );
        }
    }
}
