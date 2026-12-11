//! Real wl_data_device source/target clients. File URI payloads travel through
//! the protocol FD; the compositor does not read or reinterpret file paths.
use super::*;
use smithay::wayland::seat::WaylandFocus;
use std::{
    io::{Read, Write},
    sync::{atomic::AtomicBool, Mutex},
};
use wayland_client::protocol::{
    wl_data_device, wl_data_device_manager, wl_data_offer, wl_data_source, wl_pointer, wl_seat,
};

pub const PAYLOAD: &[u8] = b"file:///tmp/Yimi%20drag.txt\r\nfile:///tmp/%E4%B8%AD%E6%96%87.txt\r\n";
#[derive(Default)]
pub struct DragReport {
    pub activation: Arc<activation_tests::ActivationReport>,
    pub start: AtomicBool,
    pub cursor_offset_probe: AtomicBool,
    pub without_icon: AtomicBool,
    pub reject: AtomicBool,
    pub started: AtomicBool,
    pub entered: AtomicBool,
    pub dropped: AtomicBool,
    pub cancelled: AtomicBool,
    pub finished: AtomicBool,
    pub bytes: Mutex<Vec<u8>>,
    pub icon_frames: AtomicU32,
}

pub struct DragClient {
    pub manager: Option<wl_data_device_manager::WlDataDeviceManager>,
    pub(super) seat: Option<wl_seat::WlSeat>,
    device: Option<wl_data_device::WlDataDevice>,
    pointer: Option<wl_pointer::WlPointer>,
    offer: Option<wl_data_offer::WlDataOffer>,
    source: Option<wl_data_source::WlDataSource>,
    icon: Option<wl_surface::WlSurface>,
    report: Arc<DragReport>,
}
impl DragClient {
    pub fn new(report: Arc<DragReport>) -> Self {
        Self {
            manager: None,
            seat: None,
            device: None,
            pointer: None,
            offer: None,
            source: None,
            icon: None,
            report,
        }
    }
    pub fn bind_seat(&mut self, seat: wl_seat::WlSeat, qh: &QueueHandle<Probe>) {
        self.pointer = Some(seat.get_pointer(qh, ()));
        self.seat = Some(seat);
    }
    pub fn create_device(&mut self, qh: &QueueHandle<Probe>) {
        self.device = Some(self.manager.as_ref().unwrap().get_data_device(
            self.seat.as_ref().unwrap(),
            qh,
            (),
        ));
    }
}
impl Dispatch<wl_pointer::WlPointer, ()> for Probe {
    fn event(
        s: &mut Self,
        _: &wl_pointer::WlPointer,
        event: wl_pointer::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_pointer::Event::Enter { serial, .. } = event {
            if s.drag
                .report
                .cursor_offset_probe
                .swap(false, Ordering::SeqCst)
            {
                let cursor = s.compositor.as_ref().unwrap().create_surface(qh, ());
                s.drag
                    .pointer
                    .as_ref()
                    .unwrap()
                    .set_cursor(serial, Some(&cursor), 16, 15);
                let buffer = s.pool.as_ref().unwrap().create_buffer(
                    0,
                    32,
                    32,
                    128,
                    wl_shm::Format::Argb8888,
                    qh,
                    (),
                );
                cursor.attach(Some(&buffer), 12, 11);
                cursor.commit();
            }
        }
        activation_tests::pointer_event(s, &event, qh);
        if let wl_pointer::Event::Button {
            serial,
            state: wayland_client::WEnum::Value(wl_pointer::ButtonState::Pressed),
            ..
        } = event
        {
            if s.drag.report.start.swap(false, Ordering::SeqCst) {
                let source = s.drag.manager.as_ref().unwrap().create_data_source(qh, ());
                source.offer("text/uri-list".into());
                source.set_actions(wl_data_device_manager::DndAction::Copy);
                let icon = s.compositor.as_ref().unwrap().create_surface(qh, ());
                s.drag.device.as_ref().unwrap().start_drag(
                    Some(&source),
                    s.surface.as_ref().unwrap(),
                    if s.drag.report.without_icon.load(Ordering::SeqCst) {
                        None
                    } else {
                        Some(&icon)
                    },
                    serial,
                );
                use std::os::unix::fs::FileExt;
                let pixels: Vec<u8> = [32, 220, 40, 255].repeat(32 * 24);
                s.file
                    .as_ref()
                    .unwrap()
                    .write_all_at(&pixels, 4 * 1024 * 1024)
                    .unwrap();
                let buffer = s.pool.as_ref().unwrap().create_buffer(
                    4 * 1024 * 1024,
                    32,
                    24,
                    32 * 4,
                    wl_shm::Format::Argb8888,
                    qh,
                    (),
                );
                // Legacy attach delta exercises icon offset accumulation.
                icon.attach(Some(&buffer), -8, -12);
                icon.damage(0, 0, 32, 24);
                icon.frame(qh, ());
                icon.commit();
                s.drag.icon = Some(icon);
                s.drag.source = Some(source);
                s.drag.report.started.store(true, Ordering::SeqCst);
            }
        }
    }
}
impl Dispatch<wl_data_device::WlDataDevice, ()> for Probe {
    fn event(
        s: &mut Self,
        _: &wl_data_device::WlDataDevice,
        event: wl_data_device::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_data_device::Event::Enter {
                serial,
                id: Some(offer),
                ..
            } => {
                s.drag.report.entered.store(true, Ordering::SeqCst);
                if s.drag.report.reject.load(Ordering::SeqCst) {
                    offer.accept(serial, None);
                } else {
                    offer.accept(serial, Some("text/uri-list".into()));
                    offer.set_actions(
                        wl_data_device_manager::DndAction::Copy,
                        wl_data_device_manager::DndAction::Copy,
                    );
                }
                s.drag.offer = Some(offer);
            }
            wl_data_device::Event::Drop => {
                s.drag.report.dropped.store(true, Ordering::SeqCst);
                let offer = s.drag.offer.as_ref().unwrap();
                let (reader, writer) = UnixStream::pair().unwrap();
                offer.receive("text/uri-list".into(), writer.as_fd());
                drop(writer);
                let report = s.drag.report.clone();
                thread::spawn(move || {
                    reader
                        .set_read_timeout(Some(Duration::from_secs(2)))
                        .unwrap();
                    let mut bytes = Vec::new();
                    let _ = (&reader).read_to_end(&mut bytes);
                    *report.bytes.lock().unwrap() = bytes;
                });
                offer.finish();
            }
            _ => {}
        }
    }
    wayland_client::event_created_child!(Probe, wl_data_device::WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (wl_data_offer::WlDataOffer, ())
    ]);
}
impl Dispatch<wl_data_source::WlDataSource, ()> for Probe {
    fn event(
        s: &mut Self,
        _: &wl_data_source::WlDataSource,
        event: wl_data_source::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_data_source::Event::Send { mime_type, fd } => {
                assert_eq!(mime_type, "text/uri-list");
                File::from(fd).write_all(PAYLOAD).unwrap();
            }
            wl_data_source::Event::Cancelled => {
                s.drag.report.cancelled.store(true, Ordering::SeqCst);
            }
            wl_data_source::Event::DndFinished => {
                s.drag.report.finished.store(true, Ordering::SeqCst);
            }
            _ => {}
        }
    }
}
impl Dispatch<wayland_client::protocol::wl_callback::WlCallback, ()> for Probe {
    fn event(
        s: &mut Self,
        _: &wayland_client::protocol::wl_callback::WlCallback,
        _: wayland_client::protocol::wl_callback::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        s.drag.report.icon_frames.fetch_add(1, Ordering::SeqCst);
        // A new bufferless commit with another offset must accumulate once.
        if let Some(icon) = s.drag.icon.as_ref() {
            icon.attach(None, 2, 3);
            icon.commit();
        }
    }
}

