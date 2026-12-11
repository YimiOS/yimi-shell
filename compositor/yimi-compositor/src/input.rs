//! Pointer/keyboard input for the winit backend.
//!
//! There is still no explicit pointer grab: a title-bar drag is tracked with the press
//! that triggered the xdg-shell `move` request. That keeps the drag math in one
//! place and makes "no drift" a property we can reason about without a grab
//! state machine.

use smithay::{
    backend::{
        input::{
            AbsolutePositionEvent, Axis, Event, InputBackend, InputEvent, KeyState,
            KeyboardKeyEvent, PointerAxisEvent, PointerButtonEvent, PointerMotionEvent,
        },
        winit::WinitEvent,
    },
    desktop::{layer_map_for_output, LayerSurface, WindowSurfaceType},
    input::{
        keyboard::{FilterResult, Keysym},
        pointer::{AxisFrame, ButtonEvent, MotionEvent},
    },
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{Logical, Physical, Point, Rectangle, Size, SERIAL_COUNTER},
};

use crate::state::{PressState, State};

/// Button code used when a move request arrives without a recorded press.
pub const BTN_LEFT: u32 = 0x110;
pub const BTN_RIGHT: u32 = 0x111;

pub fn next_serial() -> smithay::utils::Serial {
    SERIAL_COUNTER.next_serial()
}

/// Keep a pointer location inside the output's logical geometry.
fn clamp_pointer(
    location: Point<f64, Logical>,
    output: Rectangle<i32, Logical>,
) -> Point<f64, Logical> {
    Point::from((
        location.x.clamp(
            output.loc.x as f64,
            (output.loc.x + output.size.w - 1) as f64,
        ),
        location.y.clamp(
            output.loc.y as f64,
            (output.loc.y + output.size.h - 1) as f64,
        ),
    ))
}

impl State {
    pub fn handle_winit_event(&mut self, event: WinitEvent) {
        match event {
            WinitEvent::Resized { size, .. } => self.on_resized(size),
            WinitEvent::Input(event) => self.on_input(event),
            WinitEvent::CloseRequested => self.running = false,
            WinitEvent::Redraw => self.redraw_needed = true,
            WinitEvent::Focus(_) => {}
        }
    }

    /// Feed a non-winit backend (libinput/DRM) into the shared input path.
    #[allow(dead_code)] // used by the upcoming DRM backend
    pub fn handle_input<B: InputBackend>(&mut self, event: InputEvent<B>) {
        self.on_input(event);
    }

    fn on_resized(&mut self, size: Size<i32, Physical>) {
        if size.w <= 0 || size.h <= 0 {
            return;
        }
        let mode = smithay::output::Mode {
            size,
            refresh: 60_000,
        };
        self.output
            .change_current_state(Some(mode), None, None, None);
        self.output.set_preferred(mode);
        self.space.map_output(&self.output, (0, 0));
        layer_map_for_output(&self.output).arrange();
        self.broadcast_outputs();
        self.request_redraw();
        tracing::info!(?size, "output resized");
    }

    fn on_input<B: InputBackend>(&mut self, event: InputEvent<B>) {
        self.request_redraw();
        match event {
            InputEvent::Keyboard { event } => self.on_keyboard::<B>(event),
            InputEvent::PointerMotionAbsolute { event } => {
                self.on_pointer_motion_absolute::<B>(event)
            }
            InputEvent::PointerMotion { event } => self.on_pointer_motion::<B>(event),
            InputEvent::PointerButton { event } => self.on_pointer_button::<B>(event),
            InputEvent::PointerAxis { event } => self.on_pointer_axis::<B>(event),
            _ => {}
        }
    }

    fn on_keyboard<B: InputBackend>(&mut self, event: B::KeyboardKeyEvent) {
        self.keyboard_key(event.key_code(), event.state(), event.time_msec());
    }

