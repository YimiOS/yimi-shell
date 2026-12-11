//! Bubblewrap sandbox for integrated AppImage (`.iapp`) bundles.
//!
//! `.mapp` bundles are Yimi applications and launch directly; `.iapp` bundles
//! are third-party AppImages and get a private HOME, a read-only host root,
//! a hidden host HOME, a private `/tmp`, and unshared process/IPC/user/UTS
//! namespaces. Network is shared by default because most desktop applications
//! need it; the user can opt an individual app out of network access. Only the
//! private HOME and the session runtime directory are writable.

use std::collections::HashSet;
use std::env;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::BundleDisplay;

const SANDBOX_HOME: &str = "/tmp/yimi-home";
const OPTOUT_HEADER: &str = "# Yimi .iapp sandbox opt-outs (one canonical iapp: id per line)\n";
const NETWORK_HEADER: &str =
    "# Yimi .iapp sandbox network opt-outs (one canonical iapp: id per line)\n";
const PERMISSIONS_HEADER: &str = "# Yimi .iapp sandbox file grants (app-id<TAB>ro|rw<TAB>path)\n";
const MAX_GRANTS_PER_APP: usize = 32;

/// One host directory explicitly granted to an `.iapp`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct SandboxPermission {
    /// Canonical absolute host path.
    pub path: String,
    pub read_only: bool,
}

fn sandbox_key(app_id: &str) -> String {
    let key: String = app_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if key.is_empty() {
        "app".to_string()
    } else {
        key
    }
}

fn sandbox_base() -> Result<PathBuf, String> {
    if let Some(dir) = env::var_os("YIMI_SANDBOX_DIR") {
        return Ok(PathBuf::from(dir));
    }
    let home = env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| "HOME 未设置，无法创建沙箱目录".to_string())?;
    let data_home = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".local/share"));
    Ok(data_home.join("yimi/sandbox"))
}

fn sandbox_config_dir() -> Result<PathBuf, String> {
    let home = env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| "HOME 未设置，无法读取沙箱策略".to_string())?;
    let config_home = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".config"));
    Ok(config_home.join("yimi/sandbox"))
}

fn sandbox_optout_path() -> Result<PathBuf, String> {
    // Tests point this at a temporary file so they never touch the user's
    // real sandbox policy.
    #[cfg(test)]
    if let Some(path) = env::var_os("YIMI_SANDBOX_OPTOUT") {
        return Ok(PathBuf::from(path));
    }
    Ok(sandbox_config_dir()?.join("optout"))
}

fn sandbox_network_path() -> Result<PathBuf, String> {
    // Tests point this at a temporary file so they never touch the user's
    // real sandbox policy.
    #[cfg(test)]
    if let Some(path) = env::var_os("YIMI_SANDBOX_NETWORK") {
        return Ok(PathBuf::from(path));
    }
    Ok(sandbox_config_dir()?.join("network"))
}

fn sandbox_permissions_path() -> Result<PathBuf, String> {
    // Tests point this at a temporary file so they never touch the user's
    // real sandbox policy.
    #[cfg(test)]
    if let Some(path) = env::var_os("YIMI_SANDBOX_PERMISSIONS") {
        return Ok(PathBuf::from(path));
    }
    Ok(sandbox_config_dir()?.join("permissions"))
}

fn valid_sandbox_app_id(app_id: &str) -> bool {
    app_id.starts_with("iapp:")
        && app_id.len() > "iapp:".len()
        && app_id.len() <= 256
        && !app_id
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || matches!(c, '/' | '\\'))
}

fn load_optouts() -> HashSet<String> {
    let Ok(path) = sandbox_optout_path() else {
        return HashSet::new();
    };
    let Ok(content) = fs::read_to_string(path) else {
        return HashSet::new();
    };
    content
        .lines()
        .map(str::trim)
        .filter(|line| valid_sandbox_app_id(line))
        .map(str::to_owned)
        .collect()
}

/// Return the canonical `iapp:` IDs that the user explicitly allowed to run
/// outside the sandbox.
pub fn list_sandbox_optouts() -> Vec<String> {
    let mut ids: Vec<String> = load_optouts().into_iter().collect();
    ids.sort();
    ids
}

/// Whether the user has explicitly opted this `.iapp` out of the sandbox.
///
/// This is deliberately a user-level decision: an `Info.toml` inside the
/// bundle cannot disable sandboxing by itself.
pub fn is_sandbox_opted_out(app_id: &str) -> bool {
    valid_sandbox_app_id(app_id) && load_optouts().contains(app_id)
}

/// Persist a user decision to run an `.iapp` directly or restore its sandbox.
pub fn set_sandbox_opted_out(app_id: &str, opted_out: bool) -> Result<(), String> {
    if !valid_sandbox_app_id(app_id) {
        return Err(format!("无效的 .iapp 标识: {app_id}"));
    }
    let path = sandbox_optout_path()?;
    let parent = path
        .parent()
        .ok_or_else(|| format!("无效的沙箱策略路径: {}", path.display()))?;
    fs::create_dir_all(parent)
        .map_err(|err| format!("创建沙箱策略目录 {} 失败: {err}", parent.display()))?;

    let mut ids = load_optouts();
    if opted_out {
        ids.insert(app_id.to_string());
    } else {
        ids.remove(app_id);
    }

    let mut content = OPTOUT_HEADER.to_string();
    let mut sorted: Vec<_> = ids.into_iter().collect();
    sorted.sort();
    for id in sorted {
        content.push_str(&id);
        content.push('\n');
    }

    let temp = parent.join(format!(
        ".optout-{}-{}.tmp",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or_default()
    ));
    fs::write(&temp, content)
        .map_err(|err| format!("写入沙箱策略 {} 失败: {err}", temp.display()))?;
    fs::set_permissions(&temp, fs::Permissions::from_mode(0o644))
        .map_err(|err| format!("设置沙箱策略权限失败: {err}"))?;
    fs::rename(&temp, &path).map_err(|err| {
        let _ = fs::remove_file(&temp);
        format!("保存沙箱策略 {} 失败: {err}", path.display())
    })
}

