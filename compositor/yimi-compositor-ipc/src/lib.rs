//! Versioned NDJSON protocol shared by `yimi-compositor` and `shell-core`.
//!
//! One request per line, one response per line. `subscribe` switches the
//! connection into an event stream after its ack.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// IPC protocol version. Shell checks this before using the adapter.
pub const VERSION: u32 = 1;

pub const METHOD_VERSION: &str = "version";
pub const METHOD_LIST_WINDOWS: &str = "list_windows";
pub const METHOD_LIST_WORKSPACES: &str = "list_workspaces";
pub const METHOD_LIST_OUTPUTS: &str = "list_outputs";
pub const METHOD_FOCUS_WINDOW: &str = "focus_window";
pub const METHOD_CLOSE_WINDOW: &str = "close_window";
pub const METHOD_FOCUS_WORKSPACE: &str = "focus_workspace";
pub const METHOD_SUBSCRIBE: &str = "subscribe";
pub const METHOD_QUIT: &str = "quit";
pub const METHOD_CREATE_ACTIVATION_TOKEN: &str = "create_activation_token";

pub const EVENT_WINDOWS_CHANGED: &str = "windows_changed";
pub const EVENT_WORKSPACES_CHANGED: &str = "workspaces_changed";
pub const EVENT_FOCUS_CHANGED: &str = "focus_changed";
pub const EVENT_OUTPUTS_CHANGED: &str = "outputs_changed";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Request {
    pub id: u64,
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

impl Request {
    pub fn new(id: u64, method: impl Into<String>, params: Value) -> Self {
        Self {
            id,
            method: method.into(),
            params,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Response {
    pub id: u64,
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl Response {
    pub fn ok(id: u64, data: Value) -> Self {
        Self {
            id,
            ok: true,
            data: Some(data),
            error: None,
        }
    }

    pub fn error(id: u64, error: impl Into<String>) -> Self {
        Self {
            id,
            ok: false,
            data: None,
            error: Some(error.into()),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EventMessage {
    pub event: String,
    pub data: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WindowInfo {
    pub id: u64,
    pub title: String,
    pub app_id: String,
    pub pid: Option<u32>,
    pub workspace_id: Option<u64>,
    pub is_focused: bool,
    pub is_floating: bool,
    pub is_minimized: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkspaceInfo {
    pub id: u64,
    pub idx: u8,
    pub name: String,
    pub output: String,
    pub is_active: bool,
    pub is_focused: bool,
    pub is_urgent: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OutputInfo {
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub scale: f64,
    pub transform: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VersionInfo {
    pub version: u32,
    pub name: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_roundtrip() {
        let request = Request::new(42, METHOD_FOCUS_WINDOW, serde_json::json!({"id": 7}));
        let line = serde_json::to_string(&request).unwrap();
        let parsed: Request = serde_json::from_str(&line).unwrap();
        assert_eq!(parsed.id, 42);
        assert_eq!(parsed.method, METHOD_FOCUS_WINDOW);
        assert_eq!(parsed.params["id"], 7);
    }

    #[test]
    fn response_error_omits_data() {
        let line = serde_json::to_string(&Response::error(1, "nope")).unwrap();
        assert!(!line.contains("data"));
        let parsed: Response = serde_json::from_str(&line).unwrap();
        assert!(!parsed.ok);
        assert_eq!(parsed.error.as_deref(), Some("nope"));
    }

    #[test]
    fn event_windows_roundtrip() {
        let event = EventMessage {
            event: EVENT_WINDOWS_CHANGED.to_string(),
            data: serde_json::to_value(vec![WindowInfo {
                id: 1,
                title: "终端".to_string(),
                app_id: "terminal".to_string(),
                pid: Some(9),
                workspace_id: Some(1),
                is_focused: true,
                is_floating: true,
                is_minimized: false,
            }])
            .unwrap(),
        };
        let line = serde_json::to_string(&event).unwrap();
        let parsed: EventMessage = serde_json::from_str(&line).unwrap();
        let windows: Vec<WindowInfo> = serde_json::from_value(parsed.data).unwrap();
        assert_eq!(windows[0].app_id, "terminal");
        assert!(windows[0].is_focused);
    }
}
