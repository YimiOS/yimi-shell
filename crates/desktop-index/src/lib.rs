//! Shared application catalog for Yimi Shell.
//!
//! Scans XDG `.desktop` files plus Yimi `.mapp` and `.iapp` bundles in
//! `/Applications`. This is not a file-search index or a daemon.
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(feature = "gtk4-icons")]
pub mod icon;
mod sandbox;

pub use sandbox::{
    clear_sandbox_permissions, is_network_disabled, is_sandbox_opted_out, list_network_disabled,
    list_sandbox_optouts, list_sandbox_permissions, remove_sandbox_permission, sandbox_presets,
    set_network_disabled, set_sandbox_opted_out, set_sandbox_permission, SandboxPermission,
};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct AppUsage {
    pub id: String,
    pub count: u64,
    pub last_used: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct AppEntry {
    /// Canonical stable ID: `desktop:<id>`, `mapp:<bundle-id>`, or `iapp:<bundle-id>`.
    pub id: String,
    pub kind: String,
    pub name: String,
    pub comment: String,
    pub icon: String,
    pub terminal: bool,
    pub enhanced: bool,
    /// Explicit Wayland app_id / X11 WM_CLASS aliases, independent of icon names.
    #[serde(default)]
    pub window_ids: Vec<String>,
}

struct CatalogEntry {
    info: AppEntry,
    launch: LaunchKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BundleDisplay {
    Auto,
    Wayland,
    X11,
}

enum LaunchKind {
    Desktop(PathBuf),
    Bundle {
        dir: PathBuf,
        exec: PathBuf,
        sandbox: bool,
        display: BundleDisplay,
    },
}

#[derive(Deserialize)]
struct BundleInfo {
    id: String,
    #[serde(default)]
    bundle_name: String,
    #[serde(default)]
    exec: String,
    #[serde(default)]
    icon: String,
    #[serde(default)]
    comment: String,
    #[serde(default)]
    names: HashMap<String, String>,
    #[serde(default)]
    enhanced: Option<bool>,
    #[serde(default)]
    source: String,
    #[serde(default)]
    display: Option<String>,
    #[serde(default)]
    window_ids: Vec<String>,
}

fn application_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();

    if let Some(home) = env::var_os("HOME") {
        dirs.push(PathBuf::from(home).join(".local/share/applications"));
    }
    if let Some(data_home) = env::var_os("XDG_DATA_HOME") {
        dirs.insert(0, PathBuf::from(data_home).join("applications"));
    }

    let data_dirs =
        env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".to_string());
    for dir in data_dirs.split(':').filter(|dir| !dir.is_empty()) {
        dirs.push(PathBuf::from(dir).join("applications"));
    }

    let mut seen = HashSet::new();
    dirs.retain(|dir| seen.insert(dir.clone()));
    dirs
}

fn bundle_dirs() -> Vec<PathBuf> {
    if let Ok(custom) = env::var("YIMI_APPLICATIONS_DIRS") {
        return custom
            .split(':')
            .filter(|dir| !dir.is_empty())
            .map(PathBuf::from)
            .collect();
    }

    // User bundles come first so a per-user app wins over a system-wide app
    // with the same bundle ID.
    let mut dirs = Vec::new();
    if let Some(home) = env::var_os("HOME") {
        dirs.push(PathBuf::from(home).join("Applications"));
    }
    dirs.push(PathBuf::from("/Applications"));
    dirs
}

fn locale_tags() -> Vec<String> {
    let mut tags = Vec::new();
    for key in ["LC_ALL", "LANGUAGE", "LANG"] {
        let Ok(value) = env::var(key) else {
            continue;
        };
        for part in value.split(':') {
            let tag = part
                .split('.')
                .next()
                .unwrap_or(part)
                .split('@')
                .next()
                .unwrap_or(part)
                .trim();
            if !tag.is_empty() && !tags.iter().any(|existing| existing == tag) {
                tags.push(tag.to_string());
            }
        }
    }
    for fallback in ["zh_CN", "zh", "en"] {
        if !tags.iter().any(|tag| tag == fallback) {
            tags.push(fallback.to_string());
        }
    }
    tags
}

fn parse_bool(value: Option<&String>) -> bool {
    value
        .map(|value| value.eq_ignore_ascii_case("true"))
        .unwrap_or(false)
}

fn localized<'a>(fields: &'a HashMap<String, String>, key: &str) -> Option<&'a String> {
    for tag in locale_tags() {
        if let Some(value) = fields.get(&format!("{key}[{tag}]")) {
            return Some(value);
        }
    }
    fields.get(key)
}

