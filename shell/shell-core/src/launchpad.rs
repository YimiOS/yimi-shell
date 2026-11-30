//! Launchpad 布局：页面顺序 + 文件夹引用。
//!
//! 只存数据，不涉及 GTK/图标；原生 Launchpad 与（将来的）其他前端共用。
//! 文件位置与 Tauri 版一致：`$XDG_DATA_HOME/yimi/launchpad/layout.toml`
//! （回退 `~/.local/share/yimi/launchpad/layout.toml`）。
//!
//! 页面条目是应用规范 ID；文件夹在页面里用 `folder:<id>` 表示。

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

/// 每页 7×4。
pub const PAGE_SIZE: usize = 28;
pub const SCHEMA: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Layout {
    pub schema: u32,
    #[serde(default)]
    pub pages: Vec<Vec<String>>,
    #[serde(default)]
    pub folders: Vec<Folder>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Folder {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub apps: Vec<String>,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            schema: SCHEMA,
            pages: vec![Vec::new()],
            folders: Vec::new(),
        }
    }
}

pub fn data_home() -> Result<PathBuf> {
    if let Some(dir) = std::env::var_os("XDG_DATA_HOME") {
        return Ok(PathBuf::from(dir));
    }
    std::env::var_os("HOME")
        .map(|home| PathBuf::from(home).join(".local/share"))
        .ok_or_else(|| Error::Unavailable("HOME 与 XDG_DATA_HOME 都未设置".to_string()))
}

pub fn layout_path() -> Result<PathBuf> {
    Ok(data_home()?.join("yimi/launchpad/layout.toml"))
}

pub fn load() -> Result<Layout> {
    load_at(&layout_path()?)
}

pub fn load_at(path: &Path) -> Result<Layout> {
    match std::fs::read_to_string(path) {
        Ok(text) => toml::from_str(&text)
            .map_err(|err| Error::Other(format!("Launchpad 布局解析失败: {err}"))),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Layout::default()),
        Err(err) => Err(Error::Io(err)),
    }
}

