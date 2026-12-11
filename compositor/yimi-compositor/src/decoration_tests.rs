//! End-to-end protocol/interaction tests without owning a GPU, seat or desktop.
use super::*;
use crate::{
    input::BTN_LEFT,
    ipc::IpcHandle,
    state::{BackendData, ClientState},
};
use smithay::{
    backend::input::ButtonState,
    output::{Mode as OutputMode, Output, PhysicalProperties, Subpixel},
    reexports::wayland_server::{protocol::wl_shm::Format as ShmFormat, Display},
    wayland::dmabuf::DmabufState,
};
use std::{
    fs::File,
    os::{fd::AsFd, unix::net::UnixStream},
    sync::{
        atomic::{AtomicU32, Ordering},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};
use wayland_client::{
    protocol::{wl_buffer, wl_compositor, wl_registry, wl_shm, wl_shm_pool, wl_surface},
    Connection, Dispatch, QueueHandle,
};
use wayland_protocols::xdg::{
    decoration::zv1::client::{zxdg_decoration_manager_v1, zxdg_toplevel_decoration_v1},
    shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base},
};

#[path = "activation_tests.rs"]
mod activation_tests;

#[path = "dnd_tests.rs"]
mod dnd_tests;
use dnd_tests::{DragClient, DragReport};

struct Probe {
    compositor: Option<wl_compositor::WlCompositor>,
    shm: Option<wl_shm::WlShm>,
    wm: Option<xdg_wm_base::XdgWmBase>,
    manager: Option<zxdg_decoration_manager_v1::ZxdgDecorationManagerV1>,
    surface: Option<wl_surface::WlSurface>,
    top: Option<xdg_toplevel::XdgToplevel>,
    pool: Option<wl_shm_pool::WlShmPool>,
    file: Option<File>,
    width: i32,
    height: i32,
    negotiated: Arc<AtomicU32>,
    closed: bool,
    drag: DragClient,
    activation: activation_tests::ActivationClient,
}
impl Dispatch<wl_registry::WlRegistry, ()> for Probe {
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
                "xdg_activation_v1" => s.activation.manager = Some(registry.bind(name, 1, qh, ())),
                "wl_shm" => s.shm = Some(registry.bind(name, 1, qh, ())),
                "wl_seat" => s
                    .drag
                    .bind_seat(registry.bind(name, version.min(7), qh, ()), qh),
                "wl_data_device_manager" => {
                    s.drag.manager = Some(registry.bind(name, version.min(3), qh, ()))
                }
                "xdg_wm_base" => s.wm = Some(registry.bind(name, version.min(5), qh, ())),
                "zxdg_decoration_manager_v1" => s.manager = Some(registry.bind(name, 1, qh, ())),
                _ => {}
            }
        }
    }
}
impl Dispatch<xdg_wm_base::XdgWmBase, ()> for Probe {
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
impl Dispatch<xdg_toplevel::XdgToplevel, ()> for Probe {
    fn event(
        s: &mut Self,
        _: &xdg_toplevel::XdgToplevel,
        event: xdg_toplevel::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_toplevel::Event::Configure { width, height, .. } = event {
            if width > 0 {
                s.width = width;
            }
            if height > 0 {
                s.height = height;
            }
        }
        if let xdg_toplevel::Event::Close = event {
            s.closed = true;
        }
    }
}
impl Dispatch<xdg_surface::XdgSurface, ()> for Probe {
    fn event(
        s: &mut Self,
        xdg: &xdg_surface::XdgSurface,
        event: xdg_surface::Event,
        _: &(),
        connection: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            xdg.ack_configure(serial);
            let buffer = s.pool.as_ref().unwrap().create_buffer(
                0,
                s.width,
                s.height,
                s.width * 4,
                wl_shm::Format::Argb8888,
                qh,
                (),
            );
            let surface = s.surface.as_ref().unwrap();
            xdg.set_window_geometry(0, 0, s.width, s.height);
            surface.attach(Some(&buffer), 0, 0);
            surface.damage(0, 0, s.width, s.height);
            surface.commit();
            activation_tests::send_activation(s, connection, qh);
        }
    }
}
impl Dispatch<zxdg_toplevel_decoration_v1::ZxdgToplevelDecorationV1, ()> for Probe {
    fn event(
        s: &mut Self,
        _: &zxdg_toplevel_decoration_v1::ZxdgToplevelDecorationV1,
        event: zxdg_toplevel_decoration_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zxdg_toplevel_decoration_v1::Event::Configure {
            mode: wayland_client::WEnum::Value(mode),
        } = event
        {
            s.negotiated.store(mode as u32, Ordering::SeqCst);
        }
    }
}
wayland_client::delegate_noop!(Probe: ignore wl_compositor::WlCompositor);
wayland_client::delegate_noop!(Probe: ignore wl_shm::WlShm);
wayland_client::delegate_noop!(Probe: ignore wl_shm_pool::WlShmPool);
wayland_client::delegate_noop!(Probe: ignore wl_buffer::WlBuffer);
wayland_client::delegate_noop!(Probe: ignore wl_surface::WlSurface);
wayland_client::delegate_noop!(Probe: ignore zxdg_decoration_manager_v1::ZxdgDecorationManagerV1);

