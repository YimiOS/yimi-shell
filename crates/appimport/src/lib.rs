//! Import an AppImage into a Yimi `.iapp` application bundle.
//!
//! AppImages are extracted with `--appimage-extract` (no FUSE required), then
//! copied into `~/Applications/<id>.iapp` or `/Applications/<id>.iapp` with a
//! generated `Info.toml`.
use base64::{engine::general_purpose::STANDARD as BASE64_STANDARD, Engine as _};
use semver::Version;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::env;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug)]
pub struct ImportedApp {
    pub id: String,
    pub path: PathBuf,
}

/// An application bundle currently present in `~/Applications` or
/// `/Applications`, as shown by Settings.
#[derive(Serialize, Clone, Debug)]
pub struct InstalledApp {
    pub id: String,
    pub name: String,
    pub comment: String,
    pub kind: String,
    pub path: PathBuf,
    pub system: bool,
    pub source_path: String,
    pub source_sha256: String,
    pub enhanced: bool,
    pub version: String,
    pub update_url: String,
    pub homepage: String,
    pub license: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct UpdateInfo {
    pub current_version: String,
    pub latest_version: String,
    pub download_url: String,
    pub sha256: String,
    pub notes: String,
    pub available: bool,
    pub signature_verified: bool,
    pub signature_key: String,
    #[serde(default)]
    pub next_key_id: String,
    #[serde(default)]
    pub next_public_key: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct UpdateCheckResult {
    pub id: String,
    pub name: String,
    pub available: bool,
    pub update: Option<UpdateInfo>,
    pub error: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct UpdateStatus {
    pub schema: u32,
    pub checked_at: u64,
    pub results: Vec<UpdateCheckResult>,
}

#[derive(Serialize, Clone, Debug)]
pub struct UpdatedApp {
    pub id: String,
    pub version: String,
    pub path: PathBuf,
    pub source_path: PathBuf,
    pub rotated_key: Option<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct TrustedKey {
    pub key_id: String,
    pub path: PathBuf,
    pub system: bool,
    pub revoked: bool,
}

#[derive(Deserialize)]
struct UpdateManifest {
    #[serde(default)]
    version: String,
    #[serde(default)]
    download_url: String,
    #[serde(default)]
    sha256: String,
    #[serde(default)]
    notes: String,
    #[serde(default)]
    signature: String,
    #[serde(default)]
    key_id: String,
    #[serde(default)]
    next_key_id: String,
    #[serde(default)]
    next_public_key: String,
}

#[derive(Deserialize, Default)]
struct BundleInfoFile {
    #[serde(default)]
    id: String,
    #[serde(default)]
    bundle_name: String,
    #[serde(default)]
    comment: String,
    #[serde(default)]
    names: HashMap<String, String>,
    #[serde(default)]
    source_path: String,
    #[serde(default)]
    source_sha256: String,
    #[serde(default)]
    enhanced: Option<bool>,
    #[serde(default)]
    source: String,
    #[serde(default)]
    version: String,
    #[serde(default)]
    update_url: String,
    #[serde(default)]
    homepage: String,
    #[serde(default)]
    license: String,
}

#[derive(Deserialize)]
struct EnhancedInfo {
    #[serde(default)]
    schema: u32,
    #[serde(default)]
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    entry: String,
    #[serde(default)]
    desktop: String,
    #[serde(default)]
    icon: String,
    #[serde(default)]
    comment: String,
    #[serde(default)]
    names: HashMap<String, String>,
    #[serde(default)]
    bundle_name: String,
    #[serde(default)]
    version: String,
    #[serde(default)]
    update_url: String,
    #[serde(default)]
    homepage: String,
    #[serde(default)]
    license: String,
}

#[derive(Serialize)]
struct GeneratedInfo {
    schema: u32,
    id: String,
    bundle_name: String,
    kind: String,
    exec: String,
    icon: String,
    window_ids: Vec<String>,
    comment: String,
    source: String,
    enhanced: bool,
    source_path: String,
    source_sha256: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    version: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    update_url: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    homepage: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    license: String,
    names: BTreeMap<String, String>,
}

struct DesktopInfo {
    name: String,
    comment: String,
    icon: String,
    path: PathBuf,
    window_ids: Vec<String>,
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

fn localized<'a>(fields: &'a HashMap<String, String>, key: &str) -> Option<&'a String> {
    for tag in locale_tags() {
        if let Some(value) = fields.get(&format!("{key}[{tag}]")) {
            return Some(value);
        }
    }
    fields.get(key)
}

fn parse_desktop(path: &Path) -> Option<DesktopInfo> {
    let text = fs::read_to_string(path).ok()?;
    let mut fields = HashMap::new();
    let mut in_entry = false;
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
    let exec = fields.get("Exec")?;
    if exec.is_empty() {
        return None;
    }
    Some(DesktopInfo {
        name: localized(&fields, "Name").cloned().unwrap_or_default(),
        comment: localized(&fields, "Comment").cloned().unwrap_or_default(),
        icon: fields.get("Icon").cloned().unwrap_or_default(),
        path: path.to_path_buf(),
        window_ids: fields
            .get("StartupWMClass")
            .filter(|value| !value.is_empty())
            .cloned()
            .into_iter()
            .collect(),
    })
}

fn walk_files(root: &Path, extension: &str) -> Vec<PathBuf> {
    let mut result = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(read_dir) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in read_dir.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().and_then(|ext| ext.to_str()) == Some(extension) {
                result.push(path);
            }
        }
    }
    result.sort();
    result
}

/// Bundle-internal paths must stay inside the bundle. Absolute paths and `..`
/// would otherwise let a crafted `yimi.toml` execute files outside the app.
fn safe_relative(value: &str) -> Option<PathBuf> {
    if value.is_empty() {
        return None;
    }
    let path = Path::new(value);
    if path.is_absolute() {
        return None;
    }
    let mut clean = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => clean.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    if clean.as_os_str().is_empty() {
        None
    } else {
        Some(clean)
    }
}

fn is_inside_bundle(root: &Path, relative: &Path) -> bool {
    let Ok(root) = root.canonicalize() else {
        return false;
    };
    let Ok(file) = root.join(relative).canonicalize() else {
        return false;
    };
    file.starts_with(&root)
}

fn find_icon(root: &Path, requested: &str) -> String {
    if let Some(relative) = safe_relative(requested) {
        let relative_name = relative.to_string_lossy().into_owned();
        if is_inside_bundle(root, &relative) {
            return relative_name;
        }
        for extension in ["png", "svg", "xpm"] {
            let candidate = PathBuf::from(format!("{relative_name}.{extension}"));
            if is_inside_bundle(root, &candidate) {
                return candidate.to_string_lossy().into_owned();
            }
        }
    }
    let dir_icon = Path::new(".DirIcon");
    if is_inside_bundle(root, dir_icon) {
        return ".DirIcon".to_string();
    }
    for extension in ["png", "svg"] {
        if let Some(candidate) = walk_files(root, extension).into_iter().next() {
            if let Ok(relative) = candidate.strip_prefix(root) {
                if is_inside_bundle(root, relative) {
                    return relative.to_string_lossy().into_owned();
                }
            }
        }
    }
    String::new()
}

fn sha256(path: &Path) -> String {
    Command::new("sha256sum")
        .arg(path)
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| {
            String::from_utf8(output.stdout)
                .ok()
                .and_then(|text| text.split_whitespace().next().map(str::to_string))
        })
        .unwrap_or_default()
}

