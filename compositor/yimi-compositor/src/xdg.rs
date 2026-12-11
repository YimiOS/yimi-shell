//! xdg-shell policy: toplevel mapping, focus, close, move requests and popups.

use smithay::{
    desktop::{
        find_popup_root_surface, get_popup_toplevel_coords, PopupKeyboardGrab, PopupKind,
        PopupPointerGrab, PopupUngrabStrategy, Window,
    },
    input::{
        pointer::{Focus, GrabStartData, PointerHandle},
        Seat, SeatHandler,
    },
    reexports::{
        wayland_protocols::xdg::shell::server::xdg_toplevel,
        wayland_server::{protocol::wl_seat, Resource},
    },
    utils::Serial,
    wayland::seat::WaylandFocus,
    wayland::shell::xdg::{
        PopupSurface, PositionerState, ToplevelSurface, XdgShellHandler, XdgShellState,
    },
};

use crate::{
    layout,
    state::{MoveState, State},
};

/// A title-bar or CSD edge request is sent *during* the implicit click grab.
/// Accept that grab's serial; never reject all grabbed pointers or fall back to
/// an unverified current position for stale requests.
fn request_grab<D: SeatHandler + 'static>(
    pointer: &PointerHandle<D>,
    serial: Serial,
) -> Option<GrabStartData<D>> {
    pointer
        .has_grab(serial)
        .then(|| pointer.grab_start_data())
        .flatten()
}

impl State {
    fn interactive_request_start(
        &self,
        window: &Window,
        seat: &wl_seat::WlSeat,
        serial: Serial,
    ) -> Option<GrabStartData<Self>> {
        if Seat::<Self>::from_resource(seat).as_ref() != Some(&self.seat)
            || self.moving.is_some()
            || self.resizing.is_some()
        {
            return None;
        }
        let press = self.press.as_ref()?;
        if press.serial != serial || press.window.as_ref() != Some(window) {
            return None;
        }
        let grab = request_grab(&self.seat.get_pointer()?, serial)?;
        if grab.button != press.button || grab.location != press.location {
            return None;
        }
        let grabbed_client = grab.focus.as_ref()?.0.client()?;
        let window_client = window.wl_surface()?.client()?;
        (grabbed_client.id() == window_client.id()).then_some(grab)
    }
}

impl XdgShellHandler for State {
    fn xdg_shell_state(&mut self) -> &mut XdgShellState {
        &mut self.xdg_shell_state
    }

    fn new_toplevel(&mut self, surface: ToplevelSurface) {
        let window = Window::new_wayland_window(surface.clone());
        let cascade_index = self.next_cascade;
        self.next_cascade = self.next_cascade.wrapping_add(1);

        // Keep new windows inside the area left by Panel/Dock. This is a
        // hint; the first buffer is clamped again below.
        surface.with_pending_state(|state| {
            state.bounds = Some(self.work_area().size);
        });
        self.pending_placements
            .push((window.clone(), cascade_index, false));
        let initial = layout::initial_position(self.output_geometry());
        self.register_window(&window, initial);
        self.space.map_element(window.clone(), initial, true);
        self.focus_window(&window);
        self.broadcast_windows();
        self.broadcast_focus();
        self.request_redraw();

        tracing::info!(
            id = ?surface.wl_surface().id(),
            cascade_index,
            "new toplevel mapped"
        );
    }

    fn new_popup(&mut self, surface: PopupSurface, _positioner: PositionerState) {
        self.unconstrain_popup(&surface);
        if let Err(err) = self.popups.track_popup(PopupKind::from(surface.clone())) {
            tracing::warn!(?err, "failed to track popup");
        }
    }

