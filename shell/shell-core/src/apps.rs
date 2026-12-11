//! 应用目录：包装 `yimi-desktop-index`，给 Shell 提供统一入口。
//!
//! 扫描规则、`.mapp`/`.iapp` 解析、沙箱启动都在 desktop-index 里，
//! Shell 不重复实现；这里只补「按 niri app_id 找应用」这类 Shell 侧需求。

pub use yimi_desktop_index::{
    icon_versions, launch, list_app_usage, list_apps, AppEntry, AppUsage, IconVersion,
};

#[cfg(feature = "gtk4-icons")]
pub use yimi_desktop_index::icon;

use crate::error::{Error, Result};

/// 按 niri 的 `app_id` 找目录条目。
///
/// desktop-index 目前不解析 `StartupWMClass`，所以这里只能做规范化匹配：
/// 优先比规范 ID 的尾段，再退到图标名。匹配不到由 UI 回退到通用图标。
pub fn find_by_app_id(app_id: &str) -> Option<AppEntry> {
    find_in(&list_apps(), app_id).cloned()
}

/// Exact canonical identity wins over inferred aliases, regardless of scan order.
pub fn find_in<'a>(entries: &'a [AppEntry], app_id: &str) -> Option<&'a AppEntry> {
    yimi_desktop_index::find_window_app(entries, app_id)
}

#[cfg(test)]
fn matches_app_id(app: &AppEntry, target: &str) -> bool {
    find_in(std::slice::from_ref(app), target).is_some()
}

/// 按规范 ID（`desktop:`/`mapp:`/`iapp:`）启动；Dock 固定项用这个。
pub fn launch_id(id: &str) -> Result<()> {
    launch(id).map_err(Error::Other)
}

/// 启动应用并传递当前用户操作对应的一次性激活令牌。
pub fn launch_id_with_token(id: &str, token: Option<&str>) -> Result<()> {
    yimi_desktop_index::launch_with_token(id, token).map_err(Error::Other)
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
            window_ids: Vec::new(),
        }
    }

    #[test]
    fn exact_identity_beats_another_apps_name_or_icon() {
        let mut misleading = entry("iapp:other", "screenshot");
        misleading.name = "Screenshot".into();
        let native = entry(
            "mapp:org.yimi.Screenshot",
            "/Applications/Screenshot.mapp/Resources/icon.png",
        );
        let catalog = vec![misleading, native.clone()];
        assert_eq!(find_in(&catalog, "screenshot").unwrap().id, native.id);
        let catalog = vec![
            entry("iapp:fake", "example"),
            entry("desktop:example", "different"),
        ];
        assert_eq!(find_in(&catalog, "example").unwrap().id, "desktop:example");
    }

    #[test]
    fn native_bundle_matches_short_wayland_id() {
        let app = entry(
            "mapp:org.yimi.Screenshot",
            "/Applications/Screenshot.mapp/Resources/icon.png",
        );
        assert!(matches_app_id(&app, "screenshot"));
        assert!(!matches_app_id(&app, "icon"));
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
