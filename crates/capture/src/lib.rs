//! Yimi 截图/取色适配层。
//!
//! Screenshot、Color Picker、Screen Recorder 共用。GTK 侧只负责选路径、
//! 显示预览；真正调用合成器后端的是这里。当前实现：
//!
//! - [`NiriCapture`]：`niri msg action screenshot-*` / `niri msg pick-color`。
//! - [`GrimCapture`]：grim + slurp 兜底（grim 的窗口截图没有等价命令，
//!   返回 [`Error::Unsupported`]）。
//!
//! 未来 Smithay 合成器实现同一个 [`CaptureBackend`]，应用不需要改。
//!
//! 许可证：MIT。

mod grim;
mod niri;

use std::path::{Path, PathBuf};
use std::time::Duration;

pub use grim::GrimCapture;
pub use niri::NiriCapture;

/// 屏幕/窗口截图默认等待文件出现的时限。
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(10);

/// 区域截图要等用户拖框，默认给 2 分钟。
pub const REGION_TIMEOUT: Duration = Duration::from_secs(120);

/// 截图模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureMode {
    Screen,
    /// `id` 为 niri 窗口 id；`None` 表示当前聚焦窗口。
    Window {
        id: Option<u64>,
    },
    /// 打开合成器的区域选择 UI。
    Region,
}

/// 一次截图请求。
#[derive(Debug, Clone)]
pub struct CaptureRequest {
    pub mode: CaptureMode,
    /// 必须是绝对路径；文件不能事先存在，避免把旧文件当成新截图。
    pub path: PathBuf,
    pub show_pointer: bool,
}

impl CaptureRequest {
    pub fn new(mode: CaptureMode, path: impl Into<PathBuf>) -> Result<Self> {
        let path = path.into();
        if !path.is_absolute() {
            return Err(Error::InvalidPath(path));
        }
        Ok(Self {
            mode,
            path,
            show_pointer: false,
        })
    }

    pub fn show_pointer(mut self, show_pointer: bool) -> Self {
        self.show_pointer = show_pointer;
        self
    }
}

/// 取到的颜色，sRGB 0–255。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Color {
    pub fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    /// `#rrggbb`。
    pub fn to_hex(self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }
}

/// 合成器截图后端。
pub trait CaptureBackend {
    fn name(&self) -> &'static str;

    /// 截图并把文件写到 `request.path`，返回实际路径。
    fn capture(&self, request: &CaptureRequest) -> Result<PathBuf>;

    /// 进入取色模式；用户取消时返回 [`Error::NoColor`]。
    fn pick_color(&self) -> Result<Color>;
}

/// 选择可用的后端：niri 会话优先，其次 grim。
///
/// 不能只看 `niri` 二进制是否存在：切到 Umbriel 后 niri 仍可能留在 PATH 里，
/// 但 `NIRI_SOCKET` 不存在，niri IPC 会失败。以会话环境变量为准。
pub fn probe() -> Result<Box<dyn CaptureBackend + Send + Sync>> {
    if std::env::var_os("NIRI_SOCKET").is_some() && program_exists("niri") {
        Ok(Box::new(NiriCapture::new()))
    } else if program_exists("grim") && program_exists("slurp") {
        Ok(Box::new(GrimCapture::new()))
    } else {
        Err(Error::MissingProgram(
            "niri（NIRI_SOCKET）或 grim + slurp".to_string(),
        ))
    }
}

/// 截图错误。
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("I/O 错误：{0}")]
    Io(#[from] std::io::Error),

    #[error("截图路径必须是绝对路径：{}", .0.display())]
    InvalidPath(PathBuf),

    #[error("目标文件已存在，拒绝覆盖：{}", .0.display())]
    AlreadyExists(PathBuf),

    #[error("找不到命令：{0}")]
    MissingProgram(String),

    #[error("命令 {program} 失败（{status}）：{stderr}")]
    CommandFailed {
        program: String,
        status: String,
        stderr: String,
    },

    #[error("等待截图文件超时（{} 秒）：{}", seconds, path.display())]
    Timeout { path: PathBuf, seconds: u64 },

    #[error("用户取消了取色")]
    NoColor,

    #[error("无法解析合成器输出：{0}")]
    Parse(String),

    #[error("{0}")]
    Unsupported(&'static str),
}

/// 截图结果别名。
pub type Result<T> = std::result::Result<T, Error>;

pub(crate) fn validate_request(request: &CaptureRequest) -> Result<()> {
    if !request.path.is_absolute() {
        return Err(Error::InvalidPath(request.path.clone()));
    }
    if request.path.exists() {
        return Err(Error::AlreadyExists(request.path.clone()));
    }
    if let Some(parent) = request.path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    Ok(())
}

pub(crate) fn timeout_for(mode: CaptureMode) -> Duration {
    match mode {
        CaptureMode::Region => REGION_TIMEOUT,
        _ => DEFAULT_TIMEOUT,
    }
}

pub(crate) fn wait_for_file(path: &Path, timeout: Duration) -> Result<()> {
    let started = std::time::Instant::now();
    let poll = Duration::from_millis(25);
    loop {
        match std::fs::metadata(path) {
            Ok(metadata) if metadata.len() > 0 => return Ok(()),
            _ if started.elapsed() >= timeout => {
                return Err(Error::Timeout {
                    path: path.to_path_buf(),
                    seconds: timeout.as_secs(),
                })
            }
            _ => std::thread::sleep(poll),
        }
    }
}

pub(crate) fn run(program: &str, args: &[String]) -> Result<std::process::Output> {
    let output = std::process::Command::new(program)
        .args(args)
        .output()
        .map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                Error::MissingProgram(program.to_string())
            } else {
                Error::Io(error)
            }
        })?;
    if !output.status.success() {
        return Err(Error::CommandFailed {
            program: program.to_string(),
            status: output
                .status
                .code()
                .map(|code| format!("exit {code}"))
                .unwrap_or_else(|| "signal".to_string()),
            stderr: String::from_utf8_lossy(&output.stderr).trim().to_string(),
        });
    }
    Ok(output)
}

pub(crate) fn program_exists(name: &str) -> bool {
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path).any(|dir| {
        let candidate = dir.join(name);
        candidate.is_file()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_requires_absolute_path() {
        assert!(matches!(
            CaptureRequest::new(CaptureMode::Screen, "relative.png"),
            Err(Error::InvalidPath(_))
        ));
        let request = CaptureRequest::new(CaptureMode::Screen, "/tmp/yimi-shot.png").unwrap();
        assert!(request.path.is_absolute());
        assert!(!request.show_pointer);
    }

    #[test]
    fn color_formats_as_hex() {
        assert_eq!(Color::new(0, 15, 255).to_hex(), "#000fff");
    }

    #[test]
    fn wait_for_file_times_out() {
        let path = std::env::temp_dir().join(format!(
            "yimi-capture-missing-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let error = wait_for_file(&path, Duration::from_millis(30)).unwrap_err();
        assert!(matches!(error, Error::Timeout { .. }));
    }

    #[test]
    fn probe_finds_niri_in_a_yimi_session() {
        // 单元测试可能在没有 niri 的 CI 里跑；这里只验证探测不 panic。
        let _ = probe();
    }
}