fn run_probe(
    socket: UnixStream,
    client_side: bool,
    negotiated: Arc<AtomicU32>,
    min: (i32, i32),
    max: (i32, i32),
    drag_report: Arc<DragReport>,
) {
    let connection = Connection::from_socket(socket).unwrap();
    let mut queue = connection.new_event_queue();
    let qh = queue.handle();
    connection.display().get_registry(&qh, ());
    let mut probe = Probe {
        compositor: None,
        shm: None,
        wm: None,
        manager: None,
        surface: None,
        top: None,
        pool: None,
        file: None,
        width: 360,
        height: 200,
        negotiated,
        closed: false,
        activation: activation_tests::ActivationClient::new(drag_report.activation.clone()),
        drag: DragClient::new(drag_report),
    };
    if queue.roundtrip(&mut probe).is_err() {
        return;
    }
    probe.drag.create_device(&qh);
    let fd = rustix::fs::memfd_create(c"titlebar-test", rustix::fs::MemfdFlags::CLOEXEC).unwrap();
    let file = File::from(fd);
    file.set_len(8 * 1024 * 1024).unwrap();
    probe.pool = Some(probe.shm.as_ref().unwrap().create_pool(
        file.as_fd(),
        8 * 1024 * 1024,
        &qh,
        (),
    ));
    probe.file = Some(file);
    let surface = probe.compositor.as_ref().unwrap().create_surface(&qh, ());
    let xdg = probe
        .wm
        .as_ref()
        .unwrap()
        .get_xdg_surface(&surface, &qh, ());
    let top = xdg.get_toplevel(&qh, ());
    top.set_min_size(min.0, min.1);
    top.set_max_size(max.0, max.1);
    top.set_title("统一标题栏 — Native probe".into());
    top.set_app_id("dev.yimi.DecorationProbe".into());
    let decor = probe
        .manager
        .as_ref()
        .unwrap()
        .get_toplevel_decoration(&top, &qh, ());
    decor.set_mode(if client_side {
        zxdg_toplevel_decoration_v1::Mode::ClientSide
    } else {
        zxdg_toplevel_decoration_v1::Mode::ServerSide
    });
    probe.surface = Some(surface.clone());
    probe.top = Some(top);
    surface.commit();
    while !probe.closed && queue.blocking_dispatch(&mut probe).is_ok() {}
    if probe.closed {
        decor.destroy();
        probe.top.as_ref().unwrap().destroy();
        xdg.destroy();
        surface.destroy();
        let _ = connection.flush();
    }
}

