//! Compositor state and Smithay protocol delegations.
//!
//! M1 still keeps all protocol state in one struct. Splitting it into
//! per-protocol modules is M1 work; the important part now is that the global
//! list and the handler surface are explicit and reviewable.

use std::time::Instant;

use serde_json::Value;
use yimi_compositor_ipc::{
    OutputInfo, Response, VersionInfo, WindowInfo, WorkspaceInfo, METHOD_CLOSE_WINDOW,
    METHOD_FOCUS_WINDOW, METHOD_FOCUS_WORKSPACE, METHOD_LIST_OUTPUTS, METHOD_LIST_WINDOWS,
    METHOD_LIST_WORKSPACES, METHOD_VERSION, VERSION,
};

use smithay::{
    backend::{
        allocator::dmabuf::Dmabuf,
        renderer::{
            damage::OutputDamageTracker,
            element::solid::SolidColorBuffer,
            gles::GlesRenderer,
            utils::{on_commit_buffer_handler, with_renderer_surface_state},
            Color32F, ImportDma,
        },
        winit::WinitGraphicsBackend,
    },
    desktop::{layer_map_for_output, space::Space, LayerSurface, PopupKind, PopupManager, Window},
    input::{keyboard::LedState, pointer::CursorImageStatus, Seat, SeatHandler, SeatState},
    output::Output,
    reexports::{
        wayland_protocols::xdg::{
            decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode as DecorationMode,
            shell::server::xdg_toplevel,
        },
        wayland_server::{
            backend::{ClientData, GlobalId},
            protocol::{wl_buffer, wl_surface::WlSurface},
            DisplayHandle, Resource,
        },
    },
    utils::{Logical, Point, Rectangle, Serial, Size},
    wayland::{
        buffer::BufferHandler,
        compositor::{
            get_parent, with_states, CompositorClientState, CompositorHandler, CompositorState,
            SubsurfaceCachedState,
        },
        dmabuf::{DmabufGlobal, DmabufHandler, DmabufState, ImportNotifier},
        input_method::{InputMethodHandler, InputMethodManagerState, PopupSurface},
        output::{OutputHandler, OutputManagerState},
        seat::WaylandFocus,
        selection::{
            data_device::{
                set_data_device_focus, ClientDndGrabHandler, DataDeviceHandler, DataDeviceState,
                ServerDndGrabHandler,
            },
            ext_data_control,
            primary_selection::{
                set_primary_focus, PrimarySelectionHandler, PrimarySelectionState,
            },
            wlr_data_control, SelectionHandler,
        },
        shell::{
            wlr_layer::{
                KeyboardInteractivity, Layer, LayerSurface as WlrLayerSurface, LayerSurfaceData,
                WlrLayerShellHandler, WlrLayerShellState,
            },
            xdg::{
                decoration::{XdgDecorationHandler, XdgDecorationState},
                ToplevelSurface, XdgShellState, XdgToplevelSurfaceData,
            },
        },
        shm::{ShmHandler, ShmState},
        text_input::TextInputManagerState,
        viewporter::ViewporterState,
        virtual_keyboard::VirtualKeyboardManagerState,
    },
};

use crate::layout;

/// Default cascade distance between windows, in logical pixels.
pub const CASCADE_STEP: i32 = 32;

/// Number of static workspaces in M1.
pub const WORKSPACE_COUNT: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowMode {
    Normal,
    Maximized,
    Fullscreen,
}

/// Fullscreen state is separate from the normal/maximized restore target.
#[derive(Clone)]
pub struct FullscreenRestore {
    mode: WindowMode,
    location: Point<i32, Logical>,
    size: Option<Size<i32, Logical>>,
}

/// Toplevel state independent of its current visibility in Space.
#[derive(Clone)]
pub struct ManagedWindow {
    pub id: u64,
    pub window: Window,
    pub title: String,
    pub app_id: String,
    pub workspace: usize,
    pub location: Point<i32, Logical>,
    pub mode: WindowMode,
    pub minimized: bool,
    pub restore_location: Option<Point<i32, Logical>>,
    pub restore_size: Option<Size<i32, Logical>>,
    pub fullscreen_restore: Option<FullscreenRestore>,
}

/// State captured on a pointer press so xdg-shell `move` requests can start a
/// drag without relying on an explicit Smithay pointer grab.
#[derive(Debug, Clone)]
pub struct PressState {
    pub serial: Serial,
    pub location: Point<f64, Logical>,
    pub button: u32,
    pub window: Option<Window>,
}

/// A title-bar/window drag currently in progress.
#[derive(Debug, Clone)]
pub struct MoveState {
    pub window: Window,
    pub start_pointer: Point<f64, Logical>,
    pub initial_location: Point<i32, Logical>,
    pub button: u32,
    /// True when the compositor consumed the button (Super+drag); the client
    /// never saw the press, so the release must not be forwarded either.
    pub compositor_owned: bool,
}

/// A compositor-owned interactive resize.
#[derive(Debug, Clone)]
pub struct ResizeState {
    pub window: Window,
    pub start_pointer: Point<f64, Logical>,
    pub initial: Rectangle<i32, Logical>,
    pub edges: xdg_toplevel::ResizeEdge,
    pub button: u32,
    pub compositor_owned: bool,
}

/// Semi-transparent drop-zone preview drawn above windows while dragging.
pub struct SnapPreview {
    pub buffer: SolidColorBuffer,
    pub location: Point<i32, Logical>,
}

pub struct WinitData {
    pub backend: WinitGraphicsBackend<GlesRenderer>,
    pub damage_tracker: OutputDamageTracker,
}

/// Output backend. Protocol/window state never matches on the variant except
/// for the two backend-specific operations: presenting a frame and importing a
/// dmabuf. That is what keeps the layout and IPC code backend agnostic.
pub enum BackendData {
    Winit(WinitData),
    Drm(crate::drm::DrmData),
    #[cfg(test)]
    HeadlessTest,
}

#[derive(Default)]
pub struct ClientState {
    pub compositor_state: CompositorClientState,
}

impl ClientData for ClientState {}

pub struct State {
    pub display_handle: DisplayHandle,
    pub socket_name: String,
    pub running: bool,

    pub space: Space<Window>,
    pub popups: PopupManager,
    pub output: Output,
    pub backend_data: BackendData,
    pub dmabuf_state: DmabufState,
    pub _dmabuf_global: DmabufGlobal,

    pub compositor_state: CompositorState,
    pub data_device_state: DataDeviceState,
    pub primary_selection_state: PrimarySelectionState,
    pub wlr_data_control_state: wlr_data_control::DataControlState,
    pub ext_data_control_state: ext_data_control::DataControlState,
    pub keyboard_devices: Vec<smithay::reexports::input::Device>,
    pub keyboard_leds: LedState,
    pub shm_state: ShmState,
    pub seat_state: SeatState<Self>,
    pub seat: Seat<Self>,
    pub xdg_shell_state: XdgShellState,
    pub activation_state: smithay::wayland::xdg_activation::XdgActivationState,
    pub activation_inputs: std::collections::VecDeque<crate::activation::ActivationInput>,
    pub last_user_input: Option<Instant>,
    pub layer_shell_state: WlrLayerShellState,
    pub _xdg_decoration_state: XdgDecorationState,
    pub kde_decoration_state: smithay::wayland::shell::kde::decoration::KdeDecorationState,
    pub _viewporter_state: ViewporterState,
    pub _output_manager_state: OutputManagerState,
    pub _output_global: GlobalId,
    pub _text_input_manager_state: TextInputManagerState,
    pub _input_method_manager_state: InputMethodManagerState,
    pub _virtual_keyboard_manager_state: VirtualKeyboardManagerState,
    /// Input method candidate/预编辑 popup surfaces, rendered above windows.
    pub ime_popups: Vec<PopupSurface>,
    /// Client-owned drag icon is not a managed window and never receives input.
    pub dnd_icon: Option<WlSurface>,
    pub dnd_active: bool,
    pub dnd_icon_offset: Point<i32, Logical>,

