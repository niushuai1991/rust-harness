//! 测试夹具：构建插件目录、市场目录与本地 git 仓库。
//!
//! 仅在测试编译下使用；仓库提交使用内联身份避免依赖全局 git 配置。

use super::git_util::run_git;
use std::path::{Path, PathBuf};

/// 在 root 下写一个插件目录（可选带 `.plugin/plugin.json`），含一个技能。
pub fn write_plugin_tree(root: &Path, name: &str, version: &str, with_manifest: bool) {
    let plugin_dir = root.join(name);
    std::fs::create_dir_all(plugin_dir.join("skills").join("alpha")).unwrap();
    if with_manifest {
        std::fs::create_dir_all(plugin_dir.join(".plugin")).unwrap();
        std::fs::write(
            plugin_dir.join(".plugin").join("plugin.json"),
            format!(r#"{{"name":"{name}","description":"演示插件","version":"{version}"}}"#),
        )
        .unwrap();
    }
    std::fs::write(
        plugin_dir.join("skills").join("alpha").join("SKILL.md"),
        "---\nname: alpha\ndescription: 示例技能\n---\n正文\n",
    )
    .unwrap();
}

/// 在 root 下写一个市场目录：`.plugin/marketplace.json` + 相对路径插件 local-one。
pub fn write_marketplace_tree(root: &Path) {
    std::fs::create_dir_all(root.join(".plugin")).unwrap();
    std::fs::write(
        root.join(".plugin").join("marketplace.json"),
        r#"{
            "name": "demo-market",
            "owner": {"name": "测试"},
            "plugins": [
                {"name": "local-one", "description": "相对路径插件", "source": "./plugins/local-one"}
            ]
        }"#,
    )
    .unwrap();
    write_plugin_tree(&root.join("plugins"), "local-one", "1.0.0", true);
}

/// 把目录变成 git 仓库并全部提交，返回 HEAD sha。
pub fn commit_all(repo: &Path, message: &str) -> String {
    run_git(&["init", "-b", "main"], Some(repo)).unwrap();
    run_git(&["add", "."], Some(repo)).unwrap();
    run_git(
        &[
            "-c",
            "user.email=t@example.com",
            "-c",
            "user.name=t",
            "commit",
            "-m",
            message,
        ],
        Some(repo),
    )
    .unwrap();
    run_git(&["rev-parse", "HEAD"], Some(repo)).unwrap()
}

/// 本地路径转成可直接 clone 的 URL 形式（正斜杠）。
pub fn path_as_url(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// 便捷持有 tempdir。
pub struct TempRoot(pub PathBuf);

impl TempRoot {
    pub fn new() -> Self {
        Self(tempfile::tempdir().unwrap().keep())
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}
