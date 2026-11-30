//! Yimi 应用的平台层。
//!
//! 这里只放**不依赖 GTK**、所有原生应用都会重复写的系统胶水：
//!
//! - [`xdg`]：XDG 目录与应用目录约定（`~/.config/yimi/<app>` 等）。
//! - [`config`]：TOML/JSON 读取与原子写（0600）。
//! - [`spawn`]：后台进程回收、`xdg-open`。
//! - [`notify`]：`org.freedesktop.Notifications`。
//!
//! 业务逻辑、UI、GTK 类型都不要进这个 crate；需要显示的东西放
//! `yimi-appkit`，需要文件搜索/计算/截图/解压的放各自的共享 crate。
//!
//! 计划中的 MPRIS 服务端与 Secret Service keyring 尚未实现（Wave 3/4 才用到），
//! 不要在应用里假装它们可用。
//!
//! 许可证：MIT。

pub mod config;
pub mod error;
pub mod notify;
pub mod spawn;
pub mod xdg;

pub use config::{read_json, read_toml, write_atomic, write_json_atomic, write_toml_atomic};
pub use error::{Error, Result};
pub use xdg::XdgDirs;

/// 所有 Yimi 用户数据都放在这个命名空间下：`<xdg>/yimi/<app>/`。
pub const APP_NAMESPACE: &str = "yimi";

/// 打开（必要时轮转）某个应用的日志文件。
///
/// 日志是追加写、文件权限 0600；超过 `max_bytes` 时把旧文件改名为
/// `<file>.1`（覆盖上一份），避免长期运行把用户磁盘写满。目录创建失败
/// 会返回错误，调用方应回退到只写 stderr。
pub fn open_log_file(dirs: &XdgDirs, app: &str, max_bytes: u64) -> Result<std::fs::File> {
    let path = dirs.app_log_path(app);
    open_log_file_at(&path, max_bytes)
}

/// [`open_log_file`] 的可注入路径版本（测试/自定义日志位置用）。
pub fn open_log_file_at(path: &std::path::Path, max_bytes: u64) -> Result<std::fs::File> {
    use std::io::Write;

    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if max_bytes > 0 {
        if let Ok(metadata) = std::fs::metadata(path) {
            if metadata.len() > max_bytes {
                let name = path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "log".to_string());
                let rotated = path.with_file_name(format!("{name}.1"));
                // Windows 上 rename 不能覆盖，Linux 上可以；先删旧的更稳。
                let _ = std::fs::remove_file(&rotated);
                std::fs::rename(path, &rotated)?;
            }
        }
    }
    let mut file = config::open_private_append(path)?;
    let _ = writeln!(
        file,
        "--- yimi log {} pid={} ---",
        chrono_like_timestamp(),
        std::process::id()
    );
    Ok(file)
}

/// 不引入 chrono 的粗粒度时间戳：只用于日志分隔行，精度到秒。
fn chrono_like_timestamp() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};

    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    format!("unix:{secs}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[test]
    fn log_file_is_created_and_rotated() {
        let dir = std::env::temp_dir().join(format!(
            "yimi-platform-log-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let path = dir.join("log");
        let mut file = open_log_file_at(&path, 16).unwrap();
        use std::io::Write;
        writeln!(file, "0123456789abcdef0123456789abcdef").unwrap();
        drop(file);

        let mut file = open_log_file_at(&path, 16).unwrap();
        writeln!(file, "new").unwrap();
        drop(file);

        let mut content = String::new();
        std::fs::File::open(&path)
            .unwrap()
            .read_to_string(&mut content)
            .unwrap();
        assert!(content.contains("new"));
        assert!(!content.contains("0123456789abcdef0123456789abcdef"));
        assert!(path.with_file_name("log.1").exists());

        let _ = std::fs::remove_dir_all(dir);
    }
}