    pub focused: Option<Window>,
    pub header_cache: crate::decoration::HeaderCache,
    pub decoration_hover: Option<(u64, crate::decoration::Hit)>,
    pub decoration_press: Option<(u64, crate::decoration::Hit)>,
    pub last_title_click: Option<(u64, u32, Point<f64, Logical>)>,
    /// External focus rings are opt-in until client geometry is validated
    /// across GTK/Qt/Electron; CSD activation and Dock focus dots stay active.
    pub focus_border_enabled: bool,
    pub focused_layer: Option<LayerSurface>,
    /// Cursor requested by the focused client. Named cursors use the built-in
    /// arrow; surface cursors are rendered directly (DRM backend only).
    pub cursor_status: CursorImageStatus,
    /// Pointer position in output-logical coordinates.
    pub cursor_location: Point<f64, Logical>,
    pub cursor_theme: crate::cursor::CursorTheme,
    pub ipc: crate::ipc::IpcHandle,
    pub next_window_id: u64,
    pub windows: Vec<ManagedWindow>,
    pub focus_stack: Vec<Window>,
    pub active_workspace: usize,
    pub next_cascade: usize,
    /// Windows waiting for their first non-empty buffer before being placed.
    /// The bool is set after we asked an oversized window to resize once.
    pub pending_placements: Vec<(Window, usize, bool)>,
    pub press: Option<PressState>,
    pub moving: Option<MoveState>,
    pub resizing: Option<ResizeState>,
    pub snap_preview: Option<SnapPreview>,
    /// Set by input/commit/layout changes; the main loop only touches EGL when
    /// this is true. Binding the renderer every millisecond is what made the
    /// first M0 build idle at ~27% CPU on llvmpipe.
    pub redraw_needed: bool,
    pub start_time: Instant,
}