    /// Shared physical-backend keyboard entry, also used by protocol tests.
    /// Virtual keyboards intentionally bypass this shortcut filter in Smithay.
    pub(crate) fn keyboard_key(
        &mut self,
        keycode: smithay::input::keyboard::Keycode,
        key_state: KeyState,
        time: u32,
    ) {
        let keyboard = match self.seat.get_keyboard() {
            Some(keyboard) => keyboard.clone(),
            None => return,
        };
        let serial = next_serial();
        if key_state == KeyState::Pressed {
            self.last_user_input = Some(std::time::Instant::now());
        }
        let activation_focus = keyboard.current_focus();
        let intercepted = keyboard.input(
            self,
            keycode,
            key_state,
            serial,
            time,
            |state, modifiers, keysym| -> FilterResult<()> {
                if key_state != KeyState::Pressed {
                    return FilterResult::Forward;
                }

                let symbol = keysym.modified_sym();
                let shift = modifiers.shift;

                // Keep Super+Up/Down window-state controls, Ctrl snapping,
                // and Shift workspace moves intact: spatial focus uses Alt.
                if modifiers.logo && modifiers.alt && !modifiers.ctrl && !shift {
                    let direction = match symbol {
                        Keysym::Left => Some(crate::layout::Direction::Left),
                        Keysym::Right => Some(crate::layout::Direction::Right),
                        Keysym::Up => Some(crate::layout::Direction::Up),
                        Keysym::Down => Some(crate::layout::Direction::Down),
                        _ => None,
                    };
                    if let Some(direction) = direction {
                        state.focus_direction(direction);
                        return FilterResult::Intercept(());
                    }
                }

                if modifiers.logo && modifiers.ctrl {
                    let region = match symbol {
                        Keysym::Left => Some(crate::layout::SnapRegion::LeftHalf),
                        Keysym::Right => Some(crate::layout::SnapRegion::RightHalf),
                        Keysym::Up => Some(crate::layout::SnapRegion::TopHalf),
                        Keysym::Down => Some(crate::layout::SnapRegion::BottomHalf),
                        Keysym::_1 => Some(crate::layout::SnapRegion::TopLeft),
                        Keysym::_2 => Some(crate::layout::SnapRegion::TopRight),
                        Keysym::_3 => Some(crate::layout::SnapRegion::BottomLeft),
                        Keysym::_4 => Some(crate::layout::SnapRegion::BottomRight),
                        _ => None,
                    };
                    if let Some(region) = region {
                        if let Some(window) = state.focused.clone() {
                            state.snap_window(&window, region);
                        }
                        return FilterResult::Intercept(());
                    }
                }

                if modifiers.logo && shift && matches!(symbol, Keysym::E | Keysym::e) {
                    tracing::info!("quit shortcut pressed; stopping compositor");
                    state.running = false;
                    return FilterResult::Intercept(());
                }

                if modifiers.logo && shift && matches!(symbol, Keysym::R | Keysym::r) {
                    state.respawn_shell();
                    return FilterResult::Intercept(());
                }

                if modifiers.logo && modifiers.shift {
                    let delta = match symbol {
                        Keysym::Left => Some(-1),
                        Keysym::Right => Some(1),
                        _ => None,
                    };
                    if let Some(delta) = delta {
                        state.move_focused_to_workspace_relative(delta);
                        return FilterResult::Intercept(());
                    }
                }

                if modifiers.logo {
                    let workspace = match symbol {
                        Keysym::_1 => Some(0),
                        Keysym::_2 => Some(1),
                        Keysym::_3 => Some(2),
                        Keysym::_4 => Some(3),
                        _ => None,
                    }
                    // Shift+1 produces `exclam` from modified_sym(); use the
                    // level-0 symbol for Super+Shift+1..4 = move to workspace.
                    .or_else(|| {
                        if !shift {
                            return None;
                        }
                        match keysym.raw_syms().first().copied() {
                            Some(Keysym::_1) => Some(0),
                            Some(Keysym::_2) => Some(1),
                            Some(Keysym::_3) => Some(2),
                            Some(Keysym::_4) => Some(3),
                            _ => None,
                        }
                    });
                    if let Some(workspace) = workspace {
                        if shift {
                            state.move_focused_to_workspace(workspace);
                        } else {
                            state.switch_workspace(workspace);
                        }
                        return FilterResult::Intercept(());
                    }

                    match symbol {
                        Keysym::q => state.close_focused(),
                        Keysym::Tab => state.cycle_focus(shift),
                        Keysym::Up => state.toggle_maximized_focused(),
                        Keysym::Down => state.restore_or_minimize_focused(),
                        Keysym::h | Keysym::H => state.minimize_focused(),
                        Keysym::f | Keysym::F => state.toggle_fullscreen_focused(),
                        _ => return FilterResult::Forward,
                    }
                    return FilterResult::Intercept(());
                }

                if modifiers.alt {
                    match symbol {
                        Keysym::F4 => state.close_focused(),
                        Keysym::Tab => state.cycle_focus(shift),
                        _ => return FilterResult::Forward,
                    }
                    return FilterResult::Intercept(());
                }

                FilterResult::Forward
            },
        );
        if intercepted.is_none() && key_state == KeyState::Pressed {
            if let Some(surface) = activation_focus {
                self.record_activation_input(serial, &surface);
            }
        }
    }

