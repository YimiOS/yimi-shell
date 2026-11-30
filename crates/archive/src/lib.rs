//! Yimi 归档核心：打开、枚举、安全解压。
//!
//! 后端是系统 **libarchive**（`-larchive`，Debian 包 `libarchive-dev`）：
//! 支持 zip、tar、tar.gz、tar.xz、7z，libarchive 还能读更多格式；是否暴露
//! 新扩展名由 [`Format`] / [`detect_format`] 决定。路径穿越、符号链接、
//! zip bomb 等安全检查仍由本 crate 做，不依赖 libarchive 的写盘接口。
//!
//! 安全规则（不可关闭）：
//!
//! - 拒绝绝对路径、`..`、Windows 分隔符、空路径。
//! - 符号链接/硬链接/设备节点不落盘，计入 `skipped`。
//! - 条目数、解压总字节数有上限；读取时按剩余额度截断，防止 zip bomb。
//! - 落盘前检查父目录 canonical path 仍在目标目录内，避免复用目标目录里
//!   预先存在的符号链接逃逸。
//!
//! 许可证：MIT。

mod libarchive;
mod safe;

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

pub use safe::safe_relative_path;

/// 归档格式（按扩展名识别；实际解码统一走 libarchive）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Zip,
    Tar,
    TarGz,
    TarXz,
    SevenZ,
}

impl Format {
    pub fn name(self) -> &'static str {
        match self {
            Self::Zip => "zip",
            Self::Tar => "tar",
            Self::TarGz => "tar.gz",
            Self::TarXz => "tar.xz",
            Self::SevenZ => "7z",
        }
    }
}

/// 条目类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    File,
    Directory,
    Symlink,
    Other,
}

/// 归档中的一个条目。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// 已清洗的相对路径。
    pub path: PathBuf,
    pub kind: EntryKind,
    pub size: u64,
    pub mode: Option<u32>,
}

/// 解压参数。
#[derive(Debug, Clone)]
pub struct ExtractOptions {
    pub max_entries: usize,
    pub max_total_bytes: u64,
    pub overwrite: bool,
    /// 保留归档里的 0777 权限位；setuid/setgid/sticky 永远会被剥掉。
    pub preserve_permissions: bool,
}

impl Default for ExtractOptions {
    fn default() -> Self {
        Self {
            max_entries: 20_000,
            max_total_bytes: 8 * 1024 * 1024 * 1024,
            overwrite: false,
            preserve_permissions: true,
        }
    }
}

/// 解压结果。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ExtractReport {
    /// 处理过的条目数（包括跳过的链接）。
    pub entries: usize,
    /// 实际写出的字节数。
    pub bytes: u64,
    /// 因类型不安全而跳过的条目数。
    pub skipped: usize,
}

/// 打开的归档。
#[derive(Debug, Clone)]
pub struct Archive {
    path: PathBuf,
    format: Format,
}

impl Archive {
    /// 打开并识别格式；路径必须存在且是普通文件。
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref().to_path_buf();
        let metadata = fs::metadata(&path)?;
        if !metadata.is_file() {
            return Err(Error::Message(format!("不是普通文件：{}", path.display())));
        }
        let format = detect_format(&path).ok_or_else(|| Error::UnknownFormat(path.clone()))?;
        Ok(Self { path, format })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn format(&self) -> Format {
        self.format
    }

    /// 枚举条目；路径已清洗，遇到不安全路径直接报错。
    pub fn entries(&self) -> Result<Vec<Entry>> {
        libarchive::entries(&self.path)
    }

    /// 解压到 `dest`。目标目录不存在时创建。
    pub fn extract(
        &self,
        dest: impl AsRef<Path>,
        options: &ExtractOptions,
    ) -> Result<ExtractReport> {
        libarchive::extract(&self.path, dest.as_ref(), options)
    }
}

/// 按扩展名识别格式；不认识返回 `None`。
pub fn detect_format(path: &Path) -> Option<Format> {
    let name = path.file_name()?.to_string_lossy().to_ascii_lowercase();
    if name.ends_with(".tar.gz") || name.ends_with(".tgz") {
        Some(Format::TarGz)
    } else if name.ends_with(".tar.xz") || name.ends_with(".txz") {
        Some(Format::TarXz)
    } else if name.ends_with(".tar") {
        Some(Format::Tar)
    } else if name.ends_with(".zip") {
        Some(Format::Zip)
    } else if name.ends_with(".7z") {
        Some(Format::SevenZ)
    } else {
        None
    }
}

