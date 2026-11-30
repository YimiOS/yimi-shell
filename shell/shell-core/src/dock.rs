//! Dock 持久化：`~/.config/yimi/dock.json` 的 `pinned` 数组。
//!
//! 语义与冻结的 Tauri Dock 保持一致：去空白、去控制字符、大小写不敏感去重、
//! 最多 32 项、原子写。改这里就等于改两条 Dock 的共同行为。

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

pub const MAX_PINNED: usize = 32;
const MAX_ID_LEN: usize = 128;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DockLayout {
    #[serde(default)]
    pub pinned: Vec<String>,
}

/// `$XDG_CONFIG_HOME/yimi/dock.json`，回退 `~/.config/yimi/dock.json`。
pub fn config_path() -> Result<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .ok_or_else(|| Error::Unavailable("HOME 与 XDG_CONFIG_HOME 都未设置".to_string()))?;
    Ok(base.join("yimi").join("dock.json"))
}

/// 读取并清洗固定项；文件不存在时返回空布局。
pub fn load() -> Result<DockLayout> {
    load_at(&config_path()?)
}

/// 清洗后写回；调用方拿到的是实际落盘的列表。
pub fn set_pinned(ids: Vec<String>) -> Result<Vec<String>> {
    let pinned = sanitize(ids);
    save_at(
        &config_path()?,
        &DockLayout {
            pinned: pinned.clone(),
        },
    )?;
    Ok(pinned)
}

pub fn pinned() -> Result<Vec<String>> {
    Ok(sanitize(load()?.pinned))
}

/// 追加一个固定项（已存在则保持原样），返回落盘后的列表。
pub fn pin(id: &str) -> Result<Vec<String>> {
    pin_at(&config_path()?, id)
}

/// 移除固定项（大小写不敏感），返回落盘后的列表。
pub fn unpin(id: &str) -> Result<Vec<String>> {
    unpin_at(&config_path()?, id)
}

pub(crate) fn pin_at(path: &Path, id: &str) -> Result<Vec<String>> {
    let mut ids = sanitize(load_at(path)?.pinned);
    if !ids.iter().any(|existing| existing.eq_ignore_ascii_case(id)) {
        ids.push(id.to_string());
    }
    let pinned = sanitize(ids);
    save_at(
        path,
        &DockLayout {
            pinned: pinned.clone(),
        },
    )?;
    Ok(pinned)
}

pub(crate) fn unpin_at(path: &Path, id: &str) -> Result<Vec<String>> {
    let pinned: Vec<String> = sanitize(load_at(path)?.pinned)
        .into_iter()
        .filter(|existing| !existing.eq_ignore_ascii_case(id))
        .collect();
    save_at(
        path,
        &DockLayout {
            pinned: pinned.clone(),
        },
    )?;
    Ok(pinned)
}

/// 规范化固定项列表。
///
/// 规则来自 `apps/dock/src-tauri/src/lib.rs::sanitize_pinned`：
/// 顺序保留、大小写不敏感去重、超出上限截断。
pub fn sanitize(ids: Vec<String>) -> Vec<String> {
    let mut result = Vec::new();
    let mut seen = HashSet::new();
    for id in ids {
        let id = id.trim();
        if id.is_empty() || id.len() > MAX_ID_LEN || id.chars().any(char::is_control) {
            continue;
        }
        if seen.insert(id.to_lowercase()) {
            result.push(id.to_string());
            if result.len() == MAX_PINNED {
                break;
            }
        }
    }
    result
}

pub(crate) fn load_at(path: &Path) -> Result<DockLayout> {
    match std::fs::read_to_string(path) {
        Ok(text) => {
            let layout: DockLayout = serde_json::from_str(&text)
                .map_err(|err| Error::Other(format!("Dock 布局解析失败: {err}")))?;
            Ok(DockLayout {
                pinned: sanitize(layout.pinned),
            })
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(DockLayout::default()),
        Err(err) => Err(Error::Io(err)),
    }
}

/// 先写临时文件再 `rename`，避免掉电/崩溃留下半个 JSON。
pub(crate) fn save_at(path: &Path, layout: &DockLayout) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let layout = DockLayout {
        pinned: sanitize(layout.pinned.clone()),
    };
    let json = serde_json::to_string_pretty(&layout)?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_trims_dedupes_and_keeps_order() {
        let ids = vec![
            "  alacritty ".to_string(),
            String::new(),
            "Alacritty".to_string(),
            "firefox".to_string(),
        ];
        assert_eq!(sanitize(ids), vec!["alacritty", "firefox"]);
    }

    #[test]
    fn sanitize_rejects_controls_and_long_ids() {
        let long = "x".repeat(MAX_ID_LEN + 1);
        let ids = vec!["bad\nid".to_string(), long, "ok".to_string()];
        assert_eq!(sanitize(ids), vec!["ok"]);
    }

    #[test]
    fn sanitize_caps_at_limit() {
        let ids = (0..MAX_PINNED + 5)
            .map(|index| format!("app-{index}"))
            .collect();
        assert_eq!(sanitize(ids).len(), MAX_PINNED);
    }

    #[test]
    fn pin_and_unpin_are_persisted_and_idempotent() {
        let dir = std::env::temp_dir().join(format!("yimi-dock-pin-{}", std::process::id()));
        let path = dir.join("dock.json");
        let _ = std::fs::remove_dir_all(&dir);

        assert_eq!(
            pin_at(&path, "desktop:Clash Verge.desktop").unwrap(),
            vec!["desktop:Clash Verge.desktop"]
        );
        // 重复固定（大小写不同）不会产生第二条。
        assert_eq!(
            pin_at(&path, "DESKTOP:clash verge.desktop").unwrap().len(),
            1
        );
        // 顺序保留：再固定一个。
        let pinned = pin_at(&path, "desktop:xterm.desktop").unwrap();
        assert_eq!(pinned.len(), 2);
        assert_eq!(load_at(&path).unwrap().pinned, pinned);

        // 移除是大小写不敏感的。
        let left = unpin_at(&path, "desktop:XTERM.desktop").unwrap();
        assert_eq!(left, vec!["desktop:Clash Verge.desktop"]);
        assert_eq!(load_at(&path).unwrap().pinned, left);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_file_loads_empty_layout() {
        let path = std::env::temp_dir().join("yimi-dock-test-missing.json");
        let _ = std::fs::remove_file(&path);
        assert_eq!(load_at(&path).unwrap(), DockLayout::default());
    }

    #[test]
    fn layout_roundtrips_atomically() {
        let dir = std::env::temp_dir().join(format!("yimi-dock-test-{}", std::process::id()));
        let path = dir.join("dock.json");
        let layout = DockLayout {
            pinned: vec!["alacritty".to_string(), "Alacritty".to_string()],
        };
        save_at(&path, &layout).unwrap();
        assert_eq!(load_at(&path).unwrap().pinned, vec!["alacritty"]);
        // 临时文件不应残留。
        assert!(!path.with_extension("json.tmp").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