    fn on_pointer_motion_absolute<B: InputBackend>(
        &mut self,
        event: B::PointerMotionAbsoluteEvent,
    ) {
        let output_geometry = self.output_geometry();
        let location =
            event.position_transformed(output_geometry.size) + output_geometry.loc.to_f64();
        let time = event.time_msec();
        self.pointer_motion(location, time);
    }

    /// Relative motion is what a real mouse/trackpad reports through libinput.
    /// The nested backend only sends absolute motion, so this path is what makes
    /// the DRM session usable.
    fn on_pointer_motion<B: InputBackend>(&mut self, event: B::PointerMotionEvent) {
        let time = event.time_msec();
        if self.seat.get_pointer().is_none() {
            return;
        }
        // Tiny drag deltas still move the visible cursor. Accumulate from that
        // position, not the last motion sent to the client/implicit grab.
        let current = self.cursor_location;
        let location = clamp_pointer(
            Point::from((current.x + event.delta_x(), current.y + event.delta_y())),
            self.output_geometry(),
        );
        self.pointer_motion(location, time);
    }

    /// Initialise the pointer at the output centre so the first relative
    /// movement does not start from the top-left corner.
    pub fn init_pointer(&mut self) {
        let output = self.output_geometry();
        let location = Point::from((
            output.loc.x as f64 + output.size.w as f64 / 2.0,
            output.loc.y as f64 + output.size.h as f64 / 2.0,
        ));
        self.cursor_location = location;
        let serial = next_serial();
        if let Some(pointer) = self.seat.get_pointer() {
            pointer.motion(
                self,
                None,
                &MotionEvent {
                    location,
                    serial,
                    time: 0,
                },
            );
            pointer.frame(self);
        }
        self.request_redraw();
    }

    pub(crate) fn pointer_motion(&mut self, location: Point<f64, Logical>, time: u32) {
        self.cursor_location = location;
        let serial = next_serial();
        let pointer = match self.seat.get_pointer() {
            Some(pointer) => pointer.clone(),
            None => return,
        };

        if let Some(resizing) = self.resizing.clone() {
            use smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::ResizeEdge;
            let edges = resizing.edges;
            let left = matches!(
                edges,
                ResizeEdge::Left | ResizeEdge::TopLeft | ResizeEdge::BottomLeft
            );
            let right = matches!(
                edges,
                ResizeEdge::Right | ResizeEdge::TopRight | ResizeEdge::BottomRight
            );
            let top = matches!(
                edges,
                ResizeEdge::Top | ResizeEdge::TopLeft | ResizeEdge::TopRight
            );
            let bottom = matches!(
                edges,
                ResizeEdge::Bottom | ResizeEdge::BottomLeft | ResizeEdge::BottomRight
            );
            let (new_location, new_size) = crate::layout::resize_geometry(
                resizing.initial,
                location - resizing.start_pointer,
                left,
                right,
                top,
                bottom,
                self.window_size_limits(&resizing.window),
            );
            if let Some(toplevel) = resizing.window.toplevel() {
                toplevel.with_pending_state(|state| {
                    state.size = Some(new_size);
                });
                let _ = toplevel.send_configure();
            }
            self.space
                .map_element(resizing.window.clone(), new_location, false);
            if let Some(entry) = self.managed_mut(&resizing.window) {
                entry.location = new_location;
            }
            pointer.motion(
                self,
                None,
                &MotionEvent {
                    location,
                    serial,
                    time,
                },
            );
            pointer.frame(self);
            return;
        }

        if let Some(mut moving) = self.moving.clone() {
            let delta = location - moving.start_pointer;
            if delta.x.abs() < 4. && delta.y.abs() < 4. {
                pointer.frame(self);
                return;
            }
            self.last_title_click = None;
            if self.decorated(&moving.window)
                && self
                    .managed(&moving.window)
                    .is_some_and(|entry| entry.mode == crate::state::WindowMode::Maximized)
            {
                let entry = self.managed(&moving.window).cloned().unwrap();
                let width = moving.window.geometry().size.w.max(1);
                let fraction = ((moving.start_pointer.x - moving.initial_location.x as f64)
                    / width as f64)
                    .clamp(0., 1.);
                let title_y = moving.start_pointer.y
                    - (moving.initial_location.y - crate::decoration::HEIGHT) as f64;
                let size = entry.restore_size.unwrap_or(moving.window.geometry().size);
                self.set_maximized(&moving.window, false);
                moving.initial_location = (
                    (location.x - fraction * size.w as f64).round() as i32,
                    (location.y + crate::decoration::HEIGHT as f64 - title_y).round() as i32,
                )
                    .into();
                moving.start_pointer = location;
                self.moving = Some(moving.clone());
            }
            let new_location = crate::layout::drag_position(
                moving.initial_location,
                moving.start_pointer,
                location,
            );
            self.space
                .map_element(moving.window.clone(), new_location, false);
            if let Some(entry) = self.managed_mut(&moving.window) {
                entry.location = new_location;
            }
            self.update_snap_preview(crate::layout::snap_region(location, self.output_geometry()));
            // Keep the client unfocused while the compositor owns the drag.
            pointer.motion(
                self,
                None,
                &MotionEvent {
                    location,
                    serial,
                    time,
                },
            );
            pointer.frame(self);
            return;
        }

        let over_decoration = self.update_decoration_hover(location);
        let under = if over_decoration {
            None
        } else {
            self.surface_under(location)
        };
        pointer.motion(
            self,
            under,
            &MotionEvent {
                location,
                serial,
                time,
            },
        );
        // Leaving a client resets its cursor in Smithay. Apply compositor
        // chrome *after* that notification so it cannot erase a resize cursor.
        if over_decoration {
            self.update_decoration_hover(location);
        }
        pointer.frame(self);
    }