impl State {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        display_handle: DisplayHandle,
        socket_name: String,
        output: Output,
        backend_data: BackendData,
        shm_formats: Vec<smithay::reexports::wayland_server::protocol::wl_shm::Format>,
        dmabuf_state: DmabufState,
        dmabuf_global: DmabufGlobal,
        ipc: crate::ipc::IpcHandle,
    ) -> Self {
        let dh = display_handle.clone();
        tracing::info!(socket = %socket_name, "initializing compositor state");

        let mut shm_state = ShmState::new::<Self>(&dh, vec![]);
        shm_state.update_formats(shm_formats);

        let compositor_state = CompositorState::new::<Self>(&dh);
        let data_device_state = DataDeviceState::new::<Self>(&dh);
        let primary_selection_state = PrimarySelectionState::new::<Self>(&dh);
        let wlr_data_control_state = wlr_data_control::DataControlState::new::<Self, _>(
            &dh,
            Some(&primary_selection_state),
            |_| true,
        );
        let ext_data_control_state = ext_data_control::DataControlState::new::<Self, _>(
            &dh,
            Some(&primary_selection_state),
            |_| true,
        );
        let xdg_shell_state = XdgShellState::new::<Self>(&dh);
        let layer_shell_state = WlrLayerShellState::new::<Self>(&dh);
        let xdg_decoration_state = XdgDecorationState::new::<Self>(&dh);
        let kde_decoration_state = smithay::wayland::shell::kde::decoration::KdeDecorationState::new::<Self>(
            &dh,
            smithay::reexports::wayland_protocols_misc::server_decoration::server::org_kde_kwin_server_decoration_manager::Mode::Server,
        );
        let viewporter_state = ViewporterState::new::<Self>(&dh);
        let output_manager_state = OutputManagerState::new_with_xdg_output::<Self>(&dh);
        let output_global = output.create_global::<Self>(&dh);
        let text_input_manager_state = TextInputManagerState::new::<Self>(&dh);
        let input_method_manager_state =
            InputMethodManagerState::new::<Self, _>(&dh, |_client| true);
        let virtual_keyboard_manager_state =
            VirtualKeyboardManagerState::new::<Self, _>(&dh, |_client| true);

        let mut seat_state = SeatState::new();
        let mut seat = seat_state.new_wl_seat(&dh, "seat0");
        seat.add_pointer();
        seat.add_keyboard(Default::default(), 200, 25)
            .expect("failed to initialize the seat keyboard");

        let mut space = Space::default();
        space.map_output(&output, (0, 0));

        Self {
            display_handle,
            socket_name,
            running: true,
            space,
            popups: PopupManager::default(),
            output,
            backend_data,
            dmabuf_state,
            _dmabuf_global: dmabuf_global,
            compositor_state,
            data_device_state,
            primary_selection_state,
            wlr_data_control_state,
            ext_data_control_state,
            keyboard_devices: Vec::new(),
            keyboard_leds: LedState::default(),
            shm_state,
            seat_state,
            seat,
            xdg_shell_state,
            activation_state: smithay::wayland::xdg_activation::XdgActivationState::new::<Self>(
                &dh,
            ),
            activation_inputs: Default::default(),
            last_user_input: None,
            layer_shell_state,
            _xdg_decoration_state: xdg_decoration_state,
            kde_decoration_state,
            _viewporter_state: viewporter_state,
            _output_manager_state: output_manager_state,
            _output_global: output_global,
            _text_input_manager_state: text_input_manager_state,
            _input_method_manager_state: input_method_manager_state,
            _virtual_keyboard_manager_state: virtual_keyboard_manager_state,
            ime_popups: Vec::new(),
            dnd_icon: None,
            dnd_active: false,
            dnd_icon_offset: (0, 0).into(),
            focused: None,
            header_cache: crate::decoration::HeaderCache::default(),
            decoration_hover: None,
            decoration_press: None,
            last_title_click: None,
            focus_border_enabled: std::env::var("YIMI_FOCUS_BORDER").as_deref() == Ok("1"),
            focused_layer: None,
            cursor_status: CursorImageStatus::default_named(),
            cursor_location: Point::from((0.0, 0.0)),
            cursor_theme: crate::cursor::CursorTheme::load(),
            ipc,
            next_window_id: 1,
            windows: Vec::new(),
            focus_stack: Vec::new(),
            active_workspace: 0,
            next_cascade: 0,
            pending_placements: Vec::new(),
            press: None,
            moving: None,
            resizing: None,
            snap_preview: None,
            redraw_needed: true,
            start_time: Instant::now(),
        }
    }

    /// Restart yimi-shell after the Shell process died. The Shell is usually
    /// launched as a child command; the compositor keeps this escape hatch so a
    /// crash does not leave the session without Panel/Dock.
    pub fn respawn_shell(&self) {
        let shell = std::env::var("YIMI_SHELL_BIN")
            .unwrap_or_else(|_| "/usr/local/bin/yimi-shell".to_string());
        let mut command = std::process::Command::new(&shell);
        command
            .env("WAYLAND_DISPLAY", &self.socket_name)
            .env("GDK_BACKEND", "wayland")
            .env("QT_QPA_PLATFORM", "wayland")
            .env("YIMI_COMPOSITOR", "smithay")
            .env("XCURSOR_THEME", self.cursor_theme.theme_name())
            .env("XCURSOR_SIZE", self.cursor_theme.size().to_string())
            .env_remove("DISPLAY");
        if let Ok(ipc) = std::env::var("YIMI_COMPOSITOR_SOCKET") {
            command.env("YIMI_COMPOSITOR_SOCKET", ipc);
        }
        match command.spawn() {
            Ok(mut child) => {
                tracing::info!(pid = child.id(), "respawned yimi-shell");
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
            }
            Err(err) => tracing::error!(?err, "failed to respawn yimi-shell"),
        }
    }

    pub fn managed(&self, window: &Window) -> Option<&ManagedWindow> {
        self.windows.iter().find(|entry| &entry.window == window)
    }

    pub fn managed_mut(&mut self, window: &Window) -> Option<&mut ManagedWindow> {
        self.windows
            .iter_mut()
            .find(|entry| &entry.window == window)
    }

    fn update_window_metadata(&mut self, window: &Window) -> bool {
        let (title, app_id) = window_metadata(window);
        if let Some(entry) = self.managed_mut(window) {
            if entry.title == title && entry.app_id == app_id {
                return false;
            }
            entry.title = title;
            entry.app_id = app_id;
            return true;
        }
        false
    }

    pub fn window_infos(&self) -> Vec<WindowInfo> {
        self.windows
            .iter()
            .map(|entry| WindowInfo {
                id: entry.id,
                title: entry.title.clone(),
                app_id: entry.app_id.clone(),
                pid: None,
                workspace_id: Some(entry.workspace as u64 + 1),
                is_focused: self.focused.as_ref() == Some(&entry.window),
                is_floating: true,
                is_minimized: entry.minimized,
            })
            .collect()
    }

    pub fn workspace_infos(&self) -> Vec<WorkspaceInfo> {
        (0..WORKSPACE_COUNT)
            .map(|index| WorkspaceInfo {
                id: index as u64 + 1,
                idx: index as u8 + 1,
                name: format!("{}", index + 1),
                output: self.output.name().clone(),
                is_active: index == self.active_workspace,
                is_focused: index == self.active_workspace,
                is_urgent: false,
            })
            .collect()
    }

    pub fn output_infos(&self) -> Vec<OutputInfo> {
        let geometry = self.output_geometry();
        vec![OutputInfo {
            name: self.output.name().clone(),
            x: geometry.loc.x,
            y: geometry.loc.y,
            width: geometry.size.w.max(0) as u32,
            height: geometry.size.h.max(0) as u32,
            scale: self.output.current_scale().fractional_scale(),
            transform: format!("{:?}", self.output.current_transform()).to_lowercase(),
        }]
    }

    pub(crate) fn broadcast_windows(&self) {
        let data = serde_json::to_value(self.window_infos()).unwrap_or(Value::Null);
        self.ipc
            .broadcast(yimi_compositor_ipc::EVENT_WINDOWS_CHANGED, data);
    }

    pub(crate) fn broadcast_workspaces(&self) {
        let data = serde_json::to_value(self.workspace_infos()).unwrap_or(Value::Null);
        self.ipc
            .broadcast(yimi_compositor_ipc::EVENT_WORKSPACES_CHANGED, data);
    }

    pub(crate) fn broadcast_focus(&self) {
        let data = serde_json::to_value(self.window_infos()).unwrap_or(Value::Null);
        self.ipc
            .broadcast(yimi_compositor_ipc::EVENT_FOCUS_CHANGED, data);
    }

    pub(crate) fn broadcast_outputs(&self) {
        let data = serde_json::to_value(self.output_infos()).unwrap_or(Value::Null);
        self.ipc
            .broadcast(yimi_compositor_ipc::EVENT_OUTPUTS_CHANGED, data);
    }

    pub fn handle_ipc_request(&mut self, request: crate::ipc::IpcRequest) {
        let id = request.request.id;
        let method = request.request.method.clone();
        let params = request.request.params.clone();
        let result: Result<Value, String> = match method.as_str() {
            yimi_compositor_ipc::METHOD_QUIT => {
                tracing::info!("quit requested through session IPC");
                self.running = false;
                Ok(Value::Null)
            }
            "inspect_windows" => Ok(serde_json::json!({
                "pointer": [self.cursor_location.x, self.cursor_location.y],
                "pointer_grabbed": self.seat.get_pointer().is_some_and(|p| p.is_grabbed()),
                "drag_active": self.dnd_active,
                "drag_icon": self.dnd_icon.is_some(),
                "exclusive_layer": self.exclusive_keyboard_layer().is_some(),
                "windows": self.windows.iter().map(|entry| {
                    let geometry = entry.window.geometry();
                    serde_json::json!({
                        "id": entry.id, "app_id": entry.app_id, "title": entry.title,
                        "mode": format!("{:?}", entry.mode), "minimized": entry.minimized,
                        "server_titlebar": self.decorated(&entry.window),
                        "decoration_mode": entry.window.toplevel().map(|top| format!("{:?}", top.current_state().decoration_mode)),
                        "location": [entry.location.x, entry.location.y],
                        "geometry": [geometry.loc.x, geometry.loc.y, geometry.size.w, geometry.size.h],
                    })
                }).collect::<Vec<_>>()
            })),
            "screenshot" => crate::render::capture(
                self,
                params
                    .get("show_pointer")
                    .and_then(Value::as_bool)
                    .unwrap_or(true),
            )
            .map(|path| serde_json::json!({"path": path}))
            .map_err(|err| err.to_string()),
            yimi_compositor_ipc::METHOD_CREATE_ACTIVATION_TOKEN => self
                .create_external_activation_token()
                .map(|token| serde_json::json!({"token": token})),
            METHOD_VERSION => Ok(serde_json::to_value(VersionInfo {
                version: VERSION,
                name: "yimi-compositor".to_string(),
            })
            .unwrap_or(Value::Null)),
            METHOD_LIST_WINDOWS => {
                Ok(serde_json::to_value(self.window_infos()).unwrap_or(Value::Null))
            }
            METHOD_LIST_WORKSPACES => {
                Ok(serde_json::to_value(self.workspace_infos()).unwrap_or(Value::Null))
            }
            METHOD_LIST_OUTPUTS => {
                Ok(serde_json::to_value(self.output_infos()).unwrap_or(Value::Null))
            }
            METHOD_FOCUS_WINDOW => match params.get("id").and_then(Value::as_u64) {
                Some(window_id) => {
                    self.focus_window_by_id(window_id);
                    Ok(Value::Null)
                }
                None => Err("missing id".to_string()),
            },
            METHOD_CLOSE_WINDOW => match params.get("id").and_then(Value::as_u64) {
                Some(window_id) => {
                    self.close_window_by_id(window_id);
                    Ok(Value::Null)
                }
                None => Err("missing id".to_string()),
            },
            METHOD_FOCUS_WORKSPACE => match params.get("idx").and_then(Value::as_u64) {
                Some(idx) if idx > 0 && idx as usize <= WORKSPACE_COUNT => {
                    self.switch_workspace(idx as usize - 1);
                    Ok(Value::Null)
                }
                Some(idx) => Err(format!("workspace out of range: {idx}")),
                None => Err("missing idx".to_string()),
            },
            other => Err(format!("unknown method: {other}")),
        };

        let response = match result {
            Ok(data) => Response::ok(id, data),
            Err(err) => Response::error(id, err),
        };
        if let Ok(line) = serde_json::to_string(&response) {
            let _ = request.reply.send(line);
        }
    }

    pub fn focus_window_by_id(&mut self, id: u64) {
        let Some(entry) = self.windows.iter().find(|entry| entry.id == id) else {
            return;
        };
        let window = entry.window.clone();
        let workspace = entry.workspace;
        if workspace != self.active_workspace {
            self.switch_workspace(workspace);
        }
        self.focus_window(&window);
    }

    pub fn close_window_by_id(&mut self, id: u64) {
        if let Some(entry) = self.windows.iter().find(|entry| entry.id == id) {
            if let Some(toplevel) = entry.window.toplevel() {
                toplevel.send_close();
            }
        }
    }

    pub(crate) fn register_window(&mut self, window: &Window, location: Point<i32, Logical>) {
        let id = self.next_window_id;
        self.next_window_id = self.next_window_id.wrapping_add(1);
        let (title, app_id) = window_metadata(window);
        self.windows.push(ManagedWindow {
            id,
            window: window.clone(),
            title,
            app_id,
            workspace: self.active_workspace,
            location,
            mode: WindowMode::Normal,
            minimized: false,
            restore_location: None,
            restore_size: None,
            fullscreen_restore: None,
        });
        self.focus_stack.retain(|entry| entry != window);
        self.focus_stack.insert(0, window.clone());
    }

    pub fn unregister_window(&mut self, window: &Window) {
        if let Some(id) = self.managed(window).map(|entry| entry.id) {
            if self.decoration_hover.is_some_and(|(hover, _)| hover == id) {
                self.decoration_hover = None;
                self.cursor_status = CursorImageStatus::default_named();
            }
            if self.decoration_press.is_some_and(|(press, _)| press == id) {
                self.decoration_press = None;
            }
            if self
                .last_title_click
                .is_some_and(|(click, _, _)| click == id)
            {
                self.last_title_click = None;
            }
        }
        self.windows.retain(|entry| &entry.window != window);
        self.focus_stack.retain(|entry| entry != window);
    }

    /// Save locations for all currently mapped windows before unmapping a
    /// workspace or moving a window.
    fn save_active_locations(&mut self) {
        let locations = self
            .space
            .elements()
            .filter_map(|window| {
                self.space
                    .element_location(window)
                    .map(|location| (window.clone(), location))
            })
            .collect::<Vec<_>>();
        for (window, location) in locations {
            if let Some(entry) = self.managed_mut(&window) {
                entry.location = location;
            }
        }
    }

    /// Update or hide the drop-zone preview overlay.
    pub fn update_snap_preview(&mut self, region: Option<layout::SnapRegion>) {
        self.snap_preview = region.map(|region| {
            let target = layout::snap_geometry(self.work_area(), region);
            SnapPreview {
                buffer: SolidColorBuffer::new(target.size, Color32F::new(0.0, 0.32, 0.85, 0.22)),
                location: target.loc,
            }
        });
        self.request_redraw();
    }

    /// Apply a stacking drop zone, resizing and moving the window in one step.
    pub fn snap_window(&mut self, window: &Window, region: layout::SnapRegion) {
        // Use the regular maximize transition, not just a full-size resize:
        // clients need the Maximized state and a valid restore geometry.
        if region == layout::SnapRegion::Maximized {
            self.set_maximized(window, true);
            return;
        }
        let target = self.window_work_area(window, layout::snap_geometry(self.work_area(), region));
        if let Some(toplevel) = window.toplevel() {
            toplevel.with_pending_state(|state| {
                state.size = Some(target.size);
                state.states.unset(xdg_toplevel::State::Maximized);
            });
            let _ = toplevel.send_configure();
        }
        self.space.map_element(window.clone(), target.loc, false);
        if let Some(entry) = self.managed_mut(window) {
            entry.location = target.loc;
            entry.mode = WindowMode::Normal;
        }
        self.request_redraw();
        tracing::info!(?region, ?target, "snapped window");
    }

    pub fn work_area(&self) -> Rectangle<i32, Logical> {
        let output = self.output_geometry();
        let map = layer_map_for_output(&self.output);
        let zone = map.non_exclusive_zone();
        let loc = output.loc + zone.loc;
        let size = Size::from((zone.size.w.max(1), zone.size.h.max(1)));
        Rectangle::new(loc, size)
    }

    fn visible_on_active_workspace(&self, window: &Window) -> bool {
        self.managed(window)
            .map(|entry| entry.workspace == self.active_workspace && !entry.minimized)
            .unwrap_or(false)
    }

    pub fn switch_workspace(&mut self, workspace: usize) {
        if workspace >= WORKSPACE_COUNT || workspace == self.active_workspace {
            return;
        }

        self.save_active_locations();
        let mapped = self.space.elements().cloned().collect::<Vec<_>>();
        for window in mapped {
            self.space.unmap_elem(&window);
        }
        self.active_workspace = workspace;

        let ordered = self
            .focus_stack
            .iter()
            .rev()
            .filter(|window| {
                self.managed(window)
                    .map(|entry| entry.workspace == workspace && !entry.minimized)
                    .unwrap_or(false)
            })
            .cloned()
            .collect::<Vec<_>>();
        for window in ordered {
            if let Some(entry) = self.managed(&window) {
                let location = entry.location;
                self.space.map_element(window, location, false);
            }
        }

        let next = self
            .focus_stack
            .iter()
            .find(|window| {
                self.managed(window)
                    .map(|entry| entry.workspace == workspace)
                    .unwrap_or(false)
            })
            .cloned();
        match next {
            Some(window) => self.focus_window(&window),
            None => self.clear_keyboard_focus(),
        }
        self.broadcast_workspaces();
        self.broadcast_windows();
        self.broadcast_focus();
        self.request_redraw();
        tracing::info!(workspace, "switched workspace");
    }

    pub fn cycle_focus(&mut self, backward: bool) {
        let candidates = self
            .focus_stack
            .iter()
            .filter(|window| {
                self.managed(window)
                    .map(|entry| entry.workspace == self.active_workspace)
                    .unwrap_or(false)
            })
            .cloned()
            .collect::<Vec<_>>();
        if candidates.is_empty() {
            return;
        }
        let current = self
            .focused
            .as_ref()
            .and_then(|focused| candidates.iter().position(|window| window == focused));
        let Some(next) = layout::cycle_index(candidates.len(), current, backward) else {
            return;
        };
        self.focus_window(&candidates[next]);
    }

    /// Navigate only mapped, non-minimized windows on this workspace. Do not
    /// resurrect hidden windows or replace an exclusive Shell/popup owner.
    pub fn focus_direction(&mut self, direction: layout::Direction) {
        if self.dnd_active
            || self.exclusive_keyboard_layer().is_some()
            || self.moving.is_some()
            || self.resizing.is_some()
            || self.seat.get_keyboard().is_some_and(|keyboard| {
                keyboard
                    .with_grab(|_, grab| {
                        // An input method grab is ordinary text entry, not a modal
                        // popup: global navigation must still work in terminals.
                        !grab.is::<smithay::wayland::input_method::InputMethodKeyboardGrab>()
                    })
                    .unwrap_or(false)
            })
        {
            return;
        }
        let candidates = self
            .space
            .elements()
            .rev()
            .filter(|window| self.visible_on_active_workspace(window))
            .filter_map(|window| {
                let location = self.space.element_location(window)?;
                let area = Rectangle::new(location, window.geometry().size);
                (area.size.w > 0 && area.size.h > 0).then(|| (window.clone(), area))
            })
            .collect::<Vec<_>>();
        let Some(current) = self.focused.clone() else {
            if let Some((window, _)) = candidates.first() {
                self.focus_window(window);
            }
            return;
        };
        let Some((_, source)) = candidates.iter().find(|(window, _)| window == &current) else {
            return;
        };
        let targets = candidates
            .iter()
            .filter(|(window, _)| window != &current)
            .collect::<Vec<_>>();
        let rectangles = targets.iter().map(|(_, rect)| *rect).collect::<Vec<_>>();
        tracing::info!(?direction, source = ?source, candidates = ?rectangles, "directional focus requested");
        if let Some(index) = layout::directional_index(*source, &rectangles, direction) {
            let target = targets[index].0.clone();
            self.focus_window(&target);
        }
    }

    /// Read committed xdg limits, not a pending request that has not been
    /// applied by the client yet. Limits apply to window geometry, not shadows.
    pub fn window_size_limits(&self, window: &Window) -> layout::SizeLimits {
        window
            .wl_surface()
            .map(|surface| {
                with_states(&surface, |states| {
                    let current = *states
                        .cached_state
                        .get::<smithay::wayland::shell::xdg::SurfaceCachedState>()
                        .current();
                    layout::SizeLimits {
                        min: current.min_size,
                        max: current.max_size,
                    }
                })
            })
            .unwrap_or(layout::SizeLimits {
                min: (0, 0).into(),
                max: (0, 0).into(),
            })
    }

    pub fn set_maximized(&mut self, window: &Window, maximized: bool) {
        let Some(entry) = self.managed(window).cloned() else {
            return;
        };
        if entry.workspace != self.active_workspace || entry.minimized {
            return;
        }
        if entry.mode == WindowMode::Fullscreen {
            return;
        }
        if maximized == (entry.mode == WindowMode::Maximized) {
            return;
        }

        let area = self.window_work_area(window, self.work_area());
        if maximized {
            let location = self
                .space
                .element_location(window)
                .unwrap_or(entry.location);
            let size = window.geometry().size;
            if let Some(entry) = self.managed_mut(window) {
                entry.mode = WindowMode::Maximized;
                entry.location = area.loc;
                entry.restore_location = Some(location);
                entry.restore_size = (size.w > 0 && size.h > 0).then_some(size);
            }
            self.space.map_element(window.clone(), area.loc, false);
            if let Some(toplevel) = window.toplevel() {
                toplevel.with_pending_state(|state| {
                    state.states.set(xdg_toplevel::State::Maximized);
                    state.size = Some(area.size);
                });
                let _ = toplevel.send_configure();
            }
            tracing::info!(?area, "maximized window");
        } else {
            let location = entry.restore_location.unwrap_or(entry.location);
            let size = entry.restore_size;
            if let Some(entry) = self.managed_mut(window) {
                entry.mode = WindowMode::Normal;
                entry.location = location;
                entry.restore_location = None;
                entry.restore_size = None;
            }
            self.space.map_element(window.clone(), location, false);
            if let Some(toplevel) = window.toplevel() {
                toplevel.with_pending_state(|state| {
                    state.states.unset(xdg_toplevel::State::Maximized);
                    state.size = size;
                });
                let _ = toplevel.send_configure();
            }
            tracing::info!(?location, "restored window");
        }
        self.focus_window(window);
        self.broadcast_windows();
        self.request_redraw();
    }

    pub fn toggle_maximized_focused(&mut self) {
        let Some(window) = self.focused.clone() else {
            return;
        };
        let maximized = self
            .managed(&window)
            .map(|entry| entry.mode == WindowMode::Maximized)
            .unwrap_or(false);
        self.set_maximized(&window, !maximized);
    }

    pub fn set_fullscreen(&mut self, window: &Window, fullscreen: bool) {
        let Some(entry) = self.managed(window).cloned() else {
            return;
        };
        if entry.workspace != self.active_workspace || entry.minimized {
            return;
        }
        if fullscreen == (entry.mode == WindowMode::Fullscreen) {
            return;
        }

        let area = self.output_geometry();
        if fullscreen {
            let location = self
                .space
                .element_location(window)
                .unwrap_or(entry.location);
            let size = window.geometry().size;
            if let Some(entry) = self.managed_mut(window) {
                entry.fullscreen_restore = Some(FullscreenRestore {
                    mode: entry.mode,
                    location,
                    size: (size.w > 0 && size.h > 0).then_some(size),
                });
                entry.mode = WindowMode::Fullscreen;
                entry.location = area.loc;
            }
            self.space.map_element(window.clone(), area.loc, false);
            if let Some(toplevel) = window.toplevel() {
                toplevel.with_pending_state(|state| {
                    state.states.set(xdg_toplevel::State::Fullscreen);
                    state.states.unset(xdg_toplevel::State::Maximized);
                    state.size = Some(area.size);
                });
                let _ = toplevel.send_configure();
            }
            tracing::info!(?area, "entered fullscreen");
        } else {
            let FullscreenRestore {
                mode,
                location,
                size,
            } = entry.fullscreen_restore.unwrap_or(FullscreenRestore {
                mode: WindowMode::Normal,
                location: entry.location,
                size: None,
            });
            if let Some(entry) = self.managed_mut(window) {
                entry.mode = mode;
                entry.location = location;
                entry.fullscreen_restore = None;
            }
            self.space.map_element(window.clone(), location, false);
            if let Some(toplevel) = window.toplevel() {
                toplevel.with_pending_state(|state| {
                    state.states.unset(xdg_toplevel::State::Fullscreen);
                    if mode == WindowMode::Maximized {
                        state.states.set(xdg_toplevel::State::Maximized);
                    } else {
                        state.states.unset(xdg_toplevel::State::Maximized);
                    }
                    state.size = size;
                });
                let _ = toplevel.send_configure();
            }
            tracing::info!(?location, "left fullscreen");
        }
        self.focus_window(window);
        self.broadcast_windows();
        self.request_redraw();
    }

    pub fn toggle_fullscreen_focused(&mut self) {
        let Some(window) = self.focused.clone() else {
            return;
        };
        let fullscreen = self
            .managed(&window)
            .map(|entry| entry.mode == WindowMode::Fullscreen)
            .unwrap_or(false);
        self.set_fullscreen(&window, !fullscreen);
    }

    pub fn minimize_window(&mut self, window: &Window) {
        let Some(entry) = self.managed(window).cloned() else {
            return;
        };
        if entry.minimized || entry.workspace != self.active_workspace {
            return;
        }
        let location = self
            .space
            .element_location(window)
            .unwrap_or(entry.location);
        if let Some(entry) = self.managed_mut(window) {
            entry.location = location;
            entry.minimized = true;
        }
        self.space.unmap_elem(window);
        if self.focused.as_ref() == Some(window) {
            self.focused = None;
            self.refocus_topmost();
        }
        self.broadcast_windows();
        self.broadcast_focus();
        self.request_redraw();
        tracing::info!("window minimized");
    }

    pub fn minimize_focused(&mut self) {
        if let Some(window) = self.focused.clone() {
            self.minimize_window(&window);
        }
    }

    pub fn restore_or_minimize_focused(&mut self) {
        let Some(window) = self.focused.clone() else {
            return;
        };
        let mode = self.managed(&window).map(|entry| entry.mode);
        if mode == Some(WindowMode::Fullscreen) {
            self.set_fullscreen(&window, false);
        } else if mode == Some(WindowMode::Maximized) {
            self.set_maximized(&window, false);
        } else {
            self.minimize_window(&window);
        }
    }

    pub fn move_focused_to_workspace_relative(&mut self, delta: isize) {
        let count = WORKSPACE_COUNT as isize;
        let target = (self.active_workspace as isize + delta).rem_euclid(count) as usize;
        self.move_focused_to_workspace(target);
    }

    pub fn move_focused_to_workspace(&mut self, workspace: usize) {
        if workspace >= WORKSPACE_COUNT || workspace == self.active_workspace {
            return;
        }
        let Some(window) = self.focused.clone() else {
            return;
        };
        let Some(entry) = self.managed(&window).cloned() else {
            return;
        };
        if entry.workspace != self.active_workspace {
            return;
        }
        let location = self
            .space
            .element_location(&window)
            .unwrap_or(entry.location);
        if let Some(entry) = self.managed_mut(&window) {
            entry.workspace = workspace;
            entry.location = location;
        }
        self.space.unmap_elem(&window);
        self.focused = None;
        self.refocus_topmost();
        self.broadcast_windows();
        self.broadcast_focus();
        self.request_redraw();
        tracing::info!(workspace, "moved focused window to workspace");
    }

    pub fn output_geometry(&self) -> Rectangle<i32, Logical> {
        self.space
            .output_geometry(&self.output)
            .unwrap_or_else(|| Rectangle::from_size(Size::from((1280, 800))))
    }

    pub fn window_for_surface(&self, surface: &WlSurface) -> Option<Window> {
        self.windows
            .iter()
            .find(|entry| entry.window.wl_surface().as_deref() == Some(surface))
            .map(|entry| entry.window.clone())
    }

    pub fn focused_toplevel(&self) -> Option<ToplevelSurface> {
        self.focused
            .as_ref()
            .and_then(|window| window.toplevel().cloned())
    }

    pub fn request_redraw(&mut self) {
        self.redraw_needed = true;
    }

    pub fn close_focused(&mut self) {
        if let Some(toplevel) = self.focused_toplevel() {
            tracing::info!(id = ?toplevel.wl_surface().id(), "closing focused window");
            toplevel.send_close();
        }
    }

    /// Re-focus the most recently used non-minimized window on the active
    /// workspace, or clear keyboard focus.
    pub fn refocus_topmost(&mut self) {
        let next = self
            .focus_stack
            .iter()
            .find(|window| self.visible_on_active_workspace(window))
            .cloned();
        match next {
            Some(window) => self.focus_window(&window),
            None => self.clear_keyboard_focus(),
        }
    }

    pub fn focus_window(&mut self, window: &Window) {
        if let Some(layer) = self.exclusive_keyboard_layer() {
            self.focus_layer(&layer);
            return;
        }
        let Some(entry) = self.managed(window).cloned() else {
            return;
        };
        if entry.workspace != self.active_workspace {
            tracing::debug!("refusing to focus a window on an inactive workspace");
            return;
        }

        if entry.minimized {
            if let Some(entry) = self.managed_mut(window) {
                entry.minimized = false;
            }
        }
        if self.space.element_location(window).is_none() {
            self.space
                .map_element(window.clone(), entry.location, false);
        }
        self.space.raise_element(window, true);

        let Some(surface) = window.wl_surface().map(|surface| surface.into_owned()) else {
            return;
        };
        let serial = crate::input::next_serial();
        if let Some(keyboard) = self.seat.get_keyboard() {
            keyboard.set_focus(self, Some(surface), serial);
        }
        self.focused = Some(window.clone());
        self.focused_layer = None;
        self.focus_stack.retain(|entry| entry != window);
        self.focus_stack.insert(0, window.clone());
        self.broadcast_windows();
        self.broadcast_focus();

        // `Window::set_activated` only changes pending state; push a configure
        // for windows that already completed their initial configure.
        let windows = self.space.elements().cloned().collect::<Vec<_>>();
        for window in windows {
            if let Some(toplevel) = window.toplevel() {
                if toplevel.is_initial_configure_sent() {
                    let _ = toplevel.send_pending_configure();
                }
            }
        }
        self.request_redraw();
    }

    pub fn clear_keyboard_focus(&mut self) {
        if let Some(layer) = self.exclusive_keyboard_layer() {
            self.focus_layer(&layer);
            return;
        }
        let serial = crate::input::next_serial();
        if let Some(keyboard) = self.seat.get_keyboard() {
            keyboard.set_focus(self, None, serial);
        }
        self.focused = None;
        self.focused_layer = None;
        self.request_redraw();
    }

    pub fn focus_layer(&mut self, layer: &LayerSurface) {
        let layer = self
            .exclusive_keyboard_layer()
            .unwrap_or_else(|| layer.clone());
        if !Self::layer_is_mapped(&layer) || !layer.can_receive_keyboard_focus() {
            return;
        }
        if self.focused_layer.as_ref() == Some(&layer) {
            return;
        }
        let serial = crate::input::next_serial();
        if let Some(keyboard) = self.seat.get_keyboard() {
            keyboard.set_focus(self, Some(layer.wl_surface().clone()), serial);
        }
        self.focused = None;
        self.focused_layer = Some(layer.clone());
        for window in self.space.elements() {
            window.set_activated(false);
            if let Some(toplevel) = window.toplevel() {
                if toplevel.is_initial_configure_sent() {
                    let _ = toplevel.send_pending_configure();
                }
            }
        }
        self.broadcast_windows();
        self.broadcast_focus();
        self.request_redraw();
    }

    fn layer_is_mapped(layer: &LayerSurface) -> bool {
        layer.layer_surface().alive()
            && with_renderer_surface_state(layer.wl_surface(), |state| state.buffer().is_some())
                .unwrap_or(false)
    }

    /// Only mapped Top/Overlay surfaces can demand exclusive keyboard focus.
    /// Within one layer the most recently mapped surface wins.
    pub(crate) fn exclusive_keyboard_layer(&self) -> Option<LayerSurface> {
        let map = layer_map_for_output(&self.output);
        for level in [Layer::Overlay, Layer::Top] {
            if let Some(layer) = map.layers_on(level).rev().find(|layer| {
                Self::layer_is_mapped(layer)
                    && layer.cached_state().keyboard_interactivity
                        == KeyboardInteractivity::Exclusive
            }) {
                return Some(layer.clone());
            }
        }
        None
    }

    /// Reconcile focus after a layer maps, unmaps, or changes keyboard mode.
    fn refresh_layer_keyboard_focus(&mut self) {
        if let Some(layer) = self.exclusive_keyboard_layer() {
            self.focus_layer(&layer);
        } else if self.focused_layer.as_ref().is_some_and(|layer| {
            !Self::layer_is_mapped(layer) || !layer.can_receive_keyboard_focus()
        }) {
            self.refocus_topmost();
        }
    }

    pub fn layer_for_surface(&self, surface: &WlSurface) -> Option<LayerSurface> {
        let map = layer_map_for_output(&self.output);
        let layer = map
            .layers()
            .find(|layer| layer.wl_surface() == surface)
            .cloned();
        layer
    }
}