struct Fixture {
    display: Display<State>,
    state: State,
    sockets: Vec<UnixStream>,
    clients: Vec<thread::JoinHandle<()>>,
    negotiated: Arc<AtomicU32>,
    time: u32,
    drag_reports: Vec<Arc<DragReport>>,
}
impl Fixture {
    fn new(client_side: bool) -> Self {
        Self::with_limits(client_side, (0, 0), (0, 0))
    }
    fn with_limits(client_side: bool, min: (i32, i32), max: (i32, i32)) -> Self {
        let display = Display::<State>::new().unwrap();
        let mut dh = display.handle();
        let output = Output::new(
            "test".into(),
            PhysicalProperties {
                size: (0, 0).into(),
                subpixel: Subpixel::Unknown,
                make: "test".into(),
                model: "test".into(),
            },
        );
        output.change_current_state(
            Some(OutputMode {
                size: (800, 600).into(),
                refresh: 60000,
            }),
            Some(Transform::Normal),
            None,
            Some((0, 0).into()),
        );
        let mut dmabuf = DmabufState::new();
        let global = dmabuf.create_global::<State>(&dh, Vec::new());
        let state = State::new(
            dh.clone(),
            "test".into(),
            output,
            BackendData::HeadlessTest,
            vec![ShmFormat::Argb8888],
            dmabuf,
            global,
            IpcHandle::for_test(),
        );
        let (server, client) = UnixStream::pair().unwrap();
        let socket = client.try_clone().unwrap();
        dh.insert_client(server, Arc::new(ClientState::default()))
            .unwrap();
        let negotiated = Arc::new(AtomicU32::new(0));
        let shared = negotiated.clone();
        let report = Arc::new(DragReport::default());
        let report_client = report.clone();
        let thread =
            thread::spawn(move || run_probe(client, client_side, shared, min, max, report_client));
        let mut fixture = Self {
            display,
            state,
            sockets: vec![socket],
            clients: vec![thread],
            negotiated,
            time: 1000,
            drag_reports: vec![report],
        };
        fixture.pump_until(|s| {
            s.windows
                .first()
                .is_some_and(|e| e.window.geometry().size.w == 360)
        });
        fixture
    }
    fn add_window(&mut self) -> Window {
        let count = self.state.windows.len();
        let (server, client) = UnixStream::pair().unwrap();
        self.sockets.push(client.try_clone().unwrap());
        self.display
            .handle()
            .insert_client(server, Arc::new(ClientState::default()))
            .unwrap();
        let report = Arc::new(DragReport::default());
        self.drag_reports.push(report.clone());
        self.clients.push(thread::spawn(move || {
            run_probe(
                client,
                false,
                Arc::new(AtomicU32::new(0)),
                (0, 0),
                (0, 0),
                report,
            )
        }));
        self.pump_until(|s| {
            s.windows.len() > count && s.windows[count].window.geometry().size.w == 360
        });
        self.state.windows[count].window.clone()
    }

    fn pump_until(&mut self, check: impl Fn(&State) -> bool) {
        let end = Instant::now() + Duration::from_secs(3);
        loop {
            self.display.dispatch_clients(&mut self.state).unwrap();
            self.display.handle().flush_clients().unwrap();
            if check(&self.state) {
                return;
            }
            assert!(Instant::now() < end, "client did not commit expected state");
            thread::sleep(Duration::from_millis(1));
        }
    }
    fn window(&self) -> Window {
        self.state.windows[0].window.clone()
    }
    fn click(&mut self, point: Point<f64, Logical>) {
        self.state.pointer_motion(point, self.time);
        self.state
            .pointer_button(BTN_LEFT, ButtonState::Pressed, self.time);
        self.time += 20;
        self.state
            .pointer_button(BTN_LEFT, ButtonState::Released, self.time);
        self.time += 50;
    }
    fn title_point(&self) -> Point<f64, Logical> {
        let w = self.window();
        let p = self.state.space.element_location(&w).unwrap();
        (
            p.x as f64 + w.geometry().size.w as f64 / 2.,
            (p.y - 14) as f64,
        )
            .into()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        for socket in &self.sockets {
            let _ = socket.shutdown(std::net::Shutdown::Both);
        }
        for client in self.clients.drain(..) {
            let _ = client.join();
        }
    }
}

