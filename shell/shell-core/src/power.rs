//! 会话电源动作：注销、重启、关机。
//!
//! 全部 fire-and-forget：Shell 不应该等 `systemctl` 返回，
//! 否则 `poweroff` 成功后 Shell 会卡在一个永远不会有响应的子进程上。

use crate::{log_info, spawn_process, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerAction {
    Logout,
    Reboot,
    Shutdown,
}

impl PowerAction {
    pub fn label(self) -> &'static str {
        match self {
            PowerAction::Logout => "注销",
            PowerAction::Reboot => "重启",
            PowerAction::Shutdown => "关机",
        }
    }

    pub fn run(self) -> Result<()> {
        log_info!("power: {}", self.label());
        match self {
            // niri 的会话退出动作；不带确认对话框（确认由调用方负责）。
            PowerAction::Logout => {
                spawn_process("niri", &["msg", "action", "quit", "--skip-confirmation"])
            }
            PowerAction::Reboot => spawn_process("systemctl", &["reboot"]),
            PowerAction::Shutdown => spawn_process("systemctl", &["poweroff"]),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_are_stable() {
        assert_eq!(PowerAction::Logout.label(), "注销");
        assert_eq!(PowerAction::Reboot.label(), "重启");
        assert_eq!(PowerAction::Shutdown.label(), "关机");
    }
}