wayland_client::delegate_noop!(Probe: ignore wl_seat::WlSeat);
wayland_client::delegate_noop!(Probe: ignore wl_data_device_manager::WlDataDeviceManager);
wayland_client::delegate_noop!(Probe: ignore wl_data_offer::WlDataOffer);

fn start_drag(f: &mut Fixture) -> (Window, Window, Point<f64, Logical>) {
    let source = f.window();
    let target = f.add_window();
    for (window, x) in [(&source, 20), (&target, 420)] {
        let location = (x, 120).into();
        f.state.space.map_element(window.clone(), location, false);
        f.state.managed_mut(window).unwrap().location = location;
    }
    f.drag_reports[0].start.store(true, Ordering::SeqCst);
    f.state.focus_window(&source);
    f.state.pointer_motion((100., 200.).into(), f.time);
    f.state
        .pointer_button(BTN_LEFT, ButtonState::Pressed, f.time);
    f.pump_until(|s| s.dnd_active);
    assert_eq!(f.state.focused.as_ref(), Some(&source));
    assert!(f.state.press.is_none());
    if !f.drag_reports[0].without_icon.load(Ordering::SeqCst) {
        // Wait for the icon buffer commit as well as start_drag itself.
        f.pump_until(|s| s.dnd_icon_offset == Point::from((-8, -12)));
    }
    (source, target, (500., 200.).into())
}

