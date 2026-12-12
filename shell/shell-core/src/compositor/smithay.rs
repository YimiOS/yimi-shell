//! Smithay compositor adapter over the versioned NDJSON socket.

use std::{
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixStream,
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::Duration,
};

use async_channel::{Receiver, Sender};
use serde_json::{json, Value};
use yimi_compositor_ipc::{
    EventMessage, OutputInfo, Request, Response, WindowInfo, WorkspaceInfo, METHOD_CLOSE_WINDOW,
    METHOD_CREATE_ACTIVATION_TOKEN, METHOD_FOCUS_WINDOW, METHOD_FOCUS_WORKSPACE,
    METHOD_LIST_OUTPUTS, METHOD_LIST_WINDOWS, METHOD_LIST_WORKSPACES, METHOD_SUBSCRIBE,
    METHOD_VERSION, VERSION,
};

use crate::{
    compositor::{CompositorClient, Event, Output, Window, Workspace},
    error::{Error, Result},
    log_warn,
};

#[derive(Debug, Clone)]
pub struct SmithayClient {
    socket: PathBuf,
    next_id: Arc<AtomicU64>,
}

impl SmithayClient {
    pub fn new(socket: impl Into<PathBuf>) -> Self {
        Self {
            socket: socket.into(),
            next_id: Arc::new(AtomicU64::new(1)),
        }
    }

    /// `YIMI_COMPOSITOR_SOCKET` wins; otherwise `$XDG_RUNTIME_DIR/yimi-compositor.sock`.
    pub fn from_env() -> Result<Self> {
        let socket = if let Some(path) = std::env::var_os("YIMI_COMPOSITOR_SOCKET") {
            PathBuf::from(path)
        } else if let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR") {
            PathBuf::from(runtime).join("yimi-compositor.sock")
        } else {
            return Err(Error::Unavailable(
                "YIMI_COMPOSITOR_SOCKET/XDG_RUNTIME_DIR 均未设置".to_string(),
            ));
        };
        Ok(Self::new(socket))
    }

    fn connect(&self) -> Result<UnixStream> {
        let stream = UnixStream::connect(&self.socket).map_err(|err| {
            Error::Compositor(format!("无法连接 {}: {err}", self.socket.display()))
        })?;
        stream.set_read_timeout(Some(Duration::from_secs(2)))?;
        stream.set_write_timeout(Some(Duration::from_secs(2)))?;
        Ok(stream)
    }

    fn call(&self, method: &str, params: Value) -> Result<Value> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let request = Request::new(id, method, params);
        let mut stream = self.connect()?;
        writeln!(stream, "{}", serde_json::to_string(&request)?)?;
        stream.flush()?;

        let mut line = String::new();
        BufReader::new(stream).read_line(&mut line)?;
        let response: Response = serde_json::from_str(line.trim())?;
        if response.id != id {
            return Err(Error::Compositor(format!(
                "响应 id 不匹配: 期望 {id}, 收到 {}",
                response.id
            )));
        }
        if !response.ok {
            return Err(Error::Compositor(
                response.error.unwrap_or_else(|| "未知错误".to_string()),
            ));
        }
        Ok(response.data.unwrap_or(Value::Null))
    }

    fn list<T: serde::de::DeserializeOwned>(&self, method: &str) -> Result<Vec<T>> {
        let value = self.call(method, Value::Null)?;
        serde_json::from_value(value).map_err(Error::from)
    }

    /// End only the session owning this IPC socket; do not terminate logind or
    /// unrelated input-method/compositor processes by name.
    pub fn quit(&self) -> Result<()> {
        self.call(yimi_compositor_ipc::METHOD_QUIT, Value::Null)?;
        Ok(())
    }
}

