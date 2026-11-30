//! 系统菜单用到的只读系统信息。
//!
//! 只读 `/etc/os-release`、`/proc/sys/kernel/osrelease` 和环境变量，
//! 不跑 `uname` 子进程，也不依赖 `lsb_release`。

use std::fs;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SystemInfo {
    /// `/etc/os-release` 的 `PRETTY_NAME`，例如 `Debian GNU/Linux 13 (trixie)`。
    pub os_name: String,
    /// 内核版本，例如 `6.12.57-amd64`。
    pub kernel: String,
    /// `XDG_SESSION_TYPE`，通常为 `wayland`。
    pub session: String,
}

impl SystemInfo {
    pub fn collect() -> Self {
        Self {
            os_name: os_name(),
            kernel: kernel_version(),
            session: session_type(),
        }
    }
}

pub(crate) fn parse_os_release(text: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let value = line.strip_prefix("PRETTY_NAME=")?.trim();
        let value = value.trim_matches('"').trim();
        (!value.is_empty()).then(|| value.to_string())
    })
}

fn os_name() -> String {
    fs::read_to_string("/etc/os-release")
        .ok()
        .and_then(|text| parse_os_release(&text))
        .unwrap_or_else(|| "Linux".to_string())
}

fn kernel_version() -> String {
    fs::read_to_string("/proc/sys/kernel/osrelease")
        .map(|text| text.trim().to_string())
        .unwrap_or_default()
}

fn session_type() -> String {
    std::env::var("XDG_SESSION_TYPE").unwrap_or_else(|_| "wayland".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn os_release_prefers_pretty_name() {
        let text = "\
NAME=\"Debian GNU/Linux\"
VERSION=\"13 (trixie)\"
PRETTY_NAME=\"Debian GNU/Linux 13 (trixie)\"
ID=debian
";
        assert_eq!(
            parse_os_release(text).as_deref(),
            Some("Debian GNU/Linux 13 (trixie)")
        );
        assert_eq!(parse_os_release("ID=debian\n"), None);
        assert_eq!(parse_os_release("PRETTY_NAME=\"\"\n"), None);
    }

    #[test]
    fn collect_reads_real_kernel() {
        let info = SystemInfo::collect();
        assert!(!info.kernel.is_empty(), "内核版本不应为空");
        assert!(!info.os_name.is_empty());
    }
}
