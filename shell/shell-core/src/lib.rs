//! Yimi Shell 核心库。
//!
//! 这里放**不依赖 GTK** 的部分：合成器抽象、系统状态读取、托盘、
//! 应用目录、Dock 持久化。UI 只消费这些类型，因此 GTK 代码里
//! 不应该再出现 `niri msg`、`wpctl` 之类的直接调用。
//!
//! 许可证：MIT。

pub mod apps;
pub mod compositor;
pub mod dock;
pub mod error;
pub mod indicators;
pub mod launchpad;
pub mod logging;
pub mod menu;
pub mod power;
pub mod search;
pub mod sysinfo;
pub mod tray;

pub use compositor::{
    CompositorClient, Event, NiriClient, Output, SmithayClient, Window, Workspace,
};
pub use error::{Error, Result};
pub use menu::MenuNode;
pub use power::PowerAction;
pub use sysinfo::SystemInfo;
pub use tray::{IconPixmap, TrayEvent, TrayHost, TrayItem};

/// 按 `YIMI_COMPOSITOR` 选择适配器；Smithay 连接失败时退回 niri，
/// 这样合成器崩溃/重启不会让 Shell 起不来。
pub fn compositor_from_env() -> std::sync::Arc<dyn CompositorClient> {
    use std::sync::Arc;

    match std::env::var("YIMI_COMPOSITOR").as_deref() {
        Ok("smithay") => match SmithayClient::from_env() {
            Ok(client) => Arc::new(client),
            Err(err) => {
                log_warn!("Smithay IPC 不可用，回退 niri: {err}");
                Arc::new(NiriClient::new())
            }
        },
        _ => Arc::new(NiriClient::new()),
    }
}

/// 启动一个不需要 Shell 等待的进程，并在后台线程里 `wait()` 回收。
///
/// 常驻 Shell 反复启动应用时，不 reap 会在进程表里留下僵尸进程。
pub fn spawn_process(program: &str, args: &[&str]) -> Result<()> {
    let mut child = std::process::Command::new(program).args(args).spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// Spawn a child with an optional one-use Wayland activation token.
pub fn spawn_process_with_token(program: &str, args: &[&str], token: Option<&str>) -> Result<()> {
    let mut command = std::process::Command::new(program);
    command.args(args);
    if let Some(token) = token {
        command.env("XDG_ACTIVATION_TOKEN", token);
    }
    let mut child = command.spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}