#[test]
fn client_decoration_is_preserved_without_double_header() {
    let mut f = Fixture::new(true);
    let w = f.window();
    assert_eq!(f.negotiated.load(Ordering::SeqCst), 1);
    assert!(!f.state.decorated(&w));
    assert!(f.state.header_frames().is_empty());
}

#[test]
fn negotiated_header_buttons_move_resize_and_fullscreen() {
    let mut f = Fixture::new(false);
    let w = f.window();
    assert_eq!(f.negotiated.load(Ordering::SeqCst), 2);
    assert!(f.state.decorated(&w));
    assert_eq!(f.state.header_frames().len(), 1);
    let old = f.state.space.element_location(&w).unwrap();
    let p = f.title_point();
    // A plain title click must neither move nor snap the window.
    f.click(p);
    assert_eq!(f.state.space.element_location(&w), Some(old));
    // A second click maximizes, a single maximized click leaves it maximized.
    f.click(p);
    assert_eq!(f.state.managed(&w).unwrap().mode, WindowMode::Maximized);
    f.pump_until(|s| s.windows[0].window.geometry().size.w == 800);
    assert_eq!(f.state.space.element_location(&w).unwrap().y, HEIGHT);
    f.time += 500;
    let p = f.title_point();
    f.click(p);
    assert_eq!(f.state.managed(&w).unwrap().mode, WindowMode::Maximized);
    f.click(p);
    assert_eq!(f.state.managed(&w).unwrap().mode, WindowMode::Normal);
    f.pump_until(|s| s.windows[0].window.geometry().size.w == 360);
    f.time += 500;
    let p = f.title_point();
    f.state.pointer_motion(p, f.time);
    f.state
        .pointer_button(BTN_LEFT, ButtonState::Pressed, f.time);
    let next = p + Point::from((50., 35.));
    f.state.pointer_motion(next, f.time + 10);
    f.state
        .pointer_button(BTN_LEFT, ButtonState::Released, f.time + 20);
    assert_eq!(
        f.state.space.element_location(&w),
        Some(old + Point::from((50, 35)))
    );
    // Resize by dragging the compositor's external bottom-right edge.
    let loc = f.state.space.element_location(&w).unwrap();
    let size = w.geometry().size;
    let edge = (
        loc.x as f64 + size.w as f64 + 2.,
        loc.y as f64 + size.h as f64 + 2.,
    )
        .into();
    f.state.pointer_motion(edge, f.time);
    f.state
        .pointer_button(BTN_LEFT, ButtonState::Pressed, f.time);
    assert!(f.state.resizing.is_some());
    f.state
        .pointer_motion(edge + Point::from((40., 30.)), f.time + 10);
    f.state
        .pointer_button(BTN_LEFT, ButtonState::Released, f.time + 20);
    f.pump_until(|s| s.windows[0].window.geometry().size.w == 400);
    assert_eq!(w.geometry().size.h, 230);
    let loc = f.state.space.element_location(&w).unwrap();
    f.click(
        (
            loc.x as f64 + button_start(w.geometry().size.w) as f64 + 33.,
            (loc.y - 14) as f64,
        )
            .into(),
    );
    assert_eq!(f.state.managed(&w).unwrap().mode, WindowMode::Maximized);
    f.pump_until(|s| s.windows[0].window.geometry().size.w == 800);
    // A maximized title only restores after moving beyond the click threshold.
    f.time += 500;
    let p = f.title_point();
    f.state.pointer_motion(p, f.time);
    f.state
        .pointer_button(BTN_LEFT, ButtonState::Pressed, f.time);
    assert_eq!(f.state.managed(&w).unwrap().mode, WindowMode::Maximized);
    let point = p + Point::from((-80., 120.));
    f.state.pointer_motion(point, f.time + 10);
    f.state
        .pointer_button(BTN_LEFT, ButtonState::Released, f.time + 20);
    assert_eq!(f.state.managed(&w).unwrap().mode, WindowMode::Normal);
    f.pump_until(|s| s.windows[0].window.geometry().size.w == 400);
    // Fullscreen from maximized restores maximized geometry and its normal restore target.
    f.state.set_maximized(&w, true);
    f.pump_until(|s| s.windows[0].window.geometry().size.w == 800);
    f.state.set_fullscreen(&w, true);
    f.pump_until(|s| s.windows[0].window.geometry().size.h == 600);
    f.state.set_fullscreen(&w, false);
    assert_eq!(f.state.managed(&w).unwrap().mode, WindowMode::Maximized);
    f.pump_until(|s| s.windows[0].window.geometry().size.h == 600 - HEIGHT);
    f.state.set_maximized(&w, false);
    f.pump_until(|s| s.windows[0].window.geometry().size.w == 400);
    // Fullscreen has no header.
    f.state.set_fullscreen(&w, true);
    assert!(!f.state.decorated(&w));
    assert!(f.state.header_frames().is_empty());
    f.state.set_fullscreen(&w, false);
    f.pump_until(|s| s.windows[0].window.geometry().size.w == 400);
    let loc = f.state.space.element_location(&w).unwrap();
    f.click(
        (
            loc.x as f64 + button_start(w.geometry().size.w) as f64 + 11.,
            (loc.y - 14) as f64,
        )
            .into(),
    );
    assert!(f.state.managed(&w).unwrap().minimized);
    assert!(f.state.header_frames().is_empty());
    f.state.focus_window(&w);
    let loc = f.state.space.element_location(&w).unwrap();
    f.click(
        (
            loc.x as f64 + button_start(w.geometry().size.w) as f64 + 55.,
            (loc.y - 14) as f64,
        )
            .into(),
    );
    assert_eq!(f.state.decoration_press, None);
    f.pump_until(|s| s.windows.is_empty());
}