#[test]
fn file_uri_drag_transfers_between_clients_and_cleans_up_icon() {
    let mut f = Fixture::new(false);
    let (source, target, point) = start_drag(&mut f);
    let receiver = f.drag_reports[1].clone();
    f.state.pointer_motion(point, f.time + 10);
    f.pump_until(|_| receiver.entered.load(Ordering::SeqCst));
    // Process accept/set_actions before release, as a real client round trip.
    f.state
        .pointer_motion(point + Point::from((1., 0.)), f.time + 15);
    f.pump_until(|_| receiver.entered.load(Ordering::SeqCst));
    f.state
        .pointer_button(BTN_LEFT, ButtonState::Released, f.time + 20);
    assert!(f.state.dnd_icon.is_none());
    assert_eq!(f.state.dnd_icon_offset, (0, 0).into());
    f.pump_until(|_| receiver.bytes.lock().unwrap().as_slice() == PAYLOAD);
    let sender = f.drag_reports[0].clone();
    f.pump_until(|_| sender.finished.load(Ordering::SeqCst));
    assert!(receiver.dropped.load(Ordering::SeqCst));
    assert!(!sender.cancelled.load(Ordering::SeqCst));
    assert!(!f.state.seat.get_pointer().unwrap().is_grabbed());
    assert_eq!(f.state.focused.as_ref(), Some(&source));
    assert_eq!(
        f.state.surface_under(point).unwrap().0,
        *target.wl_surface().unwrap()
    );
    // A subsequent normal click must still focus the target.
    f.click(point);
    assert_eq!(f.state.focused.as_ref(), Some(&target));
}

#[test]
fn rejected_drop_cancels_without_transferring_file_data() {
    let mut f = Fixture::new(false);
    let (_, _, point) = start_drag(&mut f);
    let receiver = f.drag_reports[1].clone();
    receiver.reject.store(true, Ordering::SeqCst);
    f.state.pointer_motion(point, f.time + 10);
    f.pump_until(|_| receiver.entered.load(Ordering::SeqCst));
    f.state
        .pointer_button(BTN_LEFT, ButtonState::Released, f.time + 20);
    let sender = f.drag_reports[0].clone();
    f.pump_until(|_| sender.cancelled.load(Ordering::SeqCst));
    assert!(f.state.dnd_icon.is_none());
    assert!(!receiver.dropped.load(Ordering::SeqCst));
    assert!(receiver.bytes.lock().unwrap().is_empty());
    assert!(!f.state.seat.get_pointer().unwrap().is_grabbed());
}

#[test]
fn dropping_on_empty_desktop_cancels_and_restores_normal_input() {
    let mut f = Fixture::new(false);
    let _ = start_drag(&mut f);
    f.state.pointer_motion((790., 590.).into(), f.time + 10);
    f.state
        .pointer_button(BTN_LEFT, ButtonState::Released, f.time + 20);
    let sender = f.drag_reports[0].clone();
    f.pump_until(|_| sender.cancelled.load(Ordering::SeqCst));
    assert!(f.state.dnd_icon.is_none());
    assert!(!f.state.seat.get_pointer().unwrap().is_grabbed());
    f.click((100., 200.).into());
    assert_eq!(f.state.focused.as_ref(), Some(&f.window()));
}

