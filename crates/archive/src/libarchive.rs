//! 最小 libarchive 绑定：只读、按条目流式读取。
//!
//! 不调用 `archive_write_disk_*`，因为那条路径会把 libarchive 自带的路径处理
//! 和权限语义带进来。这里只取 header 和数据，落盘完全由 [`crate::Extractor`]
//! 控制，安全边界集中在一处。

use std::ffi::{CStr, CString, OsStr};
use std::fs::File;
use std::io::Write;
use std::os::raw::{c_char, c_int, c_void};
use std::path::{Component, Path, PathBuf};
use std::ptr;

use crate::{
    safe_relative_path, Entry, EntryKind, Error, ExtractOptions, ExtractReport, Extractor, Result,
};

#[repr(C)]
struct RawArchive {
    _private: [u8; 0],
}

#[repr(C)]
struct RawEntry {
    _private: [u8; 0],
}

const ARCHIVE_EOF: c_int = 1;
const ARCHIVE_WARN: c_int = -20;

const AE_IFMT: u32 = 0o170000;
const AE_IFREG: u32 = 0o100000;
const AE_IFDIR: u32 = 0o040000;
const AE_IFLNK: u32 = 0o120000;

const BLOCK_SIZE: usize = 10_240;

#[link(name = "archive")]
unsafe extern "C" {
    fn archive_read_new() -> *mut RawArchive;
    fn archive_read_support_filter_all(archive: *mut RawArchive) -> c_int;
    fn archive_read_support_format_all(archive: *mut RawArchive) -> c_int;
    fn archive_read_open_filename(
        archive: *mut RawArchive,
        filename: *const c_char,
        block_size: usize,
    ) -> c_int;
    fn archive_read_next_header(archive: *mut RawArchive, entry: *mut *mut RawEntry) -> c_int;
    fn archive_read_data(archive: *mut RawArchive, buffer: *mut c_void, size: usize) -> isize;
    fn archive_read_free(archive: *mut RawArchive) -> c_int;
    fn archive_error_string(archive: *mut RawArchive) -> *const c_char;
    fn archive_errno(archive: *mut RawArchive) -> c_int;

    fn archive_entry_pathname(entry: *mut RawEntry) -> *const c_char;
    fn archive_entry_filetype(entry: *mut RawEntry) -> u32;
    fn archive_entry_perm(entry: *mut RawEntry) -> u32;
    fn archive_entry_size(entry: *mut RawEntry) -> i64;
    fn archive_entry_symlink(entry: *mut RawEntry) -> *const c_char;
    fn archive_entry_hardlink(entry: *mut RawEntry) -> *const c_char;
}

struct Reader {
    handle: *mut RawArchive,
}

impl Reader {
    fn open(path: &Path) -> Result<Self> {
        let path = c_path(path)?;
        let handle = unsafe { archive_read_new() };
        if handle.is_null() {
            return Err(Error::Libarchive("archive_read_new 返回空指针".to_string()));
        }
        let reader = Self { handle };

        unsafe {
            let status = archive_read_support_filter_all(handle);
            if status < ARCHIVE_WARN {
                return Err(reader.error());
            }
            let status = archive_read_support_format_all(handle);
            if status < ARCHIVE_WARN {
                return Err(reader.error());
            }
            let status = archive_read_open_filename(handle, path.as_ptr(), BLOCK_SIZE);
            if status < ARCHIVE_WARN {
                return Err(reader.error());
            }
        }
        Ok(reader)
    }

    /// 读下一个 header；返回的 entry 在下一次 header 调用前有效。
    fn next(&mut self) -> Result<Option<*mut RawEntry>> {
        let mut entry: *mut RawEntry = ptr::null_mut();
        let status = unsafe { archive_read_next_header(self.handle, &mut entry) };
        if status == ARCHIVE_EOF {
            Ok(None)
        } else if status >= ARCHIVE_WARN && !entry.is_null() {
            Ok(Some(entry))
        } else {
            Err(self.error())
        }
    }

    fn read_data(&mut self, buffer: &mut [u8]) -> Result<usize> {
        let read = unsafe {
            archive_read_data(
                self.handle,
                buffer.as_mut_ptr().cast::<c_void>(),
                buffer.len(),
            )
        };
        if read < 0 {
            Err(self.error())
        } else {
            Ok(read as usize)
        }
    }

    /// 把当前条目写到 `file`，最多写 `limit + 1` 字节；超过由上层判定。
    fn copy_to(&mut self, file: &mut File, limit: u64) -> Result<u64> {
        let mut buffer = vec![0u8; 64 * 1024];
        let mut total = 0u64;
        loop {
            let want = limit
                .saturating_sub(total)
                .saturating_add(1)
                .min(buffer.len() as u64) as usize;
            if want == 0 {
                break;
            }
            let read = self.read_data(&mut buffer[..want])?;
            if read == 0 {
                break;
            }
            file.write_all(&buffer[..read])?;
            total += read as u64;
            if total > limit {
                break;
            }
        }
        Ok(total)
    }