fn copy_dir_all(source: &Path, target: &Path) -> Result<(), String> {
    fs::create_dir_all(target).map_err(|err| format!("创建 {} 失败: {err}", target.display()))?;
    let read_dir =
        fs::read_dir(source).map_err(|err| format!("读取 {} 失败: {err}", source.display()))?;
    for entry in read_dir.flatten() {
        let from = entry.path();
        let to = target.join(entry.file_name());
        let metadata = fs::symlink_metadata(&from)
            .map_err(|err| format!("读取 {} 失败: {err}", from.display()))?;
        if metadata.file_type().is_symlink() {
            let link = fs::read_link(&from)
                .map_err(|err| format!("读取符号链接 {} 失败: {err}", from.display()))?;
            #[cfg(unix)]
            std::os::unix::fs::symlink(&link, &to)
                .map_err(|err| format!("复制符号链接 {} 失败: {err}", from.display()))?;
            #[cfg(not(unix))]
            fs::copy(&from, &to).map_err(|err| format!("复制 {} 失败: {err}", from.display()))?;
        } else if metadata.is_dir() {
            copy_dir_all(&from, &to)?;
        } else {
            fs::copy(&from, &to).map_err(|err| format!("复制 {} 失败: {err}", from.display()))?;
        }
    }
    Ok(())
}

fn patch_wayland_gtk_hook(root: &Path) -> Result<(), String> {
    let hooks = root.join("apprun-hooks");
    let read_dir = match fs::read_dir(&hooks) {
        Ok(read_dir) => read_dir,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(format!("读取 {} 失败: {err}", hooks.display())),
    };
    for entry in read_dir.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("sh") {
            continue;
        }
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(_) => continue,
        };
        if !text.contains("export GDK_BACKEND=x11") {
            continue;
        }
        let patched = text.replace(
            "export GDK_BACKEND=x11",
            "export GDK_BACKEND=\"${YIMI_GDK_BACKEND:-x11}\"",
        );
        fs::write(&path, patched).map_err(|err| format!("写入 {} 失败: {err}", path.display()))?;
    }
    Ok(())
}

fn sanitize_id(value: &str) -> String {
    let mut id: String = value
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-') {
                ch
            } else {
                '-'
            }
        })
        .collect();
    while id.starts_with('-') || id.starts_with('.') {
        id.remove(0);
    }
    if id.is_empty() {
        id.push_str("app");
    }
    id
}

/// 解包期间临时补上执行位，结束后恢复原权限。
///
/// “双击 AppImage = 安装”依赖文件没有执行位（否则文件管理器会直接运行它），
/// 但 `--appimage-extract` 仍要求可执行，所以这里临时 chmod +x。
struct ExecuteGuard {
    path: std::path::PathBuf,
    original: Option<u32>,
}

impl ExecuteGuard {
    fn new(path: &Path) -> Self {
        use std::os::unix::fs::PermissionsExt;
        let original = fs::metadata(path)
            .ok()
            .map(|metadata| metadata.permissions().mode());
        if let Some(mode) = original {
            if mode & 0o111 == 0 {
                let _ = fs::set_permissions(path, fs::Permissions::from_mode(mode | 0o100));
            }
        }
        Self {
            path: path.to_path_buf(),
            original,
        }
    }
}

impl Drop for ExecuteGuard {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        if let Some(mode) = self.original {
            let _ = fs::set_permissions(&self.path, fs::Permissions::from_mode(mode));
        }
    }
}

fn is_root() -> bool {
    Command::new("id")
        .arg("-u")
        .output()
        .ok()
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .map(|uid| uid.trim() == "0")
        .unwrap_or(false)
}

pub fn import_appimage(source: &Path, system: bool) -> Result<ImportedApp, String> {
    import_appimage_mode(source, system, false, None)
}

/// Import or replace an existing `.iapp` with the same bundle ID.
pub fn import_appimage_replace(source: &Path, system: bool) -> Result<ImportedApp, String> {
    import_appimage_mode(source, system, true, None)
}

