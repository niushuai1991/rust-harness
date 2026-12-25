//! 远程审计日志的 JSONL 读写：桌面壳与 CLI 服务共用同一落盘实现。
//!
//! 日志位于宿主数据目录 `remote-audit.jsonl`，每行一条 JSON（Unix 毫秒
//! 时间戳），追加写；损坏行读取时跳过，不做轮转。
use std::path::Path;

use crate::AuditEntry;

/// 追加一条审计记录到 JSONL 日志（文件不存在时创建）。
pub async fn append_audit(path: &Path, entry: &AuditEntry) -> std::io::Result<()> {
    use tokio::io::AsyncWriteExt;
    let line = serde_json::to_string(entry)
        .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
    let mut file = tokio::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .await?;
    file.write_all(line.as_bytes()).await?;
    file.write_all(b"\n").await?;
    Ok(())
}

/// 读取日志尾部的 `limit` 条审计记录；文件缺失返回空，损坏行跳过。
pub async fn read_audit_tail(path: &Path, limit: usize) -> std::io::Result<Vec<AuditEntry>> {
    let text = match tokio::fs::read_to_string(path).await {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(err),
    };
    let mut entries = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Ok(entry) = serde_json::from_str::<AuditEntry>(line) {
            entries.push(entry);
        }
    }
    let start = entries.len().saturating_sub(limit);
    Ok(entries.split_off(start))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AuditEntry, AuditKind};

    fn audit_dir(tag: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("remote-audit-{tag}-{}", std::process::id()))
    }

    fn entry(time: u64, name: &str) -> AuditEntry {
        AuditEntry {
            time,
            kind: AuditKind::Cmd,
            name: Some(name.into()),
            ok: Some(true),
            code: None,
            detail: String::new(),
        }
    }

    #[tokio::test]
    async fn audit_appends_and_reads_tail() {
        let dir = audit_dir("append");
        tokio::fs::create_dir_all(&dir).await.unwrap();
        let path = dir.join("remote-audit.jsonl");
        append_audit(&path, &entry(1, "a")).await.unwrap();
        append_audit(&path, &entry(2, "b")).await.unwrap();
        append_audit(&path, &entry(3, "c")).await.unwrap();
        let tail = read_audit_tail(&path, 2).await.unwrap();
        assert_eq!(tail.len(), 2);
        assert_eq!(tail[0].name.as_deref(), Some("b"));
        assert_eq!(tail[1].name.as_deref(), Some("c"));
        let all = read_audit_tail(&path, 10).await.unwrap();
        assert_eq!(all.len(), 3);
        tokio::fs::remove_dir_all(&dir).await.unwrap();
    }

    #[tokio::test]
    async fn missing_audit_file_reads_empty() {
        let dir = audit_dir("missing");
        let path = dir.join("remote-audit.jsonl");
        assert_eq!(read_audit_tail(&path, 5).await.unwrap().len(), 0);
    }

    #[tokio::test]
    async fn corrupt_lines_are_skipped() {
        let dir = audit_dir("corrupt");
        tokio::fs::create_dir_all(&dir).await.unwrap();
        let path = dir.join("remote-audit.jsonl");
        let mut text = serde_json::to_string(&entry(1, "a")).unwrap();
        text.push_str("\nnot-json\n\n");
        tokio::fs::write(&path, text).await.unwrap();
        let tail = read_audit_tail(&path, 10).await.unwrap();
        assert_eq!(tail.len(), 1);
        assert_eq!(tail[0].name.as_deref(), Some("a"));
        tokio::fs::remove_dir_all(&dir).await.unwrap();
    }
}