#[test]
fn drag_icon_receives_frames_and_accumulates_each_commit_offset_once() {
    let mut f = Fixture::new(false);
    let _ = start_drag(&mut f);
    let sender = f.drag_reports[0].clone();
    crate::render::send_frame_callbacks(
        &f.state.space,
        &f.state.output,
        f.state.start_time,
        &f.state.ime_popups,
        f.state.dnd_icon.as_ref(),
    );
    f.pump_until(|s| s.dnd_icon_offset == Point::from((-6, -9)));
    assert_eq!(sender.icon_frames.load(Ordering::SeqCst), 1);
    f.state.pointer_motion((200., 220.).into(), f.time + 10);
    assert_eq!(f.state.dnd_icon_offset, (-6, -9).into());
    f.state
        .pointer_button(BTN_LEFT, ButtonState::Released, f.time + 20);
    assert!(f.state.dnd_icon.is_none());
}

#[test]
fn source_disconnect_during_drag_cleans_up_on_next_input() {
    let mut f = Fixture::new(false);
    let (source, target, point) = start_drag(&mut f);
    f.sockets[0].shutdown(std::net::Shutdown::Both).unwrap();
    f.pump_until(|s| s.managed(&source).is_none());
    // Smithay discards a grab whose origin died before dispatching new input.
    f.state.pointer_motion(point, f.time + 10);
    assert!(f.state.dnd_icon.is_none());
    f.state
        .pointer_button(BTN_LEFT, ButtonState::Released, f.time + 20);
    assert!(!f.state.seat.get_pointer().unwrap().is_grabbed());
    f.click(point);
    assert_eq!(f.state.focused.as_ref(), Some(&target));
}

#[test]
fn target_disconnect_during_drag_does_not_leave_input_grabbed() {
    let mut f = Fixture::new(false);
    let (_, target, point) = start_drag(&mut f);
    let receiver = f.drag_reports[1].clone();
    f.state.pointer_motion(point, f.time + 10);
    f.pump_until(|_| receiver.entered.load(Ordering::SeqCst));
    f.sockets[1].shutdown(std::net::Shutdown::Both).unwrap();
    f.pump_until(|s| s.managed(&target).is_none());
    f.state.pointer_motion(point, f.time + 15);
    f.state
        .pointer_button(BTN_LEFT, ButtonState::Released, f.time + 20);
    let sender = f.drag_reports[0].clone();
    f.pump_until(|_| sender.cancelled.load(Ordering::SeqCst));
    assert!(f.state.dnd_icon.is_none());
    assert!(!f.state.seat.get_pointer().unwrap().is_grabbed());
}