fn import_appimage_mode(
    source: &Path,
    system: bool,
    replace: bool,
    expected_id: Option<&str>,
) -> Result<ImportedApp, String> {
    let source = source
        .canonicalize()
        .map_err(|err| format!("找不到 AppImage {}: {err}", source.display()))?;
    if !source.is_file() {
        return Err(format!("不是文件: {}", source.display()));
    }
    if system {
        return Err("不支持系统级应用导入；用户应用安装到 ~/Applications".to_string());
    }

    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let temp = env::temp_dir().join(format!("yimi-appimport-{}-{unique}", std::process::id()));
    fs::create_dir_all(&temp).map_err(|err| format!("创建临时目录失败: {err}"))?;

    let _execute_guard = ExecuteGuard::new(&source);
    let result = (|| {
        let output = Command::new(&source)
            .arg("--appimage-extract")
            .current_dir(&temp)
            .output()
            .map_err(|err| format!("无法解包 AppImage: {err}"))?;
        if !output.status.success() {
            return Err(format!(
                "AppImage 解包失败: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        let root = temp.join("squashfs-root");
        if !root.is_dir() {
            return Err("解包后没有 squashfs-root".to_string());
        }

        let enhanced = match fs::read_to_string(root.join("yimi.toml")) {
            Ok(text) => Some(
                toml::from_str::<EnhancedInfo>(&text)
                    .map_err(|err| format!("yimi.toml 无效: {err}"))?,
            ),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
            Err(err) => return Err(format!("读取 yimi.toml 失败: {err}")),
        };
        if let Some(info) = &enhanced {
            if info.schema != 1 || info.id.trim().is_empty() || info.name.trim().is_empty() {
                return Err("yimi.toml 必须包含 schema = 1、id 和 name".to_string());
            }
            if sanitize_id(&info.id) != info.id {
                return Err("yimi.toml 中的 id 无效".to_string());
            }
        }
        let kind = if enhanced.is_some() { "mapp" } else { "iapp" };
        let desktop = if let Some(info) = &enhanced {
            if info.desktop.is_empty() {
                None
            } else {
                let relative = safe_relative(&info.desktop)
                    .ok_or_else(|| format!("desktop 路径无效: {}", info.desktop))?;
                if !is_inside_bundle(&root, &relative) {
                    return Err(format!("desktop 路径无效: {}", info.desktop));
                }
                parse_desktop(&root.join(relative))
            }
        } else {
            None
        }
        .or_else(|| {
            walk_files(&root, "desktop")
                .into_iter()
                .find_map(|path| parse_desktop(&path))
        });

        let file_stem = source
            .file_stem()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "AppImage".to_string());
        let id = sanitize_id(
            &enhanced
                .as_ref()
                .map(|info| info.id.clone())
                .filter(|id| !id.is_empty())
                .or_else(|| {
                    desktop.as_ref().and_then(|entry| {
                        entry
                            .path
                            .file_stem()
                            .map(|name| name.to_string_lossy().into_owned())
                    })
                })
                .unwrap_or_else(|| file_stem.clone()),
        );
        if let Some(expected) = expected_id {
            if format!("{kind}:{id}") != expected {
                return Err(format!(
                    "更新包 ID 不匹配：期望 {expected}，实际 {kind}:{id}；未替换应用"
                ));
            }
        }
        let name = enhanced
            .as_ref()
            .map(|info| info.name.clone())
            .filter(|name| !name.is_empty())
            .or_else(|| desktop.as_ref().map(|entry| entry.name.clone()))
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| file_stem.clone());
        let comment = enhanced
            .as_ref()
            .map(|info| info.comment.clone())
            .filter(|comment| !comment.is_empty())
            .or_else(|| desktop.as_ref().map(|entry| entry.comment.clone()))
            .unwrap_or_else(|| "AppImage 集成应用".to_string());
        let entry_raw = enhanced
            .as_ref()
            .map(|info| info.entry.clone())
            .filter(|entry| !entry.is_empty())
            .unwrap_or_else(|| "AppRun".to_string());
        let entry_path =
            safe_relative(&entry_raw).ok_or_else(|| format!("入口路径无效: {entry_raw}"))?;
        if !is_inside_bundle(&root, &entry_path) || !root.join(&entry_path).is_file() {
            return Err(format!("入口不存在: {entry_raw}"));
        }
        let entry = entry_path.to_string_lossy().into_owned();
        let icon = find_icon(
            &root,
            &enhanced
                .as_ref()
                .map(|info| info.icon.clone())
                .filter(|icon| !icon.is_empty())
                .or_else(|| desktop.as_ref().map(|entry| entry.icon.clone()))
                .unwrap_or_default(),
        );

        // Refuse ID collisions across scopes and types, including legacy enhanced
        // iapps. Migration must also update launcher references and is separate.
        let home = env::var_os("HOME")
            .map(PathBuf::from)
            .ok_or_else(|| "HOME 未设置".to_string())?;
        let user_root = home.join("Applications");
        let target = user_root.join(format!("{id}.{kind}"));
        for dir in [PathBuf::from("/Applications"), user_root.clone()] {
            if let Ok(entries) = fs::read_dir(&dir) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    let Some(ext) = path.extension().and_then(|value| value.to_str()) else {
                        continue;
                    };
                    if !matches!(ext, "mapp" | "iapp") || path == target {
                        continue;
                    }
                    if read_installed(&path, ext, dir == Path::new("/Applications")).is_some_and(
                        |app| {
                            app.id
                                .split_once(':')
                                .is_some_and(|(_, existing)| existing == id)
                        },
                    ) {
                        return Err(format!(
                            "应用 ID {id} 已被 {} 使用；请先处理冲突",
                            path.display()
                        ));
                    }
                }
            }
        }
        if let Ok(entries) = fs::read_dir("/Applications") {
            for entry in entries.flatten() {
                let path = entry.path();
                let Some(ext) = path.extension().and_then(|value| value.to_str()) else {
                    continue;
                };
                if matches!(ext, "mapp" | "iapp")
                    && read_installed(&path, ext, true).is_some_and(|app| {
                        app.id
                            .split_once(':')
                            .is_some_and(|(_, existing)| existing == id)
                    })
                {
                    return Err(format!("应用 ID {id} 属于系统自带应用"));
                }
            }
        }
        if target.exists() && !replace {
            return Err(format!("目标已存在: {}", target.display()));
        }
        let parent = target
            .parent()
            .ok_or_else(|| format!("无效目标路径: {}", target.display()))?;
        fs::create_dir_all(parent)
            .map_err(|err| format!("创建 {} 失败: {err}", parent.display()))?;
        let staging = parent.join(format!(
            ".{}.iapp.tmp-{unique}",
            target
                .file_stem()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| "app".to_string())
        ));
        if let Err(err) = copy_dir_all(&root, &staging) {
            let _ = fs::remove_dir_all(&staging);
            return Err(err);
        }
        if let Err(err) = patch_wayland_gtk_hook(&staging) {
            let _ = fs::remove_dir_all(&staging);
            return Err(err);
        }

        let mut names = BTreeMap::new();
        names.insert("default".to_string(), name.clone());
        if let Some(enhanced) = &enhanced {
            names.extend(enhanced.names.clone());
        }
        if !names.contains_key("zh_CN") && desktop.is_some() {
            names.insert("zh_CN".to_string(), name.clone());
        }
        let bundle_name = enhanced
            .as_ref()
            .map(|info| info.bundle_name.clone())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| id.clone());
        let previous = expected_id.and_then(|expected| {
            list_installed()
                .into_iter()
                .find(|candidate| candidate.id == expected)
        });
        let version = enhanced
            .as_ref()
            .map(|info| info.version.clone())
            .filter(|version| !version.is_empty())
            .or_else(|| previous.as_ref().map(|app| app.version.clone()))
            .unwrap_or_default();
        let update_url = enhanced
            .as_ref()
            .map(|info| info.update_url.clone())
            .filter(|url| !url.is_empty())
            .or_else(|| previous.as_ref().map(|app| app.update_url.clone()))
            .unwrap_or_default();
        let homepage = enhanced
            .as_ref()
            .map(|info| info.homepage.clone())
            .filter(|value| !value.is_empty())
            .or_else(|| previous.as_ref().map(|app| app.homepage.clone()))
            .unwrap_or_default();
        let license = enhanced
            .as_ref()
            .map(|info| info.license.clone())
            .filter(|value| !value.is_empty())
            .or_else(|| previous.as_ref().map(|app| app.license.clone()))
            .unwrap_or_default();
        let info = GeneratedInfo {
            schema: 1,
            id: id.clone(),
            bundle_name,
            kind: "appimage".to_string(),
            exec: entry,
            window_ids: desktop
                .as_ref()
                .map(|entry| entry.window_ids.clone())
                .unwrap_or_default(),
            icon,
            comment,
            source: "appimage".to_string(),
            enhanced: enhanced.is_some(),
            source_path: source.to_string_lossy().into_owned(),
            source_sha256: sha256(&source),
            version,
            update_url,
            homepage,
            license,
            names,
        };
        let text =
            toml::to_string_pretty(&info).map_err(|err| format!("生成 Info.toml 失败: {err}"))?;
        if let Err(err) = fs::write(staging.join("Info.toml"), text) {
            let _ = fs::remove_dir_all(&staging);
            return Err(format!("写入 Info.toml 失败: {err}"));
        }
        if let Err(err) = publish_bundle(&staging, &target, replace, unique) {
            let _ = fs::remove_dir_all(&staging);
            return Err(err);
        }

        Ok(ImportedApp {
            id: format!("{kind}:{id}"),
            path: target,
        })
    })();

    let _ = fs::remove_dir_all(&temp);
    result
}

fn publish_bundle(
    staging: &Path,
    target: &Path,
    replace: bool,
    unique: u128,
) -> Result<(), String> {
    if !target.exists() {
        return fs::rename(staging, target)
            .map_err(|err| format!("安装 {} 失败: {err}", target.display()));
    }
    if !replace {
        return Err(format!("目标已存在: {}", target.display()));
    }

    let parent = target
        .parent()
        .ok_or_else(|| format!("无效目标路径: {}", target.display()))?;
    let backup = parent.join(format!(
        ".{}.bak-{unique}",
        target
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "app.iapp".to_string())
    ));
    fs::rename(target, &backup)
        .map_err(|err| format!("备份旧应用 {} 失败: {err}", target.display()))?;
    if let Err(err) = fs::rename(staging, target) {
        let _ = fs::rename(&backup, target);
        return Err(format!("替换 {} 失败: {err}", target.display()));
    }
    if backup.is_dir() {
        let _ = fs::remove_dir_all(&backup);
    } else {
        let _ = fs::remove_file(&backup);
    }
    Ok(())
}

