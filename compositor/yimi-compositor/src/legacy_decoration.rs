//! GTK's legacy KDE decoration negotiation; rendering stays in decoration.rs.
use std::sync::atomic::{AtomicU32, Ordering};

use crate::state::State;
use smithay::{
    reexports::{
        wayland_protocols_misc::server_decoration::server::org_kde_kwin_server_decoration::{
            Mode, OrgKdeKwinServerDecoration,
        },
        wayland_server::{protocol::wl_surface::WlSurface, WEnum},
    },
    wayland::{
        compositor::with_states,
        shell::kde::decoration::{KdeDecorationHandler, KdeDecorationState},
    },
};

#[derive(Default)]
struct DecorationMode(AtomicU32);

pub fn uses_server_decoration(surface: &WlSurface) -> bool {
    with_states(surface, |states| {
        states
            .data_map
            .get::<DecorationMode>()
            .is_some_and(|mode| mode.0.load(Ordering::Relaxed) == Mode::Server as u32)
    })
}

fn set_mode(surface: &WlSurface, mode: Mode) {
    with_states(surface, |states| {
        states
            .data_map
            .insert_if_missing_threadsafe(DecorationMode::default);
        states
            .data_map
            .get::<DecorationMode>()
            .unwrap()
            .0
            .store(mode as u32, Ordering::Relaxed);
    });
}

impl KdeDecorationHandler for State {
    fn kde_decoration_state(&self) -> &KdeDecorationState {
        &self.kde_decoration_state
    }

    fn new_decoration(&mut self, surface: &WlSurface, decoration: &OrgKdeKwinServerDecoration) {
        // No decoration until the client explicitly requests its mode. In
        // particular libadwaita CSD windows must never receive a second header.
        set_mode(surface, Mode::Client);
        decoration.mode(Mode::Client);
    }

    fn request_mode(
        &mut self,
        surface: &WlSurface,
        decoration: &OrgKdeKwinServerDecoration,
        mode: WEnum<Mode>,
    ) {
        if let WEnum::Value(mode) = mode {
            set_mode(surface, mode);
            decoration.mode(mode);
            if let Some(window) = self.window_for_surface(surface) {
                if let Some(toplevel) = window.toplevel() {
                    toplevel.send_configure();
                }
            }
            self.request_redraw();
        }
    }

    fn release(&mut self, _: &OrgKdeKwinServerDecoration, surface: &WlSurface) {
        set_mode(surface, Mode::Client);
        self.request_redraw();
    }
}

smithay::delegate_kde_decoration!(State);