fn load_network_disabled() -> HashSet<String> {
    let Ok(path) = sandbox_network_path() else {
        return HashSet::new();
    };
    let Ok(content) = fs::read_to_string(path) else {
        return HashSet::new();
    };
    content
        .lines()
        .map(str::trim)
        .filter(|line| valid_sandbox_app_id(line))
        .map(str::to_owned)
        .collect()
}

/// Return the canonical `iapp:` IDs that the user configured to run without
/// network access. Network access is allowed by default.
pub fn list_network_disabled() -> Vec<String> {
    let mut ids: Vec<String> = load_network_disabled().into_iter().collect();
    ids.sort();
    ids
}

/// Whether the user disabled network access for this `.iapp`.
pub fn is_network_disabled(app_id: &str) -> bool {
    valid_sandbox_app_id(app_id) && load_network_disabled().contains(app_id)
}

/// Persist a user decision to allow or block network access for an `.iapp`.
pub fn set_network_disabled(app_id: &str, disabled: bool) -> Result<(), String> {
    if !valid_sandbox_app_id(app_id) {
        return Err(format!("无效的 .iapp 标识: {app_id}"));
    }
    let path = sandbox_network_path()?;
    let parent = path
        .parent()
        .ok_or_else(|| format!("无效的沙箱策略路径: {}", path.display()))?;
    fs::create_dir_all(parent)
        .map_err(|err| format!("创建沙箱策略目录 {} 失败: {err}", parent.display()))?;

    let mut ids = load_network_disabled();
    if disabled {
        ids.insert(app_id.to_string());
    } else {
        ids.remove(app_id);
    }

    let mut content = NETWORK_HEADER.to_string();
    let mut sorted: Vec<_> = ids.into_iter().collect();
    sorted.sort();
    for id in sorted {
        content.push_str(&id);
        content.push('\n');
    }

    let temp = parent.join(format!(
        ".network-{}-{}.tmp",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or_default()
    ));
    fs::write(&temp, content)
        .map_err(|err| format!("写入沙箱网络策略 {} 失败: {err}", temp.display()))?;
    fs::set_permissions(&temp, fs::Permissions::from_mode(0o644))
        .map_err(|err| format!("设置沙箱网络策略权限失败: {err}"))?;
    fs::rename(&temp, &path).map_err(|err| {
        let _ = fs::remove_file(&temp);
        format!("保存沙箱网络策略 {} 失败: {err}", path.display())
    })
}

fn permission_mode(read_only: bool) -> &'static str {
    if read_only {
        "ro"
    } else {
        "rw"
    }
}

fn parse_permission_mode(value: &str) -> Option<bool> {
    match value {
        "ro" => Some(true),
        "rw" => Some(false),
        _ => None,
    }
}

fn valid_permission_path_text(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 4096
        && Path::new(path).is_absolute()
        && !path
            .chars()
            .any(|c| c.is_control() || matches!(c, '\t' | '\n' | '\r'))
}

fn load_all_permissions() -> Vec<(String, SandboxPermission)> {
    let Ok(path) = sandbox_permissions_path() else {
        return Vec::new();
    };
    let Ok(content) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut result = Vec::new();
    let mut seen = HashSet::new();
    for line in content.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut fields = line.splitn(3, '\t');
        let (Some(app_id), Some(mode), Some(path)) = (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        if !valid_sandbox_app_id(app_id) || !valid_permission_path_text(path) {
            continue;
        }
        let Some(read_only) = parse_permission_mode(mode) else {
            continue;
        };
        let permission = SandboxPermission {
            path: path.to_string(),
            read_only,
        };
        if seen.insert((app_id.to_string(), path.to_string())) {
            result.push((app_id.to_string(), permission));
        }
    }
    result
}

fn save_all_permissions(entries: &[(String, SandboxPermission)]) -> Result<(), String> {
    let path = sandbox_permissions_path()?;
    let parent = path
        .parent()
        .ok_or_else(|| format!("无效的沙箱权限路径: {}", path.display()))?;
    fs::create_dir_all(parent)
        .map_err(|err| format!("创建沙箱权限目录 {} 失败: {err}", parent.display()))?;

    let mut entries = entries.to_vec();
    entries.sort_by(|(app_a, grant_a), (app_b, grant_b)| {
        app_a
            .cmp(app_b)
            .then_with(|| grant_a.path.cmp(&grant_b.path))
    });

    let mut content = PERMISSIONS_HEADER.to_string();
    for (app_id, grant) in entries {
        content.push_str(&app_id);
        content.push('\t');
        content.push_str(permission_mode(grant.read_only));
        content.push('\t');
        content.push_str(&grant.path);
        content.push('\n');
    }

    let temp = parent.join(format!(
        ".permissions-{}-{}.tmp",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or_default()
    ));
    fs::write(&temp, content)
        .map_err(|err| format!("写入沙箱权限 {} 失败: {err}", temp.display()))?;
    fs::set_permissions(&temp, fs::Permissions::from_mode(0o644))
        .map_err(|err| format!("设置沙箱权限文件权限失败: {err}"))?;
    fs::rename(&temp, &path).map_err(|err| {
        let _ = fs::remove_file(&temp);
        format!("保存沙箱权限 {} 失败: {err}", path.display())
    })
}