    fn on_pointer_button<B: InputBackend>(&mut self, event: B::PointerButtonEvent) {
        self.pointer_button(event.button_code(), event.state(), event.time_msec());
    }

    pub(crate) fn pointer_button(
        &mut self,
        button: u32,
        button_state: smithay::backend::input::ButtonState,
        time: u32,
    ) {
        let pointer = match self.seat.get_pointer() {
            Some(pointer) => pointer.clone(),
            None => return,
        };
        let serial = next_serial();
        if button_state == smithay::backend::input::ButtonState::Pressed {
            self.last_user_input = Some(std::time::Instant::now());
        }
        // The rendered cursor is authoritative, including sub-threshold drag
        // motion that has not been forwarded to Smithay's pointer focus yet.
        let location = self.cursor_location;
        let chrome_button_was_pressed = self.decoration_press.is_some();

        if button == BTN_LEFT
            && self.decoration_button(
                location,
                button_state == smithay::backend::input::ButtonState::Pressed,
                time,
            )
        {
            pointer.motion(
                self,
                None,
                &MotionEvent {
                    location,
                    serial,
                    time,
                },
            );
            // Chrome clicks never reach a client, but Smithay still needs
            // balanced button bookkeeping. Focus=None creates an empty-focus
            // implicit grab, keeping a held button owned by the compositor
            // even if the pointer leaves the header before release.
            if chrome_button_was_pressed || self.decoration_press.is_some() {
                pointer.button(
                    self,
                    &ButtonEvent {
                        button,
                        state: button_state,
                        serial,
                        time,
                    },
                );
            }
            pointer.frame(self);
            return;
        }

        if button_state == smithay::backend::input::ButtonState::Pressed {
            // Make sure the client sees an enter before the press, even when
            // winit delivers a click without a preceding motion event.
            let under = self.surface_under(location);
            pointer.motion(
                self,
                under,
                &MotionEvent {
                    location,
                    serial,
                    time,
                },
            );

            let layer = self.layer_top_under(location).map(|(layer, _, _)| layer);
            if !pointer.is_grabbed() {
                if let Some(layer) = layer.as_ref() {
                    if layer.can_receive_keyboard_focus() {
                        self.focus_layer(layer);
                    }
                } else {
                    let window = self
                        .space
                        .element_under(location)
                        .map(|(window, _)| window.clone());
                    if let Some(window) = window {
                        self.space.raise_element(&window, true);
                        self.focus_window(&window);
                    }
                }
            }

            // Super+left = compositor-owned move; Super+right = compositor-owned
            // resize. These work for clients without CSD and do not forward the
            // press to the client.
            if !pointer.is_grabbed() && layer.is_none() {
                let logo = self
                    .seat
                    .get_keyboard()
                    .map(|keyboard| keyboard.modifier_state().logo)
                    .unwrap_or(false);
                if logo && (button == BTN_LEFT || button == BTN_RIGHT) {
                    if let Some(window) = self
                        .space
                        .element_under(location)
                        .map(|(window, _)| window.clone())
                    {
                        if let Some(initial_location) = self.space.element_location(&window) {
                            self.space.raise_element(&window, true);
                            self.focus_window(&window);
                            self.request_redraw();
                            let initial = Rectangle::new(initial_location, window.geometry().size);
                            if button == BTN_LEFT {
                                self.snap_preview = None;
                                self.moving = Some(crate::state::MoveState {
                                    window,
                                    start_pointer: location,
                                    initial_location,
                                    button,
                                    compositor_owned: true,
                                });
                            } else {
                                self.snap_preview = None;
                                self.resizing = Some(crate::state::ResizeState {
                                    window,
                                    start_pointer: location,
                                    initial,
                                    edges: Self::resize_edge_for(location, initial),
                                    button,
                                    compositor_owned: true,
                                });
                            }
                            pointer.frame(self);
                            return;
                        }
                    }
                }
            }

            self.press = Some(PressState {
                serial,
                location,
                button,
                window: if layer.is_some() {
                    None
                } else {
                    self.space
                        .element_under(location)
                        .map(|(window, _)| window.clone())
                },
            });
        } else {
            if self.press.as_ref().map(|press| press.button) == Some(button) {
                self.press = None;
            }
            let was_moving = self.moving.as_ref().map(|moving| moving.button) == Some(button);
            let was_resizing =
                self.resizing.as_ref().map(|resizing| resizing.button) == Some(button);
            self.update_snap_preview(None);
            let mut skip_forward = false;
            if was_moving {
                if let Some(moving) = self.moving.take() {
                    skip_forward |= moving.compositor_owned;
                    let delta = location - moving.start_pointer;
                    if delta.x.abs() >= 4. || delta.y.abs() >= 4. {
                        if let Some(region) =
                            crate::layout::snap_region(location, self.output_geometry())
                        {
                            self.snap_window(&moving.window, region);
                        }
                    }
                }
            }
            if was_resizing {
                if let Some(resizing) = self.resizing.take() {
                    skip_forward |= resizing.compositor_owned;
                    if let Some(toplevel) = resizing.window.toplevel() {
                        toplevel.with_pending_state(|state| {
                            state.states.unset(smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::State::Resizing);
                        });
                        toplevel.send_configure();
                    }
                }
            }
            if was_moving || was_resizing {
                // Restore normal pointer focus now that the drag is over.
                let under = self.surface_under(location);
                pointer.motion(
                    self,
                    under,
                    &MotionEvent {
                        location,
                        serial,
                        time,
                    },
                );
            }
            if skip_forward {
                pointer.frame(self);
                return;
            }
        }

        if button_state == smithay::backend::input::ButtonState::Pressed {
            if let Some(surface) = pointer.current_focus() {
                self.record_activation_input(serial, &surface);
            }
        }
        pointer.button(
            self,
            &ButtonEvent {
                button,
                state: button_state,
                serial,
                time,
            },
        );
        pointer.frame(self);
    }

