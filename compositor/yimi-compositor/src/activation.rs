//! User-triggered application activation, shared by nested and DRM backends.
use std::time::{Duration, Instant};

use smithay::{
    input::Seat,
    reexports::wayland_server::{backend::ClientId, protocol::wl_surface::WlSurface, Resource},
    utils::Serial,
    wayland::xdg_activation::{
        XdgActivationHandler, XdgActivationState, XdgActivationToken, XdgActivationTokenData,
    },
};

use crate::state::State;

const TOKEN_LIFETIME: Duration = Duration::from_secs(10);
const INPUT_LIFETIME: Duration = Duration::from_secs(5);

pub(crate) struct ActivationInput {
    serial: Serial,
    client: ClientId,
    timestamp: Instant,
}

impl State {
    /// Remember actual delivered presses, not arbitrary client-supplied serials.
    /// A bounded history also lets a launcher finish processing a released click.
    pub(crate) fn record_activation_input(&mut self, serial: Serial, surface: &WlSurface) {
        if let Some(client) = surface.client() {
            if self.activation_inputs.len() >= 64 {
                self.activation_inputs.pop_front();
            }
            self.activation_inputs.push_back(ActivationInput {
                serial,
                client: client.id(),
                timestamp: Instant::now(),
            });
        }
    }

    /// Mint a one-use protocol token only in direct response to recent real input.
    pub(crate) fn create_external_activation_token(&mut self) -> Result<String, String> {
        let Some(input_time) = self.last_user_input.take() else {
            return Err("没有可用于应用启动的近期用户输入".into());
        };
        if input_time.elapsed() >= INPUT_LIFETIME {
            return Err("没有可用于应用启动的近期用户输入".into());
        }
        let (token, _) = self.activation_state.create_external_token(None);
        Ok(token.to_string())
    }

    pub(crate) fn prune_activation_tokens(&mut self) {
        self.activation_state
            .retain_tokens(|_, data| data.timestamp.elapsed() < TOKEN_LIFETIME);
        self.activation_inputs
            .retain(|input| input.timestamp.elapsed() < TOKEN_LIFETIME);
    }
}

impl XdgActivationHandler for State {
    fn activation_state(&mut self) -> &mut XdgActivationState {
        &mut self.activation_state
    }

    fn token_created(&mut self, _: XdgActivationToken, data: XdgActivationTokenData) -> bool {
        self.prune_activation_tokens();
        let Some(client) = data.client_id else {
            return false;
        };
        let Some((serial, seat)) = data.serial else {
            return false;
        };
        if Seat::<Self>::from_resource(&seat).as_ref() != Some(&self.seat) {
            return false;
        }
        if data
            .surface
            .as_ref()
            .is_some_and(|surface| surface.client().is_none_or(|owner| owner.id() != client))
        {
            return false;
        }
        self.activation_inputs
            .iter()
            .any(|input| input.serial == serial && input.client == client)
            || self.seat.get_keyboard().is_some_and(|keyboard| {
                // The protocol also allows a keyboard focus event as the trigger.
                keyboard.last_enter() == Some(serial)
                    && keyboard
                        .current_focus()
                        .and_then(|surface| surface.client())
                        .is_some_and(|owner| owner.id() == client)
            })
    }

    fn request_activation(
        &mut self,
        token: XdgActivationToken,
        data: XdgActivationTokenData,
        surface: WlSurface,
    ) {
        // Consume even refused requests: tokens must never be reusable.
        if !self.activation_state.remove_token(&token)
            || data.timestamp.elapsed() >= TOKEN_LIFETIME
            || self.exclusive_keyboard_layer().is_some()
            || self.dnd_active
            || self.moving.is_some()
            || self.resizing.is_some()
            || self.seat.get_keyboard().is_some_and(|keyboard| {
                keyboard
                    .with_grab(|_, grab| {
                        !grab.is::<smithay::wayland::input_method::InputMethodKeyboardGrab>()
                    })
                    .unwrap_or(false)
            })
        {
            return;
        }
        // Only managed toplevels can be activated; cursor/layer/popup surfaces
        // cannot become application focus. The existing IPC path restores
        // minimization and switches to the target window's workspace.
        if let Some(window) = self.window_for_surface(&surface) {
            if let Some(id) = self.managed(&window).map(|entry| entry.id) {
                self.focus_window_by_id(id);
            }
        }
    }
}

smithay::delegate_xdg_activation!(State);
