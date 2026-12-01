//! Yimi compositor — Smithay stacking slice (reference: Umbriel stacking).
//!
//! Run nested inside an existing Wayland session:
//!
//! ```text
//! cargo run -p yimi-compositor -- --command '/Applications/Files.mapp/bin/files'
//! ```
//!
//! Two backends share all protocol/layout/IPC state:
//!
//! - the default nested winit backend, for development inside niri/Plasma;
//! - `--drm`, which takes over DRM/KMS on the current TTY through libseat and
//!   feeds libinput through the same input path.
//!
//! Placement follows Umbriel stacking: centered floating windows that shift
//! diagonally only when they would completely cover a visible window.
//! Interactive resize is implemented via xdg-shell resize requests. The DRM
//! backend still needs a real TTY acceptance run; SSD, XWayland and input
//! methods are later slices.

mod cursor;
mod drm;
mod input;
mod ipc;
mod layout;
mod render;
mod state;
mod xdg;

use std::{
    path::{Path, PathBuf},
    process::{Child, Command},
    sync::Arc,
    time::Duration,
};

use smithay::{
    backend::{
        allocator::Format,
        drm::{DrmDeviceNotifier, DrmEvent},
        libinput::LibinputInputBackend,
        renderer::{gles::GlesRenderer, ImportDma, ImportMemWl},
        session::{libseat::LibSeatSessionNotifier, Event as SessionEvent},
        winit::{self, WinitEventLoop},
    },
    output::{Mode, Output, PhysicalProperties, Subpixel},
    reexports::{
        calloop::{
            channel::{channel, Event as ChannelEvent},
            generic::Generic,
            EventLoop, Interest, Mode as CalloopMode, PostAction,
        },
        wayland_server::{Display, ListeningSocket},
        winit::{dpi::LogicalSize, platform::pump_events::PumpStatus, window::WindowAttributes},
    },
    utils::Transform,
    wayland::dmabuf::DmabufState,
};

use render::RenderOutcome;
use state::{BackendData, ClientState, State, WinitData};

struct Options {
    socket: Option<String>,
    ipc_socket: Option<String>,
    commands: Vec<String>,
    width: f64,
    height: f64,
    /// Take over DRM/KMS on the current TTY instead of opening a nested window.
    drm: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            socket: None,
            ipc_socket: None,
            commands: Vec::new(),
            width: 1280.0,
            height: 800.0,
            drm: false,
        }
    }
}

/// Where the frame loop gets its events and presents frames.
enum Runtime {
    Winit(Box<WinitEventLoop>),
    Drm(Box<DrmRuntime>),
}

struct DrmRuntime {
    device_notifier: DrmDeviceNotifier,
    session_notifier: LibSeatSessionNotifier,
    libinput: LibinputInputBackend,
}

fn usage() -> &'static str {
    "yimi-compositor — Smithay stacking compositor

USAGE:
    yimi-compositor [OPTIONS]

OPTIONS:
    --drm               Take over DRM/KMS on the current TTY (libseat + libinput).
                        Without this flag a nested winit window is opened.
    --socket <NAME>     Wayland socket name, or an absolute socket path.
                        Default: auto, e.g. wayland-3 under $XDG_RUNTIME_DIR
    --ipc-socket <PATH> Shell IPC socket. Default: $XDG_RUNTIME_DIR/yimi-compositor.sock
    --command <CMD>     Run CMD with WAYLAND_DISPLAY pointing at this compositor.
                        May be repeated. CMD is executed via `sh -c`.
    --width <PX>        Nested window width (default: 1280)
    --height <PX>       Nested window height (default: 800)
    -h, --help          Show this help
    -V, --version       Show the version

BACKENDS:
    nested (default)    Run inside an existing Wayland session.
    --drm               Real session backend; requires a TTY seat and /dev/dri.

SHORTCUTS:
    Alt+F4 / Super+Q    Close the focused window
    Super+F             Toggle fullscreen
    Super+Up            Toggle maximize
    Super+Down          Restore / minimize
    Super+Ctrl+Arrows   Snap to half screen
    Super+Ctrl+1..4     Snap to quarter screen
    Super+Shift+E       Quit the compositor (works even if yimi-shell is down)
    Super+Shift+R       Restart yimi-shell if Panel/Dock disappeared
    Super+Shift+Left/Right  Move window to previous/next workspace
    Drag a title bar    Move a floating window (client-side move request)