    fn on_pointer_axis<B: InputBackend>(&mut self, event: B::PointerAxisEvent) {
        let pointer = match self.seat.get_pointer() {
            Some(pointer) => pointer.clone(),
            None => return,
        };
        let time = event.time_msec();
        let horizontal = event
            .amount(Axis::Horizontal)
            .unwrap_or_else(|| event.amount_v120(Axis::Horizontal).unwrap_or(0.0) * 15.0 / 120.0);
        let vertical = event
            .amount(Axis::Vertical)
            .unwrap_or_else(|| event.amount_v120(Axis::Vertical).unwrap_or(0.0) * 15.0 / 120.0);
        let horizontal_v120 = event.amount_v120(Axis::Horizontal);
        let vertical_v120 = event.amount_v120(Axis::Vertical);

        let mut frame = AxisFrame::new(time).source(event.source());
        if horizontal != 0.0 {
            frame = frame
                .relative_direction(Axis::Horizontal, event.relative_direction(Axis::Horizontal));
            frame = frame.value(Axis::Horizontal, horizontal);
            if let Some(discrete) = horizontal_v120 {
                frame = frame.v120(Axis::Horizontal, discrete as i32);
            }
        }
        if vertical != 0.0 {
            frame =
                frame.relative_direction(Axis::Vertical, event.relative_direction(Axis::Vertical));
            frame = frame.value(Axis::Vertical, vertical);
            if let Some(discrete) = vertical_v120 {
                frame = frame.v120(Axis::Vertical, discrete as i32);
            }
        }
        if event.source() == smithay::backend::input::AxisSource::Finger {
            if event.amount(Axis::Horizontal) == Some(0.0) {
                frame = frame.stop(Axis::Horizontal);
            }
            if event.amount(Axis::Vertical) == Some(0.0) {
                frame = frame.stop(Axis::Vertical);
            }
        }

        pointer.axis(self, frame);
        pointer.frame(self);
    }