/// 归档错误。
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("I/O 错误：{0}")]
    Io(#[from] std::io::Error),

    #[error("不认识的归档格式：{}", .0.display())]
    UnknownFormat(PathBuf),

    #[error("不安全的归档条目 {entry}：{reason}")]
    UnsafeEntry { entry: String, reason: &'static str },

    #[error("libarchive 错误：{0}")]
    Libarchive(String),

    #[error("条目数超过上限（{limit}）")]
    TooManyEntries { limit: usize },

    #[error("解压后大小超过上限（{limit} 字节），条目：{entry}")]
    TooLarge { entry: String, limit: u64 },

    #[error("目标已存在：{}", .0.display())]
    AlreadyExists(PathBuf),

    #[error("{0}")]
    Message(String),
}

pub type Result<T> = std::result::Result<T, Error>;

/// 解压目标的统一落盘器：路径校验、大小限制、覆盖策略都在这里。
struct Extractor<'a> {
    root: PathBuf,
    root_canonical: PathBuf,
    options: &'a ExtractOptions,
    report: ExtractReport,
}

impl<'a> Extractor<'a> {
    fn new(root: &Path, options: &'a ExtractOptions) -> Result<Self> {
        fs::create_dir_all(root)?;
        let root_canonical = root.canonicalize()?;
        Ok(Self {
            root: root.to_path_buf(),
            root_canonical,
            options,
            report: ExtractReport::default(),
        })
    }

    /// 校验条目名、计数，返回落盘绝对路径；不检查目标是否已存在。
    fn begin(&mut self, entry_name: &Path) -> Result<PathBuf> {
        self.report.entries += 1;
        if self.report.entries > self.options.max_entries {
            return Err(Error::TooManyEntries {
                limit: self.options.max_entries,
            });
        }
        let relative = safe_relative_path(entry_name)?;
        Ok(self.root.join(relative))
    }

    fn skip(&mut self) {
        self.report.skipped += 1;
    }

    fn ensure_dir(&mut self, path: &Path) -> Result<()> {
        self.prepare_parent(path)?;
        fs::create_dir_all(path)?;
        let canonical = path.canonicalize()?;
        if !canonical.starts_with(&self.root_canonical) {
            return Err(Error::UnsafeEntry {
                entry: path.display().to_string(),
                reason: "目标目录逃逸",
            });
        }
        Ok(())
    }

    /// 写一个文件；`writer(file, remaining)` 负责写出数据并返回实际字节数。
    fn write_entry_with<F>(
        &mut self,
        path: &Path,
        declared_size: u64,
        mode: Option<u32>,
        writer: F,
    ) -> Result<()>
    where
        F: FnOnce(&mut File, u64) -> Result<u64>,
    {
        let remaining = self
            .options
            .max_total_bytes
            .saturating_sub(self.report.bytes);
        if declared_size > remaining {
            return Err(Error::TooLarge {
                entry: path.display().to_string(),
                limit: self.options.max_total_bytes,
            });
        }

        self.prepare_parent(path)?;
        if let Ok(metadata) = path.symlink_metadata() {
            if metadata.file_type().is_symlink() {
                return Err(Error::UnsafeEntry {
                    entry: path.display().to_string(),
                    reason: "目标是符号链接",
                });
            }
            if !self.options.overwrite {
                return Err(Error::AlreadyExists(path.to_path_buf()));
            }
            if metadata.is_dir() {
                return Err(Error::AlreadyExists(path.to_path_buf()));
            }
        }

        let mut options = OpenOptions::new();
        options.write(true);
        if self.options.overwrite {
            options.create(true).truncate(true);
        } else {
            options.create_new(true);
        }
        let mut file = options.open(path)?;

        let copied = match writer(&mut file, remaining) {
            Ok(copied) => copied,
            Err(error) => {
                drop(file);
                let _ = fs::remove_file(path);
                return Err(error);
            }
        };
        if copied > remaining {
            drop(file);
            let _ = fs::remove_file(path);
            return Err(Error::TooLarge {
                entry: path.display().to_string(),
                limit: self.options.max_total_bytes,
            });
        }
        file.flush()?;
        drop(file);

        if self.options.preserve_permissions {
            if let Some(mode) = mode {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let permissions = fs::Permissions::from_mode(mode & 0o777);
                    fs::set_permissions(path, permissions)?;
                }
                #[cfg(not(unix))]
                let _ = mode;
            }
        }

