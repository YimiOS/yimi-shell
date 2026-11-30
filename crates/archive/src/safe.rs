//! 归档条目路径清洗。
//!
//! 压缩包里的名字是不可信输入：绝对路径、`..`、Windows 分隔符、空组件都
//! 必须在落盘前拒绝。调用方只把返回的相对路径 join 到目标目录。

use std::path::{Component, Path, PathBuf};

use crate::Error;

/// 把归档条目名变成安全的相对路径。
pub fn safe_relative_path(raw: &Path) -> Result<PathBuf, Error> {
    let display = raw.to_string_lossy().into_owned();
    if raw.as_os_str().is_empty() {
        return Err(Error::UnsafeEntry {
            entry: display,
            reason: "空路径",
        });
    }
    if raw.is_absolute() {
        return Err(Error::UnsafeEntry {
            entry: display,
            reason: "绝对路径",
        });
    }

    let mut safe = PathBuf::new();
    for component in raw.components() {
        match component {
            Component::CurDir => {}
            Component::Normal(part) => {
                let text = part.to_string_lossy();
                if text.contains('\\') {
                    return Err(Error::UnsafeEntry {
                        entry: display,
                        reason: "包含 Windows 路径分隔符",
                    });
                }
                safe.push(part);
            }
            Component::ParentDir => {
                return Err(Error::UnsafeEntry {
                    entry: display,
                    reason: "包含 ..",
                })
            }
            Component::RootDir | Component::Prefix(_) => {
                return Err(Error::UnsafeEntry {
                    entry: display,
                    reason: "绝对路径",
                })
            }
        }
    }

    if safe.as_os_str().is_empty() {
        return Err(Error::UnsafeEntry {
            entry: display,
            reason: "清洗后为空",
        });
    }
    Ok(safe)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normal_paths_are_kept() {
        assert_eq!(
            safe_relative_path(Path::new("docs/readme.txt")).unwrap(),
            PathBuf::from("docs/readme.txt")
        );
        assert_eq!(
            safe_relative_path(Path::new("./docs//readme.txt")).unwrap(),
            PathBuf::from("docs/readme.txt")
        );
    }

    #[test]
    fn traversal_and_absolute_paths_are_rejected() {
        for bad in [
            "../evil",
            "a/../../evil",
            "/etc/passwd",
            "..",
            ".",
            "",
            "a\\..\\evil",
            "C:\\Windows\\evil",
        ] {
            assert!(
                safe_relative_path(Path::new(bad)).is_err(),
                "{bad:?} 应该被拒绝"
            );
        }
    }
}
