//! git 命令行封装（市场克隆与提交锁定）。

use harness_contracts::{AppError, AppResult};
use std::path::Path;
use std::process::Command;

pub const GIT_ERROR: &str = "FILE_PLUGIN_GIT";

/// 运行 git 子命令，成功返回 trim 后的 stdout，失败携带 stderr。
pub fn run_git(args: &[&str], cwd: Option<&Path>) -> AppResult<String> {
    let mut cmd = Command::new("git");
    cmd.args(args);
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    // GUI 宿主进程 spawn 控制台程序（git.exe）时 Windows 会分配新的控制台
    // 窗口，表现为插件市场克隆、安装锁定提交期间终端窗口反复闪现；与
    // shell/pty/workspace 的 spawn 保持一致显式抑制（同 shell/windows.rs 的
    // CREATE_NO_WINDOW）。
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW
        cmd.creation_flags(0x0800_0000);
    }
    let out = cmd
        .output()
        .map_err(|e| AppError::new(GIT_ERROR, format!("git 启动失败: {e}")))?;
    if !out.status.success() {
        return Err(AppError::new(
            GIT_ERROR,
            format!(
                "git {} 失败: {}",
                args.join(" "),
                String::from_utf8_lossy(&out.stderr).trim()
            ),
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_git_version_works() {
        let out = run_git(&["--version"], None).unwrap();
        assert!(out.contains("git version"));
    }

    #[test]
    fn run_git_failure_carries_stderr() {
        let tmp = tempfile::tempdir().unwrap();
        let e = run_git(&["rev-parse", "HEAD"], Some(tmp.path())).unwrap_err();
        assert!(e.message.contains("失败"));
    }
}
