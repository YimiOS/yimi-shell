//! 有界文件名搜索。
//!
//! Search 的“文件”provider 与 Files 的快速查找共用。搜索必须能在
//! 20 万文件的主目录里随时停下，所以有目录项预算、深度上限和可选的取消标记。
//!
//! 默认行为与旧 `shell-core::search::search_files` 保持一致：
//! 从 `$HOME` 开始、深度 ≤ 4、预算 20 000 项、跳过隐藏项与常见构建目录。
//!
//! 许可证：MIT。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// 一次搜索默认最多遍历的目录项。
pub const FILE_WALK_BUDGET: usize = 20_000;

/// 默认最大深度（`$HOME` 为 0）。
pub const MAX_DEPTH: usize = 4;

/// 搜索参数。
#[derive(Debug, Clone)]
pub struct SearchOptions {
    pub budget: usize,
    pub max_depth: usize,
    pub limit: usize,
    pub include_hidden: bool,
    pub skip_dir_names: Vec<String>,
    /// 由 UI 线程置为 `true` 即可让后台搜索尽快返回。
    pub cancel: Option<Arc<AtomicBool>>,
}

impl Default for SearchOptions {
    fn default() -> Self {
        Self {
            budget: FILE_WALK_BUDGET,
            max_depth: MAX_DEPTH,
            limit: 50,
            include_hidden: false,
            skip_dir_names: vec![
                "node_modules".into(),
                "target".into(),
                "build".into(),
                "dist".into(),
            ],
            cancel: None,
        }
    }
}

impl SearchOptions {
    pub fn limit(mut self, limit: usize) -> Self {
        self.limit = limit;
        self
    }

    pub fn include_hidden(mut self, include_hidden: bool) -> Self {
        self.include_hidden = include_hidden;
        self
    }

    pub fn max_depth(mut self, max_depth: usize) -> Self {
        self.max_depth = max_depth;
        self
    }

    pub fn budget(mut self, budget: usize) -> Self {
        self.budget = budget;
        self
    }

    pub fn cancel(mut self, cancel: Arc<AtomicBool>) -> Self {
        self.cancel = Some(cancel);
        self
    }

    fn cancelled(&self) -> bool {
        self.cancel
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Relaxed))
    }
}

/// 在主目录里按文件名做有界搜索。
pub fn search_files(query: &str, limit: usize) -> Vec<PathBuf> {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        return Vec::new();
    };
    search_files_in(&home, query, &SearchOptions::default().limit(limit))
}

/// 在指定根目录里搜索；根目录不存在时返回空结果。
pub fn search_files_in(root: &Path, query: &str, options: &SearchOptions) -> Vec<PathBuf> {
    let query = query.trim().to_lowercase();
    if query.is_empty() || options.limit == 0 || options.cancelled() {
        return Vec::new();
    }

    let mut state = WalkState {
        query,
        options,
        budget: options.budget,
        results: Vec::new(),
    };
    walk(root, 0, &mut state);
    state.results
}

struct WalkState<'a> {
    query: String,
    options: &'a SearchOptions,
    budget: usize,
    results: Vec<PathBuf>,
}

fn walk(dir: &Path, depth: usize, state: &mut WalkState<'_>) {
    if depth > state.options.max_depth
        || state.budget == 0
        || state.results.len() >= state.options.limit
        || state.options.cancelled()
    {
        return;
    }

    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut children = Vec::new();
    for entry in entries.flatten() {
        if state.budget == 0 || state.results.len() >= state.options.limit {
            break;
        }
        if state.options.cancelled() {
            return;
        }
        state.budget -= 1;

        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if !state.options.include_hidden && name.starts_with('.') {
            continue;
        }
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if name.to_lowercase().contains(&state.query) {
            state.results.push(path.clone());
            if state.results.len() >= state.options.limit {
                return;
            }
        }
        if file_type.is_dir()
            && !state
                .options
                .skip_dir_names
                .iter()
                .any(|skip| skip == &name)
        {
            children.push(path);
        }
    }

    if depth == state.options.max_depth {
        return;
    }
    for child in children {
        walk(&child, depth + 1, state);
        if state.results.len() >= state.options.limit
            || state.budget == 0
            || state.options.cancelled()
        {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir()
                .join(format!("yimi-fsearch-{tag}-{}-{stamp}", std::process::id()));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn file(&self, relative: &str) {
            let path = self.0.join(relative);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "x").unwrap();
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn files_are_found_and_limited() {
        let dir = TempDir::new("limit");
        dir.file("report.txt");
        dir.file("docs/report-2026.txt");
        dir.file("notes.txt");

        let hits = search_files_in(&dir.0, "report", &SearchOptions::default().limit(10));
        assert_eq!(hits.len(), 2);
        assert!(hits.iter().any(|path| path.ends_with("report.txt")));
        assert!(hits.iter().any(|path| path.ends_with("report-2026.txt")));

        let limited = search_files_in(&dir.0, "report", &SearchOptions::default().limit(1));
        assert_eq!(limited.len(), 1);
    }

    #[test]
    fn hidden_and_build_directories_are_skipped_by_default() {
        let dir = TempDir::new("skip");
        dir.file(".hidden/secret.txt");
        dir.file(".hidden-note.txt");
        dir.file("target/cache-report.txt");
        dir.file("visible/report.txt");

        let hits = search_files_in(&dir.0, "report", &SearchOptions::default());
        assert_eq!(hits.len(), 1);
        assert!(hits[0].ends_with("visible/report.txt"));

        let hidden = search_files_in(
            &dir.0,
            "secret",
            &SearchOptions::default().include_hidden(true),
        );
        assert_eq!(hidden.len(), 1);
    }

    #[test]
    fn depth_and_cancel_are_respected() {
        let dir = TempDir::new("depth");
        dir.file("a/b/c/d/report-deep.txt");
        dir.file("report-shallow.txt");

        let shallow = search_files_in(&dir.0, "report", &SearchOptions::default().max_depth(1));
        assert_eq!(shallow.len(), 1);
        assert!(shallow[0].ends_with("report-shallow.txt"));

        let cancel = Arc::new(AtomicBool::new(true));
        let cancelled = search_files_in(&dir.0, "report", &SearchOptions::default().cancel(cancel));
        assert!(cancelled.is_empty());
    }

    #[test]
    fn empty_query_returns_nothing() {
        let dir = TempDir::new("empty");
        dir.file("report.txt");
        assert!(search_files_in(&dir.0, "  ", &SearchOptions::default()).is_empty());
    }
}
