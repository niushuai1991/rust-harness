//! 输入框文件引用候选：fzf 式模糊匹配与按执行根的列表缓存。

use crate::paths::list_files;
use harness_contracts::AppResult;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

/// 对文件路径列表做 fzf 式模糊过滤：大小写不敏感的子序列匹配，按评分降序
/// 返回前 `limit` 条；空查询按原顺序返回前 `limit` 条。
pub fn fuzzy_filter_files(files: &[String], query: &str, limit: usize) -> Vec<String> {
    let q: Vec<char> = query.to_lowercase().chars().collect();
    if q.is_empty() {
        return files.iter().take(limit).cloned().collect();
    }
    let mut scored: Vec<(i32, usize, &String)> = files
        .iter()
        .enumerate()
        .filter_map(|(idx, path)| score_match(path, &q).map(|score| (score, idx, path)))
        .collect();
    // 评分降序；同分时路径更短优先，再按原顺序保持稳定。
    scored.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then(a.2.len().cmp(&b.2.len()))
            .then(a.1.cmp(&b.1))
    });
    scored
        .into_iter()
        .take(limit)
        .map(|(_, _, p)| p.clone())
        .collect()
}

/// 单条路径的子序列匹配评分；查询无法按顺序命中时返回 None。
fn score_match(path: &str, q: &[char]) -> Option<i32> {
    let p: Vec<char> = path.to_lowercase().chars().collect();
    let mut positions = Vec::with_capacity(q.len());
    let mut cursor = 0usize;
    for &c in q {
        let found = p[cursor..].iter().position(|&pc| pc == c)? + cursor;
        positions.push(found);
        cursor = found + 1;
    }
    let basename_start = p.iter().rposition(|&c| c == '/').map_or(0, |i| i + 1);
    let mut score = 0i32;
    // 连续命中按长度平方激励：长连续段（子串命中）远优于分散命中。
    let mut i = 0;
    while i < positions.len() {
        let mut run_end = i;
        while run_end + 1 < positions.len() && positions[run_end + 1] == positions[run_end] + 1 {
            run_end += 1;
        }
        let run_len = (run_end - i + 1) as i32;
        score += 10 * run_len * run_len;
        i = run_end + 1;
    }
    for &pos in &positions {
        // 命中段首（路径开头或分隔符之后）加分。
        if pos == 0 || p[pos - 1] == '/' {
            score += 7;
        }
        // 命中文件名（最后一段）加分，文件名首字符额外加分。
        if pos >= basename_start {
            score += 4;
            if pos == basename_start {
                score += 10;
            }
        }
    }
    // 匹配起点越靠前越好。
    score -= positions[0] as i32;
    Some(score)
}

/// 按执行根缓存全量文件列表：TTL 内复用扫描结果，过期后重扫。
pub struct MentionFileIndex {
    ttl: Duration,
    entries: Mutex<HashMap<PathBuf, Cached>>,
}

struct Cached {
    files: Arc<Vec<String>>,
    scanned_at: Instant,
}

impl MentionFileIndex {
    /// 默认 3 秒 TTL：覆盖一次 @ 补全的连续按键，文件变动最多延迟一个 TTL 反映。
    pub fn new() -> Self {
        Self::with_ttl(Duration::from_secs(3))
    }

    pub fn with_ttl(ttl: Duration) -> Self {
        Self {
            ttl,
            entries: Mutex::new(HashMap::new()),
        }
    }

