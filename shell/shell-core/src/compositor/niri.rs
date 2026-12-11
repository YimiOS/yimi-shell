//! niri 适配器：把 `niri msg --json` 与 event-stream 映射成 [`CompositorClient`]。
//!
//! 许可边界：通过子进程调用 niri IPC，不链接 `niri-ipc` crate（GPL）。

use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::time::Duration;

use async_channel::{Receiver, Sender};
use serde::Deserialize;
use serde_json::Value;

use crate::compositor::{CompositorClient, Event, Output, Window, Workspace};
use crate::error::{Error, Result};
use crate::log_warn;

/// 事件流断开后的重连间隔。
const RECONNECT_DELAY: Duration = Duration::from_millis(500);

#[derive(Debug, Clone)]
pub struct NiriClient {
    binary: String,
}

impl Default for NiriClient {
    fn default() -> Self {
        Self {
            binary: "niri".to_string(),
        }
    }
}

impl NiriClient {
    pub fn new() -> Self {
        Self::default()
    }

    /// 指定 niri 二进制路径（测试或多版本会话用）。
    pub fn with_binary(binary: impl Into<String>) -> Self {
        Self {
            binary: binary.into(),
        }
    }

    fn json(&self, args: &[&str]) -> Result<Value> {
        let output = Command::new(&self.binary)
            .arg("msg")
            .arg("--json")
            .args(args)
            .output()?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(Error::Compositor(format!(
                "niri msg {} 失败: {}",
                args.join(" "),
                stderr.trim()
            )));
        }
        Ok(serde_json::from_slice(&output.stdout)?)
    }

    /// 执行动作并立刻返回；子进程在后台线程里等待并回收。
    ///
    /// 常驻 Shell 的点击回调不允许同步等合成器：一次 `niri msg` 的
    /// fork/exec 足够让 36px 顶栏掉帧。失败只记日志，不打断 UI。
    fn action(&self, args: &[&str]) -> Result<()> {
        let mut child = Command::new(&self.binary)
            .arg("msg")
            .arg("action")
            .args(args)
            .spawn()?;
        let description = args.join(" ");
        std::thread::spawn(move || match child.wait() {
            Ok(status) if !status.success() => {
                log_warn!("niri action {description} 退出码 {status}");
            }
            Ok(_) => {}
            Err(err) => log_warn!("niri action {description} 等待失败: {err}"),
        });
        Ok(())
    }

    /// 读一次全量状态并推送，作为事件流的初始基线。
    fn push_snapshot(&self, tx: &Sender<Event>) -> bool {
        match self.workspaces() {
            Ok(list) => {
                if tx.send_blocking(Event::WorkspacesChanged(list)).is_err() {
                    return false;
                }
            }
            Err(err) => log_warn!("查询工作区失败: {err}"),
        }
        match self.windows() {
            Ok(list) => {
                if tx.send_blocking(Event::WindowsChanged(list)).is_err() {
                    return false;
                }
            }
            Err(err) => log_warn!("查询窗口失败: {err}"),
        }
        true
    }

    fn stream_once(&self, tx: &Sender<Event>) -> Result<()> {
        let mut child = Command::new(&self.binary)
            .arg("msg")
            .arg("--json")
            .arg("event-stream")
            .stdout(Stdio::piped())
            .spawn()?;
        let Some(stdout) = child.stdout.take() else {
            return Err(Error::Compositor("event-stream 没有 stdout".to_string()));
        };

        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            if !is_relevant(&line) {
                continue;
            }
            let Some(event) = parse_event(&line) else {
                log_warn!(
                    "niri: 事件解析失败: {}",
                    line.chars().take(160).collect::<String>()
                );
                continue;
            };
            if tx.send_blocking(event).is_err() {
                break;
            }
        }

        let _ = child.wait();
        Ok(())
    }
}

impl CompositorClient for NiriClient {
    fn name(&self) -> &'static str {
        "niri"
    }

    fn version(&self) -> Result<String> {
        let value = self.json(&["version"])?;
        let compositor = value
            .get("compositor")
            .and_then(Value::as_str)
            .or_else(|| value.get("cli").and_then(Value::as_str))
            .ok_or_else(|| Error::Compositor("version 响应缺少 compositor 字段".to_string()))?;
        Ok(compositor.to_string())
    }

    fn workspaces(&self) -> Result<Vec<Workspace>> {
        parse_workspaces(&self.json(&["workspaces"])?)
    }

    fn windows(&self) -> Result<Vec<Window>> {
        parse_windows(&self.json(&["windows"])?)
    }

    fn outputs(&self) -> Result<Vec<Output>> {
        parse_outputs(&self.json(&["outputs"])?)
    }

    fn focus_workspace(&self, idx: u8) -> Result<()> {
        self.action(&["focus-workspace", &idx.to_string()])
    }

    fn activation_token(&self) -> Result<Option<String>> {
        // niri owns activation tokens internally; preserve its native launcher behavior.
        Ok(None)
    }

    fn focus_window(&self, id: u64) -> Result<()> {
        self.action(&["focus-window", "--id", &id.to_string()])
    }

    fn close_window(&self, id: u64) -> Result<()> {
        self.action(&["close-window", "--id", &id.to_string()])
    }

    fn spawn_program(&self, program: &str, args: &[&str]) -> Result<()> {
        crate::spawn_process(program, args)
    }

    fn subscribe(&self) -> Result<Receiver<Event>> {
        let (tx, rx) = async_channel::unbounded();
        let client = self.clone();
        std::thread::spawn(move || {
            client.push_snapshot(&tx);
            loop {
                if let Err(err) = client.stream_once(&tx) {
                    log_warn!("niri event-stream 中断: {err}");
                }
                std::thread::sleep(RECONNECT_DELAY);
                // 断线期间可能错过事件，重连后补一次全量状态。
                if !client.push_snapshot(&tx) {
                    return;
                }
            }
        });
        Ok(rx)
    }
}

