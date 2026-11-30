//! 应用目录：包装 `yimi-desktop-index`，给 Shell 提供统一入口。
//!
//! 扫描规则、`.mapp`/`.iapp` 解析、沙箱启动都在 desktop-index 里，
//! Shell 不重复实现；这里只补「按 niri app_id 找应用」这类 Shell 侧需求。

pub use yimi_desktop_index::{launch, list_app_usage, list_apps, AppEntry, AppUsage};

use std::path::Path;

use crate::error::{Error, Result};

/// 按 niri 的 `app_id` 找目录条目。
///
/// desktop-index 目前不解析 `StartupWMClass`，所以这里只能做规范化匹配：
/// 优先比规范 ID 的尾段，再退到图标名。匹配不到由 UI 回退到通用图标。
pub fn find_by_app_id(app_id: &str) -> Option<AppEntry> {
    let target = app_id.trim().to_lowercase();
    if target.is_empty() {
        return None;
    }
    list_apps()
        .into_iter()
        .find(|app| matches_app_id(app, &target))
}

/// 在已加载的目录快照里按 `app_id` 匹配，避免每次都重新扫描 `.desktop`。
pub fn find_in<'a>(entries: &'a [AppEntry], app_id: &str) -> Option<&'a AppEntry> {
    let target = app_id.trim().to_lowercase();
    if target.is_empty() {
        return None;
    }
    entries.iter().find(|app| matches_app_id(app, &target))
}

fn matches_app_id(app: &AppEntry, target: &str) -> bool {
    let canonical = app.id.to_lowercase();
    if canonical == target {
        return true;
    }
    let tail = canonical.rsplit(':').next().unwrap_or_default();
    let icon = app.icon.to_lowercase();
    let icon_stem = Path::new(&icon)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or_default()
        .to_string();
    if tail == target || icon == target || icon_stem == target {
        return true;
    }
    // Electron/Wayland 应用的 app_id 常是反向域名（com.microsoft.VSCode），
    // 而 .desktop 的 Icon 是短名（vscode）；按「点分后缀」再匹配一次。
    if icon.len() >= 3 && target.ends_with(&format!(".{icon}")) {
        return true;
    }
    if tail.len() >= 3 && target.ends_with(&format!(".{tail}")) {
        return true;
    }
    // 应用包（.mapp/.iapp）的 Info.toml id 常是反向域名，而窗口 app_id 是
    // 短名（DSH → dsh）；用显示名做一次规范化匹配兜底。
    let name = normalize_name(&app.name);
    !name.is_empty() && name == normalize_name(target)
}

/// 去掉空格/标点并转小写：`GitHub Desktop` → `githubdesktop`。
fn normalize_name(value: &str) -> String {
    value
        .chars()
        .filter(|ch| ch.is_alphanumeric())
        .flat_map(|ch| ch.to_lowercase())
        .collect()
}

/// 按规范 ID（`desktop:`/`mapp:`/`iapp:`）启动；Dock 固定项用这个。
pub fn launch_id(id: &str) -> Result<()> {
    launch(id).map_err(Error::Other)
}

/// 只返回应用包（`.mapp`/`.iapp`），不含 XDG `.desktop`。
///
/// 原生 Launchpad 只显示 `Applications/` 里的应用包；Search 仍用 `list_apps()`。
pub fn list_bundles() -> Vec<AppEntry> {
    list_apps()
        .into_iter()
        .filter(|app| app.kind != "desktop")
        .collect()
}

/// 按规范 ID 查目录条目。
pub fn find_by_id(id: &str) -> Option<AppEntry> {
    list_apps().into_iter().find(|app| app.id == id)
}

/// 按 niri `app_id` 启动应用。
pub fn launch_by_app_id(app_id: &str) -> Result<()> {
    let app =
        find_by_app_id(app_id).ok_or_else(|| Error::Other(format!("应用目录里没有 {app_id}")))?;
    launch(&app.id).map_err(Error::Other)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, icon: &str) -> AppEntry {
        AppEntry {
            id: id.to_string(),
            kind: "desktop".to_string(),
            name: "Test".to_string(),
            comment: String::new(),
            icon: icon.to_string(),
            terminal: false,
            enhanced: false,
        }
    }

    #[test]
    fn app_id_matching_uses_canonical_tail_and_icon() {
        let app = entry("desktop:org.gnome.Nautilus", "org.gnome.Nautilus");
        assert!(matches_app_id(&app, "org.gnome.nautilus"));
        assert!(matches_app_id(&app, "desktop:org.gnome.nautilus"));

        let bundle = entry("mapp:com.example.Editor", "editor");
        assert!(matches_app_id(&bundle, "com.example.editor"));
        assert!(matches_app_id(&bundle, "editor"));
        assert!(!matches_app_id(&bundle, "firefox"));
    }

    #[test]
    fn app_id_matching_uses_display_name_and_icon_stem() {
        let mut bundle = entry(
            "mapp:org.yimi.Dsh",
            "/home/u/Applications/DSH.mapp/Resources/icon.png",
        );
        bundle.name = "DSH".to_string();
        assert!(matches_app_id(&bundle, "dsh"));

        let mut icon = entry(
            "iapp:qqmusic",
            "/home/u/Applications/qqmusic.iapp/qqmusic.png",
        );
        icon.name = "QQ Music".to_string();
        assert!(matches_app_id(&icon, "qqmusic"));
    }

    #[test]
    fn empty_app_id_never_matches() {
        assert!(find_by_app_id("   ").is_none());
    }
}