/// Optional real GLES check, without a desktop window, seat or DRM modeset.
/// EGL device availability varies across build machines, so run explicitly.
#[test]
#[ignore = "requires an EGL device; run with --ignored drag_icon_gles"]
fn drag_icon_gles_renders_at_pointer_offset() {
    use smithay::backend::{
        egl::{EGLContext, EGLDevice, EGLDisplay},
        renderer::{
            damage::OutputDamageTracker,
            gles::{GlesRenderer, GlesTexture},
            Bind, Color32F, ExportMem, Offscreen, TextureMapping,
        },
    };
    let device = EGLDevice::enumerate().unwrap().next().expect("EGL device");
    // SAFETY: the EGL device/display/context remain alive for the renderer's
    // entire lifetime, all GLES operations stay on this test thread.
    let display = unsafe { EGLDisplay::new(device).unwrap() };
    let context = EGLContext::new(&display).unwrap();
    let mut renderer = unsafe { GlesRenderer::new(context).unwrap() };
    let mut f = Fixture::new(false);
    let _ = start_drag(&mut f);
    let elements = crate::render::dnd_elements(
        &mut renderer,
        &f.state.output,
        f.state.dnd_icon.as_ref(),
        f.state.cursor_location,
        f.state.dnd_icon_offset,
    );
    assert!(!elements.is_empty());
    let mut texture: GlesTexture = renderer
        .create_buffer(drm_fourcc::DrmFourcc::Argb8888, (800, 600).into())
        .unwrap();
    let mut framebuffer = renderer.bind(&mut texture).unwrap();
    let mut tracker = OutputDamageTracker::new((800, 600), 1., Transform::Flipped180);
    tracker
        .render_output(
            &mut renderer,
            &mut framebuffer,
            0,
            &elements,
            Color32F::new(0., 0., 0., 1.),
        )
        .unwrap();
    let mapping = renderer
        .copy_framebuffer(
            &framebuffer,
            Rectangle::from_size((800, 600).into()),
            drm_fourcc::DrmFourcc::Argb8888,
        )
        .unwrap();
    let bytes = renderer.map_texture(&mapping).unwrap();
    let mut pixels = bytes.to_vec();
    if mapping.flipped() {
        for (dst, src) in pixels
            .chunks_exact_mut(800 * 4)
            .zip(bytes.chunks_exact(800 * 4).rev())
        {
            dst.copy_from_slice(src);
        }
    }
    let pixel = |x: usize, y: usize| &pixels[(y * 800 + x) * 4..(y * 800 + x) * 4 + 4];
    // Source pointer is (100,200), icon offset (-8,-12), buffer 32x24.
    assert_eq!(pixel(93, 189), &[32, 220, 40, 255]);
    assert_eq!(pixel(122, 210), &[32, 220, 40, 255]);
    assert_eq!(pixel(91, 188), &[0, 0, 0, 255]);
    assert_eq!(pixel(124, 212), &[0, 0, 0, 255]);
    if let Ok(path) = std::env::var("YIMI_DND_PREVIEW") {
        let surface =
            cairo::ImageSurface::create_for_data(pixels, cairo::Format::ARgb32, 800, 600, 3200)
                .unwrap();
        surface
            .write_to_png(&mut File::create(path).unwrap())
            .unwrap();
    }
}

#[test]
fn iconless_drag_can_transfer_and_does_not_change_keyboard_focus() {
    let mut f = Fixture::new(false);
    f.drag_reports[0].without_icon.store(true, Ordering::SeqCst);
    let (source, _, point) = start_drag(&mut f);
    assert!(f.state.dnd_icon.is_none());
    f.state.focus_direction(crate::layout::Direction::Right);
    assert_eq!(f.state.focused.as_ref(), Some(&source));
    let receiver = f.drag_reports[1].clone();
    f.state.pointer_motion(point, f.time + 10);
    f.pump_until(|_| receiver.entered.load(Ordering::SeqCst));
    f.state
        .pointer_button(BTN_LEFT, ButtonState::Released, f.time + 20);
    f.pump_until(|_| receiver.bytes.lock().unwrap().as_slice() == PAYLOAD);
    assert!(!f.state.dnd_active);
    assert_eq!(f.state.focused.as_ref(), Some(&source));
}

#[test]
fn gtk_cursor_reuse_applies_buffer_offset_to_hotspot_once() {
    use smithay::{
        input::pointer::{CursorImageStatus, CursorImageSurfaceData},
        wayland::compositor::with_states,
    };
    let mut f = Fixture::new(false);
    let w = f.window();
    let loc = f.state.space.element_location(&w).unwrap();
    f.drag_reports[0]
        .cursor_offset_probe
        .store(true, Ordering::SeqCst);
    f.state
        .pointer_motion((loc.x as f64 + 30., loc.y as f64 + 30.).into(), f.time);
    let hotspot = |s: &State| match &s.cursor_status {
        CursorImageStatus::Surface(surface) => with_states(surface, |states| {
            states
                .data_map
                .get::<CursorImageSurfaceData>()
                .map(|data| data.lock().unwrap().hotspot)
        }),
        _ => None,
    };
    f.pump_until(|s| hotspot(s) == Some((4, 4).into()));
    let surface = match &f.state.cursor_status {
        CursorImageStatus::Surface(surface) => surface.clone(),
        _ => unreachable!(),
    };
    // A second commit with no new offset must not apply the delta twice.
    smithay::wayland::compositor::CompositorHandler::commit(&mut f.state, &surface);
    assert_eq!(hotspot(&f.state), Some((4, 4).into()));
}
