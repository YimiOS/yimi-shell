//! 系统状态指示器：音量、网络、电池、输入法、通知。
//!
//! 和 Tauri Panel 的 `indicators.rs` 保持同一原则：**读不到就返回 `None`**，
//! 由 UI 隐藏对应图标，绝不返回假值（没电池就显示 100% 是撒谎）。

use std::path::Path;
use std::process::Command;

use crate::{log_warn, Result};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Volume {
    /// 0–100。
    pub percent: u8,
    pub muted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetworkKind {
    Wifi,
    Ethernet,
    Other(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Network {
    pub kind: NetworkKind,
    pub connected: bool,
    pub connection: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Battery {
    pub percent: u8,
    /// 充电中或已充满。
    pub charging: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ime {
    /// fcitx5 当前输入法名，例如 `pinyin`、`keyboard-us`。
    pub name: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Indicators {
    pub volume: Option<Volume>,
    pub network: Option<Network>,
    pub battery: Option<Battery>,
    pub ime: Option<Ime>,
    pub notifications: Option<u32>,
}

/// 读一轮所有指示器。单项失败只影响该项。
///
/// 五项各自 fork 子进程，串行要等最慢的 `nmcli`；并行后总耗时接近最慢一项。
pub fn read() -> Indicators {
    let (volume, network, battery, ime, notifications) = std::thread::scope(|scope| {
        let volume = scope.spawn(volume);
        let network = scope.spawn(network);
        let battery = scope.spawn(battery);
        let ime = scope.spawn(ime);
        let notifications = scope.spawn(notifications);
        (
            volume.join().unwrap_or(None),
            network.join().unwrap_or(None),
            battery.join().unwrap_or(None),
            ime.join().unwrap_or(None),
            notifications.join().unwrap_or(None),
        )
    });

    Indicators {
        volume,
        network,
        battery,
        ime,
        notifications,
    }
}

/// 静音/取消静音默认输出。
///
/// 用显式 `0`/`1` 而不是 `toggle`：这台主机的 PipeWire 版本上
/// `wpctl set-mute ... toggle` 不可靠（Tauri 版踩过）。
pub fn set_mute(muted: bool) -> Result<()> {
    crate::spawn_process(
        "wpctl",
        &[
            "set-mute",
            "@DEFAULT_AUDIO_SINK@",
            if muted { "1" } else { "0" },
        ],
    )
}

/// 切换输入法（fcitx5）。
pub fn toggle_ime() -> Result<()> {
    crate::spawn_process("fcitx5-remote", &["-t"])
}

pub fn volume() -> Option<Volume> {
    let output = Command::new("wpctl")
        .args(["get-volume", "@DEFAULT_AUDIO_SINK@"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    parse_volume(&String::from_utf8_lossy(&output.stdout))
}

/// 解析 `wpctl get-volume` 的输出，例如 `Volume: 0.42 [MUTED]`。
pub(crate) fn parse_volume(text: &str) -> Option<Volume> {
    let rest = text.split("Volume:").nth(1)?.trim_start();
    let mut parts = rest.split_whitespace();
    let level: f64 = parts.next()?.parse().ok()?;
    let muted = rest.contains("[MUTED]");
    let percent = (level * 100.0).round().clamp(0.0, 100.0) as u8;
    Some(Volume { percent, muted })
}

pub fn network() -> Option<Network> {
    let output = Command::new("nmcli")
        .args([
            "-t",
            "-f",
            "DEVICE,TYPE,STATE,CONNECTION",
            "device",
            "status",
        ])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    parse_device_status(&String::from_utf8_lossy(&output.stdout))
}

/// 解析 `nmcli -t device status`：`dev:type:state:connection`。
///
/// 跳过 loopback 与未连接设备；没有可用设备时返回 `None`（UI 隐藏图标）。
pub(crate) fn parse_device_status(text: &str) -> Option<Network> {
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let mut fields = line.splitn(4, ':');
        let _device = fields.next()?;
        let kind = fields.next()?;
        let state = fields.next()?;
        let connection = fields.next().unwrap_or("").trim();
        if kind == "loopback" || !state.starts_with("connected") {
            continue;
        }
        let kind = match kind {
            "wifi" => NetworkKind::Wifi,
            "ethernet" => NetworkKind::Ethernet,
            other => NetworkKind::Other(other.to_string()),
        };
        return Some(Network {
            kind,
            connected: true,
            connection: if connection.is_empty() {
                None
            } else {
                Some(connection.to_string())
            },
        });
    }
    None
}

pub fn battery() -> Option<Battery> {
    let entries = std::fs::read_dir("/sys/class/power_supply").ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if read_trimmed(&path.join("type")).as_deref() != Some("Battery") {
            continue;
        }
        let capacity = read_trimmed(&path.join("capacity"))?;
        let status = read_trimmed(&path.join("status")).unwrap_or_default();
        if let Some(battery) = parse_battery(&capacity, &status) {
            return Some(battery);
        }
    }
    None
}

pub(crate) fn parse_battery(capacity: &str, status: &str) -> Option<Battery> {
    let percent = capacity.trim().parse::<u16>().ok()?.min(100) as u8;
    Some(Battery {
        percent,
        charging: matches!(status.trim(), "Charging" | "Full"),
    })
}

pub fn ime() -> Option<Ime> {
    let output = Command::new("fcitx5-remote").arg("-n").output().ok()?;
    if !output.status.success() {
        return None;
    }
    let name = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if name.is_empty() {
        None
    } else {
        Some(Ime { name })
    }
}

pub fn notifications() -> Option<u32> {
    let output = Command::new("makoctl").arg("list").output().ok()?;
    if !output.status.success() {
        // mako 没跑：不是错误，只是没有通知来源。
        return None;
    }
    Some(count_notifications(&String::from_utf8_lossy(
        &output.stdout,
    )))
}

pub(crate) fn count_notifications(text: &str) -> u32 {
    text.lines()
        .filter(|line| line.trim_start().starts_with("Notification "))
        .count() as u32
}

fn read_trimmed(path: &Path) -> Option<String> {
    match std::fs::read_to_string(path) {
        Ok(text) => Some(text.trim().to_string()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => {
            log_warn!("读取 {} 失败: {err}", path.display());
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_parses_level_and_mute() {
        assert_eq!(
            parse_volume("Volume: 0.42\n"),
            Some(Volume {
                percent: 42,
                muted: false
            })
        );
        assert_eq!(
            parse_volume("Volume: 0.65 [MUTED]"),
            Some(Volume {
                percent: 65,
                muted: true
            })
        );
        assert_eq!(parse_volume("garbage"), None);
    }

    #[test]
    fn network_prefers_connected_non_loopback() {
        let text = "\
lo:loopback:connected (externally):lo
ens33:ethernet:connected:Wired connection 1
wlan0:wifi:disconnected:
";
        let network = parse_device_status(text).expect("应识别有线连接");
        assert_eq!(network.kind, NetworkKind::Ethernet);
        assert!(network.connected);
        assert_eq!(network.connection.as_deref(), Some("Wired connection 1"));
        assert_eq!(
            parse_device_status("lo:loopback:connected (externally):lo\n"),
            None
        );
    }

    #[test]
    fn battery_requires_capacity() {
        assert_eq!(
            parse_battery("87\n", "Discharging\n"),
            Some(Battery {
                percent: 87,
                charging: false
            })
        );
        assert!(parse_battery("87", "Charging").unwrap().charging);
        // 超过 100 的脏数据按 100 处理，不 panic。
        assert_eq!(parse_battery("250", "Full").unwrap().percent, 100);
        assert_eq!(parse_battery("n/a", "Charging"), None);
    }

    #[test]
    fn notifications_count_only_summary_lines() {
        let text = "\
Notification 392: Screenshot captured
  App name: niri
  Urgency: normal
Notification 389: Screenshot captured
  App name: niri
";
        assert_eq!(count_notifications(text), 2);
        assert_eq!(count_notifications(""), 0);
    }
}
