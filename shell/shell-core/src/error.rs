//! 统一错误类型。
//!
//! Shell 是常驻进程：任何后台失败都只能记录并降级，不能把进程带崩。
//! 因此这里刻意不提供 `unwrap()` 友好的 `Option` 包装，调用方必须显式处理。

use std::fmt;

/// Shell 核心库的统一错误。
#[derive(Debug)]
pub enum Error {
    /// 子进程启动/等待失败。
    Io(std::io::Error),
    /// 解析 JSON 失败。
    Json(serde_json::Error),
    /// 合成器 IPC 返回了非零状态或无法解析的响应。
    Compositor(String),
    /// 运行环境缺少必需组件（session bus、设备文件等）。
    Unavailable(String),
    /// 其他错误。
    Other(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(err) => write!(f, "IO 错误: {err}"),
            Error::Json(err) => write!(f, "JSON 解析失败: {err}"),
            Error::Compositor(msg) => write!(f, "合成器错误: {msg}"),
            Error::Unavailable(msg) => write!(f, "不可用: {msg}"),
            Error::Other(msg) => write!(f, "{msg}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io(err) => Some(err),
            Error::Json(err) => Some(err),
            _ => None,
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(err: std::io::Error) -> Self {
        Error::Io(err)
    }
}

impl From<serde_json::Error> for Error {
    fn from(err: serde_json::Error) -> Self {
        Error::Json(err)
    }
}

pub type Result<T> = std::result::Result<T, Error>;
