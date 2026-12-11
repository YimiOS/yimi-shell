//! 合成器抽象（`CompositorClient`）。
//!
//! UI 只认这里的类型；niri 专有的字段、事件名、命令行都封在
//! [`niri`] 适配器里。阶段 3 接 Smithay 时换一个实现即可，UI 不改。

pub mod niri;
pub mod smithay;

pub use niri::NiriClient;
pub use smithay::SmithayClient;

use async_channel::Receiver;

use crate::error::Result;

/// IPC 版本号。Shell 启动时校验，防止 UI 和 adapter 各说各话。
pub const IPC_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Workspace {
    pub id: u64,
    /// 显示/快捷键里用的 1-based 序号。
    pub idx: u8,
    pub name: Option<String>,
    pub output: Option<String>,
    pub is_active: bool,
    pub is_focused: bool,
    pub is_urgent: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Window {
    pub id: u64,
    pub title: String,
    /// Wayland app_id（X11 应用是 WM_CLASS）。
    pub app_id: String,
    pub pid: Option<u32>,
    pub workspace_id: Option<u64>,
    pub is_focused: bool,
    pub is_floating: bool,
    pub is_urgent: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Output {
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub scale: f64,
    pub transform: String,
}

/// 合成器事件。UI 用它增量更新，而不是定时轮询。
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    WorkspacesChanged(Vec<Workspace>),
    WorkspaceActivated {
        id: u64,
        focused: bool,
    },
    WindowFocusChanged(Option<u64>),
    WindowsChanged(Vec<Window>),
    /// niri 的增量窗口事件：新开/变化/关闭。UI 收到后重新查询窗口列表即可。
    WindowOpenedOrChanged,
    WindowClosed(u64),
    OutputsChanged,
}

/// Shell 需要的合成器能力。查询是同步的（毫秒级），
/// 命令是 fire-and-forget —— 常驻 Shell 不允许因为合成器慢而卡住主循环。
pub trait CompositorClient: Send + Sync {
    /// adapter 名字，用于日志与版本校验。
    fn name(&self) -> &'static str;

    /// 合成器版本字符串。
    fn version(&self) -> Result<String>;

    fn workspaces(&self) -> Result<Vec<Workspace>>;
    fn windows(&self) -> Result<Vec<Window>>;
    fn outputs(&self) -> Result<Vec<Output>>;

    /// 按 1-based 序号切换工作区（Panel 的工作区按钮）。
    fn focus_workspace(&self, idx: u8) -> Result<()>;
    fn focus_window(&self, id: u64) -> Result<()>;
    /// Ask Smithay for a one-use token tied to recent real user input.
    fn activation_token(&self) -> Result<Option<String>> {
        Ok(None)
    }
    fn close_window(&self, id: u64) -> Result<()>;

    /// 启动一个应用/命令，由 Shell 负责回收子进程。
    fn spawn_program(&self, program: &str, args: &[&str]) -> Result<()>;

    /// 订阅事件流。实现必须后台读 IPC，不能阻塞调用者。
    fn subscribe(&self) -> Result<Receiver<Event>>;
}