fn canonical_permission_path(raw: &str) -> Result<PathBuf, String> {
    if !valid_permission_path_text(raw) {
        return Err("文件访问路径必须是绝对路径，且不能包含控制字符".to_string());
    }
    let canonical = fs::canonicalize(raw)
        .map_err(|err| format!("文件访问目录不存在或无法解析 {}: {err}", raw))?;
    if !canonical.is_dir() {
        return Err(format!("文件访问路径不是目录: {}", canonical.display()));
    }
    let host_home = env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| "HOME 未设置，无法校验文件访问路径".to_string())?;
    if canonical == Path::new("/") || canonical == host_home {
        return Err("不能授权整个根目录或整个主目录；请选择具体子目录，或使用直通模式".to_string());
    }
    Ok(canonical)
}

/// List the host directories the user explicitly granted to an `.iapp`.
///
/// This is only a grant list; the bundle cannot add entries to it.
pub fn list_sandbox_permissions(app_id: &str) -> Vec<SandboxPermission> {
    if !valid_sandbox_app_id(app_id) {
        return Vec::new();
    }
    let mut grants: Vec<_> = load_all_permissions()
        .into_iter()
        .filter_map(|(id, grant)| (id == app_id).then_some(grant))
        .collect();
    grants.sort_by(|a, b| a.path.cmp(&b.path));
    grants
}

/// Grant one host directory to an `.iapp`.
///
/// The path is canonicalized before it is stored. A later symlink swap makes
/// the grant invalid at launch instead of silently exposing the new target.
pub fn set_sandbox_permission(app_id: &str, path: &str, read_only: bool) -> Result<(), String> {
    if !valid_sandbox_app_id(app_id) {
        return Err(format!("无效的 .iapp 标识: {app_id}"));
    }
    let canonical = canonical_permission_path(path)?;
    let stored_path = canonical.to_string_lossy().into_owned();
    let mut entries = load_all_permissions();
    let same_grant =
        |id: &str, grant: &SandboxPermission| id == app_id && grant.path == stored_path;
    let existing_count = entries
        .iter()
        .filter(|(id, grant)| id == app_id && grant.path != stored_path)
        .count();
    if existing_count >= MAX_GRANTS_PER_APP {
        return Err(format!("每个应用最多授权 {MAX_GRANTS_PER_APP} 个目录"));
    }
    if let Some((_, grant)) = entries.iter_mut().find(|(id, grant)| same_grant(id, grant)) {
        grant.read_only = read_only;
    } else {
        entries.push((
            app_id.to_string(),
            SandboxPermission {
                path: stored_path,
                read_only,
            },
        ));
    }
    save_all_permissions(&entries)
}

/// Remove one directory grant from an `.iapp`.
pub fn remove_sandbox_permission(app_id: &str, path: &str) -> Result<(), String> {
    if !valid_sandbox_app_id(app_id) {
        return Err(format!("无效的 .iapp 标识: {app_id}"));
    }
    let canonical = fs::canonicalize(path)
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_else(|_| path.to_string());
    let mut entries = load_all_permissions();
    let before = entries.len();
    entries.retain(|(id, grant)| !(id == app_id && grant.path == canonical));
    if entries.len() == before {
        return Ok(());
    }
    save_all_permissions(&entries)
}

/// Remove every directory grant belonging to an app, e.g. after uninstall.
pub fn clear_sandbox_permissions(app_id: &str) -> Result<(), String> {
    if !valid_sandbox_app_id(app_id) {
        return Ok(());
    }
    let mut entries = load_all_permissions();
    let before = entries.len();
    entries.retain(|(id, _)| id != app_id);
    if entries.len() == before {
        return Ok(());
    }
    save_all_permissions(&entries)
}

/// Common host directories that exist and can be offered as presets.
pub fn sandbox_presets() -> Vec<String> {
    let Some(home) = env::var_os("HOME").map(PathBuf::from) else {
        return Vec::new();
    };
    ["Documents", "Downloads", "Pictures", "Music", "Videos"]
        .iter()
        .filter_map(|name| {
            let path = home.join(name);
            path.is_dir().then(|| {
                fs::canonicalize(&path)
                    .unwrap_or(path)
                    .to_string_lossy()
                    .into_owned()
            })
        })
        .collect()
}

fn add_permission_mounts(cmd: &mut Command, app_id: &str, bundle_dir: &Path) {
    for grant in list_sandbox_permissions(app_id) {
        let path = PathBuf::from(&grant.path);
        let Ok(canonical) = fs::canonicalize(&path) else {
            continue;
        };
        if canonical != path || canonical == Path::new("/") {
            // A symlink was swapped after the user granted the path; do not
            // silently bind a different directory.
            continue;
        }
        if canonical == bundle_dir
            || bundle_dir.starts_with(&canonical)
            || canonical.starts_with(bundle_dir)
        {
            // A grant that contains or sits inside the bundle could let an app
            // overwrite its own executable; this is not needed for file access.
            continue;
        }
        let flag = if grant.read_only {
            "--ro-bind"
        } else {
            "--bind"
        };
        cmd.arg(flag).arg(&canonical).arg(&canonical);
    }
}

