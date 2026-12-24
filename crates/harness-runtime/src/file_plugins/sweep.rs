//! 版本缓存占用标记与孤儿回收。
//!
//! 运行进程加载插件版本目录时写 `.in_use/<pid>`；清扫把无存活占用的版本
//! 目录标 `.orphaned_at`（文件 mtime 即标记时间），孤儿超过宽限期才删除，
//! 保证「更新后旧版本仍被运行中的会话使用」不丢内容。

use harness_contracts::{AppError, AppResult};
use std::path::{Path, PathBuf};
#[cfg(windows)]
use std::process::Command;
use std::time::{Duration, SystemTime};

pub const IN_USE_DIR: &str = ".in_use";
pub const ORPHANED_FILE: &str = ".orphaned_at";
/// 孤儿宽限期：30 天。
pub const ORPHAN_GRACE: Duration = Duration::from_secs(30 * 24 * 3600);

const SWEEP_ERROR: &str = "FILE_PLUGIN_SWEEP";

fn err(msg: impl Into<String>) -> AppError {
    AppError::new(SWEEP_ERROR, msg.into())
}

/// 在版本目录写当前进程占用标记（幂等，覆盖同名标记内容为当前时间）。
pub fn mark_in_use(version_dir: &Path) -> AppResult<()> {
    let dir = version_dir.join(IN_USE_DIR);
    std::fs::create_dir_all(&dir).map_err(|e| err(format!("创建占用目录失败: {e}")))?;
    let now = chrono::Utc::now().to_rfc3339();
    std::fs::write(dir.join(std::process::id().to_string()), format!("{now}\n"))
        .map_err(|e| err(format!("写入占用标记失败: {e}")))?;
    Ok(())
}

/// 进程存活探测；探测失败时保守视为存活。
pub fn pid_alive(pid: u32) -> bool {
    #[cfg(unix)]
    {
        Path::new(&format!("/proc/{pid}")).exists()
    }
    #[cfg(windows)]
    {
        // GUI 宿主进程 spawn 控制台程序（tasklist.exe）时 Windows 会分配新的
        // 控制台窗口，表现为宿主启动清扫插件缓存期间终端窗口反复闪现；与
        // shell/pty/workspace 的 spawn 保持一致显式抑制（同 shell/windows.rs
        // 的 CREATE_NO_WINDOW）。
        let mut command = Command::new("tasklist");
        command.args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"]);
        {
            use std::os::windows::process::CommandExt;
            // CREATE_NO_WINDOW
            command.creation_flags(0x0800_0000);
        }
        match command.output() {
            Ok(out) => String::from_utf8_lossy(&out.stdout).contains(&format!("\"{pid}\"")),
            Err(_) => true,
        }
    }
}

/// 清扫一个插件缓存目录（`cache/<市场>/<插件>/`，其子目录为各版本）。
/// 返回被删除的版本目录路径。
pub fn sweep_plugin_cache(
    plugin_cache_dir: &Path,
    now: SystemTime,
    grace: Duration,
) -> AppResult<Vec<PathBuf>> {
    let mut removed = Vec::new();
    for version in read_dirs(plugin_cache_dir)? {
        let in_use = version.join(IN_USE_DIR);
        let mut has_live = false;
        if in_use.is_dir() {
            let markers =
                std::fs::read_dir(&in_use).map_err(|e| err(format!("读取占用目录失败: {e}")))?;
            for marker in markers {
                let marker = marker.map_err(|e| err(format!("遍历占用目录失败: {e}")))?;
                let pid = marker.file_name().to_string_lossy().parse::<u32>().ok();
                match pid {
                    Some(p) if pid_alive(p) => has_live = true,
                    _ => {
                        let _ = std::fs::remove_file(marker.path());
                    }
                }
            }
        }
        let orphan = version.join(ORPHANED_FILE);
        if has_live {
            if orphan.exists() {
                let _ = std::fs::remove_file(&orphan);
            }
            continue;
        }
        if orphan.exists() {
            let past_grace = std::fs::metadata(&orphan)
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| now.duration_since(t).ok())
                .map(|age| age >= grace)
                .unwrap_or(false);
            if past_grace {
                std::fs::remove_dir_all(&version)
                    .map_err(|e| err(format!("删除孤儿版本 {} 失败: {e}", version.display())))?;
                removed.push(version);
            }
        } else {
            let stamp = chrono::DateTime::<chrono::Utc>::from(now).to_rfc3339();
            std::fs::write(&orphan, format!("{stamp}\n"))
                .map_err(|e| err(format!("写入孤儿标记失败: {e}")))?;
        }
    }
    Ok(removed)
}

/// 清扫整个插件缓存根（`<数据目录>/plugins/cache/`），使用真实时钟与默认宽限期。
pub fn sweep_cache_root(plugins_dir: &Path) -> AppResult<Vec<PathBuf>> {
    let cache_root = plugins_dir.join("cache");
    let mut removed = Vec::new();
    if !cache_root.exists() {
        return Ok(removed);
    }
    for market in read_dirs(&cache_root)? {
        for plugin in read_dirs(&market)? {
            removed.extend(sweep_plugin_cache(
                &plugin,
                SystemTime::now(),
                ORPHAN_GRACE,
            )?);
        }
    }
    Ok(removed)
}