impl CompositorClient for SmithayClient {
    fn name(&self) -> &'static str {
        "smithay"
    }

    fn version(&self) -> Result<String> {
        let value = self.call(METHOD_VERSION, Value::Null)?;
        let version: yimi_compositor_ipc::VersionInfo = serde_json::from_value(value)?;
        if version.version != VERSION {
            return Err(Error::Compositor(format!(
                "IPC 版本不匹配: 期望 {VERSION}, 收到 {}",
                version.version
            )));
        }
        Ok(format!("{}-ipc{}", version.name, version.version))
    }

    fn workspaces(&self) -> Result<Vec<Workspace>> {
        let workspaces: Vec<WorkspaceInfo> = self.list(METHOD_LIST_WORKSPACES)?;
        Ok(workspaces.into_iter().map(workspace_from_info).collect())
    }

    fn windows(&self) -> Result<Vec<Window>> {
        let windows: Vec<WindowInfo> = self.list(METHOD_LIST_WINDOWS)?;
        Ok(windows.into_iter().map(window_from_info).collect())
    }

    fn outputs(&self) -> Result<Vec<Output>> {
        let outputs: Vec<OutputInfo> = self.list(METHOD_LIST_OUTPUTS)?;
        Ok(outputs
            .into_iter()
            .map(|output| Output {
                name: output.name,
                x: output.x,
                y: output.y,
                width: output.width,
                height: output.height,
                scale: output.scale,
                transform: output.transform,
            })
            .collect())
    }

    fn focus_workspace(&self, idx: u8) -> Result<()> {
        self.call(METHOD_FOCUS_WORKSPACE, json!({ "idx": idx }))?;
        Ok(())
    }

    fn focus_window(&self, id: u64) -> Result<()> {
        self.call(METHOD_FOCUS_WINDOW, json!({ "id": id }))?;
        Ok(())
    }

    fn activation_token(&self) -> Result<Option<String>> {
        let value = self.call(METHOD_CREATE_ACTIVATION_TOKEN, Value::Null)?;
        value
            .get("token")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .map(Some)
            .ok_or_else(|| Error::Compositor("合成器未返回激活令牌".into()))
    }

    fn close_window(&self, id: u64) -> Result<()> {
        self.call(METHOD_CLOSE_WINDOW, json!({ "id": id }))?;
        Ok(())
    }

    fn spawn_program(&self, program: &str, args: &[&str]) -> Result<()> {
        crate::spawn_process(program, args)
    }

    fn subscribe(&self) -> Result<Receiver<Event>> {
        let mut stream = self.connect()?;
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let request = Request::new(id, METHOD_SUBSCRIBE, Value::Null);
        writeln!(stream, "{}", serde_json::to_string(&request)?)?;
        stream.flush()?;

        let mut ack = String::new();
        BufReader::new(stream.try_clone()?).read_line(&mut ack)?;
        let response: Response = serde_json::from_str(ack.trim())?;
        if !response.ok {
            return Err(Error::Compositor(
                response.error.unwrap_or_else(|| "订阅失败".to_string()),
            ));
        }

        // Subscription connections are long-lived and may sit idle; do not
        // inherit the short query timeout.
        stream.set_read_timeout(None)?;
        // Initial snapshots fit; backpressure bounds memory during UI stalls.
        let (sender, receiver) = async_channel::bounded(64);

        // niri's event stream starts with a snapshot; the Smithay socket only
        // pushes diffs, so seed the Shell before it processes events.
        if let Ok(workspaces) = self.workspaces() {
            let _ = sender.try_send(Event::WorkspacesChanged(workspaces));
        }
        if let Ok(windows) = self.windows() {
            let _ = sender.try_send(Event::WindowsChanged(windows));
        }
        if self.outputs().is_ok() {
            let _ = sender.try_send(Event::OutputsChanged);
        }

        std::thread::Builder::new()
            .name("yimi-smithay-ipc-events".to_string())
            .spawn(move || read_events(stream, sender))
            .map_err(Error::Io)?;
        Ok(receiver)
    }
}

fn read_events(stream: UnixStream, sender: Sender<Event>) {
    let reader = BufReader::new(stream);
    for line in reader.lines() {
        let Ok(line) = line else {
            break;
        };
        if line.trim().is_empty() {
            continue;
        }
        let Ok(message) = serde_json::from_str::<EventMessage>(&line) else {
            continue;
        };
        let Some(event) = event_from_message(message) else {
            continue;
        };
        if sender.send_blocking(event).is_err() {
            break;
        }
    }
    log_warn!("Smithay IPC 事件流断开");
}

