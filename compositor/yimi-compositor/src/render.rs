//! Frame presentation for both backends.
//!
//! Rendering goes through `OutputDamageTracker` for winit and `DrmCompositor`
//! for DRM; both skip the expensive path when nothing changed. The element
//! assembly (space + focus border + drop-zone preview) is shared so the two
//! backends cannot drift visually.

use std::time::Instant;

use smithay::{
    backend::renderer::{
        element::{
            memory::MemoryRenderBufferRenderElement,
            solid::{SolidColorBuffer, SolidColorRenderElement},
            surface::WaylandSurfaceRenderElement,
            Kind,
        },
        gles::GlesRenderer,
        Color32F, ImportAll, ImportMem,
    },
    desktop::{
        space::{space_render_elements, SpaceRenderElements},
        Space, Window,
    },
    input::pointer::{CursorImageStatus, CursorImageSurfaceData},
    output::Output,
    utils::{Logical, Physical, Point, Rectangle, Size},
    wayland::compositor::with_states,
    wayland::input_method::PopupSurface,
};

smithay::backend::renderer::element::render_elements! {
    pub YimiRenderElements<'a, R, E> where R: ImportAll + ImportMem;
    Space=SpaceRenderElements<R, E>,
    Custom=&'a SolidColorRenderElement,
    Surface=WaylandSurfaceRenderElement<R>,
    Arrow=MemoryRenderBufferRenderElement<R>,
}

use crate::{
    cursor::CursorTheme,
    drm::DrmData,
    state::{BackendData, SnapPreview, State, WindowMode, WinitData},
};

type YimiSpaceElement =
    SpaceRenderElements<GlesRenderer, WaylandSurfaceRenderElement<GlesRenderer>>;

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
        ..
    } = state;

    match backend_data {
        BackendData::Winit(winit) => render_winit(
            winit,
            space,
            output,
            start_time,
            snap_preview,
            border_rect,
            ime_popups,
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
        ),
    }
}

fn render_winit(
    winit: &mut WinitData,
    space: &Space<Window>,
    output: &Output,
    start_time: &Instant,
    preview: &Option<SnapPreview>,
    border_rect: Option<Rectangle<i32, Logical>>,
    ime_popups: &[PopupSurface],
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
    )?;
    let ime = ime_elements(renderer, ime_popups);
    let mut elements: Vec<
        YimiRenderElements<'_, GlesRenderer, WaylandSurfaceRenderElement<GlesRenderer>>,
    > = Vec::with_capacity(space_elements.len() + solids.len() + ime.len());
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
    drop(framebuffer);

    let Some(damage) = damage else {
        return Ok(RenderOutcome::Idle);
    };

    // Let clients know they can draw their next frame before we block in submit.
    send_frame_callbacks(space, output, *start_time);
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
    if empty {
        return Ok(RenderOutcome::Idle);
    }

    drm_output
        .queue_frame(())
        .map_err(|err| std::io::Error::other(format!("DRM queue_frame failed: {err:?}")))?;
    drm.frame_pending = true;
    send_frame_callbacks(space, output, *start_time);
    Ok(RenderOutcome::Presented)
}

fn focused_border_rect(state: &State) -> Option<Rectangle<i32, Logical>> {
    let window = state.focused.as_ref()?;
    let entry = state.managed(window)?;
    if entry.mode == WindowMode::Fullscreen || entry.minimized {
        return None;
    }
    let location = state.space.element_location(window)?;
    let bbox = window.bbox();
    let geometry = window.geometry();
    // If the client never set xdg window geometry, `geometry()` falls back to
    // `bbox()`, which includes the CSD shadow. Drawing a ring there is exactly
    // the gap the user sees. Suppress the ring instead of drawing a wrong one.
    if geometry == bbox {
        return None;
    }
    let content = Rectangle::new(location + geometry.loc, geometry.size);
    // Draw the 2px ring just outside the content instead of on top of it.
    Some(Rectangle::new(
        Point::from((
            content.loc.x - BORDER_THICKNESS,
            content.loc.y - BORDER_THICKNESS,
        )),
        Size::from((
            content.size.w + 2 * BORDER_THICKNESS,
            content.size.h + 2 * BORDER_THICKNESS,
        )),
    ))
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
) -> Result<(Vec<YimiSpaceElement>, Vec<SolidColorRenderElement>), Box<dyn std::error::Error>> {
    let space_elements =
        space_render_elements::<GlesRenderer, Window, _>(renderer, [space], output, 1.0)?;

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
) -> Vec<YimiRenderElements<'a, GlesRenderer, WaylandSurfaceRenderElement<GlesRenderer>>> {
    // Front-to-back: chrome (border/preview) is above windows; windows and
    // layer surfaces keep the order returned by `space_render_elements`.
    let mut elements = Vec::with_capacity(space_elements.len() + solids.len());
    elements.extend(solids.iter().map(YimiRenderElements::Custom));
    elements.extend(space_elements.into_iter().map(YimiRenderElements::Space));
    elements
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

fn send_frame_callbacks(space: &Space<Window>, output: &Output, start_time: Instant) {
    let time = start_time.elapsed();
    for window in space.elements().cloned().collect::<Vec<_>>() {
        window.send_frame(output, time, None, |_, _| Some(output.clone()));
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