    fn grab(&mut self, surface: PopupSurface, seat: wl_seat::WlSeat, serial: Serial) {
        let Some(seat) = Seat::from_resource(&seat) else {
            return;
        };
        let Some(root) = find_popup_root_surface(&PopupKind::Xdg(surface.clone())).ok() else {
            return;
        };
        let Ok(mut grab) = self
            .popups
            .grab_popup(root, PopupKind::Xdg(surface), &seat, serial)
        else {
            return;
        };

        if let Some(keyboard) = seat.get_keyboard() {
            // An input method's persistent grab is text-input routing, not a
            // competing modal popup. Replacing it would silently disconnect
            // the IM while its protocol grab is still alive. Keep that route
            // (and the client's existing keyboard focus) and let the toolkit
            // route keys to its menu; the pointer popup grab below still owns
            // outside-click dismissal. Ordinary modal grabs keep serial checks.
            let input_method_grab = keyboard
                .with_grab(|_, grab| {
                    grab.is::<smithay::wayland::input_method::InputMethodKeyboardGrab>()
                })
                .unwrap_or(false);
            if !input_method_grab {
                if keyboard.is_grabbed()
                    && !(keyboard.has_grab(serial)
                        || keyboard.has_grab(grab.previous_serial().unwrap_or(serial)))
                {
                    grab.ungrab(PopupUngrabStrategy::All);
                    return;
                }
                keyboard.set_focus(self, grab.current_grab(), serial);
                keyboard.set_grab(self, PopupKeyboardGrab::new(&grab), serial);
            }
        }
        if let Some(pointer) = seat.get_pointer() {
            if pointer.is_grabbed()
                && !(pointer.has_grab(serial)
                    || pointer.has_grab(grab.previous_serial().unwrap_or_else(|| grab.serial())))
            {
                grab.ungrab(PopupUngrabStrategy::All);
                return;
            }
            pointer.set_grab(self, PopupPointerGrab::new(&grab), serial, Focus::Keep);
        }
    }

    fn move_request(&mut self, surface: ToplevelSurface, seat: wl_seat::WlSeat, serial: Serial) {
        let Some(window) = self.window_for_surface(surface.wl_surface()) else {
            return;
        };
        let Some(grab) = self.interactive_request_start(&window, &seat, serial) else {
            return;
        };
        let Some(initial_location) = self.space.element_location(&window) else {
            return;
        };

        let (start_pointer, button) = (grab.location, grab.button);

        self.snap_preview = None;
        self.space.raise_element(&window, true);
        self.focus_window(&window);
        self.request_redraw();
        self.moving = Some(MoveState {
            window: window.clone(),
            start_pointer,
            initial_location,
            button,
            compositor_owned: false,
        });
        tracing::info!(
            ?initial_location,
            ?start_pointer,
            ?serial,
            "starting interactive move"
        );
    }

    fn resize_request(
        &mut self,
        surface: ToplevelSurface,
        seat: wl_seat::WlSeat,
        serial: Serial,
        edges: xdg_toplevel::ResizeEdge,
    ) {
        let Some(window) = self.window_for_surface(surface.wl_surface()) else {
            return;
        };
        let Some(grab) = self.interactive_request_start(&window, &seat, serial) else {
            return;
        };
        if edges == xdg_toplevel::ResizeEdge::None {
            return;
        }
        let Some(location) = self.space.element_location(&window) else {
            return;
        };
        let size = window.geometry().size;
        let (start_pointer, button) = (grab.location, grab.button);

        self.snap_preview = None;
        self.space.raise_element(&window, true);
        self.focus_window(&window);
        self.resizing = Some(crate::state::ResizeState {
            window: window.clone(),
            start_pointer,
            initial: smithay::utils::Rectangle::new(location, size),
            edges,
            button,
            compositor_owned: false,
        });
        surface.with_pending_state(|state| {
            state.states.set(xdg_toplevel::State::Resizing);
        });
        surface.send_configure();
        self.request_redraw();
        tracing::info!(?edges, ?location, ?size, "starting interactive resize");
    }

    fn reposition_request(
        &mut self,
        surface: PopupSurface,
        positioner: PositionerState,
        token: u32,
    ) {
        surface.with_pending_state(|state| {
            state.geometry = positioner.get_geometry();
            state.positioner = positioner;
        });
        self.unconstrain_popup(&surface);
        surface.send_repositioned(token);
    }

    fn maximize_request(&mut self, surface: ToplevelSurface) {
        if let Some(window) = self.window_for_surface(surface.wl_surface()) {
            self.set_maximized(&window, true);
        }
    }

    fn unmaximize_request(&mut self, surface: ToplevelSurface) {
        if let Some(window) = self.window_for_surface(surface.wl_surface()) {
            self.set_maximized(&window, false);
        }
    }

