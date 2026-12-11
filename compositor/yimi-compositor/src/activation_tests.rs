//! Real protocol tokens and activation requests, without touching the host seat.
use super::*;
use std::sync::{atomic::AtomicBool, Mutex};
use wayland_client::protocol::{wl_callback, wl_pointer};
use wayland_protocols::xdg::activation::v1::client::{xdg_activation_token_v1, xdg_activation_v1};

#[derive(Default)]
pub(super) struct ActivationReport {
    create: AtomicBool,
    forged: AtomicBool,
    completed: AtomicBool,
    sent: AtomicBool,
    token: Mutex<Option<String>>,
    activate: Mutex<Option<String>>,
}
pub(super) struct ActivationClient {
    pub manager: Option<xdg_activation_v1::XdgActivationV1>,
    report: Arc<ActivationReport>,
}
impl ActivationClient {
    pub fn new(report: Arc<ActivationReport>) -> Self {
        Self {
            manager: None,
            report,
        }
    }
}
wayland_client::delegate_noop!(Probe: ignore xdg_activation_v1::XdgActivationV1);
impl Dispatch<xdg_activation_token_v1::XdgActivationTokenV1, ()> for Probe {
    fn event(
        s: &mut Self,
        token: &xdg_activation_token_v1::XdgActivationTokenV1,
        event: xdg_activation_token_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_activation_token_v1::Event::Done { token: value } = event {
            *s.activation.report.token.lock().unwrap() = Some(value);
            s.activation.report.completed.store(true, Ordering::SeqCst);
            token.destroy();
        }
    }
}
pub(super) fn pointer_event(s: &mut Probe, event: &wl_pointer::Event, qh: &QueueHandle<Probe>) {
    if let wl_pointer::Event::Button {
        serial,
        state: wayland_client::WEnum::Value(wl_pointer::ButtonState::Pressed),
        ..
    } = event
    {
        if s.activation.report.create.swap(false, Ordering::SeqCst) {
            let token = s
                .activation
                .manager
                .as_ref()
                .unwrap()
                .get_activation_token(qh, ());
            token.set_serial(
                if s.activation.report.forged.load(Ordering::SeqCst) {
                    0
                } else {
                    *serial
                },
                s.drag.seat.as_ref().unwrap(),
            );
            token.set_surface(s.surface.as_ref().unwrap());
            token.commit();
        }
    }
}
pub(super) fn send_activation(s: &mut Probe, connection: &Connection, qh: &QueueHandle<Probe>) {
    let request = s.activation.report.activate.lock().unwrap().take();
    if let Some(token) = request {
        s.activation
            .manager
            .as_ref()
            .unwrap()
            .activate(token, s.surface.as_ref().unwrap());
        connection.display().sync(qh, s.activation.report.clone());
    }
}
impl Dispatch<wl_callback::WlCallback, Arc<ActivationReport>> for Probe {
    fn event(
        _: &mut Self,
        _: &wl_callback::WlCallback,
        _: wl_callback::Event,
        report: &Arc<ActivationReport>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        report.sent.store(true, Ordering::SeqCst);
    }
}
fn create(f: &mut Fixture, forged: bool) -> String {
    let report = f.drag_reports[0].activation.clone();
    report.forged.store(forged, Ordering::SeqCst);
    report.completed.store(false, Ordering::SeqCst);
    report.create.store(true, Ordering::SeqCst);
    let w = f.window();
    let loc = f.state.space.element_location(&w).unwrap();
    f.click((loc.x as f64 + 40., loc.y as f64 + 40.).into());
    f.pump_until(|_| report.completed.load(Ordering::SeqCst));
    let token = report.token.lock().unwrap().take().unwrap();
    token
}
fn activate(f: &mut Fixture, token: &str) {
    let report = f.drag_reports[0].activation.clone();
    report.sent.store(false, Ordering::SeqCst);
    *report.activate.lock().unwrap() = Some(token.into());
    f.window().toplevel().unwrap().send_configure();
    f.pump_until(|_| report.sent.load(Ordering::SeqCst));
}
#[test]
fn compositor_mints_external_token_only_after_recent_user_input() {
    let mut f = Fixture::new(false);
    assert!(f.state.create_external_activation_token().is_err());
    f.click(f.title_point());
    let token = f.state.create_external_activation_token().unwrap();
    assert!(f
        .state
        .activation_state
        .data_for_token(&token.into())
        .is_some());
}
#[test]
fn user_token_restores_minimized_window_on_another_workspace_once() {
    let mut f = Fixture::new(false);
    let first = f.window();
    let token = create(&mut f, false);
    assert!(f
        .state
        .activation_state
        .data_for_token(&token.clone().into())
        .is_some());
    f.state.minimize_focused();
    f.state.switch_workspace(1);
    let second = f.add_window();
    activate(&mut f, &token);
    assert_eq!(f.state.active_workspace, 0);
    assert_eq!(f.state.focused.as_ref(), Some(&first));
    assert!(!f.state.managed(&first).unwrap().minimized);
    assert!(f.state.space.element_location(&first).is_some());
    f.state
        .focus_window_by_id(f.state.managed(&second).unwrap().id);
    activate(&mut f, &token);
    assert_eq!(f.state.focused.as_ref(), Some(&second));
    assert_eq!(f.state.active_workspace, 1);
}
#[test]
fn forged_unknown_and_expired_tokens_do_not_change_focus() {
    let mut f = Fixture::new(false);
    let forged = create(&mut f, true);
    assert!(f
        .state
        .activation_state
        .data_for_token(&forged.clone().into())
        .is_none());
    let second = f.add_window();
    activate(&mut f, &forged);
    assert_eq!(f.state.focused.as_ref(), Some(&second));
    activate(&mut f, "unknown-token");
    assert_eq!(f.state.focused.as_ref(), Some(&second));
    // External launch tokens use the same expiry policy without a ten-second sleep.
    let data = smithay::wayland::xdg_activation::XdgActivationTokenData {
        timestamp: Instant::now() - Duration::from_secs(11),
        ..Default::default()
    };
    let expired = f
        .state
        .activation_state
        .create_external_token(data)
        .0
        .to_string();
    activate(&mut f, &expired);
    assert_eq!(f.state.focused.as_ref(), Some(&second));
    assert!(f
        .state
        .activation_state
        .data_for_token(&expired.into())
        .is_none());
}
#[test]
fn activation_during_drag_is_consumed_without_stealing_focus() {
    let mut f = Fixture::new(false);
    let token = create(&mut f, false);
    let second = f.add_window();
    f.state.dnd_active = true;
    activate(&mut f, &token);
    assert_eq!(f.state.focused.as_ref(), Some(&second));
    f.state.dnd_active = false;
    activate(&mut f, &token);
    assert_eq!(f.state.focused.as_ref(), Some(&second));
}