impl CompositorHandler for State {
    fn compositor_state(&mut self) -> &mut CompositorState {
        &mut self.compositor_state
    }

    fn client_compositor_state<'a>(
        &self,
        client: &'a smithay::reexports::wayland_server::Client,
    ) -> &'a CompositorClientState {
        &client.get_data::<ClientState>().unwrap().compositor_state
    }

    fn commit(&mut self, surface: &WlSurface) {
        on_commit_buffer_handler::<Self>(surface);
        self.request_redraw();
        self.popups.commit(surface);

        with_states(surface, |states| {
            if let Some(cursor) = states
                .data_map
                .get::<smithay::input::pointer::CursorImageSurfaceData>()
            {
                let delta = states
                    .cached_state
                    .get::<smithay::wayland::compositor::SurfaceAttributes>()
                    .current()
                    .buffer_delta
                    .take();
                if let Some(delta) = delta {
                    // GTK reuses a cursor surface when changing arrow/resize
                    // images. offset moves the image relative to the hotspot;
                    // missing this leaves the painted arrow ~12px from clicks.
                    cursor.lock().unwrap().hotspot -= delta;
                }
            }
        });

        if self.dnd_icon.as_ref() == Some(surface) {
            // wl_surface.offset (or legacy attach x/y) shifts the drag icon
            // relative to the pointer. Consume each committed delta once.
            let delta = with_states(surface, |states| {
                states
                    .cached_state
                    .get::<smithay::wayland::compositor::SurfaceAttributes>()
                    .current()
                    .buffer_delta
                    .take()
            });
            if let Some(delta) = delta {
                self.dnd_icon_offset += delta;
            }
        }

        let windows = self.space.elements().cloned().collect::<Vec<_>>();
        for window in &windows {
            if window.wl_surface().as_deref() == Some(surface) {
                window.on_commit();
            }
        }

        // Layer surfaces also need an initial configure after their first
        // commit; `LayerMap::arrange` deliberately does not send one before
        // that because the client may still be setting its size/anchors.
        if let Some(layer) = self.layer_for_surface(surface) {
            let initial_configure_sent = with_states(surface, |states| {
                states
                    .data_map
                    .get::<LayerSurfaceData>()
                    .map(|data| data.lock().unwrap().initial_configure_sent)
                    .unwrap_or(false)
            });
            if initial_configure_sent {
                let _ = layer.layer_surface().send_pending_configure();
            } else {
                layer.layer_surface().send_configure();
            }
            layer_map_for_output(&self.output).arrange();
            self.refresh_layer_keyboard_focus();
            self.request_redraw();
            return;
        }

        // Popups need their initial configure from the compositor as well.
        if let Some(popup) = self.popups.find_popup(surface) {
            if let PopupKind::Xdg(popup) = popup {
                if !popup.is_initial_configure_sent() {
                    let _ = popup.send_configure();
                }
            }
            return;
        }

        let Some(window) = windows
            .iter()
            .find(|window| window.wl_surface().as_deref() == Some(surface))
            .cloned()
        else {
            return;
        };

        if let Some(toplevel) = window.toplevel() {
            if !toplevel.is_initial_configure_sent() {
                tracing::info!(id = ?toplevel.wl_surface().id(), "sending initial configure");
                toplevel.send_configure();
            }
        }
        if self.update_window_metadata(&window) {
            self.broadcast_windows();
        }

        // The first commit is usually an empty one. Wait for a buffer before
        // centering/cascading the window at its real size.
        if let Some(index) = self
            .pending_placements
            .iter()
            .position(|(pending, _, _)| pending == &window)
        {
            let bbox = window.bbox();
            if bbox.size.w > 0 && bbox.size.h > 0 {
                let (_, cascade_index, fit_tried) = self.pending_placements.remove(index);
                let area = self.window_work_area(&window, self.work_area());
                if !fit_tried && (bbox.size.w > area.size.w || bbox.size.h > area.size.h) {
                    let fitted = Size::from((
                        bbox.size.w.min(area.size.w).max(1),
                        bbox.size.h.min(area.size.h).max(1),
                    ));
                    if let Some(toplevel) = window.toplevel() {
                        toplevel.with_pending_state(|state| {
                            state.size = Some(fitted);
                        });
                        toplevel.send_configure();
                    }
                    self.pending_placements
                        .push((window.clone(), cascade_index, true));
                    self.request_redraw();
                    tracing::info!(
                        old = ?bbox.size,
                        ?fitted,
                        ?area,
                        "window is larger than work area; requesting a fitted size"
                    );
                    return;
                }
                let existing: Vec<Rectangle<i32, Logical>> = self
                    .space
                    .elements()
                    .filter(|other| *other != &window)
                    .filter_map(|other| {
                        let loc = self.space.element_location(other)?;
                        Some(Rectangle::new(loc, other.bbox().size))
                    })
                    .collect();
                let parent_rect = window
                    .toplevel()
                    .and_then(|toplevel| toplevel.parent())
                    .and_then(|surface| self.window_for_surface(&surface))
                    .and_then(|parent| {
                        let loc = self.space.element_location(&parent)?;
                        Some(Rectangle::new(loc, parent.bbox().size))
                    });
                let location = if let Some(parent) = parent_rect {
                    layout::center_over(parent, bbox.size, area)
                } else {
                    layout::stacking_position(area, bbox.size, &existing, CASCADE_STEP)
                };
                // A client may still map larger than the work area (e.g. a
                // WebKit window restoring 1038px on a 976px area). Clamp the
                // *position* so the title bar cannot slide under Panel or off
                // the top edge; the client keeps its requested size.
                let max_x = area.loc.x + (area.size.w - bbox.size.w).max(0);
                let max_y = area.loc.y + (area.size.h - bbox.size.h).max(0);
                let location = Point::from((
                    location.x.clamp(area.loc.x, max_x),
                    location.y.clamp(area.loc.y, max_y),
                ));
                self.space.map_element(window.clone(), location, false);
                if let Some(entry) = self.managed_mut(&window) {
                    entry.location = location;
                }
                tracing::info!(
                    ?location,
                    size = ?bbox.size,
                    ?area,
                    cascade_index,
                    "placed new window"
                );
            }
        }
    }
}

