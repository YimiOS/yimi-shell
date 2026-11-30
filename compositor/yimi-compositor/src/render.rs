//! Rendering for the winit backend.
//!
//! Rendering goes through `OutputDamageTracker`, which skips the swap chain when
//! nothing changed. That is what keeps the idle loop cheap on the VM's software
//! renderer; a naive full redraw every iteration would not meet the idle CPU bar.

use smithay::{
    backend::renderer::{gles::GlesRenderer, Color32F},
    desktop::{space::space_render_elements, Window},
};

use crate::state::State;

const CLEAR_COLOR: Color32F = Color32F::new(0.08, 0.09, 0.11, 1.0);

/// Draw one frame if anything changed. Returns whether a buffer was submitted.
pub fn render(state: &mut State) -> Result<bool, Box<dyn std::error::Error>> {
    let State {
        backend_data,
        space,
        output,
        start_time,
        ..
    } = state;

    let age = backend_data.backend.buffer_age().unwrap_or(0);

    let damage = {
        let (renderer, mut framebuffer) = backend_data.backend.bind()?;
        let elements =
            space_render_elements::<GlesRenderer, Window, _>(renderer, [&*space], output, 1.0)?;
        let result = backend_data.damage_tracker.render_output(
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

    backend_data.backend.submit(Some(&damage))?;
    Ok(true)
}
