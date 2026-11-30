//! Yimi compositor — Smithay stacking slice (reference: Umbriel stacking).
//!
//! Run nested inside an existing Wayland session:
//!
//! ```text
//! cargo run -p yimi-compositor -- --command '/Applications/Files.mapp/bin/files'
//! ```
//!
//! M1 adds layer-shell, a focus stack, four workspaces, maximize/restore and
//! minimize. Placement follows Umbriel stacking: centered floating windows
//! that shift diagonally only when they would completely cover a visible
//! window. Interactive resize is implemented via xdg-shell resize requests.
//! It still has no SSD, XWayland or input methods; those are the next slices.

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
        renderer::{gles::GlesRenderer, ImportDma, ImportMemWl},
        winit,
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

use state::{BackendData, ClientState, State, WinitData};

struct Options {
    socket: Option<String>,
    ipc_socket: Option<String>,
    commands: Vec<String>,
    width: f64,
    height: f64,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            socket: None,
            ipc_socket: None,
            commands: Vec::new(),
            width: 1280.0,
            height: 800.0,
        }
    }
}

fn usage() -> &'static str {
    "yimi-compositor — Smithay M1 nested compositor

USAGE:
    yimi-compositor [OPTIONS]

OPTIONS:
    --socket <NAME>     Wayland socket name, or an absolute socket path.
                        Default: auto, e.g. wayland-3 under $XDG_RUNTIME_DIR
    --ipc-socket <PATH> Shell IPC socket. Default: $XDG_RUNTIME_DIR/yimi-compositor.sock
    --command <CMD>     Run CMD with WAYLAND_DISPLAY pointing at this compositor.
                        May be repeated. CMD is executed via `sh -c`.
    --width <PX>        Nested window width (default: 1280)
    --height <PX>       Nested window height (default: 800)
    -h, --help          Show this help
    -V, --version       Show the version

SHORTCUTS:
    Alt+F4 / Super+Q    Close the focused window
    Super+F             Toggle fullscreen
    Super+Up            Toggle maximize
    Super+Down          Restore / minimize
    Super+Ctrl+Arrows   Snap to half screen
    Super+Ctrl+1..4     Snap to quarter screen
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

    let attributes = WindowAttributes::default()
        .with_title("Yimi Compositor (Smithay M1)")
        .with_inner_size(LogicalSize::new(options.width, options.height));
    let (mut backend, mut winit) = winit::init_from_attributes::<GlesRenderer>(attributes)?;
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
    let dmabuf_formats = backend.renderer().dmabuf_formats();

    let mut event_loop = EventLoop::try_new()?;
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

    let backend_data = BackendData::Winit(WinitData {
        backend,
        damage_tracker: smithay::backend::renderer::damage::OutputDamageTracker::from_output(
            &output,
        ),
    });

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

    println!("WAYLAND_DISPLAY={socket_name}");
    println!("YIMI_COMPOSITOR_SOCKET={}", ipc_path.display());
    println!(
        "Yimi compositor ready; nested window {}x{}",
        output_size.w, output_size.h
    );
    tracing::info!(socket = %state.socket_name, ?output_size, "compositor ready");

    let mut children = spawn_commands(&options.commands, &socket_name);
    let mut frame_count: u64 = 0;

    while state.running {
        let status = winit.dispatch_new_events(|event| state.handle_winit_event(event));
        if matches!(status, PumpStatus::Exit(_)) || !state.running {
            break;
        }

        if state.redraw_needed {
            state.redraw_needed = false;
            match render::render(&mut state) {
                Ok(true) => frame_count = frame_count.wrapping_add(1),
                Ok(false) => {}
                Err(err) => {
                    tracing::error!(?err, "render failed");
                    break;
                }
            }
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

    tracing::info!(frame_count, "compositor shutting down");
    for child in &mut children {
        let _ = child.kill();
        let _ = child.wait();
    }
    Ok(())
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

fn spawn_commands(commands: &[String], socket_name: &str) -> Vec<Child> {
    let mut children = Vec::new();
    for command in commands {
        let result = Command::new("sh")
            .arg("-c")
            .arg(command)
            .env("WAYLAND_DISPLAY", socket_name)
            .env("GDK_BACKEND", "wayland")
            .env("QT_QPA_PLATFORM", "wayland")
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
