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
            // Smithay 通过其私有 IPC 正常退出，不影响其他用户会话。
            PowerAction::Logout => {
                if std::env::var("YIMI_COMPOSITOR").as_deref() == Ok("smithay") {
                    std::thread::Builder::new()
                        .name("yimi-session-logout".into())
                        .spawn(|| {
                            let started = std::time::Instant::now();
                            let unix_ms = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .unwrap_or_default()
                                .as_millis();
                            log_info!("logout: sending session quit request unix_ms={unix_ms}");
                            let result =
                                crate::SmithayClient::from_env().and_then(|client| client.quit());
                            match result {
                                Ok(()) => log_info!(
                                    "logout: session quit acknowledged in {} ms",
                                    started.elapsed().as_millis()
                                ),
                                Err(err) => crate::log_warn!(
                                    "logout IPC failed after {} ms: {err}",
                                    started.elapsed().as_millis()
                                ),
                            }
                        })?;
                    Ok(())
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