fn sandbox_home(app_id: &str) -> Result<PathBuf, String> {
    let home = sandbox_base()?.join(sandbox_key(app_id)).join("home");
    fs::create_dir_all(&home)
        .map_err(|err| format!("创建沙箱目录 {} 失败: {err}", home.display()))?;
    fs::set_permissions(&home, fs::Permissions::from_mode(0o700))
        .map_err(|err| format!("设置沙箱目录权限失败: {err}"))?;
    Ok(home)
}

fn add_runtime_mount(cmd: &mut Command) {
    let Some(runtime) = env::var_os("XDG_RUNTIME_DIR") else {
        return;
    };
    let runtime = PathBuf::from(runtime);
    if !runtime.is_dir() {
        return;
    }
    cmd.arg("--bind")
        .arg(&runtime)
        .arg(&runtime)
        .arg("--setenv")
        .arg("XDG_RUNTIME_DIR")
        .arg(&runtime);
}

fn add_optional_mounts(cmd: &mut Command) {
    for device in ["/dev/dri", "/dev/snd"] {
        if Path::new(device).exists() {
            cmd.arg("--dev-bind").arg(device).arg(device);
        }
    }
}

/// The session's GTK Wayland IM context calls GDK Wayland APIs. Loading it
/// into an X11 GTK process aborts some Tauri/Electron AppImages before mapping.
/// XIM uses the existing XMODIFIERS/fcitx X11 frontend instead; explicit fcitx,
/// ibus or other user choices are preserved. Never change the parent session.
pub(crate) fn x11_gtk_input_method(inherited: Option<&str>) -> Option<&str> {
    match inherited {
        Some("wayland") => Some("xim"),
        other => other,
    }
}

pub(crate) fn apply_x11_input_method(command: &mut Command) {
    // Auto policy selected XWayland too: override the parent's Wayland-only
    // GTK backend. Old Electron GTK builds cannot open DISPLAY otherwise.
    command
        .env("GDK_BACKEND", "x11")
        .env("YIMI_GDK_BACKEND", "x11");
    let inherited = env::var("GTK_IM_MODULE").ok();
    if let Some(value) = x11_gtk_input_method(inherited.as_deref()) {
        command.env("GTK_IM_MODULE", value);
    }
}

/// Only bundles that ship their own old `libwayland-client` need the host
/// library preloaded. Plain `.iapp` bundles keep their own environment.
pub(crate) fn wayland_preload(dir: &Path) -> Option<&'static str> {
    const LIBRARY: &str = "/usr/lib/x86_64-linux-gnu/libwayland-client.so.0";
    let bundled = dir.join("usr/lib/libwayland-client.so.0");
    if env::var_os("WAYLAND_DISPLAY").is_some() && Path::new(LIBRARY).is_file() && bundled.is_file()
    {
        Some(LIBRARY)
    } else {
        None
    }
}

fn display_ready(display: &str) -> bool {
    let Some(number) = display.trim_start_matches(':').split('.').next() else {
        return false;
    };
    if number.is_empty() || !number.chars().all(|ch| ch.is_ascii_digit()) {
        return false;
    }
    if UnixStream::connect(format!("/tmp/.X11-unix/X{number}")).is_err() {
        return false;
    }
    // A socket can exist while the server requires an auth cookie we do not
    // have (for example the SDDM X server). Ask the server for a real reply.
    Command::new("xdpyinfo")
        .arg("-display")
        .arg(display)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

fn find_in_path(program: &str) -> Option<PathBuf> {
    let path = env::var_os("PATH")?;
    env::split_paths(&path)
        .map(|dir| dir.join(program))
        .find(|candidate| candidate.is_file())
}

/// Start `xwayland-satellite` only when the bundle asks for X11 and the
/// session has no usable X11 display. niri normally provides one when the
/// satellite is installed before the session starts; this keeps the current
/// session usable without logging out.
/// 找当前会话里已经运行的 `xwayland-satellite` 的 DISPLAY（niri 通常用 `:1`）。
///
/// niri 自己拉起 satellite，但不会把 `DISPLAY` 导出给 Shell 的子进程；
/// 这里读 `/proc/<pid>/cmdline` 找 `xwayland-satellite :N`，确认 socket 可用后返回。
pub(crate) fn x11_display() -> Option<String> {
    if let Ok(display) = env::var("DISPLAY") {
        if display_ready(&display) {
            return Some(display);
        }
    }
    let entries = std::fs::read_dir("/proc").ok()?;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.chars().all(|ch| ch.is_ascii_digit()) {
            continue;
        }
        let cmdline = match std::fs::read(entry.path().join("cmdline")) {
            Ok(bytes) => bytes,
            Err(_) => continue,
        };
        if let Some(display) = display_from_cmdline(&cmdline) {
            if display_ready(&display) {
                return Some(display);
            }
        }
    }
    None
}

/// 从 `xwayland-satellite :1 -listenfd 64` 这样的 cmdline 里取 `:1`。
fn display_from_cmdline(cmdline: &[u8]) -> Option<String> {
    let args: Vec<String> = cmdline
        .split(|byte| *byte == 0)
        .map(|arg| String::from_utf8_lossy(arg).into_owned())
        .collect();
    if !args
        .iter()
        .any(|arg| arg.rsplit('/').next() == Some("xwayland-satellite"))
    {
        return None;
    }
    args.into_iter()
        .find(|arg| arg.starts_with(':') && arg[1..].starts_with(|ch: char| ch.is_ascii_digit()))
}

