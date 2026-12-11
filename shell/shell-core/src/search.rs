//! 原生 Search 的纯逻辑：应用排序，以及计算器/文件搜索的兼容导出。
//!
//! 计算器与文件搜索已经抽到共享 crate：
//! [`yimi_calc`] 与 [`yimi_fsearch`]。这里保留同名 re-export，Search 与
//! 既有调用方不需要改 API；新应用应直接依赖共享 crate。

use std::collections::HashMap;

use crate::apps::AppEntry;

pub use yimi_calc::{evaluate, format_number};
pub use yimi_fsearch::{search_files, FILE_WALK_BUDGET};

/// 按相关度给应用排序：完全相等 > 前缀 > 包含 > 备注包含。
pub fn rank_apps<'a>(apps: &'a [AppEntry], query: &str, limit: usize) -> Vec<&'a AppEntry> {
    rank_apps_with_usage(apps, query, &HashMap::new(), limit)
}

/// 同上，但同分时按最近使用排序（`usage` 是 id → 排名，越小越近）。
pub fn rank_apps_with_usage<'a>(
    apps: &'a [AppEntry],
    query: &str,
    usage: &HashMap<String, usize>,
    limit: usize,
) -> Vec<&'a AppEntry> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return Vec::new();
    }
    let mut hits: Vec<(u8, &AppEntry)> = apps
        .iter()
        .filter_map(|app| {
            let name = app.name.to_lowercase();
            let score = if name == query {
                0
            } else if name.starts_with(&query) {
                1
            } else if name.contains(&query) {
                2
            } else if app.comment.to_lowercase().contains(&query) {
                3
            } else if app.id.to_lowercase().contains(&query) {
                4
            } else {
                return None;
            };
            Some((score, app))
        })
        .collect();
    hits.sort_by(|left, right| {
        left.0
            .cmp(&right.0)
            .then_with(|| {
                let left_rank = usage.get(&left.1.id).copied().unwrap_or(usize::MAX);
                let right_rank = usage.get(&right.1.id).copied().unwrap_or(usize::MAX);
                left_rank.cmp(&right_rank)
            })
            .then_with(|| left.1.name.to_lowercase().cmp(&right.1.name.to_lowercase()))
    });
    hits.into_iter().take(limit).map(|(_, app)| app).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(id: &str, name: &str, comment: &str) -> AppEntry {
        AppEntry {
            id: id.to_string(),
            kind: "desktop".to_string(),
            name: name.to_string(),
            comment: comment.to_string(),
            icon: String::new(),
            terminal: false,
            enhanced: false,
            window_ids: Vec::new(),
        }
    }

    #[test]
    fn calculator_follows_precedence() {
        assert_eq!(evaluate("1+2*3"), Some(7.0));
        assert_eq!(evaluate("(1+2)*3"), Some(9.0));
        assert_eq!(evaluate("-2*3"), Some(-6.0));
        assert_eq!(evaluate("10%4"), Some(2.0));
        assert_eq!(evaluate("7/2"), Some(3.5));
    }

    #[test]
    fn calculator_rejects_garbage_and_division_by_zero() {
        assert_eq!(evaluate("1/0"), None);
        assert_eq!(evaluate("1+"), None);
        assert_eq!(evaluate("(1+2"), None);
        assert_eq!(evaluate("abc"), None);
        assert_eq!(evaluate(""), None);
    }

    #[test]
    fn number_formatting_trims_zeros() {
        assert_eq!(format_number(3.0), "3");
        assert_eq!(format_number(3.5), "3.5");
        assert_eq!(format_number(1.0 / 3.0), "0.3333333333");
    }

    #[test]
    fn apps_rank_exact_then_prefix_then_contains() {
        let apps = vec![
            app("desktop:gimp", "GIMP", ""),
            app("desktop:gimp-help", "GIMP Help", "manual"),
            app("desktop:photo", "Photo Editor", "gimp-like"),
        ];
        let hits = rank_apps(&apps, "gimp", 10);
        let names: Vec<&str> = hits.iter().map(|app| app.name.as_str()).collect();
        assert_eq!(names, vec!["GIMP", "GIMP Help", "Photo Editor"]);
    }

    #[test]
    fn usage_breaks_ties_between_same_score() {
        let apps = vec![
            app("desktop:a", "Editor A", ""),
            app("desktop:b", "Editor B", ""),
        ];
        let mut usage = HashMap::new();
        usage.insert("desktop:b".to_string(), 0);
        let hits = rank_apps_with_usage(&apps, "editor", &usage, 10);
        assert_eq!(hits[0].name, "Editor B");
        let hits = rank_apps(&apps, "editor", 10);
        assert_eq!(hits[0].name, "Editor A");
    }

    #[test]
    fn file_budget_constant_is_still_exported() {
        assert_eq!(FILE_WALK_BUDGET, 20_000);
    }
}