fn parse_desktop_text(path: &Path, text: &str) -> Option<CatalogEntry> {
    let mut in_entry = false;
    let mut fields = HashMap::new();

    for raw in text.lines() {
        let line = raw.trim();
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry || line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((key, value)) = line.split_once('=') {
            fields
                .entry(key.trim().to_string())
                .or_insert_with(|| value.trim().to_string());
        }
    }

    if fields.get("Type").map(String::as_str) != Some("Application") {
        return None;
    }
    if parse_bool(fields.get("NoDisplay")) || parse_bool(fields.get("Hidden")) {
        return None;
    }

    let name = localized(&fields, "Name")?.clone();
    let exec = fields.get("Exec")?.clone();
    if name.is_empty() || exec.is_empty() {
        return None;
    }

    let desktop_id = path.file_name()?.to_string_lossy().into_owned();
    let comment = localized(&fields, "Comment").cloned().unwrap_or_default();
    let icon = fields.get("Icon").cloned().unwrap_or_default();
    let terminal = parse_bool(fields.get("Terminal"));

    Some(CatalogEntry {
        info: AppEntry {
            window_ids: fields
                .get("StartupWMClass")
                .filter(|id| !id.is_empty())
                .cloned()
                .into_iter()
                .collect(),
            id: format!("desktop:{desktop_id}"),
            kind: "desktop".to_string(),
            name,
            comment,
            icon,
            terminal,
            enhanced: false,
        },
        launch: LaunchKind::Desktop(path.to_path_buf()),
    })
}

fn parse_desktop(path: &Path) -> Option<CatalogEntry> {
    let text = fs::read_to_string(path).ok()?;
    parse_desktop_text(path, &text)
}

fn bundle_name(info: &BundleInfo, dir: &Path) -> String {
    if let Some(name) = info.names.get("default") {
        if !name.is_empty() {
            return name.clone();
        }
    }
    if !info.bundle_name.is_empty() {
        return info.bundle_name.clone();
    }
    dir.file_stem()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Yimi App".to_string())
}

fn localized_bundle_name(info: &BundleInfo, dir: &Path) -> String {
    for tag in locale_tags() {
        if let Some(name) = info.names.get(&tag) {
            if !name.is_empty() {
                return name.clone();
            }
        }
    }
    bundle_name(info, dir)
}

/// Resolve one bundle using exactly the same metadata rules as catalog scans.
pub fn bundle_entry(dir: &Path) -> Option<AppEntry> {
    parse_bundle(dir).map(|entry| entry.info)
}

fn parse_bundle(dir: &Path) -> Option<CatalogEntry> {
    let extension = dir.extension().and_then(|ext| ext.to_str())?;
    let kind = match extension {
        "mapp" => "mapp",
        "iapp" => "iapp",
        _ => return None,
    };
    let text = fs::read_to_string(dir.join("Info.toml")).ok()?;
    let info: BundleInfo = toml::from_str(&text).ok()?;
    if info.id.is_empty() {
        return None;
    }

    let name = localized_bundle_name(&info, dir);
    if name.is_empty() {
        return None;
    }
    let exec_name = if info.exec.is_empty() {
        "AppRun"
    } else {
        info.exec.as_str()
    };
    if Path::new(exec_name).is_absolute()
        || Path::new(exec_name)
            .components()
            .any(|part| matches!(part, std::path::Component::ParentDir))
    {
        return None;
    }
    let exec = dir.join(exec_name);
    if !exec.is_file() {
        eprintln!(
            "[desktop-index] {} 的入口不存在: {}",
            info.id,
            exec.display()
        );
        return None;
    }

    let icon = bundle_icon(dir, &info.icon);

    let app_id = format!("{kind}:{}", info.id);
    let display = match info.display.as_deref() {
        Some("wayland") => BundleDisplay::Wayland,
        Some("x11") => BundleDisplay::X11,
        _ => BundleDisplay::Auto,
    };
    Some(CatalogEntry {
        info: AppEntry {
            window_ids: info.window_ids.clone(),
            id: app_id.clone(),
            kind: kind.to_string(),
            name,
            comment: if info.comment.is_empty() {
                if kind == "iapp" {
                    "AppImage 集成应用".to_string()
                } else {
                    "Yimi 应用".to_string()
                }
            } else {
                info.comment.clone()
            },
            icon,
            terminal: false,
            enhanced: info.enhanced.unwrap_or(info.source == "enhanced"),
        },
        launch: LaunchKind::Bundle {
            dir: dir.to_path_buf(),
            exec,
            // Electron/CEF 在 bwrap 里（私有 HOME、设备/命名空间收窄）经常白屏，
            // 这些应用默认直通；设置 YIMI_SANDBOX_ELECTRON=1 可强制沙箱。
            sandbox: kind == "iapp"
                && !sandbox::is_sandbox_opted_out(&app_id)
                && !(is_electron(dir) && env::var_os("YIMI_SANDBOX_ELECTRON").is_none()),
            display,
        },
    })
}

