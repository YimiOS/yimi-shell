//! 配置文件读写：TOML/JSON、原子替换、0600 权限。
//!
//! 配置写坏一次就够让用户丢掉全部设置，所以写入统一走
//! “同目录临时文件 → fsync → rename”。临时文件用 `create_new`，不会覆盖
//! 别的进程正在写的文件。

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use serde::Serialize;

use crate::error::{Error, Result};

/// 读取 TOML；文件不存在返回 `Ok(None)`。
pub fn read_toml<T: DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(toml::from_str(&text)?)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(Error::Io(error)),
    }
}

/// 读取 JSON；文件不存在返回 `Ok(None)`。
pub fn read_json<T: DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(serde_json::from_str(&text)?)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(Error::Io(error)),
    }
}

/// 原子写 TOML。
pub fn write_toml_atomic<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let text = toml::to_string_pretty(value)?;
    write_atomic(path, text.as_bytes())
}

/// 原子写 JSON。
pub fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let text = serde_json::to_string_pretty(value)?;
    write_atomic(path, text.as_bytes())
}

/// 原子写任意字节；文件权限强制 0600，父目录按需创建。
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent)?;
    }

    let temp = unique_temp_path(path);
    let result = (|| -> Result<()> {
        let mut file = open_private_create(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, path)?;
        // rename 之后同步父目录，崩溃时也能看到新文件名；失败不影响数据。
        if let Some(parent) = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            if let Ok(dir) = File::open(parent) {
                let _ = dir.sync_all();
            }
        }
        Ok(())
    })();

    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

/// 追加打开的私有日志文件（不存在时创建，0600）。
pub(crate) fn open_private_append(path: &Path) -> Result<File> {
    let file = OpenOptions::new().append(true).create(true).open(path)?;
    set_private(&file)?;
    Ok(file)
}

fn open_private_create(path: &Path) -> Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options.open(path)?;
    set_private(&file)?;
    Ok(file)
}

fn set_private(file: &File) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = file.metadata()?.permissions();
        permissions.set_mode(0o600);
        file.set_permissions(permissions)?;
    }
    Ok(())
}

fn unique_temp_path(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "config".to_string());
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    path.with_file_name(format!(".{name}.tmp-{}-{stamp}", std::process::id()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::{Deserialize, Serialize};

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct Demo {
        counter: u32,
        name: String,
    }

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir()
                .join(format!("yimi-config-{tag}-{}-{stamp}", std::process::id()));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn join(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn toml_round_trip_creates_parents_and_private_file() {
        let dir = TempDir::new("toml");
        let path = dir.join("nested/config.toml");
        let value = Demo {
            counter: 7,
            name: "yimi".into(),
        };

        write_toml_atomic(&path, &value).unwrap();
        assert_eq!(read_toml::<Demo>(&path).unwrap(), Some(value));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        let leftovers: Vec<_> = fs::read_dir(path.parent().unwrap())
            .unwrap()
            .filter_map(|entry| entry.ok())
            .filter(|entry| entry.file_name().to_string_lossy().contains(".tmp-"))
            .collect();
        assert!(leftovers.is_empty());
    }

    #[test]
    fn missing_file_is_none_and_invalid_toml_is_an_error() {
        let dir = TempDir::new("missing");
        assert_eq!(read_toml::<Demo>(&dir.join("none.toml")).unwrap(), None);

        let path = dir.join("broken.toml");
        fs::write(&path, "not = [valid").unwrap();
        assert!(read_toml::<Demo>(&path).is_err());
    }

    #[test]
    fn json_round_trip_and_replacement() {
        let dir = TempDir::new("json");
        let path = dir.join("config.json");
        let first = Demo {
            counter: 1,
            name: "a".into(),
        };
        write_json_atomic(&path, &first).unwrap();
        assert_eq!(read_json::<Demo>(&path).unwrap(), Some(first));

        let second = Demo {
            counter: 2,
            name: "b".into(),
        };
        write_json_atomic(&path, &second).unwrap();
        assert_eq!(read_json::<Demo>(&path).unwrap(), Some(second));
    }
}