fn window_from_info(window: WindowInfo) -> Window {
    Window {
        id: window.id,
        title: window.title,
        app_id: window.app_id,
        pid: window.pid,
        workspace_id: window.workspace_id,
        is_focused: window.is_focused,
        is_floating: window.is_floating,
        is_urgent: false,
    }
}

fn workspace_from_info(workspace: WorkspaceInfo) -> Workspace {
    Workspace {
        id: workspace.id,
        idx: workspace.idx,
        name: Some(workspace.name),
        output: Some(workspace.output),
        is_active: workspace.is_active,
        is_focused: workspace.is_focused,
        is_urgent: workspace.is_urgent,
    }
}

fn event_from_message(message: EventMessage) -> Option<Event> {
    match message.event.as_str() {
        yimi_compositor_ipc::EVENT_WINDOWS_CHANGED | yimi_compositor_ipc::EVENT_FOCUS_CHANGED => {
            let windows = serde_json::from_value::<Vec<WindowInfo>>(message.data).ok()?;
            Some(Event::WindowsChanged(
                windows.into_iter().map(window_from_info).collect(),
            ))
        }
        yimi_compositor_ipc::EVENT_WORKSPACES_CHANGED => {
            let workspaces = serde_json::from_value::<Vec<WorkspaceInfo>>(message.data).ok()?;
            Some(Event::WorkspacesChanged(
                workspaces.into_iter().map(workspace_from_info).collect(),
            ))
        }
        yimi_compositor_ipc::EVENT_OUTPUTS_CHANGED => Some(Event::OutputsChanged),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_event_maps_all_fields() {
        let event = EventMessage {
            event: yimi_compositor_ipc::EVENT_WINDOWS_CHANGED.to_string(),
            data: serde_json::json!([{
                "id": 7,
                "title": "文件",
                "app_id": "files",
                "pid": 42,
                "workspace_id": 2,
                "is_focused": true,
                "is_floating": true,
                "is_minimized": false
            }]),
        };
        match event_from_message(event).unwrap() {
            Event::WindowsChanged(windows) => {
                assert_eq!(windows.len(), 1);
                assert_eq!(windows[0].id, 7);
                assert_eq!(windows[0].title, "文件");
                assert_eq!(windows[0].app_id, "files");
                assert_eq!(windows[0].pid, Some(42));
                assert_eq!(windows[0].workspace_id, Some(2));
                assert!(windows[0].is_focused);
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[test]
    fn workspace_event_maps_indices() {
        let event = EventMessage {
            event: yimi_compositor_ipc::EVENT_WORKSPACES_CHANGED.to_string(),
            data: serde_json::json!([
                {"id": 1, "idx": 1, "name": "1", "output": "winit",
                 "is_active": true, "is_focused": true, "is_urgent": false},
                {"id": 2, "idx": 2, "name": "2", "output": "winit",
                 "is_active": false, "is_focused": false, "is_urgent": false}
            ]),
        };
        match event_from_message(event).unwrap() {
            Event::WorkspacesChanged(workspaces) => {
                assert_eq!(workspaces.len(), 2);
                assert_eq!(workspaces[0].idx, 1);
                assert!(workspaces[0].is_active);
                assert!(!workspaces[1].is_focused);
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[test]
    fn focus_event_uses_full_window_list() {
        let event = EventMessage {
            event: yimi_compositor_ipc::EVENT_FOCUS_CHANGED.to_string(),
            data: serde_json::json!([{
                "id": 3, "title": "t", "app_id": "a", "pid": null,
                "workspace_id": 1, "is_focused": true, "is_floating": true,
                "is_minimized": false
            }]),
        };
        assert!(matches!(
            event_from_message(event),
            Some(Event::WindowsChanged(_))
        ));
    }
}