pub(crate) fn ensure_xwayland() -> Result<Option<String>, String> {
    if let Some(display) = x11_display() {
        return Ok(Some(display));
    }

    let satellite = find_in_path("xwayland-satellite")
        .or_else(|| {
            let local = Path::new("/usr/local/bin/xwayland-satellite");
            local.is_file().then(|| local.to_path_buf())
        })
        .ok_or_else(|| "XWayland 不可用：未找到 xwayland-satellite".to_string())?;

    let mut last_error = String::new();
    for number in 0..8 {
        let display = format!(":{number}");
        // Do not reuse an X server we did not start: SDDM's server may require
        // an auth cookie, and a bare Xwayland without a WM leaves windows
        // unmapped. Pick a free socket and let xwayland-satellite own it.
        if Path::new(&format!("/tmp/.X11-unix/X{number}")).exists() {
            continue;
        }
        let mut child = match Command::new(&satellite)
            .arg(&display)
            .arg("-ac")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(child) => child,
            Err(err) => {
                return Err(format!(
                    "无法启动 XWayland（{}）: {err}",
                    satellite.display()
                ));
            }
        };

        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if display_ready(&display) {
                thread::spawn(move || {
                    let _ = child.wait();
                });
                return Ok(Some(display));
            }
            if let Ok(Some(status)) = child.try_wait() {
                last_error = format!("xwayland-satellite 退出: {status}");
                break;
            }
            thread::sleep(Duration::from_millis(50));
        }
        let _ = child.kill();
        let _ = child.wait();
    }
    Err(if last_error.is_empty() {
        "XWayland 没有创建可用的 X11 socket".to_string()
    } else {
        format!("XWayland 启动失败: {last_error}")
    })
}

/// AppImages with a `GDK_BACKEND=x11` hook are X11-only; use XWayland instead
/// of forcing Wayland. `display` in Info.toml overrides this choice.
pub(crate) fn needs_xwayland(dir: &Path, display: BundleDisplay) -> bool {
    match display {
        BundleDisplay::Wayland => false,
        BundleDisplay::X11 => true,
        BundleDisplay::Auto => {
            // Electron/CEF 老版本（如 QQ Music 的 Electron 8）只支持 X11；
            // 没有 DISPLAY 时 GPU 进程会反复崩溃。`chrome-sandbox` 是识别
            // Electron 应用最稳定的标志。
            if dir.join("chrome-sandbox").is_file() {
                return true;
            }
            let hooks = dir.join("apprun-hooks");
            let Ok(read_dir) = fs::read_dir(&hooks) else {
                return false;
            };
            read_dir.flatten().any(|entry| {
                let path = entry.path();
                path.extension().and_then(|ext| ext.to_str()) == Some("sh")
                    && fs::read_to_string(path).is_ok_and(|text| {
                        text.contains("GDK_BACKEND=x11") || text.contains("YIMI_GDK_BACKEND:-x11")
                    })
            })
        }
    }
}

fn add_x11_mount(cmd: &mut Command, display: &str) {
    let socket_dir = Path::new("/tmp/.X11-unix");
    if socket_dir.is_dir() {
        cmd.arg("--ro-bind")
            .arg(socket_dir)
            .arg(socket_dir)
            .arg("--setenv")
            .arg("DISPLAY")
            .arg(display);
    }
    let Some(home) = env::var_os("HOME").map(PathBuf::from) else {
        return;
    };
    let xauthority = home.join(".Xauthority");
    if xauthority.is_file() {
        cmd.arg("--ro-bind")
            .arg(&xauthority)
            .arg("/tmp/.Xauthority")
            .arg("--setenv")
            .arg("XAUTHORITY")
            .arg("/tmp/.Xauthority");
    }
}