"
}

fn parse_options() -> Result<Options, String> {
    let mut options = Options::default();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                print!("{}", usage());
                std::process::exit(0);
            }
            "-V" | "--version" => {
                println!("yimi-compositor {}", env!("CARGO_PKG_VERSION"));
                std::process::exit(0);
            }
            "--socket" => {
                options.socket = Some(args.next().ok_or("--socket needs a value")?);
            }
            "--ipc-socket" => {
                options.ipc_socket = Some(args.next().ok_or("--ipc-socket needs a value")?);
            }
            "--command" => {
                options
                    .commands
                    .push(args.next().ok_or("--command needs a value")?);
            }
            "--width" => {
                options.width = args
                    .next()
                    .ok_or("--width needs a value")?
                    .parse()
                    .map_err(|_| "--width must be a number")?;
            }
            "--drm" => {
                options.drm = true;
            }
            "--height" => {
                options.height = args
                    .next()
                    .ok_or("--height needs a value")?
                    .parse()
                    .map_err(|_| "--height must be a number")?;
            }
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    Ok(options)
}

fn main() {
    if let Err(err) = run() {
        eprintln!("yimi-compositor: {err}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let options = parse_options()?;

    let env_filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_env_filter(env_filter)
        .with_target(false)
        .init();

    let mut event_loop: EventLoop<'static, State> = EventLoop::try_new()?;
    let display: Display<State> = Display::new()?;
    let mut display_handle = display.handle();
    let (listener, socket_name) = bind_socket(options.socket.as_deref())?;

    event_loop.handle().insert_source(
        Generic::new(listener, Interest::READ, CalloopMode::Level),
        |_, listener, state: &mut State| {
            loop {
                match listener.accept() {
                    Ok(Some(stream)) => {
                        if let Err(err) = state
                            .display_handle
                            .insert_client(stream, Arc::new(ClientState::default()))
                        {
                            tracing::warn!(?err, "failed to add Wayland client");
                        }
                    }
                    Ok(None) => break,
                    Err(err) => {
                        tracing::warn!(?err, "failed to accept Wayland client");
                        break;
                    }
                }
            }
            Ok(PostAction::Continue)
        },
    )?;

    event_loop.handle().insert_source(
        Generic::new(display, Interest::READ, CalloopMode::Level),
        |_, display, state: &mut State| {
            // Safety: the display is owned by this event source and never dropped
            // before the loop ends.
            if let Err(err) = unsafe { display.get_mut().dispatch_clients(state) } {
                tracing::error!(?err, "failed to dispatch Wayland clients");
                state.running = false;
            }
            Ok(PostAction::Continue)
        },
    )?;

    // The backend owns output + renderer state. Everything after this point
    // (protocol globals, IPC, layout) is shared by nesting and DRM sessions.
    let (output, backend_data, runtime, shm_formats, dmabuf_formats) = if options.drm {
        let backend = drm::init()?;
        let drm::DrmBackend {
            output,
            data,
            device_notifier,
            session_notifier,
            libinput,
        } = backend;
        let shm_formats = data.renderer.shm_formats().collect::<Vec<_>>();
        let dmabuf_formats = data
            .renderer
            .dmabuf_formats()
            .iter()
            .copied()
            .collect::<Vec<Format>>();
        (
            output,
            BackendData::Drm(data),
            Runtime::Drm(Box::new(DrmRuntime {
                device_notifier,
                session_notifier,
                libinput,
            })),
            shm_formats,
            dmabuf_formats,
        )
    } else {
        let attributes = WindowAttributes::default()
            .with_title("Yimi Compositor (Smithay stacking)")
            .with_inner_size(LogicalSize::new(options.width, options.height));
        let (mut backend, winit) = winit::init_from_attributes::<GlesRenderer>(attributes)?;
        let output_size = backend.window_size();

        let mode = Mode {
            size: output_size,
            refresh: 60_000,
        };
        let output = Output::new(
            "winit".to_string(),
            PhysicalProperties {
                size: (0, 0).into(),
                subpixel: Subpixel::Unknown,
                make: "Yimi".into(),
                model: "Winit".into(),
            },
        );
        output.change_current_state(
            Some(mode),
            Some(Transform::Flipped180),
            None,
            Some((0, 0).into()),
        );
        output.set_preferred(mode);

        let shm_formats = backend.renderer().shm_formats().collect::<Vec<_>>();
        let dmabuf_formats = backend
            .renderer()
            .dmabuf_formats()
            .iter()
            .copied()
            .collect::<Vec<Format>>();
        let damage_tracker =
            smithay::backend::renderer::damage::OutputDamageTracker::from_output(&output);

        (
            output,
            BackendData::Winit(WinitData {
                backend,
                damage_tracker,
            }),
            Runtime::Winit(Box::new(winit)),
            shm_formats,
            dmabuf_formats,
        )
    };

    let mut dmabuf_state = DmabufState::new();
    let dmabuf_global = dmabuf_state.create_global::<State>(&display_handle, dmabuf_formats);

    let ipc_path = options
        .ipc_socket
        .as_deref()
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("XDG_RUNTIME_DIR")
                .map(|dir| PathBuf::from(dir).join("yimi-compositor.sock"))
        })
        .unwrap_or_else(|| PathBuf::from(".run/yimi-compositor.sock"));
    let (ipc_sender, ipc_receiver) = channel();
    let ipc_handle = ipc::start(&ipc_path, ipc_sender)?;

    let mut state = State::new(
        display_handle.clone(),
        socket_name.clone(),
        output,
        backend_data,
        shm_formats,
        dmabuf_state,
        dmabuf_global,
        ipc_handle,
    );

    event_loop
        .handle()
        .insert_source(ipc_receiver, |event, _, state: &mut State| {
            if let ChannelEvent::Msg(request) = event {
                state.handle_ipc_request(request);
            }
        })?;

    if options.drm {
        // libinput reports relative motion; start the pointer where a user
        // expects it instead of accumulating from (0, 0).
        state.init_pointer();
    }

    println!("WAYLAND_DISPLAY={socket_name}");
    println!("YIMI_COMPOSITOR_SOCKET={}", ipc_path.display());
    let size = match &state.backend_data {
        BackendData::Drm(drm) => (i32::from(drm.mode.size().0), i32::from(drm.mode.size().1)),
        BackendData::Winit(_) => match state.output.current_mode() {
            Some(mode) => (mode.size.w, mode.size.h),
            None => (0, 0),
        },
    };
    println!("Yimi compositor ready; {}x{}", size.0, size.1);
    tracing::info!(socket = %state.socket_name, size = ?size, "compositor ready");

    let cursor_theme = state.cursor_theme.theme_name().to_string();
    let cursor_size = state.cursor_theme.size();
    let mut children = spawn_commands(&options.commands, &socket_name, &cursor_theme, cursor_size);
    let mut frame_count: u64 = 0;

    match runtime {
        Runtime::Winit(mut winit) => {
            while state.running {
                let status = winit.dispatch_new_events(|event| state.handle_winit_event(event));
                if matches!(status, PumpStatus::Exit(_)) || !state.running {
                    break;
                }

                if state.redraw_needed && !render_once(&mut state, &mut frame_count) {
                    break;
                }

                if let Err(err) = event_loop.dispatch(Some(Duration::from_millis(20)), &mut state) {
                    tracing::error!(?err, "event loop error");
                    break;
                }

                state.space.refresh();
                state.popups.cleanup();
                if let Err(err) = display_handle.flush_clients() {
                    tracing::error!(?err, "failed to flush clients");
                    break;
                }
            }
        }
        Runtime::Drm(runtime) => {
            let DrmRuntime {
                device_notifier,
                session_notifier,
                libinput,
            } = *runtime;

            event_loop.handle().insert_source(
                device_notifier,
                |event, _metadata, state: &mut State| match event {
                    DrmEvent::VBlank(crtc) => {
                        if let BackendData::Drm(drm) = &mut state.backend_data {
                            if drm.crtc == crtc && drm.frame_pending {
                                drm.frame_pending = false;
                                if let Err(err) = drm.output.frame_submitted() {
                                    tracing::warn!(?err, "failed to mark DRM frame submitted");
                                }
                            }
                        }
                    }
                    DrmEvent::Error(err) => tracing::error!(?err, "DRM device error"),
                },
            )?;

            event_loop.handle().insert_source(
                session_notifier,
                |event, _metadata, state: &mut State| {
                    let BackendData::Drm(drm) = &mut state.backend_data else {
                        return;
                    };
                    match event {
                        SessionEvent::ActivateSession => {
                            if let Err(err) = drm.manager.device_mut().activate(false) {
                                tracing::error!(?err, "failed to activate DRM device");
                            }
                            drm.output.reset_buffers();
                            drm.active = true;
                            drm.frame_pending = false;
                            state.redraw_needed = true;
                            tracing::info!("DRM session activated");
                        }
                        SessionEvent::PauseSession => {
                            drm.manager.device_mut().pause();
                            drm.active = false;
                            tracing::info!("DRM session paused");
                        }
                    }
                },
            )?;

            event_loop.handle().insert_source(
                libinput,
                |event, _metadata, state: &mut State| {
                    // Ignore input while the VT is switched away; libseat has
                    // already revoked the devices.
                    if matches!(&state.backend_data, BackendData::Drm(drm) if drm.active) {
                        state.handle_input(event);
                    }
                },
            )?;

            while state.running {
                if let Err(err) = event_loop.dispatch(Some(Duration::from_millis(16)), &mut state) {
                    tracing::error!(?err, "event loop error");
                    break;
                }

                if state.redraw_needed && !render_once(&mut state, &mut frame_count) {
                    break;
                }

                state.space.refresh();
                state.popups.cleanup();
                if let Err(err) = display_handle.flush_clients() {
                    tracing::error!(?err, "failed to flush clients");
                    break;
                }
            }
        }
    }

    tracing::info!(frame_count, "compositor shutting down");
    for child in &mut children {
        let _ = child.kill();
        let _ = child.wait();
    }
    Ok(())
}