/// Match real use: enter/click client content, then use chrome, cancel a press,
/// and click again. Bare header-only tests missed pointer-grab bookkeeping.
#[test]
fn header_clicks_after_client_input_keep_balanced_grabs() {
    let mut f = Fixture::new(false);
    let w = f.window();
    let loc = f.state.space.element_location(&w).unwrap();
    f.click((loc.x as f64 + 100., loc.y as f64 + 60.).into());
    let pointer = f.state.seat.get_pointer().unwrap();
    assert!(!pointer.is_grabbed());
    let minimize: Point<f64, Logical> = (
        loc.x as f64 + button_start(w.geometry().size.w) as f64 + 11.,
        (loc.y - 14) as f64,
    )
        .into();
    f.state.pointer_motion(minimize, f.time);
    f.state
        .pointer_button(BTN_LEFT, ButtonState::Pressed, f.time);
    assert!(pointer.is_grabbed());
    f.state.pointer_motion(
        (loc.x as f64 + 100., loc.y as f64 + 60.).into(),
        f.time + 10,
    );
    f.state
        .pointer_button(BTN_LEFT, ButtonState::Released, f.time + 20);
    assert!(!pointer.is_grabbed());
    assert!(!f.state.managed(&w).unwrap().minimized);
    f.click(minimize);
    assert!(f.state.managed(&w).unwrap().minimized);
    assert!(!pointer.is_grabbed());
    f.state.focus_window(&w);
    f.click(minimize + Point::from((22., 0.)));
    assert_eq!(f.state.managed(&w).unwrap().mode, WindowMode::Maximized);
    assert!(!pointer.is_grabbed());
}