/// Launch an `.iapp` executable inside a bubblewrap sandbox.
pub(crate) fn launch(
    app_id: &str,
    name: &str,
    dir: &Path,
    exec: &Path,
    display: BundleDisplay,
    x11_display: Option<&str>,
    extra_args: &[String],
    activation_token: Option<&str>,
) -> Result<(), String> {
    if !dir.is_dir() {
        return Err(format!("应用目录不存在: {}", dir.display()));
    }
    if !exec.is_file() {
        return Err(format!("入口不存在: {}", exec.display()));
    }
    let home = sandbox_home(app_id)?;
    let host_home = env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| "HOME 未设置，无法启动沙箱".to_string())?;

    let mut command = Command::new("bwrap");
    // The caller (Launchpad/Search) exits right after spawning, so the
    // sandbox must not be tied to the caller's lifetime.
    command.arg("--new-session").arg("--unshare-all");
    if !is_network_disabled(app_id) {
        command.arg("--share-net");
    }
    command
        .arg("--hostname")
        .arg("yimi-sandbox")
        .arg("--cap-drop")
        .arg("ALL")
        .arg("--ro-bind")
        .arg("/")
        .arg("/")
        .arg("--tmpfs")
        .arg(&host_home)
        .arg("--tmpfs")
        .arg("/tmp")
        .arg("--dir")
        .arg(SANDBOX_HOME)
        .arg("--bind")
        .arg(&home)
        .arg(SANDBOX_HOME)
        .arg("--dev")
        .arg("/dev")
        .arg("--proc")
        .arg("/proc")
        .arg("--ro-bind")
        .arg("/sys")
        .arg("/sys")
        .arg("--tmpfs")
        .arg("/dev/shm");
    if dir != host_home && dir.starts_with(&host_home) {
        command.arg("--ro-bind").arg(dir).arg(dir);
    }
    add_permission_mounts(&mut command, app_id, dir);
    if let Some(display) = x11_display {
        add_x11_mount(&mut command, display);
        command
            .arg("--setenv")
            .arg("GDK_BACKEND")
            .arg("x11")
            .arg("--setenv")
            .arg("YIMI_GDK_BACKEND")
            .arg("x11");
        let inherited = env::var("GTK_IM_MODULE").ok();
        if let Some(value) = x11_gtk_input_method(inherited.as_deref()) {
            command.arg("--setenv").arg("GTK_IM_MODULE").arg(value);
        }
    }
    add_runtime_mount(&mut command);
    add_optional_mounts(&mut command);
    command
        .arg("--setenv")
        .arg("HOME")
        .arg(SANDBOX_HOME)
        .arg("--setenv")
        .arg("XDG_CONFIG_HOME")
        .arg(format!("{SANDBOX_HOME}/.config"))
        .arg("--setenv")
        .arg("XDG_CACHE_HOME")
        .arg(format!("{SANDBOX_HOME}/.cache"))
        .arg("--setenv")
        .arg("XDG_DATA_HOME")
        .arg(format!("{SANDBOX_HOME}/.local/share"))
        .arg("--setenv")
        .arg("XDG_STATE_HOME")
        .arg(format!("{SANDBOX_HOME}/.local/state"))
        .arg("--setenv")
        .arg("TMPDIR")
        .arg("/tmp");
    match display {
        BundleDisplay::Wayland => {
            command
                .arg("--setenv")
                .arg("GDK_BACKEND")
                .arg("wayland")
                .arg("--setenv")
                .arg("YIMI_GDK_BACKEND")
                .arg("wayland");
            if let Some(preload) = wayland_preload(dir) {
                command.arg("--setenv").arg("LD_PRELOAD").arg(preload);
            }
        }
        BundleDisplay::X11 => {
            command
                .arg("--setenv")
                .arg("GDK_BACKEND")
                .arg("x11")
                .arg("--setenv")
                .arg("YIMI_GDK_BACKEND")
                .arg("x11");
        }
        BundleDisplay::Auto => {}
    }
    if let Some(token) = activation_token {
        command
            .arg("--setenv")
            .arg("XDG_ACTIVATION_TOKEN")
            .arg(token);
    }
    command
        .arg("--setenv")
        .arg("APPDIR")
        .arg(dir)
        .arg("--chdir")
        .arg(dir)
        .arg("--");
    command.arg(exec);
    command.args(extra_args);

    command
        .spawn()
        .map(|_| ())
        .map_err(|err| format!("无法在沙箱中启动 {name}（需要 bubblewrap）: {err}"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn parses_display_from_satellite_cmdline() {
        let cmdline = b"/usr/local/bin/xwayland-satellite\0:1\0-listenfd\0";
        assert_eq!(display_from_cmdline(cmdline).as_deref(), Some(":1"));
        assert_eq!(display_from_cmdline(b"/usr/bin/niri\0--session\0"), None);
    }

    use super::*;
    use std::sync::Mutex;

    static ENV_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn sandbox_key_is_filesystem_safe() {
        assert_eq!(sandbox_key("iapp:dev.example.App"), "iapp_dev.example.App");
        assert_eq!(sandbox_key("iapp:../../evil"), "iapp_.._.._evil");
        assert_eq!(sandbox_key(""), "app");
    }

    #[test]
    fn sandbox_optout_roundtrip() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|poison| poison.into_inner());
        let dir = env::temp_dir().join(format!("yimi-sandbox-optout-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("optout");
        unsafe { env::set_var("YIMI_SANDBOX_OPTOUT", &path) };

        set_sandbox_opted_out("iapp:dev.example.SandboxOptOut", true).unwrap();
        assert!(is_sandbox_opted_out("iapp:dev.example.SandboxOptOut"));
        assert_eq!(
            list_sandbox_optouts(),
            vec!["iapp:dev.example.SandboxOptOut"]
        );
        assert!(!is_sandbox_opted_out("iapp:dev.example.Other"));
        assert!(set_sandbox_opted_out("iapp:../escape", true).is_err());

        set_sandbox_opted_out("iapp:dev.example.SandboxOptOut", false).unwrap();
        assert!(list_sandbox_optouts().is_empty());
        assert!(!is_sandbox_opted_out("iapp:dev.example.SandboxOptOut"));

        unsafe { env::remove_var("YIMI_SANDBOX_OPTOUT") };
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn sandbox_home_uses_private_permissions() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|poison| poison.into_inner());
        let dir = env::temp_dir().join(format!("yimi-sandbox-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        unsafe { env::set_var("YIMI_SANDBOX_DIR", &dir) };
        let home = sandbox_home("iapp:test").expect("home");
        let mode = fs::metadata(&home).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);
        unsafe { env::remove_var("YIMI_SANDBOX_DIR") };
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn launches_iapp_with_private_home() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|poison| poison.into_inner());
        if Command::new("bwrap").arg("--version").output().is_err() {
            return;
        }
        let root = env::var_os("HOME")
            .map(PathBuf::from)
            .expect("HOME")
            .join(".cache")
            .join(format!("yimi-sandbox-probe-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let bundle = root.join("Probe.iapp");
        fs::create_dir_all(&bundle).unwrap();
        let host_home = env::var("HOME").unwrap();
        let secret = PathBuf::from(&host_home).join(".yimi-sandbox-probe-secret");
        fs::write(&secret, "secret").unwrap();
        let script = format!(
            "#!/bin/sh\nprintf '%s' \"$HOME\" > \"$HOME/probe\"\ntouch \"{}/forbidden\" 2>/dev/null\nif [ -e \"{}\" ]; then echo visible > \"$HOME/secret-visible\"; else echo hidden > \"$HOME/secret-hidden\"; fi\n",
            host_home,
            secret.display()
        );
        let exec = bundle.join("AppRun");
        fs::write(&exec, script).unwrap();
        fs::set_permissions(&exec, fs::Permissions::from_mode(0o755)).unwrap();
        let sandbox_root = root.join("sandbox");
        unsafe { env::set_var("YIMI_SANDBOX_DIR", &sandbox_root) };
        launch(
            "iapp:test.Probe",
            "Probe",
            &bundle,
            &exec,
            BundleDisplay::Wayland,
            None,
            &[],
            None,
        )
        .unwrap();
        let home = sandbox_root.join("iapp_test.Probe/home/probe");
        for _ in 0..100 {
            if home.is_file() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let marker = sandbox_root.join("iapp_test.Probe/home/secret-hidden");
        for _ in 0..100 {
            if marker.is_file() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(
            marker.is_file(),
            "host home sentinel was visible in sandbox"
        );
        let _ = fs::remove_file(&secret);
        let value = fs::read_to_string(&home).unwrap_or_default();
        assert_eq!(value, SANDBOX_HOME);
        assert!(!Path::new(&host_home).join("forbidden").exists());
        unsafe { env::remove_var("YIMI_SANDBOX_DIR") };
        let _ = fs::remove_dir_all(&root);
    }
    #[test]
    fn network_policy_roundtrip() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|poison| poison.into_inner());
        let dir = env::temp_dir().join(format!("yimi-sandbox-network-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("network");
        unsafe { env::set_var("YIMI_SANDBOX_NETWORK", &path) };

        assert!(!is_network_disabled("iapp:dev.example.NetworkOff"));
        assert!(list_network_disabled().is_empty());
        set_network_disabled("iapp:dev.example.NetworkOff", true).unwrap();
        assert!(is_network_disabled("iapp:dev.example.NetworkOff"));
        assert_eq!(list_network_disabled(), vec!["iapp:dev.example.NetworkOff"]);
        assert!(set_network_disabled("iapp:../escape", true).is_err());

        set_network_disabled("iapp:dev.example.NetworkOff", false).unwrap();
        assert!(!is_network_disabled("iapp:dev.example.NetworkOff"));
        assert!(list_network_disabled().is_empty());

        unsafe { env::remove_var("YIMI_SANDBOX_NETWORK") };
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn sandbox_permission_roundtrip() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|poison| poison.into_inner());
        let root = env::temp_dir().join(format!("yimi-sandbox-permissions-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let docs = root.join("Documents");
        let downloads = root.join("Downloads");
        fs::create_dir_all(&docs).unwrap();
        fs::create_dir_all(&downloads).unwrap();
        let policy = root.join("permissions");
        unsafe { env::set_var("YIMI_SANDBOX_PERMISSIONS", &policy) };
        let app = "iapp:dev.example.PermissionTest";

        set_sandbox_permission(app, docs.to_str().unwrap(), true).unwrap();
        set_sandbox_permission(app, downloads.to_str().unwrap(), false).unwrap();
        let grants = list_sandbox_permissions(app);
        assert_eq!(grants.len(), 2);
        assert!(grants
            .iter()
            .any(|grant| grant.path == docs.to_string_lossy() && grant.read_only));
        assert!(grants
            .iter()
            .any(|grant| grant.path == downloads.to_string_lossy() && !grant.read_only));

        // Upsert changes the mode instead of adding a duplicate.
        set_sandbox_permission(app, docs.to_str().unwrap(), false).unwrap();
        let grants = list_sandbox_permissions(app);
        assert_eq!(grants.len(), 2);
        assert!(grants
            .iter()
            .any(|grant| grant.path == docs.to_string_lossy() && !grant.read_only));

        // Invalid paths and the whole home directory are rejected.
        assert!(set_sandbox_permission(app, "relative/path", true).is_err());
        assert!(set_sandbox_permission(app, "/does/not/exist", true).is_err());
        assert!(set_sandbox_permission(app, "/", true).is_err());
        let home = env::var("HOME").unwrap();
        assert!(set_sandbox_permission(app, &home, true).is_err());
        assert!(set_sandbox_permission("not-an-app", docs.to_str().unwrap(), true).is_err());

        remove_sandbox_permission(app, downloads.to_str().unwrap()).unwrap();
        assert_eq!(list_sandbox_permissions(app).len(), 1);
        clear_sandbox_permissions(app).unwrap();
        assert!(list_sandbox_permissions(app).is_empty());

        unsafe { env::remove_var("YIMI_SANDBOX_PERMISSIONS") };
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn mounts_only_granted_directories() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|poison| poison.into_inner());
        if Command::new("bwrap").arg("--version").output().is_err() {
            return;
        }
        let root = env::var_os("HOME")
            .map(PathBuf::from)
            .expect("HOME")
            .join(".cache")
            .join(format!("yimi-sandbox-grants-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let bundle = root.join("Grants.iapp");
        let granted_rw = root.join("granted-rw");
        let granted_ro = root.join("granted-ro");
        let denied = root.join("denied");
        for dir in [&bundle, &granted_rw, &granted_ro, &denied] {
            fs::create_dir_all(dir).unwrap();
        }
        fs::write(denied.join("secret"), "secret").unwrap();
        let policy = root.join("permissions");
        let sandbox_root = root.join("sandbox");
        unsafe {
            env::set_var("YIMI_SANDBOX_PERMISSIONS", &policy);
            env::set_var("YIMI_SANDBOX_DIR", &sandbox_root);
        }
        let app = "iapp:test.Grants";
        set_sandbox_permission(app, granted_rw.to_str().unwrap(), false).unwrap();
        set_sandbox_permission(app, granted_ro.to_str().unwrap(), true).unwrap();

        let script = format!(
            "#!/bin/sh\nprintf '%s' \"$HOME\" > \"$HOME/probe\"\nprintf ok > \"{}/rw-ok\"\nif {{ printf bad > \"{}/ro-bad\"; }} 2>/dev/null; then echo succeeded > \"$HOME/ro-write-succeeded\"; fi\nif [ -e \"{}/secret\" ]; then echo visible > \"$HOME/denied-visible\"; else echo hidden > \"$HOME/denied-hidden\"; fi\n",
            granted_rw.display(),
            granted_ro.display(),
            denied.display()
        );
        let exec = bundle.join("AppRun");
        fs::write(&exec, script).unwrap();
        fs::set_permissions(&exec, fs::Permissions::from_mode(0o755)).unwrap();
        launch(
            app,
            "Grants",
            &bundle,
            &exec,
            BundleDisplay::Wayland,
            None,
            &[],
            None,
        )
        .unwrap();

        let home = sandbox_root.join("iapp_test.Grants/home");
        for _ in 0..100 {
            if home.join("probe").is_file() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert_eq!(
            fs::read_to_string(home.join("probe")).unwrap(),
            SANDBOX_HOME
        );
        assert!(granted_rw.join("rw-ok").is_file());
        assert!(!granted_ro.join("ro-bad").exists());
        assert!(!home.join("ro-write-succeeded").exists());
        assert!(home.join("denied-hidden").is_file());
        assert!(!home.join("denied-visible").exists());

        unsafe {
            env::remove_var("YIMI_SANDBOX_PERMISSIONS");
            env::remove_var("YIMI_SANDBOX_DIR");
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn resolved_x11_backend_overrides_wayland_session_for_auto_bundles() {
        let mut command = Command::new("probe");
        command.env("GDK_BACKEND", "wayland");
        apply_x11_input_method(&mut command);
        let values = command
            .get_envs()
            .collect::<std::collections::BTreeMap<_, _>>();
        assert_eq!(
            values.get(std::ffi::OsStr::new("GDK_BACKEND")),
            Some(&Some(std::ffi::OsStr::new("x11")))
        );
        assert_eq!(
            values.get(std::ffi::OsStr::new("YIMI_GDK_BACKEND")),
            Some(&Some(std::ffi::OsStr::new("x11")))
        );
    }

    #[test]
    fn x11_input_method_replaces_only_wayland_context() {
        assert_eq!(x11_gtk_input_method(Some("wayland")), Some("xim"));
        assert_eq!(x11_gtk_input_method(Some("fcitx")), Some("fcitx"));
        assert_eq!(x11_gtk_input_method(Some("ibus")), Some("ibus"));
        assert_eq!(x11_gtk_input_method(Some("")), Some(""));
        assert_eq!(x11_gtk_input_method(None), None);
    }

    #[test]
    fn display_policy_uses_x11_only_for_x11_hooks() {
        let base = env::temp_dir().join(format!("yimi-display-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let wayland = base.join("Wayland.iapp");
        let x11 = base.join("X11.iapp");
        fs::create_dir_all(&wayland).unwrap();
        fs::create_dir_all(x11.join("apprun-hooks")).unwrap();
        fs::write(x11.join("apprun-hooks/gtk.sh"), "export GDK_BACKEND=x11\n").unwrap();

        assert!(!needs_xwayland(&wayland, BundleDisplay::Auto));
        assert!(needs_xwayland(&x11, BundleDisplay::Auto));
        assert!(!needs_xwayland(&x11, BundleDisplay::Wayland));
        assert!(needs_xwayland(&wayland, BundleDisplay::X11));

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn wayland_preload_requires_bundled_client() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|poison| poison.into_inner());
        let base = env::temp_dir().join(format!("yimi-preload-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("usr/lib")).unwrap();
        env::set_var("WAYLAND_DISPLAY", "wayland-test");
        assert!(wayland_preload(&base).is_none());

        fs::write(base.join("usr/lib/libwayland-client.so.0"), "").unwrap();
        if Path::new("/usr/lib/x86_64-linux-gnu/libwayland-client.so.0").is_file() {
            assert_eq!(
                wayland_preload(&base),
                Some("/usr/lib/x86_64-linux-gnu/libwayland-client.so.0")
            );
        }

        env::remove_var("WAYLAND_DISPLAY");
        let _ = fs::remove_dir_all(&base);
    }
}
