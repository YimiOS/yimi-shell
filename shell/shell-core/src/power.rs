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
            // 注销必须同时适配 niri 和自研合成器：niri 用它的 quit action，
            // Smithay 会话没有 niri，改为结束当前 logind session。
            PowerAction::Logout => {
                if std::env::var("YIMI_COMPOSITOR").as_deref() == Ok("smithay") {
                    match std::env::var("XDG_SESSION_ID") {
                        Ok(session) => {
                            // fcitx5's SIGTERM handler can block in its config
                            // save path for logind's full stop timeout (~90s),
                            // and the compositor may ignore logind's TERM while
                            // it is blocked in DRM. Ask fcitx to exit, then
                            // force it, start logind, and finally kill the
                            // compositor if the session still has not ended.
                            let script = "timeout 1 fcitx5-remote -e 2>/dev/null || true; \
                                pkill -KILL -x fcitx5 2>/dev/null || true; \
                                loginctl terminate-session \"$1\" & \
                                sleep 2; \
                                pkill -KILL -x yimi-compositor 2>/dev/null || true";
                            spawn_process("sh", &["-c", script, "yimi-logout", &session])
                        }
                        Err(_) => spawn_process("systemctl", &["--user", "exit"]),
                    }
                } else {
                    spawn_process("niri", &["msg", "action", "quit", "--skip-confirmation"])
                }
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