    fn resize_edge_for(
        location: Point<f64, Logical>,
        rect: Rectangle<i32, Logical>,
    ) -> smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::ResizeEdge {
        use smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::ResizeEdge;
        let edge = 24.0;
        let left = location.x < rect.loc.x as f64 + edge;
        let right = location.x > rect.loc.x as f64 + rect.size.w as f64 - edge;
        let top = location.y < rect.loc.y as f64 + edge;
        let bottom = location.y > rect.loc.y as f64 + rect.size.h as f64 - edge;
        match (left, right, top, bottom) {
            (true, _, true, _) => ResizeEdge::TopLeft,
            (_, true, true, _) => ResizeEdge::TopRight,
            (true, _, _, true) => ResizeEdge::BottomLeft,
            (_, true, _, true) => ResizeEdge::BottomRight,
            (true, false, false, false) => ResizeEdge::Left,
            (false, true, false, false) => ResizeEdge::Right,
            (false, false, true, false) => ResizeEdge::Top,
            (false, false, false, true) => ResizeEdge::Bottom,
            _ => ResizeEdge::BottomRight,
        }
    }

    /// Topmost surface under a global logical position, including layer shells
    /// and popups.
    pub fn surface_under(
        &self,
        position: Point<f64, Logical>,
    ) -> Option<(WlSurface, Point<f64, Logical>)> {
        use smithay::wayland::shell::wlr_layer::Layer;

        if let Some(hit) = self.layer_under_kinds(position, &[Layer::Overlay, Layer::Top]) {
            return Some((hit.1, hit.2));
        }
        if let Some((window, window_location)) = self.space.element_under(position) {
            if let Some((surface, surface_location)) =
                window.surface_under(position - window_location.to_f64(), WindowSurfaceType::ALL)
            {
                return Some((surface, (surface_location + window_location).to_f64()));
            }
        }
        self.layer_under_kinds(position, &[Layer::Bottom, Layer::Background])
            .map(|hit| (hit.1, hit.2))
    }

    /// Topmost Overlay/Top layer surface under a global logical position. These
    /// are the layers that may take input/focus above normal windows.
    pub fn layer_top_under(
        &self,
        position: Point<f64, Logical>,
    ) -> Option<(LayerSurface, WlSurface, Point<f64, Logical>)> {
        use smithay::wayland::shell::wlr_layer::Layer;
        self.layer_under_kinds(position, &[Layer::Overlay, Layer::Top])
    }

    fn layer_under_kinds(
        &self,
        position: Point<f64, Logical>,
        kinds: &[smithay::wayland::shell::wlr_layer::Layer],
    ) -> Option<(LayerSurface, WlSurface, Point<f64, Logical>)> {
        let output_location = self.output_geometry().loc;
        let local = position - output_location.to_f64();
        let map = layer_map_for_output(&self.output);
        for kind in kinds {
            let Some(layer) = map.layer_under(*kind, local).cloned() else {
                continue;
            };
            let Some(geometry) = map.layer_geometry(&layer) else {
                continue;
            };
            if let Some((surface, location)) =
                layer.surface_under(local - geometry.loc.to_f64(), WindowSurfaceType::ALL)
            {
                return Some((
                    layer,
                    surface,
                    (location + geometry.loc + output_location).to_f64(),
                ));
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pointer_stays_inside_output() {
        let output: Rectangle<i32, Logical> = Rectangle::new((0, 0).into(), (1920, 1080).into());
        let inside = clamp_pointer(Point::from((400.0, 300.0)), output);
        assert_eq!(inside, Point::from((400.0, 300.0)));
    }

    #[test]
    fn pointer_is_clamped_to_edges() {
        let output: Rectangle<i32, Logical> = Rectangle::new((100, 50).into(), (800, 600).into());
        assert_eq!(
            clamp_pointer(Point::from((0.0, 0.0)), output),
            Point::from((100.0, 50.0))
        );
        assert_eq!(
            clamp_pointer(Point::from((5000.0, 5000.0)), output),
            Point::from((899.0, 649.0))
        );
    }
}