    /// 返回执行根下的全量文件列表（遵守忽略规则）；TTL 内直接复用缓存。
    pub fn files(&self, root: &Path) -> AppResult<Arc<Vec<String>>> {
        let mut entries = self.lock();
        if let Some(cached) = entries
            .get(root)
            .filter(|cached| cached.scanned_at.elapsed() < self.ttl)
        {
            return Ok(cached.files.clone());
        }
        let files = Arc::new(list_files(root)?);
        entries.insert(
            root.to_path_buf(),
            Cached {
                files: files.clone(),
                scanned_at: Instant::now(),
            },
        );
        Ok(files)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<PathBuf, Cached>> {
        self.entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl Default for MentionFileIndex {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<String> {
        vec![
            "README.md".into(),
            "docs/specs/cli.md".into(),
            "frontend/App.tsx".into(),
            "frontend/fileMentions.ts".into(),
            "src/main.rs".into(),
            "src/agent.rs".into(),
            "crates/harness-platform/src/mentions.rs".into(),
        ]
    }

    #[test]
    fn empty_query_returns_original_order_limited() {
        let out = fuzzy_filter_files(&sample(), "", 3);
        assert_eq!(out, ["README.md", "docs/specs/cli.md", "frontend/App.tsx"]);
    }

    #[test]
    fn substring_query_matches_case_insensitive() {
        let out = fuzzy_filter_files(&sample(), "Main.Rs", 20);
        assert_eq!(out, ["src/main.rs"]);
    }

    #[test]
    fn subsequence_match_hits_without_contiguity() {
        let out = fuzzy_filter_files(&sample(), "mnrs", 20);
        assert!(out.contains(&"src/main.rs".to_string()));
        assert_eq!(out.len(), 2);
    }

    #[test]
    fn out_of_order_query_does_not_match() {
        let files: Vec<String> = vec!["src/main.rs".into()];
        assert!(fuzzy_filter_files(&files, "rsnm", 20).is_empty());
    }

    #[test]
    fn consecutive_hit_ranks_above_scattered() {
        let files: Vec<String> = vec![
            "ma_i_n.txt".into(),
            "media_info_plan.txt".into(),
            "src/main.rs".into(),
        ];
        let out = fuzzy_filter_files(&files, "main", 20);
        assert_eq!(out, ["src/main.rs", "ma_i_n.txt", "media_info_plan.txt"]);
    }

    #[test]
    fn basename_hit_ranks_above_directory_hit() {
        let files: Vec<String> = vec!["tools/read/notes.md".into(), "docs/readme.md".into()];
        let out = fuzzy_filter_files(&files, "read", 20);
        assert_eq!(out, ["docs/readme.md", "tools/read/notes.md"]);
    }

    #[test]
    fn shorter_path_wins_on_equal_score() {
        let files: Vec<String> = vec!["a/b/c/main.rs".into(), "src/main.rs".into()];
        let out = fuzzy_filter_files(&files, "main", 20);
        assert_eq!(out[0], "src/main.rs");
    }

    #[test]
    fn limit_truncates_matches() {
        let files: Vec<String> = (0..30).map(|i| format!("{i}.ts")).collect();
        assert_eq!(fuzzy_filter_files(&files, "", 20).len(), 20);
    }

    #[test]
    fn no_match_returns_empty() {
        assert!(fuzzy_filter_files(&sample(), "zzzz", 20).is_empty());
    }

    #[test]
    fn index_reuses_cached_list_within_ttl() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.txt"), b"x").unwrap();
        let index = MentionFileIndex::with_ttl(Duration::from_secs(3600));
        let first = index.files(dir.path()).unwrap();
        assert_eq!(first.as_slice(), ["a.txt"]);
        std::fs::write(dir.path().join("b.txt"), b"x").unwrap();
        let second = index.files(dir.path()).unwrap();
        assert!(Arc::ptr_eq(&first, &second));
        assert_eq!(second.as_slice(), ["a.txt"]);
    }

    #[test]
    fn index_rescans_after_ttl_expiry() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.txt"), b"x").unwrap();
        let index = MentionFileIndex::with_ttl(Duration::ZERO);
        let first = index.files(dir.path()).unwrap();
        assert_eq!(first.as_slice(), ["a.txt"]);
        std::fs::write(dir.path().join("b.txt"), b"x").unwrap();
        let second = index.files(dir.path()).unwrap();
        assert_eq!(second.as_slice(), ["a.txt", "b.txt"]);
        assert!(!Arc::ptr_eq(&first, &second));
    }
}