#[test]
fn top_drop_maximizes_and_restores_instead_of_making_a_top_half() {
    let mut f = Fixture::new(false);
    let w = f.window();
    let p = f.title_point();
    f.state.pointer_motion(p, f.time);
    f.state
        .pointer_button(BTN_LEFT, ButtonState::Pressed, f.time);
    f.state.pointer_motion((400., 5.).into(), f.time + 10);
    assert!(f.state.snap_preview.is_some());
    f.state
        .pointer_button(BTN_LEFT, ButtonState::Released, f.time + 20);
    assert_eq!(f.state.managed(&w).unwrap().mode, WindowMode::Maximized);
    f.pump_until(|s| s.windows[0].window.geometry().size.w == 800);
    assert_eq!(w.geometry().size.h, 600 - HEIGHT);
    f.state.set_maximized(&w, false);
    f.pump_until(|s| s.windows[0].window.geometry().size.w == 360);
    // The maximize transition preserves the original floating size.
    assert_eq!(w.geometry().size.h, 200);
}

#[test]
fn spatial_focus_skips_minimized_and_other_workspaces_without_wrapping() {
    use crate::layout::Direction;
    let mut f = Fixture::new(false);
    let left = f.window();
    let right = f.add_window();
    let hidden = f.add_window();
    for (window, x) in [(&left, 10), (&right, 410), (&hidden, 390)] {
        let location = (x, 120).into();
        f.state.space.map_element(window.clone(), location, false);
        f.state.managed_mut(window).unwrap().location = location;
    }
    f.state.minimize_window(&hidden);
    f.state.focus_window(&left);
    f.state.focus_direction(Direction::Right);
    assert_eq!(f.state.focused.as_ref(), Some(&right));
    assert!(f.state.managed(&hidden).unwrap().minimized);
    assert_eq!(f.state.space.elements().last(), Some(&right));
    f.state.focus_direction(Direction::Right);
    assert_eq!(f.state.focused.as_ref(), Some(&right));
    f.state.focus_direction(Direction::Left);
    assert_eq!(f.state.focused.as_ref(), Some(&left));
    f.state.managed_mut(&right).unwrap().workspace = 1;
    f.state.space.unmap_elem(&right);
    f.state.focus_direction(Direction::Right);
    assert_eq!(f.state.focused.as_ref(), Some(&left));
    assert_eq!(f.state.managed(&right).unwrap().workspace, 1);
}

#[test]
fn physical_keyboard_shortcut_routes_direction_without_changing_window_mode() {
    use smithay::backend::input::KeyState;
    let mut f = Fixture::new(false);
    let left = f.window();
    let right = f.add_window();
    for (window, x) in [(&left, 10), (&right, 410)] {
        let location = (x, 120).into();
        f.state.space.map_element(window.clone(), location, false);
        f.state.managed_mut(window).unwrap().location = location;
    }
    f.state.focus_window(&left);
    // evdev codes plus XKB offset: left Meta, left Alt, Right, Left.
    for code in [133u32, 64, 114] {
        f.state.keyboard_key(code.into(), KeyState::Pressed, f.time);
    }
    assert_eq!(f.state.focused.as_ref(), Some(&right));
    f.state
        .keyboard_key(114u32.into(), KeyState::Released, f.time + 1);
    f.state
        .keyboard_key(113u32.into(), KeyState::Pressed, f.time + 2);
    assert_eq!(f.state.focused.as_ref(), Some(&left));
    for code in [113u32, 64, 133] {
        f.state
            .keyboard_key(code.into(), KeyState::Released, f.time + 3);
    }
    assert_eq!(f.state.managed(&left).unwrap().mode, WindowMode::Normal);
    assert_eq!(f.state.managed(&right).unwrap().mode, WindowMode::Normal);
}

