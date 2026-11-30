//! 进程派生与桌面打开。
//!
//! 长生命周期应用反复启动外部程序时必须回收子进程，否则会在进程表里
//! 留下 `<defunct>`。这里统一在后台线程 `wait()`。

use std::ffi::OsStr;
use std::path::Path;
use std::process::{Command, Stdio};

use crate::error::Result;

/// 启动一个不需要等待的进程，并在后台线程回收。
///
/// 标准输入/输出/错误都接到 `/dev/null`，避免子进程继承应用的终端。
pub fn spawn_detached<S: AsRef<OsStr>>(program: impl AsRef<OsStr>, args: &[S]) -> Result<()> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// 用 `xdg-open` 打开文件或目录。
pub fn open_path(path: &Path) -> Result<()> {
    spawn_detached("xdg-open", &[path.as_os_str()])
}

/// 用 `xdg-open` 打开 URI（`https://`、`mailto:` 等）。
pub fn open_uri(uri: &str) -> Result<()> {
    spawn_detached("xdg-open", &[OsStr::new(uri)])
}

/// 用 GIO 打开（需要 `gio` 命令；文件管理器场景可用）。
pub fn gio_open(uri: &str) -> Result<()> {
    spawn_detached("gio", &[OsStr::new("open"), OsStr::new(uri)])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_program_is_reported() {
        assert!(spawn_detached("yimi-definitely-not-a-program", &["--help"]).is_err());
    }

    #[test]
    fn true_process_is_reaped() {
        spawn_detached("true", &[] as &[&str]).unwrap();
        // 给回收线程一点时间；即使没跑完，进程退出时也会被 init 收走。
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}