fn bundle_dirs() -> Vec<PathBuf> {
    if let Ok(custom) = env::var("YIMI_APPLICATIONS_DIRS") {
        return custom
            .split(':')
            .filter(|dir| !dir.is_empty())
            .map(PathBuf::from)
            .collect();
    }

    let mut dirs = Vec::new();
    if let Some(home) = env::var_os("HOME") {
        dirs.push(PathBuf::from(home).join("Applications"));
    }
    dirs.push(PathBuf::from("/Applications"));
    dirs
}

fn installed_name(info: &BundleInfoFile, dir: &Path) -> String {
    for tag in locale_tags() {
        if let Some(name) = info.names.get(&tag) {
            if !name.is_empty() {
                return name.clone();
            }
        }
    }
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
        .unwrap_or_else(|| "Yimi 应用".to_string())
}

fn read_installed(dir: &Path, kind: &str, system: bool) -> Option<InstalledApp> {
    let info: BundleInfoFile =
        toml::from_str(&fs::read_to_string(dir.join("Info.toml")).ok()?).ok()?;
    if info.id.is_empty() {
        return None;
    }
    let name = installed_name(&info, dir);
    if name.is_empty() {
        return None;
    }
    Some(InstalledApp {
        id: format!("{kind}:{}", info.id),
        name,
        comment: if info.comment.is_empty() {
            if kind == "iapp" {
                "AppImage 集成应用".to_string()
            } else {
                "Yimi 应用".to_string()
            }
        } else {
            info.comment
        },
        kind: kind.to_string(),
        path: dir.to_path_buf(),
        system,
        source_path: info.source_path,
        source_sha256: info.source_sha256,
        enhanced: info.enhanced.unwrap_or(info.source == "enhanced"),
        version: info.version,
        update_url: info.update_url,
        homepage: info.homepage,
        license: info.license,
    })
}

/// Installed `.mapp`/`.iapp` bundles, user directory first.
pub fn list_installed() -> Vec<InstalledApp> {
    let mut seen = HashSet::new();
    let mut apps = Vec::new();
    for dir in bundle_dirs() {
        let system = dir.as_path() == Path::new("/Applications");
        let Ok(read_dir) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in read_dir.flatten() {
            let path = entry.path();
            let Some(kind) = path.extension().and_then(|ext| ext.to_str()) else {
                continue;
            };
            if !matches!(kind, "mapp" | "iapp") || !path.is_dir() {
                continue;
            }
            let Some(app) = read_installed(&path, kind, system) else {
                continue;
            };
            if seen.insert(app.id.clone()) {
                apps.push(app);
            }
        }
    }
    apps.sort_by_key(|app| app.name.to_lowercase());
    apps
}

/// Remove a user bundle. System bundles cannot be removed by this API.
pub fn remove_app(id: &str, allow_system: bool) -> Result<(), String> {
    let app = list_installed()
        .into_iter()
        .find(|app| app.id == id)
        .ok_or_else(|| format!("找不到应用: {id}"))?;
    let _ = allow_system; // Retained for API compatibility; never grants removal.
    if app.system {
        return Err(format!("{} 是系统自带应用，不能删除", app.name));
    }
    let home = env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| "HOME 未设置".to_string())?;
    if app.path.parent() != Some(home.join("Applications").as_path()) {
        return Err(format!(
            "拒绝删除用户目录之外的路径: {}",
            app.path.display()
        ));
    }
    fs::remove_dir_all(&app.path)
        .map_err(|err| format!("删除 {} 失败: {err}", app.path.display()))?;
    Ok(())
}

fn parse_version(value: &str) -> Result<Version, String> {
    let value = value.trim();
    let value = value.strip_prefix('v').unwrap_or(value);
    Version::parse(value).map_err(|err| format!("版本号无效 {value}: {err}"))
}

fn validate_update_url(url: &str) -> Result<(), String> {
    let url = url.trim();
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err("更新地址必须是 http(s) URL".to_string());
    }
    if url.chars().any(|ch| ch.is_whitespace() || ch.is_control()) {
        return Err("更新地址包含空白或控制字符".to_string());
    }
    Ok(())
}

fn validate_sha256(value: &str) -> Result<(), String> {
    if value.is_empty() {
        return Ok(());
    }
    if value.len() != 64 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("更新清单的 sha256 必须是 64 位十六进制".to_string());
    }
    Ok(())
}

fn valid_key_id(key_id: &str) -> bool {
    !key_id.is_empty()
        && key_id.len() <= 128
        && !key_id.starts_with('.')
        && !key_id.contains("..")
        && key_id
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
}