impl OutputHandler for State {}

impl BufferHandler for State {
    fn buffer_destroyed(&mut self, _buffer: &wl_buffer::WlBuffer) {}
}

impl ShmHandler for State {
    fn shm_state(&self) -> &ShmState {
        &self.shm_state
    }
}

impl SeatHandler for State {
    type KeyboardFocus = WlSurface;
    type PointerFocus = WlSurface;
    type TouchFocus = WlSurface;

    fn seat_state(&mut self) -> &mut SeatState<Self> {
        &mut self.seat_state
    }

    fn focus_changed(&mut self, seat: &Seat<Self>, focused: Option<&WlSurface>) {
        let client = focused.and_then(Resource::client);
        set_data_device_focus(&self.display_handle, seat, client.clone());
        set_primary_focus(&self.display_handle, seat, client);
        self.focused = focused.and_then(|surface| self.window_for_surface(surface));
        self.focused_layer = if self.focused.is_some() {
            None
        } else {
            focused.and_then(|surface| self.layer_for_surface(surface))
        };
    }

    fn cursor_image(&mut self, _seat: &Seat<Self>, image: CursorImageStatus) {
        // Client cursor updates and pointer leave notifications may arrive
        // while an interactive resize owns the pointer. Keep its edge cursor
        // stable instead of alternating with the client's default arrow.
        self.cursor_status = if let Some(resizing) = &self.resizing {
            CursorImageStatus::Named(crate::decoration::resize_cursor(resizing.edges))
        } else if let Some((_, crate::decoration::Hit::Resize(edge))) = self.decoration_hover {
            CursorImageStatus::Named(crate::decoration::resize_cursor(edge))
        } else {
            image
        };
        self.request_redraw();
    }