    fn fullscreen_request(
        &mut self,
        surface: ToplevelSurface,
        _output: Option<smithay::reexports::wayland_server::protocol::wl_output::WlOutput>,
    ) {
        if let Some(window) = self.window_for_surface(surface.wl_surface()) {
            self.set_fullscreen(&window, true);
        }
    }

    fn unfullscreen_request(&mut self, surface: ToplevelSurface) {
        if let Some(window) = self.window_for_surface(surface.wl_surface()) {
            self.set_fullscreen(&window, false);
        }
    }

    fn minimize_request(&mut self, surface: ToplevelSurface) {
        if let Some(window) = self.window_for_surface(surface.wl_surface()) {
            self.minimize_window(&window);
        }
    }

    fn toplevel_destroyed(&mut self, surface: ToplevelSurface) {
        let Some(window) = self.window_for_surface(surface.wl_surface()) else {
            return;
        };
        self.space.unmap_elem(&window);
        self.request_redraw();
        self.pending_placements
            .retain(|(pending, _, _)| pending != &window);
        if self.press.as_ref().and_then(|press| press.window.as_ref()) == Some(&window) {
            self.press = None;
        }
        if self.moving.as_ref().map(|moving| &moving.window) == Some(&window) {
            self.moving = None;
            self.update_snap_preview(None);
        }
        if self.resizing.as_ref().map(|resizing| &resizing.window) == Some(&window) {
            self.resizing = None;
            self.update_snap_preview(None);
        }

        let was_focused = self.focused.as_ref() == Some(&window);
        tracing::info!(id = ?surface.wl_surface().id(), was_focused, "toplevel destroyed");
        self.unregister_window(&window);
        if was_focused {
            self.focused = None;
            self.refocus_topmost();
        }
        self.broadcast_windows();
        self.broadcast_focus();
    }

    fn popup_destroyed(&mut self, _surface: PopupSurface) {}
}

impl State {
    fn unconstrain_popup(&self, popup: &PopupSurface) {
        let kind = PopupKind::Xdg(popup.clone());
        let Some(root) = find_popup_root_surface(&kind).ok() else {
            return;
        };
        let Some(window) = self.window_for_surface(&root) else {
            return;
        };
        let Some(window_geometry) = self.space.element_geometry(&window) else {
            return;
        };

        let mut target = self.output_geometry();
        target.loc -= get_popup_toplevel_coords(&kind);
        target.loc -= window_geometry.loc;

        popup.with_pending_state(|state| {
            state.geometry = state.positioner.get_unconstrained_geometry(target);
        });
    }
}

#[cfg(test)]
mod drag_request_tests {
    use super::*;
    use smithay::{
        backend::input::ButtonState,
        input::{pointer::ButtonEvent, SeatState},
        reexports::wayland_server::protocol::wl_surface::WlSurface,
    };

    struct TestSeat {
        seats: SeatState<Self>,
    }

    impl SeatHandler for TestSeat {
        type KeyboardFocus = WlSurface;
        type PointerFocus = WlSurface;
        type TouchFocus = WlSurface;
        fn seat_state(&mut self) -> &mut SeatState<Self> {
            &mut self.seats
        }
    }

    #[test]
    fn implicit_click_grab_allows_matching_request_until_release() {
        let mut data = TestSeat {
            seats: SeatState::new(),
        };
        let mut seat = data.seats.new_seat("drag-regression");
        let pointer = seat.add_pointer();
        let serial = crate::input::next_serial();
        assert!(request_grab(&pointer, serial).is_none());
        pointer.button(
            &mut data,
            &ButtonEvent {
                serial,
                time: 1,
                button: crate::input::BTN_LEFT,
                state: ButtonState::Pressed,
            },
        );
        // This is the implicit grab that the old `is_grabbed()` guard rejected.
        assert!(pointer.is_grabbed());
        assert_eq!(
            request_grab(&pointer, serial).unwrap().button,
            crate::input::BTN_LEFT
        );
        assert!(request_grab(&pointer, crate::input::next_serial()).is_none());
        pointer.button(
            &mut data,
            &ButtonEvent {
                serial: crate::input::next_serial(),
                time: 2,
                button: crate::input::BTN_LEFT,
                state: ButtonState::Released,
            },
        );
        assert!(request_grab(&pointer, serial).is_none());
    }
}