/// Present one frame and translate the backend outcome into "keep rendering".
fn render_once(state: &mut State, frame_count: &mut u64) -> bool {
    state.redraw_needed = false;
    match render::render(state) {
        Ok(RenderOutcome::Presented) => {
            *frame_count = frame_count.wrapping_add(1);
            true
        }
        Ok(RenderOutcome::Idle) => true,
        Ok(RenderOutcome::Deferred) => {
            state.redraw_needed = true;
            true
        }
        Err(err) => {
            // A bad frame must not take down the whole session: losing the
            // compositor kills Panel/Dock and leaves no way to log out.
            tracing::error!(?err, "render failed; keeping the session alive");
            state.redraw_needed = false;
            true
        }
    }
}

/// Bind the compositor socket. `WAYLAND_DISPLAY` may be either a name under
/// `$XDG_RUNTIME_DIR` or an absolute path; absolute paths are useful when the
/// runtime directory is not writable (for example in the DSH workspace sandbox).
fn bind_socket(
    requested: Option<&str>,
) -> Result<(ListeningSocket, String), Box<dyn std::error::Error>> {
    match requested {
        Some(path) if Path::new(path).is_absolute() => {
            let path = PathBuf::from(path);
            let listener = ListeningSocket::bind_absolute(path.clone())?;
            Ok((listener, path.to_string_lossy().into_owned()))
        }
        Some(name) => {
            let listener = ListeningSocket::bind(name)?;
            Ok((listener, name.to_string()))
        }
        None => {
            for index in 1..=32 {
                let name = format!("wayland-{index}");
                match ListeningSocket::bind(&name) {
                    Ok(listener) => return Ok((listener, name)),
                    Err(smithay::reexports::wayland_server::BindError::AlreadyInUse) => continue,
                    Err(err) => return Err(Box::new(err)),
                }
            }
            Err("no free Wayland socket name in wayland-1..wayland-32".into())
        }
    }
}

fn spawn_commands(
    commands: &[String],
    socket_name: &str,
    cursor_theme: &str,
    cursor_size: u32,
) -> Vec<Child> {
    let mut children = Vec::new();
    for command in commands {
        let result = Command::new("sh")
            .arg("-c")
            .arg(command)
            .env("WAYLAND_DISPLAY", socket_name)
            .env("GDK_BACKEND", "wayland")
            .env("QT_QPA_PLATFORM", "wayland")
            // Keep toolkit clients on the same cursor theme as the compositor,
            // even when GTK/Qt settings would otherwise pick another default.
            .env("XCURSOR_THEME", cursor_theme)
            .env("XCURSOR_SIZE", cursor_size.to_string())
            .env_remove("DISPLAY")
            .spawn();
        match result {
            Ok(child) => {
                tracing::info!(command, pid = child.id(), "spawned test client");
                children.push(child);
            }
            Err(err) => tracing::warn!(command, ?err, "failed to spawn test client"),
        }
    }
    children
}