        self.report.bytes += copied;
        Ok(())
    }

    fn prepare_parent(&self, path: &Path) -> Result<()> {
        let Some(parent) = path.parent() else {
            return Ok(());
        };
        fs::create_dir_all(parent)?;
        let canonical = parent.canonicalize()?;
        if !canonical.starts_with(&self.root_canonical) {
            return Err(Error::UnsafeEntry {
                entry: path.display().to_string(),
                reason: "父目录逃逸",
            });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir()
                .join(format!("yimi-archive-{tag}-{}-{stamp}", std::process::id()));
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

    fn write_zip(path: &Path, name: &str, content: &[u8]) {
        let file = File::create(path).unwrap();
        let mut writer = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        writer.add_directory("docs/", options).unwrap();
        writer.start_file(name, options).unwrap();
        writer.write_all(content).unwrap();
        writer.finish().unwrap();
    }

    fn write_tar_gz(path: &Path, name: &str, content: &[u8]) {
        let file = File::create(path).unwrap();
        let encoder = flate2::write::GzEncoder::new(file, flate2::Compression::default());
        let mut builder = tar::Builder::new(encoder);
        let mut header = tar::Header::new_gnu();
        header.set_size(content.len() as u64);
        header.set_mode(0o755);
        header.set_cksum();
        builder
            .append_data(&mut header, name, Cursor::new(content))
            .unwrap();
        builder.finish().unwrap();
    }

    fn write_tar_xz(path: &Path, name: &str, content: &[u8]) {
        let file = File::create(path).unwrap();
        let encoder = xz2::write::XzEncoder::new(file, 6);
        let mut builder = tar::Builder::new(encoder);
        let mut header = tar::Header::new_gnu();
        header.set_size(content.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        builder
            .append_data(&mut header, name, Cursor::new(content))
            .unwrap();
        builder.finish().unwrap();
    }

    fn write_tar_symlink(path: &Path) {
        let file = File::create(path).unwrap();
        let mut builder = tar::Builder::new(file);
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::Symlink);
        header.set_size(0);
        header.set_mode(0o777);
        header.set_link_name("docs/readme.txt").unwrap();
        header.set_cksum();
        builder
            .append_data(&mut header, "docs/link", Cursor::new(Vec::<u8>::new()))
            .unwrap();
        builder.finish().unwrap();
    }

    #[test]
    fn detects_known_formats() {
        assert_eq!(detect_format(Path::new("a.zip")), Some(Format::Zip));
        assert_eq!(detect_format(Path::new("a.tar.gz")), Some(Format::TarGz));
        assert_eq!(detect_format(Path::new("a.tgz")), Some(Format::TarGz));
        assert_eq!(detect_format(Path::new("a.tar.xz")), Some(Format::TarXz));
        assert_eq!(detect_format(Path::new("a.tar")), Some(Format::Tar));
        assert_eq!(detect_format(Path::new("a.7z")), Some(Format::SevenZ));
        assert_eq!(detect_format(Path::new("a.rar")), None);
    }

    #[test]
    fn zip_is_listed_and_extracted() {
        let dir = TempDir::new("zip");
        let archive_path = dir.join("apps.zip");
        write_zip(&archive_path, "docs/readme.txt", b"hello yimi");

        let archive = Archive::open(&archive_path).unwrap();
        assert_eq!(archive.format(), Format::Zip);
        let entries = archive.entries().unwrap();
        assert!(entries
            .iter()
            .any(|entry| entry.path.ends_with("readme.txt")));

        let dest = dir.join("out");
        let report = archive.extract(&dest, &ExtractOptions::default()).unwrap();
        assert!(report.entries >= 2);
        assert_eq!(
            fs::read_to_string(dest.join("docs/readme.txt")).unwrap(),
            "hello yimi"
        );
    }

    #[test]
    fn tar_gz_is_extracted() {
        let dir = TempDir::new("targz");
        let archive_path = dir.join("apps.tar.gz");
        write_tar_gz(&archive_path, "bin/tool", b"#!/bin/sh\n");
        let archive = Archive::open(&archive_path).unwrap();
        let dest = dir.join("out");
        archive.extract(&dest, &ExtractOptions::default()).unwrap();
        assert_eq!(
            fs::read_to_string(dest.join("bin/tool")).unwrap(),
            "#!/bin/sh\n"
        );
    }

    #[test]
    fn tar_xz_is_extracted() {
        let dir = TempDir::new("tarxz");
        let archive_path = dir.join("apps.tar.xz");
        write_tar_xz(&archive_path, "share/data.txt", b"xz data");
        let archive = Archive::open(&archive_path).unwrap();
        let dest = dir.join("out");
        archive.extract(&dest, &ExtractOptions::default()).unwrap();
        assert_eq!(
            fs::read_to_string(dest.join("share/data.txt")).unwrap(),
            "xz data"
        );
    }

    fn write_tar_with_root_dir(path: &Path) {
        let file = File::create(path).unwrap();
        let mut builder = tar::Builder::new(file);
        let mut directory = tar::Header::new_gnu();
        directory.set_entry_type(tar::EntryType::Directory);
        directory.set_size(0);
        directory.set_mode(0o755);
        directory.set_cksum();
        builder
            .append_data(&mut directory, "./", Cursor::new(Vec::<u8>::new()))
            .unwrap();

        let mut file_header = tar::Header::new_gnu();
        file_header.set_size(4);
        file_header.set_mode(0o644);
        file_header.set_cksum();
        builder
            .append_data(&mut file_header, "note.txt", Cursor::new(b"root"))
            .unwrap();
        builder.finish().unwrap();
    }

    #[test]
    fn root_directory_entry_is_ignored() {
        let dir = TempDir::new("root-dir");
        let archive_path = dir.join("root.tar");
        write_tar_with_root_dir(&archive_path);
        let archive = Archive::open(&archive_path).unwrap();
        let entries = archive.entries().unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].path, PathBuf::from("note.txt"));

        let dest = dir.join("out");
        archive.extract(&dest, &ExtractOptions::default()).unwrap();
        assert_eq!(fs::read_to_string(dest.join("note.txt")).unwrap(), "root");
    }

    #[test]
    fn tar_symlink_is_skipped() {
        let dir = TempDir::new("symlink");
        let archive_path = dir.join("links.tar");
        write_tar_symlink(&archive_path);
        let archive = Archive::open(&archive_path).unwrap();
        let entries = archive.entries().unwrap();
        assert!(entries.iter().any(|entry| entry.kind == EntryKind::Symlink));

        let dest = dir.join("out");
        let report = archive.extract(&dest, &ExtractOptions::default()).unwrap();
        assert_eq!(report.skipped, 1);
        assert!(!dest.join("docs/link").exists());
    }

    #[test]
    fn sevenz_is_listed_and_extracted() {
        let dir = TempDir::new("sevenz");
        // fixture 由 p7zip 生成；sevenz-rust 写出的 7z 头 libarchive 会判为损坏。
        let archive_path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data/readme.7z");
        let archive = Archive::open(&archive_path).unwrap();
        assert_eq!(archive.format(), Format::SevenZ);
        let entries = archive.entries().unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].size, 9);

        let dest = dir.join("out");
        archive.extract(&dest, &ExtractOptions::default()).unwrap();
        assert_eq!(
            fs::read_to_string(dest.join("readme.txt")).unwrap(),
            "seven zip"
        );
    }

    #[test]
    fn unsafe_zip_entry_is_rejected() {
        let dir = TempDir::new("traversal");
        let archive_path = dir.join("evil.zip");
        write_zip(&archive_path, "../evil.txt", b"evil");
        let archive = Archive::open(&archive_path).unwrap();
        let error = archive.entries().unwrap_err();
        assert!(matches!(error, Error::UnsafeEntry { .. }));
        let error = archive
            .extract(dir.join("out"), &ExtractOptions::default())
            .unwrap_err();
        assert!(matches!(error, Error::UnsafeEntry { .. }));
        assert!(!dir.0.join("evil.txt").exists());
    }

    #[test]
    fn zip_bomb_limits_are_enforced() {
        let dir = TempDir::new("bomb");
        let archive_path = dir.join("bomb.zip");
        write_zip(&archive_path, "big.bin", &[0u8; 1024]);
        let archive = Archive::open(&archive_path).unwrap();
        let options = ExtractOptions {
            max_total_bytes: 16,
            ..ExtractOptions::default()
        };
        let error = archive.extract(dir.join("out"), &options).unwrap_err();
        assert!(matches!(error, Error::TooLarge { .. }));
    }

    #[test]
    fn existing_files_are_not_overwritten_by_default() {
        let dir = TempDir::new("overwrite");
        let archive_path = dir.join("apps.zip");
        write_zip(&archive_path, "docs/readme.txt", b"new");
        let archive = Archive::open(&archive_path).unwrap();
        let dest = dir.join("out");
        fs::create_dir_all(dest.join("docs")).unwrap();
        fs::write(dest.join("docs/readme.txt"), b"old").unwrap();

        let error = archive
            .extract(&dest, &ExtractOptions::default())
            .unwrap_err();
        assert!(matches!(error, Error::AlreadyExists(_)));
        assert_eq!(
            fs::read_to_string(dest.join("docs/readme.txt")).unwrap(),
            "old"
        );

        let options = ExtractOptions {
            overwrite: true,
            ..ExtractOptions::default()
        };
        archive.extract(&dest, &options).unwrap();
        assert_eq!(
            fs::read_to_string(dest.join("docs/readme.txt")).unwrap(),
            "new"
        );
    }
}