fn read_dirs(dir: &Path) -> AppResult<Vec<PathBuf>> {
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for entry in
        std::fs::read_dir(dir).map_err(|e| err(format!("读取目录 {} 失败: {e}", dir.display())))?
    {
        let entry = entry.map_err(|e| err(format!("遍历目录失败: {e}")))?;
        if entry
            .file_type()
            .map_err(|e| err(format!("读取文件类型失败: {e}")))?
            .is_dir()
        {
            out.push(entry.path());
        }
    }
    out.sort();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn version_dir(root: &Path, name: &str) -> PathBuf {
        let dir = root.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("content.txt"), "x").unwrap();
        dir
    }

    fn in_use_marker(dir: &Path, pid: u32) -> PathBuf {
        let marker_dir = dir.join(IN_USE_DIR);
        std::fs::create_dir_all(&marker_dir).unwrap();
        let marker = marker_dir.join(pid.to_string());
        std::fs::write(&marker, "t").unwrap();
        marker
    }

    fn dead_pid() -> u32 {
        #[cfg(windows)]
        let mut child = std::process::Command::new("cmd")
            .args(["/C", "exit 0"])
            .spawn()
            .expect("spawn");
        #[cfg(not(windows))]
        let mut child = std::process::Command::new("sh")
            .arg("-c")
            .arg("exit 0")
            .spawn()
            .expect("spawn");
        let pid = child.id();
        child.wait().unwrap();
        pid
    }

    fn set_mtime(path: &Path, t: SystemTime) {
        let f = std::fs::File::options().write(true).open(path).unwrap();
        f.set_times(std::fs::FileTimes::new().set_modified(t))
            .unwrap();
    }

    #[test]
    fn pid_alive_matches_reality() {
        assert!(pid_alive(std::process::id()));
        assert!(!pid_alive(dead_pid()));
    }

    #[test]
    fn mark_in_use_writes_pid_marker() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = version_dir(tmp.path(), "1.0.0");
        mark_in_use(&dir).unwrap();
        assert!(
            dir.join(IN_USE_DIR)
                .join(std::process::id().to_string())
                .exists()
        );
        mark_in_use(&dir).unwrap();
        let marker_dir = dir.join(IN_USE_DIR);
        assert_eq!(
            std::fs::read_dir(&marker_dir).unwrap().count(),
            1,
            "幂等不重复"
        );
    }

    #[test]
    fn sweep_skips_versions_with_live_pid() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = version_dir(tmp.path(), "1.0.0");
        in_use_marker(&dir, std::process::id());
        let removed = sweep_plugin_cache(tmp.path(), SystemTime::now(), ORPHAN_GRACE).unwrap();
        assert!(removed.is_empty());
        assert!(dir.exists());
        assert!(!dir.join(ORPHANED_FILE).exists(), "存活占用不应被标孤儿");
    }

    #[test]
    fn sweep_marks_unmarked_version_orphaned_and_keeps_it() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = version_dir(tmp.path(), "1.0.0");
        let removed = sweep_plugin_cache(tmp.path(), SystemTime::now(), ORPHAN_GRACE).unwrap();
        assert!(removed.is_empty());
        assert!(dir.join(ORPHANED_FILE).exists(), "无占用首次清扫打孤儿标记");
        assert!(dir.exists());
        // 二次清扫仍在宽限期内，保留
        let removed = sweep_plugin_cache(tmp.path(), SystemTime::now(), ORPHAN_GRACE).unwrap();
        assert!(removed.is_empty());
        assert!(dir.exists());
    }

    #[test]
    fn sweep_removes_orphans_past_grace() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = version_dir(tmp.path(), "1.0.0");
        let orphan = dir.join(ORPHANED_FILE);
        std::fs::write(&orphan, "old").unwrap();
        let past = SystemTime::now() - ORPHAN_GRACE - Duration::from_secs(3600);
        set_mtime(&orphan, past);
        let removed = sweep_plugin_cache(tmp.path(), SystemTime::now(), ORPHAN_GRACE).unwrap();
        assert_eq!(removed, vec![dir.clone()]);
        assert!(!dir.exists());
    }

    #[test]
    fn sweep_treats_dead_pid_as_unoccupied() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = version_dir(tmp.path(), "1.0.0");
        in_use_marker(&dir, dead_pid());
        let removed = sweep_plugin_cache(tmp.path(), SystemTime::now(), ORPHAN_GRACE).unwrap();
        assert!(removed.is_empty());
        assert!(dir.join(ORPHANED_FILE).exists(), "死进程占用视为无占用");
    }

    #[test]
    fn sweep_cleans_dead_markers_but_keeps_live_ones() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = version_dir(tmp.path(), "1.0.0");
        let dead = in_use_marker(&dir, dead_pid());
        let live = in_use_marker(&dir, std::process::id());
        sweep_plugin_cache(tmp.path(), SystemTime::now(), ORPHAN_GRACE).unwrap();
        assert!(!dead.exists(), "死进程标记应清理");
        assert!(live.exists(), "存活进程标记保留");
        assert!(dir.exists());
        assert!(!dir.join(ORPHANED_FILE).exists());
    }

    #[test]
    fn sweep_cache_root_walks_market_and_plugin_levels() {
        let pd = tempfile::tempdir().unwrap();
        let plugin_a = pd.path().join("cache").join("m1").join("a");
        let old = version_dir(&plugin_a, "0.1.0");
        let orphan = old.join(ORPHANED_FILE);
        std::fs::write(&orphan, "old").unwrap();
        set_mtime(
            &orphan,
            SystemTime::now() - ORPHAN_GRACE - Duration::from_secs(60),
        );
        let plugin_b = pd.path().join("cache").join("m1").join("b");
        let live = version_dir(&plugin_b, "1.0.0");
        in_use_marker(&live, std::process::id());
        let removed = sweep_cache_root(pd.path()).unwrap();
        assert_eq!(removed, vec![old.clone()]);
        assert!(!old.exists());
        assert!(live.exists());
    }

    #[test]
    fn sweep_missing_cache_root_is_noop() {
        let pd = tempfile::tempdir().unwrap();
        let removed = sweep_cache_root(pd.path()).unwrap();
        assert!(removed.is_empty());
    }
}