    fn led_state_changed(&mut self, _seat: &Seat<Self>, leds: LedState) {
        self.keyboard_leds = leds;
        self.sync_keyboard_leds();
    }
}

impl State {
    pub fn sync_keyboard_leds(&mut self) {
        if matches!(&self.backend_data, BackendData::Drm(drm) if drm.active) {
            for device in &mut self.keyboard_devices {
                device.led_update(self.keyboard_leds.into());
            }
        }
    }
}

impl InputMethodHandler for State {
    fn new_popup(&mut self, surface: PopupSurface) {
        self.ime_popups.retain(|popup| popup != &surface);
        tracing::info!(surface = ?surface.wl_surface().id(), "input method popup mapped");
        self.ime_popups.push(surface);
        self.request_redraw();
    }

    fn dismiss_popup(&mut self, surface: PopupSurface) {
        self.ime_popups.retain(|popup| popup != &surface);
        self.request_redraw();
    }

    fn popup_repositioned(&mut self, _surface: PopupSurface) {
        self.request_redraw();
    }

    fn parent_geometry(&self, parent: &WlSurface) -> Rectangle<i32, Logical> {
        // Text-input-v3 may be enabled on a subsurface rather than directly on
        // the xdg toplevel. Walk up the surface tree and accumulate subsurface
        // offsets; otherwise the candidate popup is placed at (0, 0).
        let mut surface = parent.clone();
        let mut offset = Point::<i32, Logical>::from((0, 0));
        loop {
            if let Some(window) = self.window_for_surface(&surface) {
                if let Some(location) = self.space.element_location(&window) {
                    return Rectangle::new(location + offset, window.bbox().size);
                }
            }
            if let Some(layer) = self.layer_for_surface(&surface) {
                let map = layer_map_for_output(&self.output);
                if let Some(geometry) = map.layer_geometry(&layer) {
                    return Rectangle::new(geometry.loc + offset, geometry.size);
                }
            }
            let Some(next) = get_parent(&surface) else {
                break;
            };
            let child_offset = with_states(&surface, |states| {
                states
                    .cached_state
                    .get::<SubsurfaceCachedState>()
                    .current()
                    .location
            });
            offset += child_offset;
            surface = next;
        }
        tracing::warn!(
            parent = ?parent.id(),
            "input method popup parent is not attached to a window"
        );
        Rectangle::new((0, 0).into(), (1, 1).into())
    }
}