fn config_home() -> Option<PathBuf> {
    env::var_os("XDG_CONFIG_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
}

fn trusted_key_path(key_id: &str, system: bool) -> Result<(PathBuf, bool), String> {
    if !valid_key_id(key_id) {
        return Err(format!("更新公钥 ID 无效: {key_id}"));
    }
    let system_path = Path::new("/etc/yimi/trusted-keys").join(format!("{key_id}.pem"));
    if system {
        if system_path.is_file() {
            return Ok((system_path, true));
        }
        return Err(format!(
            "找不到受信任的系统更新公钥 {key_id}；请安装到 /etc/yimi/trusted-keys/{key_id}.pem"
        ));
    }
    if let Some(config) = config_home() {
        let user_path = config
            .join("yimi")
            .join("trusted-keys")
            .join(format!("{key_id}.pem"));
        if user_path.is_file() {
            return Ok((user_path, false));
        }
    }
    if system_path.is_file() {
        return Ok((system_path, true));
    }
    Err(format!(
        "找不到受信任的更新公钥 {key_id}；用户级安装到 ~/.config/yimi/trusted-keys/{key_id}.pem，系统级安装到 /etc/yimi/trusted-keys/{key_id}.pem"
    ))
}

fn revoked_keys_path(system: bool) -> Option<PathBuf> {
    if system {
        return Some(Path::new("/etc/yimi/trusted-keys/revoked").to_path_buf());
    }
    config_home().map(|config| config.join("yimi").join("trusted-keys").join("revoked"))
}

fn load_revoked_keys(system: bool) -> HashSet<String> {
    let Some(path) = revoked_keys_path(system) else {
        return HashSet::new();
    };
    let Ok(text) = fs::read_to_string(path) else {
        return HashSet::new();
    };
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .filter(|line| valid_key_id(line))
        .map(ToOwned::to_owned)
        .collect()
}

fn save_revoked_keys(system: bool, keys: &HashSet<String>) -> Result<(), String> {
    let directory = trusted_key_dir(system)?;
    fs::create_dir_all(&directory)
        .map_err(|err| format!("创建信任公钥目录 {} 失败: {err}", directory.display()))?;
    let mut ids: Vec<&str> = keys.iter().map(String::as_str).collect();
    ids.sort_unstable();
    let mut data = String::from("# Key IDs revoked for Yimi AppImage updates.\n");
    for id in ids {
        data.push_str(id);
        data.push('\n');
    }
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let temporary = directory.join(format!(".revoked.tmp-{unique}"));
    if let Err(err) = fs::write(&temporary, data) {
        let _ = fs::remove_file(&temporary);
        return Err(format!("写入吊销列表失败: {err}"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Err(err) = fs::set_permissions(&temporary, fs::Permissions::from_mode(0o644)) {
            let _ = fs::remove_file(&temporary);
            return Err(format!("设置吊销列表权限失败: {err}"));
        }
    }
    if let Err(err) = fs::rename(&temporary, directory.join("revoked")) {
        let _ = fs::remove_file(&temporary);
        return Err(format!("保存吊销列表失败: {err}"));
    }
    Ok(())
}

fn is_key_revoked(key_id: &str, system: bool) -> bool {
    valid_key_id(key_id) && load_revoked_keys(system).contains(key_id)
}

/// Revoke a key ID for the given scope. Revocation survives deleting/reinstalling
/// the key file and is checked before signature verification.
pub fn revoke_trusted_key(key_id: &str, system: bool) -> Result<(), String> {
    let key_id = key_id.trim();
    if !valid_key_id(key_id) {
        return Err(format!("更新公钥 ID 无效: {key_id}"));
    }
    let mut keys = load_revoked_keys(system);
    if !keys.insert(key_id.to_string()) {
        return Ok(());
    }
    save_revoked_keys(system, &keys)
}

/// Remove a key ID from the revocation list.
pub fn unrevoke_trusted_key(key_id: &str, system: bool) -> Result<(), String> {
    let key_id = key_id.trim();
    if !valid_key_id(key_id) {
        return Err(format!("更新公钥 ID 无效: {key_id}"));
    }
    let mut keys = load_revoked_keys(system);
    if !keys.remove(key_id) {
        return Ok(());
    }
    save_revoked_keys(system, &keys)
}

fn trusted_key_dir(system: bool) -> Result<PathBuf, String> {
    if system {
        if !is_root() {
            return Err("管理系统更新公钥需要管理员权限".to_string());
        }
        return Ok(PathBuf::from("/etc/yimi/trusted-keys"));
    }
    config_home()
        .map(|config| config.join("yimi").join("trusted-keys"))
        .ok_or_else(|| "HOME 或 XDG_CONFIG_HOME 未设置".to_string())
}

fn collect_trusted_keys(
    dir: &Path,
    system: bool,
    revoked: &HashSet<String>,
    keys: &mut Vec<TrustedKey>,
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() || path.extension().and_then(|ext| ext.to_str()) != Some("pem") {
            continue;
        }
        let Some(key_id) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        if !valid_key_id(key_id) {
            continue;
        }
        let is_revoked = revoked.contains(key_id);
        keys.push(TrustedKey {
            key_id: key_id.to_string(),
            path,
            system,
            revoked: is_revoked,
        });
    }
}

/// List trusted Ed25519 update keys from the user and system stores.
pub fn list_trusted_keys() -> Vec<TrustedKey> {
    let mut keys = Vec::new();
    let user_revoked = load_revoked_keys(false);
    let system_revoked = load_revoked_keys(true);
    if let Some(config) = config_home() {
        collect_trusted_keys(
            &config.join("yimi").join("trusted-keys"),
            false,
            &user_revoked,
            &mut keys,
        );
    }
    collect_trusted_keys(
        Path::new("/etc/yimi/trusted-keys"),
        true,
        &system_revoked,
        &mut keys,
    );
    keys.sort_by(|left, right| {
        left.key_id
            .cmp(&right.key_id)
            .then(left.system.cmp(&right.system))
    });
    keys
}

fn validate_public_key_pem(pem: &[u8]) -> Result<(), String> {
    if pem.is_empty() {
        return Err("更新公钥内容为空".to_string());
    }
    if pem.len() > 32 * 1024 {
        return Err("更新公钥文件过大".to_string());
    }
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let directory = env::temp_dir().join(format!(
        "yimi-update-next-key-{}-{unique}",
        std::process::id()
    ));
    fs::create_dir_all(&directory).map_err(|err| format!("创建公钥校验临时目录失败: {err}"))?;
    let path = directory.join("next-key.pem");
    let result = (|| -> Result<(), String> {
        fs::write(&path, pem).map_err(|err| format!("写入待校验公钥失败: {err}"))?;
        validate_public_key(&path)
    })();
    let _ = fs::remove_dir_all(&directory);
    result
}

fn rotation_key(
    manifest: &UpdateManifest,
    system: bool,
) -> Result<Option<(String, Vec<u8>)>, String> {
    let key_id = manifest.next_key_id.trim();
    let encoded = manifest.next_public_key.trim();
    if key_id.is_empty() && encoded.is_empty() {
        return Ok(None);
    }
    if key_id.is_empty() || encoded.is_empty() {
        return Err(
            "更新清单的密钥轮换信息不完整：next_key_id 和 next_public_key 必须同时提供".to_string(),
        );
    }
    if !valid_key_id(key_id) {
        return Err(format!("更新清单的 next_key_id 无效: {key_id}"));
    }
    let pem = BASE64_STANDARD
        .decode(encoded)
        .map_err(|err| format!("更新清单的 next_public_key 不是有效 base64: {err}"))?;
    validate_public_key_pem(&pem)?;
    if is_key_revoked(key_id, system) || is_key_revoked(key_id, true) {
        return Err(format!("更新公钥 {key_id} 已被吊销，拒绝轮换到该公钥"));
    }
    Ok(Some((key_id.to_string(), pem)))
}

fn validate_public_key(path: &Path) -> Result<(), String> {
    if !path.is_file() {
        return Err(format!("更新公钥文件不存在: {}", path.display()));
    }
    let output = Command::new("openssl")
        .args(["pkey", "-pubin", "-in"])
        .arg(path)
        .args(["-text", "-noout"])
        .output()
        .map_err(|err| format!("无法执行 openssl 读取更新公钥: {err}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            "无法读取更新公钥；需要 PEM 格式的公钥文件".to_string()
        } else {
            format!("无法读取更新公钥: {stderr}")
        });
    }
    let text = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    if !text.to_ascii_uppercase().contains("ED25519") {
        return Err("更新公钥必须是 Ed25519 公钥（PEM）".to_string());
    }
    Ok(())
}

/// Install/replace a trusted Ed25519 public key as `<key_id>.pem`.
///
/// System keys require root and go to `/etc/yimi/trusted-keys`; user keys go to
/// `$XDG_CONFIG_HOME/yimi/trusted-keys` or `~/.config/yimi/trusted-keys`.
pub fn install_trusted_key(source: &Path, key_id: &str, system: bool) -> Result<PathBuf, String> {
    let key_id = key_id.trim();
    if !valid_key_id(key_id) {
        return Err(format!("更新公钥 ID 无效: {key_id}"));
    }
    let directory = trusted_key_dir(system)?;
    if is_key_revoked(key_id, system) {
        return Err(format!(
            "更新公钥 {key_id} 已被吊销；请先使用 --unrevoke-key 解除吊销"
        ));
    }
    validate_public_key(source)?;
    fs::create_dir_all(&directory)
        .map_err(|err| format!("创建信任公钥目录 {} 失败: {err}", directory.display()))?;
    let target = directory.join(format!("{key_id}.pem"));
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let temporary = directory.join(format!(".{key_id}.pem.tmp-{unique}"));
    let data =
        fs::read(source).map_err(|err| format!("读取更新公钥 {} 失败: {err}", source.display()))?;
    if let Err(err) = fs::write(&temporary, data) {
        let _ = fs::remove_file(&temporary);
        return Err(format!("写入更新公钥失败: {err}"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Err(err) = fs::set_permissions(&temporary, fs::Permissions::from_mode(0o644)) {
            let _ = fs::remove_file(&temporary);
            return Err(format!("设置更新公钥权限失败: {err}"));
        }
    }
    if target.is_dir() {
        let _ = fs::remove_file(&temporary);
        return Err(format!("信任公钥目标不是文件: {}", target.display()));
    }
    if let Err(err) = fs::rename(&temporary, &target) {
        let _ = fs::remove_file(&temporary);
        return Err(format!("安装更新公钥到 {} 失败: {err}", target.display()));
    }
    Ok(target)
}

fn install_rotation_key(info: &UpdateInfo, system: bool) -> Result<String, String> {
    let key_id = info.next_key_id.trim();
    if key_id.is_empty() {
        return Err("更新清单缺少 next_key_id".to_string());
    }
    let pem = BASE64_STANDARD
        .decode(info.next_public_key.trim())
        .map_err(|err| format!("轮换公钥不是有效 base64: {err}"))?;
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let directory = env::temp_dir().join(format!(
        "yimi-update-rotate-key-{}-{unique}",
        std::process::id()
    ));
    fs::create_dir_all(&directory).map_err(|err| format!("创建轮换公钥临时目录失败: {err}"))?;
    let path = directory.join("next-key.pem");
    let result = (|| -> Result<(), String> {
        fs::write(&path, pem).map_err(|err| format!("写入轮换公钥失败: {err}"))?;
        install_trusted_key(&path, key_id, system)?;
        Ok(())
    })();
    let _ = fs::remove_dir_all(&directory);
    result?;
    Ok(key_id.to_string())
}

/// Remove a trusted key, which revokes it for subsequent update checks.
pub fn remove_trusted_key(key_id: &str, system: bool) -> Result<(), String> {
    let key_id = key_id.trim();
    if !valid_key_id(key_id) {
        return Err(format!("更新公钥 ID 无效: {key_id}"));
    }
    let directory = trusted_key_dir(system)?;
    let target = directory.join(format!("{key_id}.pem"));
    if !target.is_file() {
        return Err(format!("找不到受信任的更新公钥: {key_id}"));
    }
    fs::remove_file(&target).map_err(|err| format!("删除更新公钥 {} 失败: {err}", target.display()))
}

fn signature_payload(manifest: &UpdateManifest) -> String {
    let version = manifest.version.trim();
    let download_url = manifest.download_url.trim();
    let sha256 = manifest.sha256.trim();
    let notes = manifest.notes.trim();
    let mut payload = format!(
        "yimi-update-v1\nversion:{}:{}\ndownload_url:{}:{}\nsha256:{}:{}\nnotes:{}:{}",
        version.len(),
        version,
        download_url.len(),
        download_url,
        sha256.len(),
        sha256,
        notes.len(),
        notes
    );
    let next_key_id = manifest.next_key_id.trim();
    let next_public_key = manifest.next_public_key.trim();
    if !next_key_id.is_empty() || !next_public_key.is_empty() {
        payload.push_str(&format!(
            "\nnext_key_id:{}:{}\nnext_public_key:{}:{}",
            next_key_id.len(),
            next_key_id,
            next_public_key.len(),
            next_public_key
        ));
    }
    payload
}

fn verify_manifest_signature(
    manifest: &UpdateManifest,
    system: bool,
) -> Result<Option<String>, String> {
    let signature = manifest.signature.trim();
    let key_id = manifest.key_id.trim();
    if signature.is_empty() && key_id.is_empty() {
        return Ok(None);
    }
    if signature.is_empty() || key_id.is_empty() {
        return Err("更新清单签名不完整：signature 和 key_id 必须同时提供".to_string());
    }
    if !valid_key_id(key_id) {
        return Err(format!("更新清单的 key_id 无效: {key_id}"));
    }
    let (key_path, key_system) = trusted_key_path(key_id, system)?;
    if is_key_revoked(key_id, system) || (key_system && is_key_revoked(key_id, true)) {
        return Err(format!("更新公钥 {key_id} 已被吊销，拒绝验证更新签名"));
    }
    let signature_bytes = BASE64_STANDARD
        .decode(signature)
        .map_err(|err| format!("更新签名不是有效 base64: {err}"))?;
    if signature_bytes.len() != 64 {
        return Err("更新签名长度无效，Ed25519 签名必须是 64 字节".to_string());
    }
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let directory = env::temp_dir().join(format!(
        "yimi-update-signature-{}-{unique}",
        std::process::id()
    ));
    fs::create_dir_all(&directory).map_err(|err| format!("创建签名校验临时目录失败: {err}"))?;
    let payload_path = directory.join("payload.txt");
    let signature_path = directory.join("signature.bin");
    let result = (|| -> Result<(), String> {
        fs::write(&payload_path, signature_payload(manifest))
            .map_err(|err| format!("写入签名载荷失败: {err}"))?;
        fs::write(&signature_path, &signature_bytes)
            .map_err(|err| format!("写入签名文件失败: {err}"))?;
        let output = Command::new("openssl")
            .args(["pkeyutl", "-verify", "-pubin", "-inkey"])
            .arg(&key_path)
            .args(["-rawin", "-in"])
            .arg(&payload_path)
            .args(["-sigfile"])
            .arg(&signature_path)
            .output()
            .map_err(|err| format!("无法执行 openssl 校验更新签名: {err}"))?;
        if output.status.success() {
            Ok(())
        } else {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            Err(format!(
                "更新清单签名验证失败{}",
                if stderr.is_empty() {
                    String::new()
                } else {
                    format!(": {stderr}")
                }
            ))
        }
    })();
    let _ = fs::remove_dir_all(&directory);
    result?;
    Ok(Some(key_id.to_string()))
}

fn fetch_update_manifest(url: &str) -> Result<String, String> {
    validate_update_url(url)?;
    const MAX_MANIFEST_BYTES: usize = 1024 * 1024;
    let output = Command::new("curl")
        .args([
            "--fail",
            "--silent",
            "--show-error",
            "--location",
            "--connect-timeout",
            "8",
            "--max-time",
            "20",
            "--max-redirs",
            "3",
            "--max-filesize",
            "1048576",
            "--proto",
            "=https,http",
            "--proto-redir",
            "=https,http",
            "--user-agent",
            "yimi-appimport/0.1",
        ])
        .arg(url)
        .output()
        .map_err(|err| format!("无法执行 curl: {err}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        return Err(format!(
            "检查更新失败: {}",
            if stderr.is_empty() { stdout } else { stderr }
        ));
    }
    if output.stdout.len() > MAX_MANIFEST_BYTES {
        return Err("更新清单超过 1 MiB".to_string());
    }
    String::from_utf8(output.stdout).map_err(|err| format!("更新清单不是 UTF-8: {err}"))
}

/// Check an enhanced `.iapp` against its `update_url` JSON manifest.
///
/// The manifest is intentionally small and has no executable content:
/// `{ "version": "1.3.0", "download_url": "...", "sha256": "...", "notes": "..." }`.
pub fn check_update(app: &InstalledApp) -> Result<UpdateInfo, String> {
    if app.update_url.trim().is_empty() {
        return Err(format!("{} 没有配置 update_url", app.name));
    }
    let text = fetch_update_manifest(&app.update_url)?;
    let manifest: UpdateManifest =
        serde_json::from_str(&text).map_err(|err| format!("更新清单格式错误: {err}"))?;
    if manifest.version.trim().is_empty() {
        return Err("更新清单缺少 version".to_string());
    }
    if !manifest.download_url.trim().is_empty() {
        validate_update_url(&manifest.download_url)?;
    }
    validate_sha256(&manifest.sha256)?;
    let signature_key = verify_manifest_signature(&manifest, app.system)?;
    let rotation = rotation_key(&manifest, app.system)?;
    if rotation.is_some() && signature_key.is_none() {
        return Err("更新清单包含密钥轮换，但未签名；拒绝轮换".to_string());
    }

    let latest = parse_version(&manifest.version)?;
    let current = if app.version.trim().is_empty() {
        Version::new(0, 0, 0)
    } else {
        parse_version(&app.version)?
    };
    Ok(UpdateInfo {
        current_version: app.version.clone(),
        latest_version: manifest.version.trim().to_string(),
        download_url: manifest.download_url.trim().to_string(),
        sha256: manifest.sha256.trim().to_string(),
        notes: manifest.notes.trim().to_string(),
        available: latest > current,
        signature_verified: signature_key.is_some(),
        signature_key: signature_key.unwrap_or_default(),
        next_key_id: rotation
            .as_ref()
            .map(|(key_id, _)| key_id.clone())
            .unwrap_or_default(),
        next_public_key: rotation
            .as_ref()
            .map(|(_, pem)| BASE64_STANDARD.encode(pem))
            .unwrap_or_default(),
    })
}

fn update_status_path() -> PathBuf {
    update_cache_dir(false).join("update-status.json")
}

fn save_update_status(status: &UpdateStatus) -> Result<(), String> {
    let path = update_status_path();
    let parent = path
        .parent()
        .ok_or_else(|| format!("更新状态路径无效: {}", path.display()))?;
    fs::create_dir_all(parent)
        .map_err(|err| format!("创建更新状态目录 {} 失败: {err}", parent.display()))?;
    let data =
        serde_json::to_vec_pretty(status).map_err(|err| format!("序列化更新状态失败: {err}"))?;
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let temporary = parent.join(format!(".update-status.json.tmp-{unique}"));
    if let Err(err) = fs::write(&temporary, data) {
        let _ = fs::remove_file(&temporary);
        return Err(format!("写入更新状态失败: {err}"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Err(err) = fs::set_permissions(&temporary, fs::Permissions::from_mode(0o644)) {
            let _ = fs::remove_file(&temporary);
            return Err(format!("设置更新状态权限失败: {err}"));
        }
    }
    if let Err(err) = fs::rename(&temporary, &path) {
        let _ = fs::remove_file(&temporary);
        return Err(format!("保存更新状态到 {} 失败: {err}", path.display()));
    }
    Ok(())
}

/// Read the last background/batch update-check result, if any.
pub fn load_update_status() -> Option<UpdateStatus> {
    let data = fs::read_to_string(update_status_path()).ok()?;
    let status: UpdateStatus = serde_json::from_str(&data).ok()?;
    (status.schema == 1).then_some(status)
}

/// Check every installed `.iapp` that has an `update_url`, then cache the result.
///
/// Individual application failures are recorded in the result instead of
/// aborting the whole batch, so one dead vendor endpoint does not hide updates
/// for other applications.
pub fn check_all_updates() -> Result<UpdateStatus, String> {
    let mut results = Vec::new();
    for app in list_installed() {
        if app.system || app.update_url.trim().is_empty() {
            continue;
        }
        match check_update(&app) {
            Ok(info) => results.push(UpdateCheckResult {
                id: app.id.clone(),
                name: app.name.clone(),
                available: info.available,
                update: Some(info),
                error: None,
            }),
            Err(err) => results.push(UpdateCheckResult {
                id: app.id.clone(),
                name: app.name.clone(),
                available: false,
                update: None,
                error: Some(err),
            }),
        }
    }
    let checked_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    let status = UpdateStatus {
        schema: 1,
        checked_at,
        results,
    };
    save_update_status(&status)?;
    Ok(status)
}

fn update_cache_dir(system: bool) -> PathBuf {
    if system {
        return PathBuf::from("/var/cache/yimi/updates");
    }
    let base = env::var_os("XDG_CACHE_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))
        .unwrap_or_else(|| env::temp_dir().join("yimi-cache"));
    base.join("yimi").join("updates")
}

fn make_executable(path: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = fs::metadata(path)
            .map_err(|err| format!("读取 {} 权限失败: {err}", path.display()))?
            .permissions();
        permissions.set_mode(0o755);
        fs::set_permissions(path, permissions)
            .map_err(|err| format!("设置 {} 可执行权限失败: {err}", path.display()))?;
    }
    Ok(())
}

fn download_update_package(app: &InstalledApp, info: &UpdateInfo) -> Result<PathBuf, String> {
    if info.download_url.trim().is_empty() {
        return Err("更新清单缺少 download_url，已取消".to_string());
    }
    if info.sha256.trim().is_empty() {
        return Err("更新清单缺少 sha256，拒绝下载未校验的更新".to_string());
    }
    validate_update_url(&info.download_url)?;

    let cache = update_cache_dir(app.system);
    fs::create_dir_all(&cache)
        .map_err(|err| format!("创建更新缓存 {} 失败: {err}", cache.display()))?;
    let bundle_id = app.id.strip_prefix("iapp:").unwrap_or(&app.id);
    let file_name = format!(
        "{}-{}.AppImage",
        sanitize_id(bundle_id),
        sanitize_id(info.latest_version.trim())
    );
    let destination = cache.join(file_name);
    let expected = info.sha256.trim().to_ascii_lowercase();
    if destination.is_file() && sha256(&destination).eq_ignore_ascii_case(&expected) {
        make_executable(&destination)?;
        return Ok(destination);
    }

    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let partial = cache.join(format!(".{}.part-{unique}", sanitize_id(bundle_id)));
    let output = Command::new("curl")
        .args([
            "--fail",
            "--silent",
            "--show-error",
            "--location",
            "--connect-timeout",
            "10",
            "--max-time",
            "600",
            "--max-redirs",
            "3",
            "--max-filesize",
            "2147483648",
            "--proto",
            "=https,http",
            "--proto-redir",
            "=https,http",
            "--user-agent",
            "yimi-appimport/0.1",
            "--output",
        ])
        .arg(&partial)
        .arg(&info.download_url)
        .output()
        .map_err(|err| format!("无法执行 curl 下载更新: {err}"))?;
    if !output.status.success() {
        let _ = fs::remove_file(&partial);
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(format!(
            "下载更新失败: {}",
            if stderr.is_empty() {
                "curl 返回错误"
            } else {
                &stderr
            }
        ));
    }
    if !partial.is_file() {
        return Err("下载完成后没有找到更新文件".to_string());
    }
    let actual = sha256(&partial);
    if !actual.eq_ignore_ascii_case(&expected) {
        let _ = fs::remove_file(&partial);
        return Err(format!(
            "更新包 SHA-256 不匹配：期望 {expected}，实际 {}",
            if actual.is_empty() {
                "无法计算"
            } else {
                &actual
            }
        ));
    }
    if destination.exists() {
        let _ = fs::remove_file(&destination);
    }
    fs::rename(&partial, &destination)
        .map_err(|err| format!("保存更新包 {} 失败: {err}", destination.display()))?;
    make_executable(&destination)?;
    Ok(destination)
}

/// Download, verify, and atomically install a newer `.iapp`.
///
/// This never runs silently: callers must explicitly invoke it after showing
/// the user the remote version and download source. The manifest's SHA-256 is
/// required and verified before the existing bundle is replaced.
pub fn update_app(id: &str, allow_system: bool) -> Result<UpdatedApp, String> {
    let app = list_installed()
        .into_iter()
        .find(|app| app.id == id)
        .ok_or_else(|| format!("找不到应用: {id}"))?;
    let _ = allow_system;
    if app.system {
        return Err(format!("{} 是系统自带应用，不能通过此入口更新", app.name));
    }
    let home = env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| "HOME 未设置".to_string())?;
    if app.path.parent() != Some(home.join("Applications").as_path()) {
        return Err(format!(
            "拒绝更新用户目录之外的路径: {}",
            app.path.display()
        ));
    }

    let info = check_update(&app)?;
    if !info.available {
        return Err(format!("{} 已是最新版本", app.name));
    }
    if !info.signature_verified {
        return Err(format!(
            "{} 的更新清单未签名或签名未验证；拒绝自动安装，请发布者使用受信任密钥签名",
            app.name
        ));
    }
    let source = download_update_package(&app, &info)?;
    let imported = import_appimage_mode(&source, app.system, true, Some(&app.id))
        .map_err(|err| format!("更新包已下载并校验，但安装失败: {err}"))?;
    let rotated_key = if info.next_key_id.trim().is_empty() {
        None
    } else {
        Some(
            install_rotation_key(&info, app.system)
                .map_err(|err| format!("应用已更新，但轮换签名公钥失败: {err}"))?,
        )
    };
    let version = list_installed()
        .into_iter()
        .find(|candidate| candidate.id == imported.id)
        .map(|candidate| candidate.version)
        .filter(|version| !version.is_empty())
        .unwrap_or_else(|| info.latest_version.clone());
    Ok(UpdatedApp {
        id: imported.id,
        version,
        path: imported.path,
        source_path: source,
        rotated_key,
    })
}

/// Remove a user-level `.iapp` without allowing system bundles.
pub fn uninstall_app(id: &str) -> Result<(), String> {
    remove_app(id, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_relative_accepts_bundle_paths() {
        assert_eq!(safe_relative("AppRun"), Some(PathBuf::from("AppRun")));
        assert_eq!(safe_relative("./bin/zed"), Some(PathBuf::from("bin/zed")));
    }

    #[test]
    fn safe_relative_rejects_escape_paths() {
        assert_eq!(safe_relative(""), None);
        assert_eq!(safe_relative("/bin/sh"), None);
        assert_eq!(safe_relative("../outside"), None);
        assert_eq!(safe_relative("bin/../../outside"), None);
    }

    #[test]
    fn sanitize_id_keeps_bundle_ids_and_removes_escape_prefixes() {
        assert_eq!(sanitize_id("dev.zed.Zed"), "dev.zed.Zed");
        assert_eq!(sanitize_id("../../evil"), "evil");
        assert_eq!(sanitize_id("!!!"), "app");
    }

    #[test]
    fn compares_semver_update_versions() {
        assert!(parse_version("v1.2.0").unwrap() > parse_version("1.1.9").unwrap());
        assert!(parse_version("1.0.0").unwrap() > parse_version("1.0.0-beta").unwrap());
        assert!(parse_version("not-a-version").is_err());
    }

    #[test]
    fn rejects_non_http_update_urls() {
        assert!(validate_update_url("https://example.com/update.json").is_ok());
        assert!(validate_update_url("http://127.0.0.1:8000/update.json").is_ok());
        assert!(validate_update_url("file:///etc/passwd").is_err());
        assert!(validate_update_url("https://example.com/a b").is_err());
    }

    #[test]
    fn parses_update_manifest_fields() {
        let manifest: UpdateManifest = serde_json::from_str(
            r#"{"version":"1.2.0","download_url":"https://example.com/app.AppImage","sha256":"","notes":"修复"}"#,
        )
        .unwrap();
        assert_eq!(manifest.version, "1.2.0");
        assert_eq!(manifest.notes, "修复");
        assert!(validate_sha256(&manifest.sha256).is_ok());
        assert!(validate_sha256("abc").is_err());
    }

    #[test]
    fn signature_payload_uses_length_prefixed_fields() {
        let manifest = UpdateManifest {
            version: "1.2.0".to_string(),
            download_url: "https://example.com/a.AppImage".to_string(),
            sha256: "abc".to_string(),
            notes: "a\nb".to_string(),
            signature: String::new(),
            key_id: String::new(),
            next_key_id: String::new(),
            next_public_key: String::new(),
        };
        assert_eq!(
            signature_payload(&manifest),
            "yimi-update-v1\nversion:5:1.2.0\ndownload_url:30:https://example.com/a.AppImage\nsha256:3:abc\nnotes:3:a\nb"
        );
    }

    #[test]
    fn signature_payload_includes_rotation_fields() {
        let manifest = UpdateManifest {
            version: "1.2.0".to_string(),
            download_url: "https://example.com/a.AppImage".to_string(),
            sha256: "abc".to_string(),
            notes: "rotate".to_string(),
            signature: String::new(),
            key_id: String::new(),
            next_key_id: "next".to_string(),
            next_public_key: "cGVt".to_string(),
        };
        assert_eq!(
            signature_payload(&manifest),
            "yimi-update-v1\nversion:5:1.2.0\ndownload_url:30:https://example.com/a.AppImage\nsha256:3:abc\nnotes:6:rotate\nnext_key_id:4:next\nnext_public_key:4:cGVt"
        );
    }

    #[test]
    fn rejects_unsafe_trusted_key_ids() {
        assert!(valid_key_id("yimi-release"));
        assert!(valid_key_id("dev.example.app"));
        assert!(!valid_key_id(""));
        assert!(!valid_key_id("../key"));
        assert!(!valid_key_id("/etc/passwd"));
        assert!(!valid_key_id(".hidden"));
    }
}

#[cfg(test)]
mod window_identity_tests {
    use super::*;
    #[test]
    fn import_preserves_startup_window_class() {
        let path =
            env::temp_dir().join(format!("yimi-window-alias-{}.desktop", std::process::id()));
        fs::write(&path, "[Desktop Entry]\nType=Application\nName=Demo\nExec=demo\nStartupWMClass=ActualDemoWindow\n").unwrap();
        assert_eq!(
            parse_desktop(&path).unwrap().window_ids,
            ["ActualDemoWindow"]
        );
        fs::remove_file(path).unwrap();
    }
}