#[test]
fn committed_fixed_client_size_survives_external_resize() {
    let mut f = Fixture::with_limits(false, (360, 200), (360, 200));
    let w = f.window();
    let limits = f.state.window_size_limits(&w);
    assert_eq!(limits.min, (360, 200).into());
    assert_eq!(limits.max, (360, 200).into());
    let loc = f.state.space.element_location(&w).unwrap();
    let edge: Point<f64, Logical> = (loc.x as f64 - 2., loc.y as f64 - HEIGHT as f64 - 2.).into();
    f.state.pointer_motion(edge, f.time);
    f.state
        .pointer_button(BTN_LEFT, ButtonState::Pressed, f.time);
    assert!(f.state.resizing.is_some());
    f.state
        .pointer_motion(edge + Point::from((-200., -150.)), f.time + 10);
    f.state
        .pointer_button(BTN_LEFT, ButtonState::Released, f.time + 20);
    assert_eq!(f.state.space.element_location(&w), Some(loc));
    assert_eq!(w.geometry().size, (360, 200).into());
}

#[test]
fn directional_focus_works_while_input_method_owns_keyboard_grab() {
    use smithay::{backend::input::KeyState, wayland::input_method::InputMethodKeyboardGrab};
    let mut f = Fixture::new(false);
    let left = f.window();
    let right = f.add_window();
    for (window, x) in [(&left, 10), (&right, 410)] {
        let location = (x, 120).into();
        f.state.space.map_element(window.clone(), location, false);
        f.state.managed_mut(window).unwrap().location = location;
    }
    f.state.focus_window(&left);
    for key in [133u32, 64] {
        f.state.keyboard_key(key.into(), KeyState::Pressed, f.time);
    }
    let keyboard = f.state.seat.get_keyboard().unwrap();
    keyboard.set_grab(
        &mut f.state,
        InputMethodKeyboardGrab::default(),
        crate::input::next_serial(),
    );
    assert!(keyboard.is_grabbed());
    // The arrow is intercepted before IM forwarding. The dummy grab needs no
    // input-method protocol resource because it must never receive this key.
    f.state
        .keyboard_key(114u32.into(), KeyState::Pressed, f.time + 1);
    assert_eq!(f.state.focused.as_ref(), Some(&right));
    keyboard.unset_grab(&mut f.state);
    for key in [114u32, 64, 133] {
        f.state
            .keyboard_key(key.into(), KeyState::Released, f.time + 2);
    }
}

#[test]
fn resize_cursor_survives_pointer_leave_and_delayed_client_updates() {
    use smithay::{input::pointer::CursorImageStatus, input::SeatHandler};
    let mut f = Fixture::new(false);
    let w = f.window();
    let loc = f.state.space.element_location(&w).unwrap();
    let point = (
        loc.x as f64 + w.geometry().size.w as f64 + 2.,
        loc.y as f64 + 80.,
    )
        .into();
    // Start over the client so entering compositor chrome emits a leave/default.
    f.state
        .pointer_motion((loc.x as f64 + 30., loc.y as f64 + 30.).into(), f.time);
    f.state.pointer_motion(point, f.time + 1);
    assert!(matches!(
        f.state.cursor_status,
        CursorImageStatus::Named(CursorIcon::EwResize)
    ));
    f.state
        .pointer_button(BTN_LEFT, ButtonState::Pressed, f.time + 2);
    let seat = f.state.seat.clone();
    f.state
        .cursor_image(&seat, CursorImageStatus::default_named());
    assert!(matches!(
        f.state.cursor_status,
        CursorImageStatus::Named(CursorIcon::EwResize)
    ));
    f.state
        .pointer_button(BTN_LEFT, ButtonState::Released, f.time + 3);
}

#[path = "popup_tests.rs"]
mod popup_tests;

#[path = "legacy_decoration_tests.rs"]
mod legacy_decoration_tests;
