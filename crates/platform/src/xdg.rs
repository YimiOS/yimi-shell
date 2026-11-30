//! XDG 基础目录。
//!
//! 应用不要自己拼 `~/.config`；用 [`XdgDirs`] 统一处理环境变量与测试注入。
//! 目录按 [XDG Base Directory Specification] 解析，`XDG_*_HOME` 为空时回退默认值。
//!
//! [XDG Base Directory Specification]: https://specifications.freedesktop.org/basedir-spec/latest/

use std::path::{Path, PathBuf};

use crate::APP_NAMESPACE;

/// 一组 XDG 目录。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XdgDirs {
    config_home: PathBuf,
    data_home: PathBuf,
    state_home: PathBuf,
    cache_home: PathBuf,
    runtime_dir: Option<PathBuf>,
}

impl XdgDirs {
    /// 从当前进程环境解析；`HOME` 缺失时使用 `.`（不应发生在桌面会话里）。
    pub fn from_env() -> Self {
        let home = std::env::var_os("HOME")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        Self {
            config_home: env_path("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config")),
            data_home: env_path("XDG_DATA_HOME").unwrap_or_else(|| home.join(".local/share")),
            state_home: env_path("XDG_STATE_HOME").unwrap_or_else(|| home.join(".local/state")),
            cache_home: env_path("XDG_CACHE_HOME").unwrap_or_else(|| home.join(".cache")),
            runtime_dir: env_path("XDG_RUNTIME_DIR"),
        }
    }

    /// 显式构造，测试或多用户工具用。
    pub fn new(
        config_home: impl Into<PathBuf>,
        data_home: impl Into<PathBuf>,
        state_home: impl Into<PathBuf>,
        cache_home: impl Into<PathBuf>,
        runtime_dir: Option<PathBuf>,
    ) -> Self {
        Self {
            config_home: config_home.into(),
            data_home: data_home.into(),
            state_home: state_home.into(),
            cache_home: cache_home.into(),
            runtime_dir,
        }
    }

    /// 以某个 HOME 为根构造默认目录，方便测试/沙箱。
    pub fn with_home(home: impl AsRef<Path>) -> Self {
        let home = home.as_ref();
        Self {
            config_home: home.join(".config"),
            data_home: home.join(".local/share"),
            state_home: home.join(".local/state"),
            cache_home: home.join(".cache"),
            runtime_dir: None,
        }
    }

    pub fn config_home(&self) -> &Path {
        &self.config_home
    }

    pub fn data_home(&self) -> &Path {
        &self.data_home
    }

    pub fn state_home(&self) -> &Path {
        &self.state_home
    }

    pub fn cache_home(&self) -> &Path {
        &self.cache_home
    }

    pub fn runtime_dir(&self) -> Option<&Path> {
        self.runtime_dir.as_deref()
    }

    /// `~/.config/yimi/<app>`。
    pub fn app_config_dir(&self, app: &str) -> PathBuf {
        self.config_home.join(APP_NAMESPACE).join(app)
    }

    /// `~/.local/share/yimi/<app>`。
    pub fn app_data_dir(&self, app: &str) -> PathBuf {
        self.data_home.join(APP_NAMESPACE).join(app)
    }

    /// `~/.local/state/yimi/<app>`。
    pub fn app_state_dir(&self, app: &str) -> PathBuf {
        self.state_home.join(APP_NAMESPACE).join(app)
    }

    /// `~/.cache/yimi/<app>`。
    pub fn app_cache_dir(&self, app: &str) -> PathBuf {
        self.cache_home.join(APP_NAMESPACE).join(app)
    }

    /// 默认配置文件路径：`~/.config/yimi/<app>/config.toml`。
    pub fn app_config_file(&self, app: &str) -> PathBuf {
        self.app_config_dir(app).join("config.toml")
    }

    /// 默认日志路径：`~/.local/state/yimi/<app>/log`。
    pub fn app_log_path(&self, app: &str) -> PathBuf {
        self.app_state_dir(app).join("log")
    }
}

fn env_path(key: &str) -> Option<PathBuf> {
    std::env::var_os(key)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_paths_follow_the_yimi_convention() {
        let dirs = XdgDirs::new("/cfg", "/data", "/state", "/cache", None);
        assert_eq!(
            dirs.app_config_file("terminal"),
            PathBuf::from("/cfg/yimi/terminal/config.toml")
        );
        assert_eq!(
            dirs.app_log_path("terminal"),
            PathBuf::from("/state/yimi/terminal/log")
        );
        assert_eq!(
            dirs.app_cache_dir("terminal"),
            PathBuf::from("/cache/yimi/terminal")
        );
        assert_eq!(
            dirs.app_data_dir("terminal"),
            PathBuf::from("/data/yimi/terminal")
        );
        assert!(dirs.runtime_dir().is_none());
    }

    #[test]
    fn with_home_uses_standard_fallbacks() {
        let dirs = XdgDirs::with_home("/home/tester");
        assert_eq!(dirs.config_home(), Path::new("/home/tester/.config"));
        assert_eq!(dirs.data_home(), Path::new("/home/tester/.local/share"));
        assert_eq!(dirs.state_home(), Path::new("/home/tester/.local/state"));
        assert_eq!(dirs.cache_home(), Path::new("/home/tester/.cache"));
    }
}
