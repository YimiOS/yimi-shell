//! Popup grabs must coexist with persistent input-method keyboard routing.
use super::*;
use smithay::wayland::input_method::InputMethodKeyboardGrab;
use std::sync::atomic::AtomicBool;
use wayland_client::protocol::wl_seat;
use wayland_protocols::xdg::shell::client::{xdg_popup, xdg_positioner};

#[derive(Default)]
struct PopupClient {
    compositor: Option<wl_compositor::WlCompositor>,
    wm: Option<xdg_wm_base::XdgWmBase>,
    seat: Option<wl_seat::WlSeat>,
    dismissed: Arc<AtomicBool>,
}
impl Dispatch<wl_registry::WlRegistry, ()> for PopupClient {
    fn event(
        s: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        {
            match interface.as_str() {
                "wl_compositor" => s.compositor = Some(registry.bind(name, version.min(4), qh, ())),
                "xdg_wm_base" => s.wm = Some(registry.bind(name, 1, qh, ())),
                "wl_seat" => s.seat = Some(registry.bind(name, version.min(7), qh, ())),
                _ => {}
            }
        }
    }
}
impl Dispatch<xdg_wm_base::XdgWmBase, ()> for PopupClient {
    fn event(
        _: &mut Self,
        wm: &xdg_wm_base::XdgWmBase,
        event: xdg_wm_base::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            wm.pong(serial);
        }
    }
}
impl Dispatch<xdg_surface::XdgSurface, ()> for PopupClient {
    fn event(
        _: &mut Self,
        surface: &xdg_surface::XdgSurface,
        event: xdg_surface::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            surface.ack_configure(serial);
        }
    }
}
impl Dispatch<xdg_popup::XdgPopup, ()> for PopupClient {
    fn event(
        s: &mut Self,
        _: &xdg_popup::XdgPopup,
        event: xdg_popup::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_popup::Event::PopupDone = event {
            s.dismissed.store(true, Ordering::SeqCst);
        }
    }
}
wayland_client::delegate_noop!(PopupClient: ignore wl_compositor::WlCompositor);
wayland_client::delegate_noop!(PopupClient: ignore wl_surface::WlSurface);
wayland_client::delegate_noop!(PopupClient: ignore wl_seat::WlSeat);
wayland_client::delegate_noop!(PopupClient: ignore xdg_toplevel::XdgToplevel);
wayland_client::delegate_noop!(PopupClient: ignore xdg_positioner::XdgPositioner);

fn popup_keeps_keyboard_route(input_method: bool) {
    let mut f = Fixture::new(false);
    let keyboard = f.state.seat.get_keyboard().unwrap();
    if input_method {
        keyboard.set_grab(
            &mut f.state,
            InputMethodKeyboardGrab::default(),
            crate::input::next_serial(),
        );
    }
    let serial = crate::input::next_serial();
    let dismissed = Arc::new(AtomicBool::new(false));
    let ready = Arc::new(AtomicBool::new(false));
    let (server, client) = UnixStream::pair().unwrap();
    f.sockets.push(client.try_clone().unwrap());
    f.display
        .handle()
        .insert_client(server, Arc::new(ClientState::default()))
        .unwrap();
    let done = dismissed.clone();
    let connected = ready.clone();
    f.clients.push(thread::spawn(move || {
        let connection = Connection::from_socket(client).unwrap();
        let mut queue = connection.new_event_queue();
        let qh = queue.handle();
        let mut s = PopupClient {
            dismissed: done,
            ..Default::default()
        };
        connection.display().get_registry(&qh, ());
        if queue.roundtrip(&mut s).is_err() {
            return;
        }
        let wm = s.wm.as_ref().unwrap();
        let root = s.compositor.as_ref().unwrap().create_surface(&qh, ());
        let root_xdg = wm.get_xdg_surface(&root, &qh, ());
        let top = root_xdg.get_toplevel(&qh, ());
        root.commit();
        let surface = s.compositor.as_ref().unwrap().create_surface(&qh, ());
        let xdg = wm.get_xdg_surface(&surface, &qh, ());
        let positioner = wm.create_positioner(&qh, ());
        positioner.set_size(100, 100);
        positioner.set_anchor_rect(0, 0, 1, 1);
        let popup = xdg.get_popup(Some(&root_xdg), &positioner, &qh, ());
        popup.grab(s.seat.as_ref().unwrap(), serial.into());
        surface.commit();
        if queue.roundtrip(&mut s).is_ok() {
            connected.store(true, Ordering::SeqCst);
        }
        // Keep protocol objects alive until the fixture closes this connection.
        while queue.blocking_dispatch(&mut s).is_ok() {}
        drop((top, popup));
    }));
    let deadline = Instant::now() + Duration::from_secs(3);
    while !ready.load(Ordering::SeqCst) {
        f.display.dispatch_clients(&mut f.state).unwrap();
        f.display.handle().flush_clients().unwrap();
        assert!(
            Instant::now() < deadline,
            "popup client did not finish roundtrip"
        );
        thread::sleep(Duration::from_millis(1));
    }
    assert!(
        !dismissed.load(Ordering::SeqCst),
        "menu was immediately dismissed"
    );
    assert!(f.state.seat.get_pointer().unwrap().is_grabbed());
    assert_eq!(
        keyboard.with_grab(|_, grab| grab.is::<InputMethodKeyboardGrab>()),
        Some(input_method)
    );
    // A keyboard-triggered menu must not drop the IM protocol's active grab.
    if input_method {
        keyboard.unset_grab(&mut f.state);
    }
}

#[test]
fn popup_preserves_input_method_keyboard_grab() {
    popup_keeps_keyboard_route(true);
}

#[test]
fn popup_without_input_method_uses_normal_keyboard_grab() {
    popup_keeps_keyboard_route(false);
}
