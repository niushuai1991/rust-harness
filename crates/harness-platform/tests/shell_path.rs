//! 插件 bin 目录的沙箱执行链路：`ensure_world_read_execute` 授权 + `run_in`
//! extra PATH 追加后，沙箱受限令牌能解析并执行插件 bin 下的可执行文件。

#![cfg(windows)]

use harness_platform::{ShellService, ensure_world_read_execute};
use tokio_util::sync::CancellationToken;

fn workspace() -> (tempfile::TempDir, std::path::PathBuf) {
    let temp = tempfile::tempdir().unwrap();
    let work = temp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    (temp, work)
}

#[tokio::test]
async fn sandboxed_shell_resolves_plugin_tool_from_extra_path() {
    let (temp, work) = workspace();
    // bin 目录与执行根互不相邻，模拟插件 bin 位于数据目录、执行根在别处的形态；
    // 祖先目录未授予 World，遍历依赖受限令牌保留的旁路遍历特权。
    let bin = temp.path().join("plugin-cache").join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(
        bin.join("plugintool.cmd"),
        "@echo off\r\necho PLUGIN_TOOL_OK\r\n",
    )
    .unwrap();
    ensure_world_read_execute(&bin).unwrap();

    let out = ShellService::run_in(
        &work,
        &uuid::Uuid::new_v4().to_string(),
        "plugintool",
        CancellationToken::new(),
        true,
        &[bin],
    )
    .await
    .unwrap();
    assert_eq!(out.exit_code, 0, "stderr: {}", out.stderr);
    assert!(out.stdout.contains("PLUGIN_TOOL_OK"), "{}", out.stdout);
}

#[tokio::test]
async fn sandboxed_shell_without_extra_path_cannot_resolve_plugin_tool() {
    let (temp, work) = workspace();
    let bin = temp.path().join("plugin-cache").join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(
        bin.join("plugintool.cmd"),
        "@echo off\r\necho PLUGIN_TOOL_OK\r\n",
    )
    .unwrap();
    ensure_world_read_execute(&bin).unwrap();

    let out = ShellService::run_in(
        &work,
        &uuid::Uuid::new_v4().to_string(),
        "plugintool",
        CancellationToken::new(),
        true,
        &[],
    )
    .await
    .unwrap();
    assert_ne!(out.exit_code, 0, "无 extra PATH 时不得解析插件工具");
}
