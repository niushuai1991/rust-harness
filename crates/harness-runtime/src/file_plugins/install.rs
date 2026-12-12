//! 插件安装与卸载：来源解析 → 暂存 → 版本化缓存 → 写登记。
//!
//! 缓存路径 `cache/<市场>/<插件>/<版本或sha>/`；同 id 同版本重复安装拒绝；
//! 卸载移除登记并删除该插件的缓存目录。

use super::git_util::run_git;
use super::manifest::{MarketplaceEntry, MarketplaceManifest, PluginManifest, PluginSource};
use super::marketplace::{clone_repo, head_sha, read_marketplace_manifest};
use super::registry::{
    InstalledEntry, InstalledRegistry, InstalledScope, MarketplaceRegistration, load_marketplaces,
};
use harness_contracts::{AppError, AppResult};
use std::path::Path;

#[cfg(test)]
use std::path::PathBuf;

pub const INSTALL_ERROR: &str = "FILE_PLUGIN_INSTALL";

fn err(msg: impl Into<String>) -> AppError {
    AppError::new(INSTALL_ERROR, msg.into())
}

fn now_rfc3339() -> String {
    chrono::Utc::now().to_rfc3339()
}

/// 递归复制目录；跳过 `.git`。
pub(crate) fn copy_dir(src: &Path, dst: &Path) -> AppResult<()> {
    std::fs::create_dir_all(dst)
        .map_err(|e| err(format!("创建目录 {} 失败: {e}", dst.display())))?;
    for entry in
        std::fs::read_dir(src).map_err(|e| err(format!("读取目录 {} 失败: {e}", src.display())))?
    {
        let entry = entry.map_err(|e| err(format!("遍历目录失败: {e}")))?;
        let name = entry.file_name();
        if name == ".git" {
            continue;
        }
        let target = dst.join(&name);
        if entry
            .file_type()
            .map_err(|e| err(format!("读取文件类型失败: {e}")))?
            .is_dir()
        {
            copy_dir(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), &target)
                .map_err(|e| err(format!("复制 {} 失败: {e}", entry.path().display())))?;
        }
    }
    Ok(())
}

/// 安装 `插件名@市场名`，返回登记条目。
pub fn install_plugin(plugins_dir: &Path, spec: &str) -> AppResult<InstalledEntry> {
    let (plugin_name, market) = spec
        .split_once('@')
        .ok_or_else(|| err("插件标识必须是 插件名@市场名"))?;
    let known = load_marketplaces(plugins_dir)?;
    let reg = known
        .get(market)
        .ok_or_else(|| err(format!("未登记市场 {market}")))?;
    let manifest = read_marketplace_manifest(&reg.install_location)?;
    let entry = manifest
        .plugins
        .iter()
        .find(|e| e.name == plugin_name)
        .ok_or_else(|| err(format!("市场 {market} 中未找到插件 {plugin_name}")))?;
    let staging = plugins_dir.join(format!(".staging-{}", uuid::Uuid::new_v4()));
    let result = stage_and_install(plugins_dir, market, reg, &manifest, entry, &staging);
    let _ = std::fs::remove_dir_all(&staging);
    result
}

