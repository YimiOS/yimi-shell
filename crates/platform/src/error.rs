//! 统一错误类型。应用不要 `unwrap()`，把错误交给 appkit 的错误横幅。

/// Yimi 平台层错误。
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("I/O 错误：{0}")]
    Io(#[from] std::io::Error),

    #[error("TOML 解析失败：{0}")]
    TomlDecode(#[from] toml::de::Error),

    #[error("TOML 序列化失败：{0}")]
    TomlEncode(#[from] toml::ser::Error),

    #[error("JSON 错误：{0}")]
    Json(#[from] serde_json::Error),

    #[error("D-Bus 错误：{0}")]
    Dbus(#[from] zbus::Error),

    #[error("{0}")]
    Message(String),
}

/// 平台层结果。
pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    /// 构造一条给用户看的错误。
    pub fn msg(message: impl Into<String>) -> Self {
        Self::Message(message.into())
    }
}
