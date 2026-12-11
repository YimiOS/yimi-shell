use super::*;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use wayland_client::Proxy;
use wayland_protocols_misc::server_decoration::client::{
    org_kde_kwin_server_decoration as decor, org_kde_kwin_server_decoration_manager as manager,
};

#[derive(Default)]
struct Client {
    compositor: Option<wl_compositor::WlCompositor>,
    manager: Option<manager::OrgKdeKwinServerDecorationManager>,
    mode: u32,
}
impl Dispatch<wl_registry::WlRegistry, ()> for Client {
    fn event(
        s: &mut Self,
        r: &wl_registry::WlRegistry,
        e: wl_registry::Event,
        _: &(),
        _: &Connection,
        q: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name, interface, ..
        } = e
        {
            match interface.as_str() {
                "wl_compositor" => s.compositor = Some(r.bind(name, 4, q, ())),
                "org_kde_kwin_server_decoration_manager" => {
                    s.manager = Some(r.bind(name, 1, q, ()))
                }
                _ => {}
            }
        }
    }
}
impl Dispatch<decor::OrgKdeKwinServerDecoration, ()> for Client {
    fn event(
        s: &mut Self,
        _: &decor::OrgKdeKwinServerDecoration,
        e: decor::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let decor::Event::Mode {
            mode: wayland_client::WEnum::Value(mode),
        } = e
        {
            s.mode = mode as u32;
        }
    }
}
wayland_client::delegate_noop!(Client: ignore wl_compositor::WlCompositor);
wayland_client::delegate_noop!(Client: ignore wl_surface::WlSurface);
wayland_client::delegate_noop!(Client: ignore manager::OrgKdeKwinServerDecorationManager);

#[test]
fn gtk_legacy_decoration_server_client_and_release() {
    let mut f = Fixture::new(true);
    let (server, socket) = UnixStream::pair().unwrap();
    f.sockets.push(socket.try_clone().unwrap());
    let server_client = f
        .display
        .handle()
        .insert_client(server, Arc::new(ClientState::default()))
        .unwrap();
    let phase = Arc::new(AtomicU32::new(0));
    let surface_id = Arc::new(AtomicU32::new(0));
    let next = phase.clone();
    let id = surface_id.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    f.clients.push(thread::spawn(move || {
        let connection = Connection::from_socket(socket).unwrap();
        let mut queue = connection.new_event_queue();
        let q = queue.handle();
        let mut client = Client::default();
        connection.display().get_registry(&q, ());
        queue.roundtrip(&mut client).unwrap();
        let surface = client.compositor.as_ref().unwrap().create_surface(&q, ());
        id.store(surface.id().protocol_id(), Ordering::SeqCst);
        let decoration = client.manager.as_ref().unwrap().create(&surface, &q, ());
        for (index, mode) in [
            None,
            Some(decor::Mode::Server),
            Some(decor::Mode::Client),
            Some(decor::Mode::Server),
            None,
        ]
        .into_iter()
        .enumerate()
        {
            if index == 4 {
                decoration.release();
            } else if let Some(mode) = mode {
                decoration.request_mode(mode);
            }
            queue.roundtrip(&mut client).unwrap();
            if let Some(mode) = mode {
                assert_eq!(client.mode, mode as u32);
            }
            next.store(index as u32 + 1, Ordering::SeqCst);
            if rx.recv().is_err() {
                return;
            }
        }
    }));
    for (index, expected) in [false, true, false, true, false].into_iter().enumerate() {
        let deadline = Instant::now() + Duration::from_secs(3);
        while phase.load(Ordering::SeqCst) < index as u32 + 1 {
            f.display.dispatch_clients(&mut f.state).unwrap();
            f.display.handle().flush_clients().unwrap();
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(1));
        }
        let surface: WlSurface = server_client
            .object_from_protocol_id(&f.display.handle(), surface_id.load(Ordering::SeqCst))
            .unwrap();
        assert_eq!(
            crate::legacy_decoration::uses_server_decoration(&surface),
            expected
        );
        // Existing xdg CSD windows are never overridden by this new protocol.
        assert!(!f.state.decorated(&f.window()));
        tx.send(()).unwrap();
    }
}