impl SelectionHandler for State {
    type SelectionUserData = ();
}

impl DataDeviceHandler for State {
    fn data_device_state(&self) -> &DataDeviceState {
        &self.data_device_state
    }
}

impl PrimarySelectionHandler for State {
    fn primary_selection_state(&self) -> &PrimarySelectionState {
        &self.primary_selection_state
    }
}

impl wlr_data_control::DataControlHandler for State {
    fn data_control_state(&self) -> &wlr_data_control::DataControlState {
        &self.wlr_data_control_state
    }
}

impl ext_data_control::DataControlHandler for State {
    fn data_control_state(&self) -> &ext_data_control::DataControlState {
        &self.ext_data_control_state
    }
}

impl ClientDndGrabHandler for State {
    fn started(
        &mut self,
        _source: Option<smithay::reexports::wayland_server::protocol::wl_data_source::WlDataSource>,
        icon: Option<WlSurface>,
        _seat: Seat<Self>,
    ) {
        self.dnd_icon = icon;
        self.dnd_active = true;
        self.dnd_icon_offset = (0, 0).into();
        // This press now belongs to data transfer, not a window move/resize.
        self.press = None;
        self.decoration_press = None;
        self.last_title_click = None;
        self.update_snap_preview(None);
        self.request_redraw();
        tracing::info!(icon = self.dnd_icon.is_some(), "client drag started");
    }