/// 解析应用包里的图标路径。
///
/// AppImage 的 `Info.toml` 里 `icon` 常写成不带扩展名的名字
/// （例如 `github-desktop`，包内实际是 `github-desktop.png`），或者干脆为空。
/// 无扩展名时先补图片扩展名，再尝试原路径和固定位置；排除可执行文件。
pub fn bundle_icon(dir: &Path, icon: &str) -> String {
    let mut candidates = Vec::new();
    if !icon.is_empty() {
        let raw = Path::new(icon);
        let joined = if raw.is_absolute() {
            raw.to_path_buf()
        } else {
            dir.join(raw)
        };
        if joined.extension().is_none() {
            for ext in ["png", "svg", "xpm", "webp", "jpg", "ico"] {
                candidates.push(joined.with_extension(ext));
            }
        }
        candidates.push(joined);
    }
    for fallback in ["Resources/icon.png", ".DirIcon", "icon.png"] {
        candidates.push(dir.join(fallback));
    }
    // A matching filename is insufficient: AppImages also contain same-named
    // ELF executables. Reject binaries and corrupt resources before UI loading.
    candidates
        .into_iter()
        .find(|path| is_icon_file(path))
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn is_icon_file(path: &Path) -> bool {
    use std::io::Read;
    let Ok(mut file) = fs::File::open(path) else {
        return false;
    };
    let mut header = [0_u8; 4096];
    let Ok(len) = file.read(&mut header) else {
        return false;
    };
    let data = &header[..len];
    data.starts_with(b"\x89PNG\r\n\x1a\n")
        || data.starts_with(b"\xff\xd8\xff")
        || data.starts_with(b"GIF8")
        || data.starts_with(b"\x00\x00\x01\x00")
        || (data.starts_with(b"RIFF") && data.get(8..12) == Some(b"WEBP"))
        || data.starts_with(b"/* XPM */")
        || std::str::from_utf8(data).is_ok_and(|text| text.contains("<svg"))
}

fn load_entries() -> Vec<CatalogEntry> {
    let mut by_id: HashMap<String, CatalogEntry> = HashMap::new();
    let mut seen_bundles = HashSet::new();

    for dir in bundle_dirs() {
        let Ok(read_dir) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in read_dir.flatten() {
            let path = entry.path();
            let extension = path.extension().and_then(|ext| ext.to_str());
            if !matches!(extension, Some("mapp") | Some("iapp")) {
                continue;
            }
            if !path.is_dir() || !seen_bundles.insert(path.clone()) {
                continue;
            }
            if let Some(app) = parse_bundle(&path) {
                by_id.entry(app.info.id.clone()).or_insert(app);
            }
        }
    }

    for dir in application_dirs() {
        let Ok(read_dir) = fs::read_dir(dir) else {
            continue;
        };
        for entry in read_dir.flatten() {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("desktop") {
                continue;
            }
            if let Some(app) = parse_desktop(&path) {
                by_id.entry(app.info.id.clone()).or_insert(app);
            }
        }
    }

    let mut entries: Vec<_> = by_id.into_values().collect();
    entries.sort_by_key(|a| a.info.name.to_lowercase());
    entries
}

fn strip_field_codes(exec: &str) -> String {
    exec.split_whitespace()
        .filter(|part| !part.starts_with('%'))
        .collect::<Vec<_>>()
        .join(" ")
}

/// All visible applications, deduplicated by canonical ID and sorted by name.
pub fn list_apps() -> Vec<AppEntry> {
    load_entries().into_iter().map(|entry| entry.info).collect()
}

const USAGE_SCHEMA: u32 = 1;
const USAGE_LIMIT: usize = 200;

#[derive(Serialize, Deserialize, Default)]
struct UsageDb {
    #[serde(default)]
    schema: u32,
    #[serde(default)]
    apps: BTreeMap<String, UsageRecord>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
struct UsageRecord {
    count: u64,
    last_used: u64,
}

fn usage_path() -> Option<PathBuf> {
    if let Some(path) = env::var_os("YIMI_LAUNCH_USAGE") {
        return Some(PathBuf::from(path));
    }
    let base = env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state")))?;
    Some(base.join("yimi/launcher/usage.json"))
}

fn load_usage() -> UsageDb {
    let Some(path) = usage_path() else {
        return UsageDb::default();
    };
    let Ok(text) = fs::read_to_string(path) else {
        return UsageDb::default();
    };
    let mut db: UsageDb = serde_json::from_str(&text).unwrap_or_default();
    if db.schema != USAGE_SCHEMA {
        db = UsageDb::default();
    }
    db
}

fn save_usage(db: &UsageDb) -> Result<(), String> {
    let path = usage_path().ok_or_else(|| "找不到用户状态目录".to_string())?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|err| format!("无法创建启动记录目录: {err}"))?;
    }
    let text =
        serde_json::to_string_pretty(db).map_err(|err| format!("无法序列化启动记录: {err}"))?;
    let temp = path.with_extension(format!("json.tmp-{}", std::process::id()));
    fs::write(&temp, text).map_err(|err| format!("无法写入启动记录: {err}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&temp, fs::Permissions::from_mode(0o644));
    }
    fs::rename(&temp, &path).map_err(|err| format!("无法保存启动记录: {err}"))
}

fn record_launch(id: &str) {
    if !id.starts_with("desktop:") && !id.starts_with("mapp:") && !id.starts_with("iapp:") {
        return;
    }
    let mut db = load_usage();
    db.schema = USAGE_SCHEMA;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    let record = db.apps.entry(id.to_string()).or_default();
    record.count = record.count.saturating_add(1);
    record.last_used = now;

    if db.apps.len() > USAGE_LIMIT {
        let mut entries = db
            .apps
            .iter()
            .map(|(id, record)| (id.clone(), record.last_used))
            .collect::<Vec<_>>();
        entries.sort_by_key(|(_, last_used)| *last_used);
        for (id, _) in entries.into_iter().take(db.apps.len() - USAGE_LIMIT) {
            db.apps.remove(&id);
        }
    }
    let _ = save_usage(&db);
}

/// Launch usage records, most recent first. Used to rank Search/Launchpad results.
pub fn list_app_usage() -> Vec<AppUsage> {
    let db = load_usage();
    let mut usage = db
        .apps
        .into_iter()
        .map(|(id, record)| AppUsage {
            id,
            count: record.count,
            last_used: record.last_used,
        })
        .collect::<Vec<_>>();
    usage.sort_by(|left, right| {
        right
            .last_used
            .cmp(&left.last_used)
            .then_with(|| right.count.cmp(&left.count))
            .then_with(|| left.id.cmp(&right.id))
    });
    usage
}

/// Launch an application by canonical ID (`desktop:...`, `mapp:...`, `iapp:...`).
pub fn launch(id: &str) -> Result<(), String> {
    launch_with_token(id, None)
}

/// Launch with a compositor-minted XDG activation token from a recent user action.
pub fn launch_with_token(id: &str, activation_token: Option<&str>) -> Result<(), String> {
    let entry = load_entries()
        .into_iter()
        .find(|entry| entry.info.id == id)
        .ok_or_else(|| format!("找不到应用: {id}"))?;
    let launched_id = entry.info.id.clone();

    match entry.launch {
        LaunchKind::Desktop(path) => {
            // niri 不导出 DISPLAY；从正在运行的 xwayland-satellite 取。
            let x11_display = sandbox::x11_display();
            if entry.info.terminal {
                let text = fs::read_to_string(&path).unwrap_or_default();
                let command = text
                    .lines()
                    .find_map(|line| line.strip_prefix("Exec="))
                    .map(strip_field_codes)
                    .filter(|command| !command.is_empty())
                    .ok_or_else(|| format!("{} 没有可执行命令", entry.info.name))?;
                let mut launcher = Command::new("/Applications/Terminal.mapp/bin/terminal");
                launcher.args(["-e", "sh", "-lc", command.as_str()]);
                if let Some(token) = activation_token {
                    launcher.env("XDG_ACTIVATION_TOKEN", token);
                }
                if let Some(display) = &x11_display {
                    launcher.env("DISPLAY", display);
                }
                launcher
                    .spawn()
                    .map_err(|err| format!("无法启动 {}: {err}", entry.info.name))?;
            } else {
                let path = path.to_string_lossy().into_owned();
                let mut launcher = Command::new("gio");
                launcher.args(["launch", path.as_str()]);
                if let Some(token) = activation_token {
                    launcher.env("XDG_ACTIVATION_TOKEN", token);
                }
                if let Some(display) = &x11_display {
                    launcher.env("DISPLAY", display);
                }
                launcher
                    .spawn()
                    .map_err(|err| format!("无法启动 {}: {err}", entry.info.name))?;
            }
        }
        LaunchKind::Bundle {
            dir,
            exec,
            sandbox: use_sandbox,
            display,
        } => {
            let x11_display = if sandbox::needs_xwayland(&dir, display) {
                sandbox::ensure_xwayland()?
            } else {
                None
            };
            let extra_args = bundle_extra_args(&dir);
            if use_sandbox {
                sandbox::launch(
                    &entry.info.id,
                    &entry.info.name,
                    &dir,
                    &exec,
                    display,
                    x11_display.as_deref(),
                    &extra_args,
                    activation_token,
                )?;
            } else {
                let mut command = Command::new(&exec);
                command.args(&extra_args);
                command.current_dir(&dir);
                // AppRun 在无参数时能自己推断 APPDIR，但带参数时会把 `$1`
                // 当成路径去探测（例如 `--disable-gpu`），最终找到 `/`。
                // 解包后的 bundle 没有 AppImage runtime 设置它，这里显式给出。
                command.env("APPDIR", &dir);
                if let Some(token) = activation_token {
                    command.env("XDG_ACTIVATION_TOKEN", token);
                }
                match display {
                    BundleDisplay::Wayland => {
                        command.env("GDK_BACKEND", "wayland");
                        command.env("YIMI_GDK_BACKEND", "wayland");
                        if let Some(preload) = sandbox::wayland_preload(&dir) {
                            command.env("LD_PRELOAD", preload);
                        }
                    }
                    BundleDisplay::X11 => {
                        command.env("GDK_BACKEND", "x11");
                        command.env("YIMI_GDK_BACKEND", "x11");
                    }
                    BundleDisplay::Auto => {}
                }
                if let Some(display) = x11_display {
                    command.env("DISPLAY", display);
                    sandbox::apply_x11_input_method(&mut command);
                }
                command
                    .spawn()
                    .map_err(|err| format!("无法启动 {}: {err}", entry.info.name))?;
            }
        }
    }

    record_launch(&launched_id);
    Ok(())
}

/// 判断应用包是否为 Electron/CEF（AppImage 里带 `chrome-sandbox`）。
pub(crate) fn is_electron(dir: &Path) -> bool {
    dir.join("chrome-sandbox").is_file()
}

/// Electron/CEF 应用在无硬件加速（本机 VM）或 bwrap 沙箱里 GPU 进程会反复
/// 崩溃（`The display compositor is frequently crashing`），默认加软件渲染
/// 参数；设置 `YIMI_ELECTRON_GPU=1` 可强制保留 GPU。
fn bundle_extra_args(dir: &Path) -> Vec<String> {
    if !is_electron(dir) || std::env::var_os("YIMI_ELECTRON_GPU").is_some() {
        return Vec::new();
    }
    if let Some(args) = std::env::var_os("YIMI_ELECTRON_ARGS") {
        return args
            .to_string_lossy()
            .split_whitespace()
            .map(str::to_string)
            .collect();
    }
    vec![
        "--disable-gpu".to_string(),
        "--disable-gpu-compositing".to_string(),
        // bwrap 里 chrome-sandbox 的 setuid helper 不可用，GPU 进程会反复
        // 重启并触发 `display compositor is frequently crashing`。
        "--no-sandbox".to_string(),
    ]
}

/// Resolve an icon name or absolute icon path to a data URL.
///
/// Requires the `icons` feature because icon-theme lookup uses GTK.
#[cfg(feature = "icons")]
pub fn resolve_icon(icon: &str, size: i32) -> Option<String> {
    use base64::Engine;
    use gtk::prelude::*;

    if icon.is_empty() {
        return None;
    }

    let path = Path::new(icon);
    let bytes = if path.is_absolute() && path.is_file() {
        fs::read(path).ok()?
    } else {
        let theme = gtk::IconTheme::default()?;
        let info = theme.lookup_icon(icon, size, gtk::IconLookupFlags::empty())?;
        let pixbuf = info.load_icon().ok()?;
        pixbuf.save_to_bufferv("png", &[]).ok()?
    };

    let ext = if icon.to_ascii_lowercase().ends_with(".svg") {
        "svg+xml"
    } else if icon.to_ascii_lowercase().ends_with(".xpm") {
        "x-xpixmap"
    } else {
        "png"
    };
    let encoded = base64::engine::general_purpose::STANDARD.encode(&bytes);
    Some(format!("data:image/{ext};base64,{encoded}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundle_icon_falls_back_to_extension() {
        let dir = std::env::temp_dir().join(format!("yimi-bundle-icon-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        // 没有文件时保留原路径，避免 panic。
        assert!(bundle_icon(&dir, "app").is_empty());

        // 同名可执行文件与 png 同时存在时必须选 png，而不是可执行文件。
        std::fs::write(dir.join("app"), b"binary").unwrap();
        std::fs::write(dir.join("app.png"), b"\x89PNG\r\n\x1a\n").unwrap();
        assert!(bundle_icon(&dir, "app").ends_with("/app.png"));

        // icon 为空时退到 .DirIcon。
        std::fs::write(dir.join(".DirIcon"), b"\x89PNG\r\n\x1a\n").unwrap();
        assert!(bundle_icon(&dir, "").ends_with("/.DirIcon"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    fn sample_path() -> PathBuf {
        PathBuf::from("/tmp/org.example.App.desktop")
    }

    #[test]
    fn parses_minimal_desktop_entry() {
        let entry = parse_desktop_text(
            &sample_path(),
            "[Desktop Entry]\nType=Application\nName=Example\nComment=A test\nIcon=example\nExec=example %U\n",
        )
        .expect("entry should parse");

        assert_eq!(entry.info.id, "desktop:org.example.App.desktop");
        assert_eq!(entry.info.kind, "desktop");
        assert_eq!(entry.info.name, "Example");
        assert_eq!(entry.info.comment, "A test");
        assert_eq!(entry.info.icon, "example");
        assert!(!entry.info.terminal);
    }

    #[test]
    fn prefers_chinese_name() {
        let entry = parse_desktop_text(
            &sample_path(),
            "[Desktop Entry]\nType=Application\nName=Example\nName[zh_CN]=示例\nExec=example\n",
        )
        .expect("entry should parse");
        assert_eq!(entry.info.name, "示例");
    }

    #[test]
    fn skips_hidden_and_non_application() {
        let hidden = "[Desktop Entry]\nType=Application\nName=Hidden\nExec=x\nHidden=true\n";
        let link = "[Desktop Entry]\nType=Link\nName=Link\nURL=https://example.com\n";
        assert!(parse_desktop_text(&sample_path(), hidden).is_none());
        assert!(parse_desktop_text(&sample_path(), link).is_none());
    }

    #[test]
    fn strips_exec_field_codes() {
        assert_eq!(strip_field_codes("example %U --flag %f"), "example --flag");
    }

    #[test]
    fn parses_bundle_info() {
        let dir = Path::new("/Applications/Launchpad.mapp");
        let info: BundleInfo = toml::from_str(
            "schema = 1\nid = \"org.yimi.Launchpad\"\nbundle_name = \"Launchpad\"\nexec = \"bin/yimi-launchpad\"\n[names]\ndefault = \"Launchpad\"\nzh_CN = \"启动台\"\n",
        )
        .expect("info should parse");
        assert_eq!(localized_bundle_name(&info, dir), "启动台");
        assert_eq!(bundle_name(&info, dir), "Launchpad");
    }

    #[test]
    fn usage_records_rank_recent_and_frequent_apps() {
        let path = env::temp_dir().join(format!("yimi-usage-test-{}.json", std::process::id()));
        let _ = fs::remove_file(&path);
        env::set_var("YIMI_LAUNCH_USAGE", &path);

        record_launch("iapp:dev.example.Recent");
        record_launch("iapp:dev.example.Recent");
        record_launch("desktop:org.example.Other");

        let usage = list_app_usage();
        assert_eq!(usage.len(), 2);
        assert_eq!(usage[0].id, "iapp:dev.example.Recent");
        assert_eq!(usage[0].count, 2);
        assert_eq!(usage[1].id, "desktop:org.example.Other");
        assert_eq!(usage[1].count, 1);

        let saved: UsageDb = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(saved.schema, USAGE_SCHEMA);
        assert_eq!(saved.apps.len(), 2);

        env::remove_var("YIMI_LAUNCH_USAGE");
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn iapp_sandbox_ignores_bundle_opt_out_and_mapp_is_trusted() {
        let base = env::temp_dir().join(format!("yimi-bundle-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);

        let make_bundle = |name: &str, extension: &str, sandbox: Option<bool>| {
            let dir = base.join(format!("{name}.{extension}"));
            fs::create_dir_all(&dir).unwrap();
            let exec = dir.join("AppRun");
            fs::write(&exec, "#!/bin/sh\n").unwrap();
            let mut info = format!(
                "schema = 1\nid = \"dev.example.{name}\"\nbundle_name = \"{name}\"\nexec = \"AppRun\"\n"
            );
            if let Some(value) = sandbox {
                info.push_str(&format!("sandbox = {value}\n"));
            }
            fs::write(dir.join("Info.toml"), info).unwrap();
            dir
        };

        let default_iapp = parse_bundle(&make_bundle("Default", "iapp", None)).unwrap();
        assert!(matches!(
            default_iapp.launch,
            LaunchKind::Bundle {
                sandbox: true,
                display: BundleDisplay::Auto,
                ..
            }
        ));

        // A bundle-declared sandbox=false must not disable the sandbox.
        let bundle_opt_out = parse_bundle(&make_bundle("OptOut", "iapp", Some(false))).unwrap();
        assert!(matches!(
            bundle_opt_out.launch,
            LaunchKind::Bundle {
                sandbox: true,
                display: BundleDisplay::Auto,
                ..
            }
        ));

        let mapp = parse_bundle(&make_bundle("Trusted", "mapp", Some(true))).unwrap();
        assert!(matches!(
            mapp.launch,
            LaunchKind::Bundle {
                sandbox: false,
                display: BundleDisplay::Auto,
                ..
            }
        ));

        let display_bundle = parse_bundle(&make_bundle("Display", "iapp", None)).unwrap();
        if let LaunchKind::Bundle { display, .. } = display_bundle.launch {
            assert_eq!(display, BundleDisplay::Auto);
        }

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn parses_explicit_display_mode() {
        let base = env::temp_dir().join(format!("yimi-display-parse-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let dir = base.join("Display.iapp");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("AppRun"), "#!/bin/sh\n").unwrap();
        fs::write(
            dir.join("Info.toml"),
            "schema = 1\nid = \"dev.example.Display\"\nbundle_name = \"Display\"\nexec = \"AppRun\"\ndisplay = \"wayland\"\n",
        )
        .unwrap();
        let entry = parse_bundle(&dir).unwrap();
        assert!(matches!(
            entry.launch,
            LaunchKind::Bundle {
                display: BundleDisplay::Wayland,
                ..
            }
        ));
        let _ = fs::remove_dir_all(&base);
    }
}

/// Match a window to one canonical catalog entry. Strong identities win;
/// ambiguous guesses are rejected instead of depending on directory scan order.
pub fn find_window_app<'a>(entries: &'a [AppEntry], app_id: &str) -> Option<&'a AppEntry> {
    let target = app_id.trim().to_lowercase();
    if target.is_empty() {
        return None;
    }
    let mut best = None;
    let mut best_score = 0;
    let mut ambiguous = false;
    for app in entries {
        let score = window_match_score(app, &target);
        if score > best_score {
            best = Some(app);
            best_score = score;
            ambiguous = false;
        } else if score > 0
            && score == best_score
            && best.is_some_and(|best: &AppEntry| best.id != app.id)
        {
            ambiguous = true;
        }
    }
    if ambiguous {
        None
    } else {
        best
    }
}

fn window_match_score(app: &AppEntry, target: &str) -> u8 {
    let id = app.id.to_lowercase();
    let tail = id.rsplit(':').next().unwrap_or_default();
    if id == target || tail == target {
        return 100;
    }
    if app
        .window_ids
        .iter()
        .any(|id| id.eq_ignore_ascii_case(target))
    {
        return 90;
    }
    if let Some(short) = tail.strip_prefix("org.yimi.") {
        if short == target || format!("dev.yimi.{short}") == target {
            return 80;
        }
    }
    if tail.strip_suffix(".desktop") == Some(target) {
        return 70;
    }
    let icon = app.icon.to_lowercase();
    let stem = Path::new(&icon)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or_default();
    if !icon.is_empty() && (icon == target || (!matches!(stem, "icon" | "logo") && stem == target))
    {
        return 60;
    }
    let normalize = |value: &str| {
        value
            .chars()
            .filter(|ch| ch.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect::<String>()
    };
    if !app.name.is_empty() && normalize(&app.name) == normalize(target) {
        return 40;
    }
    if (icon.len() >= 3 && !Path::new(&icon).is_absolute() && target.ends_with(&format!(".{icon}")))
        || (tail.len() >= 3 && target.ends_with(&format!(".{tail}")))
    {
        return 20;
    }
    0
}

#[cfg(test)]
mod app_contract_tests {
    use super::*;
    fn app(id: &str) -> AppEntry {
        AppEntry {
            id: id.into(),
            kind: "mapp".into(),
            name: "Demo".into(),
            comment: String::new(),
            icon: String::new(),
            terminal: false,
            enhanced: false,
            window_ids: Vec::new(),
        }
    }
    #[test]
    fn native_ids_explicit_aliases_and_ambiguity() {
        for name in ["Terminal", "Files", "Screenshot", "Settings", "Archive"] {
            let catalog = [app(&format!("mapp:org.yimi.{name}"))];
            assert_eq!(
                find_window_app(&catalog, &name.to_lowercase()),
                Some(&catalog[0])
            );
            assert_eq!(
                find_window_app(&catalog, &format!("dev.yimi.{name}")),
                Some(&catalog[0])
            );
        }
        let mut first = app("iapp:first");
        first.window_ids = vec!["custom.window".into()];
        let mut second = app("iapp:second");
        second.name = "custom.window".into();
        assert_eq!(
            find_window_app(&[first.clone(), second.clone()], "custom.window")
                .unwrap()
                .id,
            first.id
        );
        second.window_ids = first.window_ids.clone();
        assert!(find_window_app(&[first, second], "custom.window").is_none());
    }
    #[test]
    fn metadata_and_icon_lifecycle_share_one_contract() {
        let root = env::temp_dir().join(format!("yimi-contract-{}", std::process::id()));
        let bundle = root.join("Demo.mapp");
        fs::create_dir_all(bundle.join("Resources")).unwrap();
        fs::write(bundle.join("AppRun"), b"#!/bin/sh").unwrap();
        fs::write(
            bundle.join("Info.toml"),
            r#"id = "org.yimi.Demo"
icon = "demo"
window_ids = ["custom.demo"]
[names]
default = "Demo"
"#,
        )
        .unwrap();
        fs::write(bundle.join("demo"), b"\x7fELF executable").unwrap();
        assert!(bundle_entry(&bundle).unwrap().icon.is_empty());
        let svg = bundle.join("demo.svg");
        fs::write(
            &svg,
            br#"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32"/>"#,
        )
        .unwrap();
        let entry = bundle_entry(&bundle).unwrap();
        assert_eq!(entry.window_ids, ["custom.demo"]);
        assert_eq!(entry.icon, svg.to_string_lossy());
        fs::write(&svg, b"broken").unwrap();
        fs::write(bundle.join("Resources/icon.png"), b"\x89PNG\r\n\x1a\n").unwrap();
        assert!(bundle_entry(&bundle)
            .unwrap()
            .icon
            .ends_with("Resources/icon.png"));
        fs::remove_file(bundle.join("Resources/icon.png")).unwrap();
        assert!(bundle_entry(&bundle).unwrap().icon.is_empty());
        fs::write(
            bundle.join("Info.toml"),
            "id = \"escape\"\nexec = \"../outside\"\n",
        )
        .unwrap();
        assert!(bundle_entry(&bundle).is_none());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn desktop_startup_class_is_an_explicit_window_alias() {
        let catalog = parse_desktop_text(Path::new("/tmp/example.desktop"),
            "[Desktop Entry]\nType=Application\nName=Demo\nExec=demo\nStartupWMClass=ActualWindow\n").unwrap();
        assert_eq!(catalog.info.window_ids, ["ActualWindow"]);
        assert!(find_window_app(&[catalog.info], "actualwindow").is_some());
    }
}

/// Version of a file-backed icon. Includes inode/ctime so atomic replacement or
/// preserved mtimes do not leave stale textures in a long-running surface.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IconVersion {
    path: String,
    modified: Option<SystemTime>,
    len: Option<u64>,
    changed: Option<(u64, i64, i64)>,
}

pub fn icon_version(icon: &str) -> IconVersion {
    use std::os::unix::fs::MetadataExt;
    let metadata = fs::metadata(icon).ok();
    IconVersion {
        path: icon.to_owned(),
        modified: metadata.as_ref().and_then(|meta| meta.modified().ok()),
        len: metadata.as_ref().map(|meta| meta.len()),
        changed: metadata.map(|meta| (meta.ino(), meta.ctime(), meta.ctime_nsec())),
    }
}

pub fn icon_versions(catalog: &[AppEntry]) -> Vec<IconVersion> {
    catalog
        .iter()
        .filter(|app| Path::new(&app.icon).is_absolute())
        .map(|app| icon_version(&app.icon))
        .collect()
}