fn stage_and_install(
    plugins_dir: &Path,
    market: &str,
    reg: &MarketplaceRegistration,
    manifest: &MarketplaceManifest,
    entry: &MarketplaceEntry,
    staging: &Path,
) -> AppResult<InstalledEntry> {
    let mut pinned_sha: Option<String> = None;
    match &entry.source {
        PluginSource::Relative(p) => {
            let base = manifest
                .metadata
                .as_ref()
                .and_then(|m| m.plugin_root.clone())
                .unwrap_or_default();
            let from = reg.install_location.join(base).join(p);
            copy_dir(&from, staging)?;
            pinned_sha = head_sha(&reg.install_location);
        }
        PluginSource::Git(g) => {
            let checkout = g.sha.as_deref().or(g.r#ref.as_deref());
            clone_repo(&g.url, staging, checkout)?;
            pinned_sha = g
                .sha
                .clone()
                .or_else(|| run_git(&["rev-parse", "HEAD"], Some(staging)).ok());
        }
        PluginSource::Local(l) => {
            copy_dir(Path::new(&l.path), staging)?;
        }
    }
    let manifest_path = staging.join(".plugin").join("plugin.json");
    let plugin_manifest = if manifest_path.exists() {
        let text = std::fs::read_to_string(&manifest_path)
            .map_err(|e| err(format!("读取插件清单失败: {e}")))?;
        Some(PluginManifest::parse(&text)?)
    } else if entry.strict {
        return Err(err(format!(
            "插件 {} 缺少 .plugin/plugin.json（strict 条目）",
            entry.name
        )));
    } else {
        None
    };
    let name = plugin_manifest
        .as_ref()
        .and_then(|m| m.name.clone())
        .unwrap_or_else(|| entry.name.clone());
    let version = plugin_manifest
        .as_ref()
        .and_then(|m| m.version.clone())
        .or(pinned_sha.clone())
        .unwrap_or_else(|| "0".to_string());
    let cache_dir = plugins_dir
        .join("cache")
        .join(market)
        .join(&name)
        .join(&version);
    if cache_dir.exists() {
        return Err(err(format!("插件 {name}@{market} 版本 {version} 已安装")));
    }
    copy_dir(staging, &cache_dir)?;
    let rel = cache_dir
        .strip_prefix(plugins_dir)
        .unwrap_or(&cache_dir)
        .to_path_buf();
    let out = InstalledEntry {
        scope: InstalledScope::User,
        install_path: rel,
        version,
        installed_at: now_rfc3339(),
        last_updated: now_rfc3339(),
        git_commit_sha: pinned_sha,
    };
    let mut registry = InstalledRegistry::load(plugins_dir)?.0;
    registry.record(format!("{name}@{market}"), out.clone());
    registry.save(plugins_dir)?;
    Ok(out)
}

/// 卸载 `插件名@市场名`：移除全部 scope 的登记条目并删除缓存目录。
pub fn uninstall_plugin(plugins_dir: &Path, spec: &str) -> AppResult<()> {
    let mut registry = InstalledRegistry::load(plugins_dir)?.0;
    let entries = registry
        .plugins
        .remove(spec)
        .ok_or_else(|| err(format!("未安装插件 {spec}")))?;
    registry.save(plugins_dir)?;
    for entry in &entries {
        if let Some(plugin_root) = entry.install_path.parent() {
            let abs = plugins_dir.join(plugin_root);
            if abs.starts_with(plugins_dir.join("cache")) {
                let _ = std::fs::remove_dir_all(abs);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::file_plugins::marketplace::add_marketplace;
    use crate::file_plugins::registry::{InstalledRegistry, MarketplaceSource};
    use crate::file_plugins::test_fixtures::{
        TempRoot, commit_all, path_as_url, write_marketplace_tree, write_plugin_tree,
    };

    fn setup_git_market() -> (TempRoot, String) {
        let pd = TempRoot::new();
        let repo = TempRoot::new();
        write_marketplace_tree(repo.path());
        let sha = commit_all(repo.path(), "init");
        add_marketplace(
            pd.path(),
            MarketplaceSource::Git {
                url: path_as_url(repo.path()),
            },
        )
        .unwrap();
        (pd, sha)
    }

    #[test]
    fn install_relative_source_records_entry_and_cache() {
        let (pd, sha) = setup_git_market();
        let entry = install_plugin(pd.path(), "local-one@demo-market").unwrap();
        assert_eq!(entry.version, "1.0.0");
        assert_eq!(entry.scope, InstalledScope::User);
        assert_eq!(
            entry.install_path,
            PathBuf::from("cache")
                .join("demo-market")
                .join("local-one")
                .join("1.0.0")
        );
        assert_eq!(entry.git_commit_sha.as_deref(), Some(sha.as_str()));
        let cache = pd
            .path()
            .join("cache")
            .join("demo-market")
            .join("local-one")
            .join("1.0.0");
        assert!(cache.join(".plugin").join("plugin.json").exists());
        assert!(cache.join("skills").join("alpha").join("SKILL.md").exists());
        assert!(!cache.join(".git").exists(), "缓存不应包含 .git");
        let (reg, _) = InstalledRegistry::load(pd.path()).unwrap();
        assert_eq!(reg.plugins["local-one@demo-market"].len(), 1);
    }

    #[test]
    fn install_twice_same_version_is_rejected() {
        let (pd, _) = setup_git_market();
        install_plugin(pd.path(), "local-one@demo-market").unwrap();
        let e = install_plugin(pd.path(), "local-one@demo-market").unwrap_err();
        assert!(e.message.contains("已安装"));
    }

    #[test]
    fn install_unknown_marketplace_or_plugin_is_rejected() {
        let (pd, _) = setup_git_market();
        let e = install_plugin(pd.path(), "x@no-market").unwrap_err();
        assert!(e.message.contains("未登记市场"));
        let e2 = install_plugin(pd.path(), "zzz@demo-market").unwrap_err();
        assert!(e2.message.contains("未找到"));
        let e3 = install_plugin(pd.path(), "bad-spec").unwrap_err();
        assert!(e3.message.contains("插件名@市场名"));
    }

    #[test]
    fn install_local_source_entry() {
        let pd = TempRoot::new();
        let plugin_root = TempRoot::new();
        write_plugin_tree(plugin_root.path(), "ext-one", "2.0.0", true);
        let ext_dir = plugin_root.path().join("ext-one");
        let market = TempRoot::new();
        std::fs::create_dir_all(market.path().join(".plugin")).unwrap();
        std::fs::write(
            market.path().join(".plugin").join("marketplace.json"),
            format!(
                r#"{{"name":"demo-market","plugins":[{{"name":"ext-one","source":{{"source":"local","path":"{}"}}}}]}}"#,
                path_as_url(&ext_dir)
            ),
        )
        .unwrap();
        add_marketplace(
            pd.path(),
            MarketplaceSource::Local {
                path: market.path().to_path_buf(),
            },
        )
        .unwrap();
        let entry = install_plugin(pd.path(), "ext-one@demo-market").unwrap();
        assert_eq!(entry.version, "2.0.0");
        assert_eq!(entry.git_commit_sha, None);
        assert!(
            pd.path()
                .join("cache")
                .join("demo-market")
                .join("ext-one")
                .join("2.0.0")
                .exists()
        );
    }

    #[test]
    fn strict_entry_requires_plugin_manifest() {
        let pd = TempRoot::new();
        let market = TempRoot::new();
        std::fs::create_dir_all(market.path().join(".plugin")).unwrap();
        std::fs::create_dir_all(market.path().join("plugins").join("bare-one")).unwrap();
        std::fs::write(
            market.path().join(".plugin").join("marketplace.json"),
            r#"{"name":"demo-market","plugins":[{"name":"bare-one","source":"./plugins/bare-one","strict":true}]}"#,
        )
        .unwrap();
        add_marketplace(
            pd.path(),
            MarketplaceSource::Local {
                path: market.path().to_path_buf(),
            },
        )
        .unwrap();
        let e = install_plugin(pd.path(), "bare-one@demo-market").unwrap_err();
        assert!(e.message.contains("plugin.json"));
    }

    #[test]
    fn non_strict_missing_manifest_falls_back_to_entry() {
        let (pd, sha) = setup_git_market();
        // 往市场克隆里塞一个无清单插件目录并补充市场条目
        let clone = pd.path().join("marketplaces").join("demo-market");
        write_plugin_tree(&clone.join("plugins"), "bare-one", "0", false);
        let mp = clone.join(".plugin").join("marketplace.json");
        std::fs::write(&mp, r#"{"name":"demo-market","plugins":[{"name":"local-one","source":"./plugins/local-one"},{"name":"bare-one","source":"./plugins/bare-one"}]}"#).unwrap();
        let entry = install_plugin(pd.path(), "bare-one@demo-market").unwrap();
        assert_eq!(entry.version, sha, "无清单时版本目录取市场 HEAD sha");
        assert_eq!(
            entry.install_path,
            PathBuf::from("cache")
                .join("demo-market")
                .join("bare-one")
                .join(&sha)
        );
        assert!(
            pd.path()
                .join("cache")
                .join("demo-market")
                .join("bare-one")
                .join(&sha)
                .join("skills")
                .join("alpha")
                .join("SKILL.md")
                .exists()
        );
    }

    #[test]
    fn uninstall_removes_registry_and_cache() {
        let (pd, _) = setup_git_market();
        let entry = install_plugin(pd.path(), "local-one@demo-market").unwrap();
        uninstall_plugin(pd.path(), "local-one@demo-market").unwrap();
        let (reg, _) = InstalledRegistry::load(pd.path()).unwrap();
        assert!(!reg.plugins.contains_key("local-one@demo-market"));
        assert!(!pd.path().join(&entry.install_path).exists());
        let e = uninstall_plugin(pd.path(), "local-one@demo-market").unwrap_err();
        assert!(e.message.contains("未安装"));
    }
}