/// 便宜的预过滤：WindowsChanged 一行可能是几十 KB，
/// 没必要为丢弃的事件把每一行都反序列化。
fn is_relevant(line: &str) -> bool {
    line.contains("\"WorkspacesChanged\"")
        || line.contains("\"WorkspaceActivated\"")
        || line.contains("\"WindowFocusChanged\"")
        || line.contains("\"WindowsChanged\"")
        || line.contains("\"WindowOpenedOrChanged\"")
        || line.contains("\"WindowClosed\"")
        || line.contains("\"OutputsChanged\"")
}

#[derive(Debug, Deserialize)]
struct RawWorkspace {
    id: u64,
    idx: u8,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    output: Option<String>,
    #[serde(default)]
    is_active: bool,
    #[serde(default)]
    is_focused: bool,
    #[serde(default)]
    is_urgent: bool,
}

impl From<RawWorkspace> for Workspace {
    fn from(raw: RawWorkspace) -> Self {
        Self {
            id: raw.id,
            idx: raw.idx,
            name: raw.name,
            output: raw.output,
            is_active: raw.is_active,
            is_focused: raw.is_focused,
            is_urgent: raw.is_urgent,
        }
    }
}

#[derive(Debug, Deserialize)]
struct RawWindow {
    id: u64,
    #[serde(default)]
    title: String,
    #[serde(default)]
    app_id: String,
    #[serde(default)]
    pid: Option<u32>,
    #[serde(default)]
    workspace_id: Option<u64>,
    #[serde(default)]
    is_focused: bool,
    #[serde(default)]
    is_floating: bool,
    #[serde(default)]
    is_urgent: bool,
}

impl From<RawWindow> for Window {
    fn from(raw: RawWindow) -> Self {
        Self {
            id: raw.id,
            title: raw.title,
            app_id: raw.app_id,
            pid: raw.pid,
            workspace_id: raw.workspace_id,
            is_focused: raw.is_focused,
            is_floating: raw.is_floating,
            is_urgent: raw.is_urgent,
        }
    }
}

#[derive(Debug, Deserialize)]
struct RawLogical {
    #[serde(default)]
    x: i32,
    #[serde(default)]
    y: i32,
    #[serde(default)]
    width: u32,
    #[serde(default)]
    height: u32,
    #[serde(default = "default_scale")]
    scale: f64,
    #[serde(default)]
    transform: String,
}

fn default_scale() -> f64 {
    1.0
}

#[derive(Debug, Deserialize)]
struct RawOutput {
    name: String,
    #[serde(default)]
    logical: Option<RawLogical>,
}

pub(crate) fn parse_workspaces(value: &Value) -> Result<Vec<Workspace>> {
    let raw: Vec<RawWorkspace> = serde_json::from_value(value.clone())?;
    let mut list: Vec<Workspace> = raw.into_iter().map(Workspace::from).collect();
    list.sort_by_key(|workspace| workspace.idx);
    Ok(list)
}

pub(crate) fn parse_windows(value: &Value) -> Result<Vec<Window>> {
    let raw: Vec<RawWindow> = serde_json::from_value(value.clone())?;
    let mut list: Vec<Window> = raw.into_iter().map(Window::from).collect();
    list.sort_by_key(|window| window.id);
    Ok(list)
}

pub(crate) fn parse_outputs(value: &Value) -> Result<Vec<Output>> {
    let map = value
        .as_object()
        .ok_or_else(|| Error::Compositor("outputs 响应不是对象".to_string()))?;
    let mut list = Vec::new();
    for (name, raw) in map {
        let raw: RawOutput = serde_json::from_value(raw.clone())?;
        let Some(logical) = raw.logical else {
            continue; // 关闭的输出没有 logic 几何
        };
        list.push(Output {
            name: if raw.name.is_empty() {
                name.clone()
            } else {
                raw.name
            },
            x: logical.x,
            y: logical.y,
            width: logical.width,
            height: logical.height,
            scale: logical.scale,
            transform: logical.transform,
        });
    }
    list.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(list)
}

