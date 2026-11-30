//! Rendering for the winit backend.
//!
//! Rendering goes through `OutputDamageTracker`, which skips the swap chain when
//! nothing changed. That is what keeps the idle loop cheap on the VM's software
//! renderer; a naive full redraw every iteration would not meet the idle CPU bar.

use smithay::{
    backend::renderer::{
        element::{
            solid::{SolidColorBuffer, SolidColorRenderElement},
            Kind,
        },
        gles::GlesRenderer,
        Color32F, ImportAll,
    },
    desktop::{
        space::{space_render_elements, SpaceRenderElements},
        Window,
    },
};

smithay::backend::renderer::element::render_elements! {
    pub YimiRenderElements<'a, R, E> where R: ImportAll;
    Space=SpaceRenderElements<R, E>,
    Custom=&'a SolidColorRenderElement,
}

use crate::state::{BackendData, State, WindowMode};

const CLEAR_COLOR: Color32F = Color32F::new(0.08, 0.09, 0.11, 1.0);

/// Draw one frame if anything changed. Returns whether a buffer was submitted.
pub fn render(state: &mut State) -> Result<bool, Box<dyn std::error::Error>> {
    // A 2px TDesign-blue border around the focused floating window. It is a
    // custom render element, so it does not participate in input or focus.
    let border_rect = state.focused.as_ref().and_then(|window| {
        let entry = state.managed(window)?;
        if entry.mode == WindowMode::Fullscreen || entry.minimized {
            return None;
        }
        let location = state.space.element_location(window)?;
        Some(smithay::utils::Rectangle::new(location, window.bbox().size))
    });

    let State {
        backend_data,
        space,
        output,
        start_time,
        snap_preview,
        ..
    } = state;

    let BackendData::Winit(winit) = backend_data;

    let age = winit.backend.buffer_age().unwrap_or(0);

    let damage = {
        let (renderer, mut framebuffer) = winit.backend.bind()?;
        let space_elements =
            space_render_elements::<GlesRenderer, Window, _>(renderer, [&*space], output, 1.0)?;
        let preview = snap_preview.as_ref().map(|preview| {
            SolidColorRenderElement::from_buffer(
                &preview.buffer,
                (preview.location.x, preview.location.y),
                1.0,
                1.0,
                Kind::Unspecified,
            )
        });
        let border_color = Color32F::new(0.0, 0.32, 0.85, 0.75);
        let mut border_buffers = Vec::new();
        if let Some(rect) = border_rect {
            let w = rect.size.w.max(1);
            let h = rect.size.h.max(1);
            let thickness = 2;
            border_buffers.push(SolidColorBuffer::new((w, thickness), border_color));
            border_buffers.push(SolidColorBuffer::new((w, thickness), border_color));
            border_buffers.push(SolidColorBuffer::new(
                (thickness, (h - 2 * thickness).max(1)),
                border_color,
            ));
            border_buffers.push(SolidColorBuffer::new(
                (thickness, (h - 2 * thickness).max(1)),
                border_color,
            ));
        }
        let border_elements = if border_buffers.is_empty() {
            Vec::new()
        } else {
            let rect = border_rect.expect("border buffers imply a rect");
            vec![
                SolidColorRenderElement::from_buffer(
                    &border_buffers[0],
                    (rect.loc.x, rect.loc.y),
                    1.0,
                    1.0,
                    Kind::Unspecified,
                ),
                SolidColorRenderElement::from_buffer(
                    &border_buffers[1],
                    (rect.loc.x, rect.loc.y + rect.size.h - 2),
                    1.0,
                    1.0,
                    Kind::Unspecified,
                ),
                SolidColorRenderElement::from_buffer(
                    &border_buffers[2],
                    (rect.loc.x, rect.loc.y + 2),
                    1.0,
                    1.0,
                    Kind::Unspecified,
                ),
                SolidColorRenderElement::from_buffer(
                    &border_buffers[3],
                    (rect.loc.x + rect.size.w - 2, rect.loc.y + 2),
                    1.0,
                    1.0,
                    Kind::Unspecified,
                ),
            ]
        };
        let mut elements: Vec<YimiRenderElements<'_, GlesRenderer, _>> = Vec::with_capacity(
            space_elements.len() + usize::from(preview.is_some()) + border_elements.len(),
        );
        elements.extend(space_elements.into_iter().map(YimiRenderElements::Space));
        if let Some(preview) = preview.as_ref() {
            elements.push(YimiRenderElements::Custom(preview));
        }
        for border in &border_elements {
            elements.push(YimiRenderElements::Custom(border));
        }
        let result = winit.damage_tracker.render_output(
            renderer,
            &mut framebuffer,
            age,
            &elements,
            CLEAR_COLOR,
        )?;
        result.damage.cloned()
    };

    let Some(damage) = damage else {
        return Ok(false);
    };

    // Let clients know they can draw their next frame before we block in submit.
    let time = start_time.elapsed();
    for window in space.elements().cloned().collect::<Vec<_>>() {
        window.send_frame(output, time, None, |_, _| Some(output.clone()));
    }

    winit.backend.submit(Some(&damage))?;
    Ok(true)
}