/// 先写临时文件再 rename，避免留下半个 TOML。
pub fn save_at(path: &Path, layout: &Layout) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let text = toml::to_string_pretty(layout)
        .map_err(|err| Error::Other(format!("Launchpad 布局序列化失败: {err}")))?;
    let tmp = path.with_extension("toml.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

impl Layout {
    /// 用当前应用列表生成默认布局（按传入顺序切页）。
    pub fn from_apps(app_ids: impl IntoIterator<Item = String>) -> Self {
        let ids: Vec<String> = app_ids.into_iter().collect();
        Self {
            schema: SCHEMA,
            pages: chunk_pages(ids),
            folders: Vec::new(),
        }
    }

    /// 清理已卸载的应用/空文件夹，并把新应用追加到末尾。
    ///
    /// 目录为空时不做清理（目录临时不可读时不能把布局清空）。
    pub fn reconcile(mut self, current: &[String]) -> (Self, bool) {
        let mut changed = false;
        if self.schema != SCHEMA {
            self.schema = SCHEMA;
            changed = true;
        }
        if self.pages.is_empty() {
            self.pages.push(Vec::new());
            changed = true;
        }

        if !current.is_empty() {
            let available: HashSet<&str> = current.iter().map(String::as_str).collect();
            for folder in &mut self.folders {
                let before = folder.apps.len();
                folder.apps.retain(|id| available.contains(id.as_str()));
                if folder.apps.len() != before {
                    changed = true;
                }
            }
            let folder_count = self.folders.len();
            self.folders.retain(|folder| !folder.apps.is_empty());
            if self.folders.len() != folder_count {
                changed = true;
            }

            let folder_ids: HashSet<String> = self
                .folders
                .iter()
                .map(|folder| folder.id.clone())
                .collect();
            let before_pages = self.pages.len();
            let mut pages = Vec::with_capacity(before_pages);
            for page in self.pages.drain(..) {
                let before = page.len();
                let kept: Vec<String> = page
                    .into_iter()
                    .filter(|id| match id.strip_prefix("folder:") {
                        Some(folder_id) => folder_ids.contains(folder_id),
                        None => available.contains(id.as_str()),
                    })
                    .collect();
                if kept.len() != before {
                    changed = true;
                }
                if !kept.is_empty() {
                    pages.push(kept);
                }
            }
            if pages.is_empty() {
                pages.push(Vec::new());
            }
            if pages.len() != before_pages {
                changed = true;
            }
            self.pages = pages;
        }

        // 去重：页面与文件夹里第一次出现的位置生效。
        let mut seen: HashSet<String> = HashSet::new();
        for page in &mut self.pages {
            let before = page.len();
            page.retain(|id| seen.insert(id.clone()));
            if page.len() != before {
                changed = true;
            }
        }
        for folder in &mut self.folders {
            let before = folder.apps.len();
            folder.apps.retain(|id| seen.insert(id.clone()));
            if folder.apps.len() != before {
                changed = true;
            }
        }
        // 去重后可能剩下空文件夹：一并移除并清掉页面里的 `folder:` 引用。
        let folder_count = self.folders.len();
        self.folders.retain(|folder| !folder.apps.is_empty());
        if self.folders.len() != folder_count {
            changed = true;
            let folder_ids: HashSet<String> = self
                .folders
                .iter()
                .map(|folder| folder.id.clone())
                .collect();
            for page in &mut self.pages {
                page.retain(|id| match id.strip_prefix("folder:") {
                    Some(folder_id) => folder_ids.contains(folder_id),
                    None => true,
                });
            }
            if self.pages.is_empty() {
                self.pages.push(Vec::new());
            }
        }

        // 新应用追加到最后一页，满了再开新页。
        for id in current {
            if seen.contains(id) {
                continue;
            }
            if self.pages.last().map(Vec::len).unwrap_or(0) >= PAGE_SIZE {
                self.pages.push(Vec::new());
            }
            self.pages.last_mut().expect("至少有一页").push(id.clone());
            seen.insert(id.clone());
            changed = true;
        }

        (self, changed)
    }

    pub fn all_app_ids(&self) -> Vec<String> {
        let mut ids = Vec::new();
        for page in &self.pages {
            for id in page {
                if !id.starts_with("folder:") {
                    ids.push(id.clone());
                }
            }
        }
        for folder in &self.folders {
            ids.extend(folder.apps.iter().cloned());
        }
        ids
    }

    pub fn folder(&self, id: &str) -> Option<&Folder> {
        self.folders.iter().find(|folder| folder.id == id)
    }
}

fn chunk_pages(ids: Vec<String>) -> Vec<Vec<String>> {
    let mut pages: Vec<Vec<String>> = ids.chunks(PAGE_SIZE).map(|chunk| chunk.to_vec()).collect();
    if pages.is_empty() {
        pages.push(Vec::new());
    }
    pages
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(count: usize) -> Vec<String> {
        (0..count)
            .map(|index| format!("mapp:app-{index}"))
            .collect()
    }

    #[test]
    fn pages_hold_28_items() {
        let layout = Layout::from_apps(ids(30));
        assert_eq!(layout.pages.len(), 2);
        assert_eq!(layout.pages[0].len(), PAGE_SIZE);
        assert_eq!(layout.pages[1].len(), 2);
    }

    #[test]
    fn empty_catalog_does_not_wipe_layout() {
        let mut layout = Layout::from_apps(ids(3));
        layout.folders.push(Folder {
            id: "a".to_string(),
            name: "A".to_string(),
            icon: None,
            apps: vec!["mapp:folder-app".to_string()],
        });
        let (next, changed) = layout.clone().reconcile(&[]);
        assert!(!changed);
        assert_eq!(next, layout);
    }

    #[test]
    fn removes_missing_and_appends_new() {
        let mut layout = Layout::from_apps(vec!["mapp:gone".to_string()]);
        layout.folders.push(Folder {
            id: "f".to_string(),
            name: "F".to_string(),
            icon: None,
            apps: vec!["mapp:gone".to_string(), "mapp:kept".to_string()],
        });
        layout.pages[0].push("folder:f".to_string());

        let current = vec!["mapp:kept".to_string(), "mapp:new".to_string()];
        let (next, changed) = layout.reconcile(&current);
        assert!(changed);
        assert!(next.pages[0].contains(&"mapp:new".to_string()));
        assert!(next.folder("f").is_some());
        assert_eq!(next.folder("f").unwrap().apps, vec!["mapp:kept"]);
        let mut all = next.all_app_ids();
        all.sort();
        assert_eq!(all, vec!["mapp:kept", "mapp:new"]);
    }

    #[test]
    fn dedupes_across_pages_and_folders() {
        let mut layout = Layout::from_apps(vec![
            "mapp:a".to_string(),
            "mapp:b".to_string(),
            "mapp:a".to_string(),
        ]);
        layout.folders.push(Folder {
            id: "f".to_string(),
            name: "F".to_string(),
            icon: None,
            apps: vec!["mapp:b".to_string()],
        });
        let (next, changed) = layout.reconcile(&["mapp:a".to_string(), "mapp:b".to_string()]);
        assert!(changed);
        assert!(next.folder("f").is_none());
        assert_eq!(next.all_app_ids(), vec!["mapp:a", "mapp:b"]);
    }

    #[test]
    fn roundtrips_toml() {
        let dir = std::env::temp_dir().join(format!("yimi-launchpad-{}", std::process::id()));
        let path = dir.join("layout.toml");
        let _ = std::fs::remove_dir_all(&dir);

        let layout = Layout::from_apps(vec!["mapp:a".to_string()]);
        save_at(&path, &layout).unwrap();
        assert_eq!(load_at(&path).unwrap(), layout);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("schema = 1"));
        assert!(text.contains("mapp:a"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