    fn dropped(&mut self, _target: Option<WlSurface>, validated: bool, _seat: Seat<Self>) {
        // Data transfer can complete after release; the visual icon ends now.
        // Do not change keyboard focus/clipboard ownership while dropping.
        self.dnd_icon = None;
        self.dnd_active = false;
        self.dnd_icon_offset = (0, 0).into();
        self.request_redraw();
        tracing::info!(validated, "client drag ended");
    }
}
impl ServerDndGrabHandler for State {
    fn send(&mut self, _mime_type: String, _fd: std::os::unix::io::OwnedFd, _seat: Seat<Self>) {}
}

impl DmabufHandler for State {
    fn dmabuf_state(&mut self) -> &mut DmabufState {
        &mut self.dmabuf_state
    }

    fn dmabuf_imported(
        &mut self,
        _global: &DmabufGlobal,
        dmabuf: Dmabuf,
        notifier: ImportNotifier,
    ) {
        let imported = match &mut self.backend_data {
            BackendData::Winit(winit) => winit
                .backend
                .renderer()
                .import_dmabuf(&dmabuf, None)
                .is_ok(),
            BackendData::Drm(drm) => drm.renderer.import_dmabuf(&dmabuf, None).is_ok(),
            #[cfg(test)]
            BackendData::HeadlessTest => false,
        };
        if imported {
            let _ = notifier.successful::<Self>();
        } else {
            notifier.failed();
        }
    }
}

impl WlrLayerShellHandler for State {
    fn shell_state(&mut self) -> &mut WlrLayerShellState {
        &mut self.layer_shell_state
    }

    fn new_layer_surface(
        &mut self,
        surface: WlrLayerSurface,
        output: Option<smithay::reexports::wayland_server::protocol::wl_output::WlOutput>,
        _layer: Layer,
        namespace: String,
    ) {
        let output = output
            .and_then(|output| Output::from_resource(&output))
            .unwrap_or_else(|| self.output.clone());
        let layer = LayerSurface::new(surface, namespace.clone());
        let mut map = layer_map_for_output(&output);
        if let Err(err) = map.map_layer(&layer) {
            tracing::warn!(?err, namespace, "failed to map layer surface");
        } else {
            tracing::info!(namespace, "mapped layer surface");
        }
        self.request_redraw();
    }

    fn layer_destroyed(&mut self, surface: WlrLayerSurface) {
        let mut map = layer_map_for_output(&self.output);
        let layer = map
            .layers()
            .find(|layer| layer.layer_surface() == &surface)
            .cloned();
        if let Some(layer) = layer {
            map.unmap_layer(&layer);
        }
        drop(map);
        if self
            .focused_layer
            .as_ref()
            .map(|layer| layer.layer_surface() == &surface)
            .unwrap_or(false)
        {
            self.focused_layer = None;
            self.refocus_topmost();
        }
        self.request_redraw();
    }
}

impl XdgDecorationHandler for State {
    fn new_decoration(&mut self, toplevel: ToplevelSurface) {
        toplevel.with_pending_state(|state| {
            state.decoration_mode = Some(DecorationMode::ServerSide);
        });
    }

    fn request_mode(&mut self, toplevel: ToplevelSurface, mode: DecorationMode) {
        toplevel.with_pending_state(|state| {
            // Respect explicit CSD: integrated toolbar/tab headers keep their
            // own controls and never receive a second compositor title bar.
            state.decoration_mode = Some(mode);
        });
        if toplevel.is_initial_configure_sent() {
            let _ = toplevel.send_pending_configure();
        }
    }

    fn unset_mode(&mut self, toplevel: ToplevelSurface) {
        toplevel.with_pending_state(|state| {
            state.decoration_mode = Some(DecorationMode::ServerSide);
        });
        if toplevel.is_initial_configure_sent() {
            toplevel.send_pending_configure();
        }
    }
}

smithay::delegate_compositor!(State);
smithay::delegate_data_device!(State);
smithay::delegate_primary_selection!(State);
smithay::delegate_data_control!(State);
smithay::delegate_ext_data_control!(State);
smithay::delegate_input_method_manager!(State);
smithay::delegate_text_input_manager!(State);
smithay::delegate_virtual_keyboard_manager!(State);
smithay::delegate_dmabuf!(State);
smithay::delegate_layer_shell!(State);
smithay::delegate_output!(State);
smithay::delegate_seat!(State);
smithay::delegate_shm!(State);
smithay::delegate_viewporter!(State);
smithay::delegate_xdg_decoration!(State);
smithay::delegate_xdg_shell!(State);

fn window_metadata(window: &Window) -> (String, String) {
    let Some(surface) = window.wl_surface() else {
        return (String::new(), String::new());
    };
    with_states(surface.as_ref(), |states| {
        let Some(data) = states.data_map.get::<XdgToplevelSurfaceData>() else {
            return (String::new(), String::new());
        };
        let data = data.lock().unwrap();
        (
            data.title.clone().unwrap_or_default(),
            data.app_id.clone().unwrap_or_default(),
        )
    })
}