/// 把一行 event-stream JSON 映射成 [`Event`]；无关事件返回 `None`。
pub(crate) fn parse_event(line: &str) -> Option<Event> {
    let value: Value = serde_json::from_str(line).ok()?;

    if let Some(payload) = value.get("WorkspacesChanged") {
        let list = parse_workspaces(payload.get("workspaces")?).ok()?;
        return Some(Event::WorkspacesChanged(list));
    }
    if let Some(payload) = value.get("WorkspaceActivated") {
        return Some(Event::WorkspaceActivated {
            id: payload.get("id")?.as_u64()?,
            focused: payload.get("focused").and_then(Value::as_bool)?,
        });
    }
    if let Some(payload) = value.get("WindowFocusChanged") {
        return Some(Event::WindowFocusChanged(payload.get("id")?.as_u64()));
    }
    if value.get("WindowOpenedOrChanged").is_some() {
        return Some(Event::WindowOpenedOrChanged);
    }
    if let Some(payload) = value.get("WindowClosed") {
        let id = payload
            .get("id")
            .and_then(Value::as_u64)
            .unwrap_or_default();
        return Some(Event::WindowClosed(id));
    }
    if let Some(payload) = value.get("WindowsChanged") {
        let list = parse_windows(payload.get("windows")?).ok()?;
        return Some(Event::WindowsChanged(list));
    }
    if value.get("OutputsChanged").is_some() {
        return Some(Event::OutputsChanged);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORKSPACES: &str = r#"[
        {"id":2,"idx":2,"name":null,"output":"Virtual-1","is_urgent":false,
         "is_active":false,"is_focused":false,"active_window_id":null},
        {"id":1,"idx":1,"name":"main","output":"Virtual-1","is_urgent":true,
         "is_active":true,"is_focused":true,"active_window_id":3}
    ]"#;

    const WINDOWS: &str = r#"[
        {"id":42,"title":"Yimi 设置","app_id":"yimi-settings","pid":124246,
         "workspace_id":1,"is_focused":false,"is_floating":false,"is_urgent":false},
        {"id":3,"title":"Firefox","app_id":"firefox-esr","pid":null,
         "workspace_id":null,"is_focused":true,"is_floating":true,"is_urgent":true}
    ]"#;

    const OUTPUTS: &str = r#"{
        "Virtual-1":{"name":"Virtual-1","logical":{"x":0,"y":0,"width":1920,
            "height":1080,"scale":1.5,"transform":"Normal"}},
        "HDMI-A-1":{"name":"HDMI-A-1"}
    }"#;

    #[test]
    fn workspaces_are_sorted_by_index_and_keep_flags() {
        let value: Value = serde_json::from_str(WORKSPACES).unwrap();
        let list = parse_workspaces(&value).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].idx, 1);
        assert_eq!(list[0].name.as_deref(), Some("main"));
        assert!(list[0].is_focused);
        assert!(list[0].is_urgent);
        assert_eq!(list[1].output.as_deref(), Some("Virtual-1"));
    }

    #[test]
    fn windows_keep_nullable_fields() {
        let value: Value = serde_json::from_str(WINDOWS).unwrap();
        let list = parse_windows(&value).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].id, 3);
        assert_eq!(list[0].workspace_id, None);
        assert_eq!(list[0].pid, None);
        assert!(list[0].is_floating);
        assert_eq!(list[1].app_id, "yimi-settings");
        assert_eq!(list[1].pid, Some(124246));
    }

    #[test]
    fn outputs_skip_disabled_outputs() {
        let value: Value = serde_json::from_str(OUTPUTS).unwrap();
        let list = parse_outputs(&value).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].name, "Virtual-1");
        assert_eq!(list[0].width, 1920);
        assert_eq!(list[0].scale, 1.5);
    }

    #[test]
    fn events_map_to_typed_variants() {
        let line = r#"{"WorkspacesChanged":{"workspaces":[{"id":1,"idx":1,"is_active":true,"is_focused":true}]}}"#;
        match parse_event(line) {
            Some(Event::WorkspacesChanged(list)) => {
                assert_eq!(list.len(), 1);
                assert!(list[0].is_focused);
            }
            other => panic!("意外事件: {other:?}"),
        }

        let focus = r#"{"WindowFocusChanged":{"id":7}}"#;
        assert_eq!(parse_event(focus), Some(Event::WindowFocusChanged(Some(7))));

        let focus_none = r#"{"WindowFocusChanged":{"id":null}}"#;
        assert_eq!(
            parse_event(focus_none),
            Some(Event::WindowFocusChanged(None))
        );

        let activated = r#"{"WorkspaceActivated":{"id":2,"focused":true}}"#;
        assert_eq!(
            parse_event(activated),
            Some(Event::WorkspaceActivated {
                id: 2,
                focused: true
            })
        );

        assert_eq!(parse_event(r#"{"ConfigLoaded":{}}"#), None);
    }

    #[test]
    fn irrelevant_lines_are_filtered_before_parsing() {
        assert!(is_relevant(r#"{"WindowsChanged":{"windows":[]}}"#));
        assert!(!is_relevant(r#"{"CastsChanged":{"casts":[]}}"#));
    }
}