    fn error(&self) -> Error {
        let code = unsafe { archive_errno(self.handle) };
        let message = unsafe {
            let message = archive_error_string(self.handle);
            if message.is_null() {
                format!("未知错误（errno {code}）")
            } else {
                CStr::from_ptr(message).to_string_lossy().into_owned()
            }
        };
        Error::Libarchive(message)
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        unsafe {
            archive_read_free(self.handle);
        }
    }
}

/// 枚举归档条目。
pub(crate) fn entries(path: &Path) -> Result<Vec<Entry>> {
    let mut reader = Reader::open(path)?;
    let mut entries = Vec::new();
    while let Some(entry) = reader.next()? {
        let entry_path = entry_path(entry)?;
        let kind = entry_kind(entry);
        // `tar -cf x.tar .` 会带一个 "./" 目录条目；它不是要落盘的内容。
        if kind == EntryKind::Directory && is_root_dir(&entry_path) {
            continue;
        }
        let path = safe_relative_path(&entry_path)?;
        entries.push(Entry {
            path,
            kind,
            size: entry_size(entry),
            mode: entry_mode(entry),
        });
    }
    Ok(entries)
}

/// 解压归档。
pub(crate) fn extract(path: &Path, dest: &Path, options: &ExtractOptions) -> Result<ExtractReport> {
    let mut reader = Reader::open(path)?;
    let mut extractor = Extractor::new(dest, options)?;

    while let Some(entry) = reader.next()? {
        let entry_path = entry_path(entry)?;
        let kind = entry_kind(entry);
        if kind == EntryKind::Directory && is_root_dir(&entry_path) {
            continue;
        }
        let target = extractor.begin(&entry_path)?;
        match kind {
            EntryKind::Directory => extractor.ensure_dir(&target)?,
            EntryKind::File => {
                let size = entry_size(entry);
                let mode = entry_mode(entry);
                extractor.write_entry_with(&target, size, mode, |file, remaining| {
                    reader.copy_to(file, remaining)
                })?;
            }
            EntryKind::Symlink | EntryKind::Other => extractor.skip(),
        }
    }

    Ok(extractor.report)
}

fn entry_path(entry: *mut RawEntry) -> Result<PathBuf> {
    let pathname = unsafe { archive_entry_pathname(entry) };
    if pathname.is_null() {
        return Err(Error::Libarchive("条目没有文件名".to_string()));
    }
    let bytes = unsafe { CStr::from_ptr(pathname) }.to_bytes();
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        Ok(PathBuf::from(OsStr::from_bytes(bytes)))
    }
    #[cfg(not(unix))]
    {
        Ok(PathBuf::from(String::from_utf8_lossy(bytes).into_owned()))
    }
}

fn entry_kind(entry: *mut RawEntry) -> EntryKind {
    unsafe {
        if !archive_entry_symlink(entry).is_null() || !archive_entry_hardlink(entry).is_null() {
            return EntryKind::Symlink;
        }
        match archive_entry_filetype(entry) & AE_IFMT {
            AE_IFDIR => EntryKind::Directory,
            AE_IFLNK => EntryKind::Symlink,
            AE_IFREG => EntryKind::File,
            _ => EntryKind::Other,
        }
    }
}

fn entry_size(entry: *mut RawEntry) -> u64 {
    let size = unsafe { archive_entry_size(entry) };
    if size > 0 {
        size as u64
    } else {
        0
    }
}

fn entry_mode(entry: *mut RawEntry) -> Option<u32> {
    let mode = unsafe { archive_entry_perm(entry) } & 0o777;
    // 有些格式不记录权限；0 不能当成 "chmod 000"，否则文件解出来不可读。
    if mode == 0 {
        None
    } else {
        Some(mode)
    }
}

fn c_path(path: &Path) -> Result<CString> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        CString::new(path.as_os_str().as_bytes())
            .map_err(|_| Error::Message("归档路径包含 NUL".to_string()))
    }
    #[cfg(not(unix))]
    {
        CString::new(path.to_string_lossy().as_bytes())
            .map_err(|_| Error::Message("归档路径包含 NUL".to_string()))
    }
}

fn is_root_dir(path: &Path) -> bool {
    let mut saw_component = false;
    for component in path.components() {
        match component {
            Component::CurDir => saw_component = true,
            _ => return false,
        }
    }
    saw_component
}
