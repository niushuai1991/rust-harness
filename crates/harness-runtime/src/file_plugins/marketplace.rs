//! 市场管理：添加（克隆/登记）、更新、移除。
//!
//! git 来源克隆到 `<数据目录>/plugins/marketplaces/<市场名>/`；本地来源只登记
//! 不复制。同名市场已存在时拒绝，走 update 更新。

use super::git_util::run_git;
use super::manifest::MarketplaceManifest;
use super::registry::{
    InstalledRegistry, MarketplaceRegistration, MarketplaceSource, load_marketplaces,
    save_marketplaces,
};
use harness_contracts::{AppError, AppResult};
use std::path::{Path, PathBuf};

pub const MARKETPLACE_ERROR: &str = "FILE_PLUGIN_MARKETPLACE";

fn err(msg: impl Into<String>) -> AppError {
    AppError::new(MARKETPLACE_ERROR, msg.into())
}

fn now_rfc3339() -> String {
    chrono::Utc::now().to_rfc3339()
}

pub(crate) fn marketplaces_dir(plugins_dir: &Path) -> PathBuf {
    plugins_dir.join("marketplaces")
}

pub(crate) fn marketplace_manifest_path(dir: &Path) -> PathBuf {
    dir.join(".plugin").join("marketplace.json")
}

pub(crate) fn read_marketplace_manifest(dir: &Path) -> AppResult<MarketplaceManifest> {
    let path = marketplace_manifest_path(dir);
    let text = std::fs::read_to_string(&path)
        .map_err(|_| err(format!("市场目录缺少清单: {}", path.display())))?;
    MarketplaceManifest::parse(&text)
}

fn staging_dir(plugins_dir: &Path) -> PathBuf {
    marketplaces_dir(plugins_dir).join(format!(".staging-{}", uuid::Uuid::new_v4()))
}

fn git_url(source: &MarketplaceSource) -> Option<String> {
    match source {
        MarketplaceSource::Git { url } => Some(url.clone()),
        MarketplaceSource::Github { repo } => Some(format!("https://github.com/{repo}.git")),
        MarketplaceSource::Local { .. } => None,
    }
}

/// 克隆仓库到 target；`checkout` 非 None 时不做浅克隆以便检出任意提交。
pub(crate) fn clone_repo(url: &str, target: &Path, checkout: Option<&str>) -> AppResult<()> {
    if checkout.is_some() {
        run_git(&["clone", url, &target.to_string_lossy()], None)?;
        run_git(&["checkout", checkout.unwrap()], Some(target))?;
    } else {
        run_git(
            &["clone", "--depth", "1", url, &target.to_string_lossy()],
            None,
        )?;
    }
    Ok(())
}

/// 市场克隆目录的 HEAD sha；本地目录返回 None。
pub(crate) fn head_sha(dir: &Path) -> Option<String> {
    if dir.join(".git").exists() {
        run_git(&["rev-parse", "HEAD"], Some(dir)).ok()
    } else {
        None
    }
}

/// 添加市场并登记。返回登记条目（含解析出的市场名）。
pub fn add_marketplace(
    plugins_dir: &Path,
    source: MarketplaceSource,
) -> AppResult<MarketplaceRegistration> {
    let known = load_marketplaces(plugins_dir)?;
    let md = marketplaces_dir(plugins_dir);
    std::fs::create_dir_all(&md).map_err(|e| err(format!("创建市场目录失败: {e}")))?;
    let (name, staged): (String, Option<PathBuf>) = match &source {
        MarketplaceSource::Local { path } => {
            let manifest = read_marketplace_manifest(path)?;
            (manifest.name.unwrap_or_default(), None)
        }
        _ => {
            let url = git_url(&source).ok_or_else(|| err("无法解析 git 地址"))?;
            let staging = staging_dir(plugins_dir);
            if let Err(e) =
                clone_repo(&url, &staging, None).and_then(|_| read_marketplace_manifest(&staging))
            {
                let _ = std::fs::remove_dir_all(&staging);
                return Err(e);
            }
            let name = read_marketplace_manifest(&staging)?
                .name
                .unwrap_or_default();
            (name, Some(staging))
        }
    };
    if known.contains_key(&name) {
        if let Some(s) = &staged {
            let _ = std::fs::remove_dir_all(s);
        }
        return Err(err(format!(
            "市场 {name} 已存在，更新请使用 marketplace update"
        )));
    }
    let install_location = match staged {
        Some(s) => {
            let target = md.join(&name);
            std::fs::rename(&s, &target).map_err(|e| err(format!("市场目录就位失败: {e}")))?;
            target
        }
        None => match &source {
            MarketplaceSource::Local { path } => path.clone(),
            _ => unreachable!("git 来源必有 staging"),
        },
    };
    let reg = MarketplaceRegistration {
        source,
        install_location,
        last_updated: now_rfc3339(),
    };
    let mut known = known;
    known.insert(name.clone(), reg.clone());
    save_marketplaces(plugins_dir, &known)?;
    Ok(reg)
}

/// 更新市场；`name` 为 None 时更新全部 git 来源市场。返回实际更新的市场名。
pub fn update_marketplace(plugins_dir: &Path, name: Option<&str>) -> AppResult<Vec<String>> {
    let mut known = load_marketplaces(plugins_dir)?;
    let targets: Vec<String> = match name {
        Some(n) => {
            if !known.contains_key(n) {
                return Err(err(format!("未登记市场 {n}")));
            }
            vec![n.to_string()]
        }
        None => known.keys().cloned().collect(),
    };
    let mut updated = Vec::new();
    for target in targets {
        let reg = known
            .get(&target)
            .cloned()
            .ok_or_else(|| err(format!("未登记市场 {target}")))?;
        let reg = match &reg.source {
            MarketplaceSource::Local { path } => {
                read_marketplace_manifest(path)?;
                MarketplaceRegistration {
                    last_updated: now_rfc3339(),
                    ..reg
                }
            }
            _ => {
                let url = git_url(&reg.source)
                    .ok_or_else(|| err(format!("市场 {target} 来源无法解析 git 地址")))?;
                let staging = staging_dir(plugins_dir);
                if let Err(e) = clone_repo(&url, &staging, None)
                    .and_then(|_| read_marketplace_manifest(&staging))
                {
                    let _ = std::fs::remove_dir_all(&staging);
                    return Err(e);
                }
                let new_name = read_marketplace_manifest(&staging)?
                    .name
                    .unwrap_or_default();
                if new_name != target {
                    let _ = std::fs::remove_dir_all(&staging);
                    return Err(err(format!(
                        "市场 {target} 清单 name 变更为 {new_name}，请先移除后重新添加"
                    )));
                }
                let old_backup =
                    marketplaces_dir(plugins_dir).join(format!(".old-{}", uuid::Uuid::new_v4()));
                std::fs::rename(&reg.install_location, &old_backup)
                    .map_err(|e| err(format!("旧市场目录改名失败: {e}")))?;
                if let Err(e) = std::fs::rename(&staging, &reg.install_location) {
                    let _ = std::fs::rename(&old_backup, &reg.install_location);
                    return Err(err(format!("新市场目录就位失败: {e}")));
                }
                let _ = std::fs::remove_dir_all(&old_backup);
                MarketplaceRegistration {
                    last_updated: now_rfc3339(),
                    ..reg
                }
            }
        };
        known.insert(target.clone(), reg);
        updated.push(target);
    }
    save_marketplaces(plugins_dir, &known)?;
    Ok(updated)
}

/// 移除市场：git 来源删除克隆目录；市场下仍有已安装插件时拒绝。
pub fn remove_marketplace(plugins_dir: &Path, name: &str) -> AppResult<()> {
    let mut known = load_marketplaces(plugins_dir)?;
    let reg = known
        .get(name)
        .cloned()
        .ok_or_else(|| err(format!("未登记市场 {name}")))?;
    let installed = InstalledRegistry::load(plugins_dir)?.0;
    let suffix = format!("@{name}");
    if installed.plugins.keys().any(|k| k.ends_with(&suffix)) {
        return Err(err(format!("市场 {name} 下仍有已安装插件，请先卸载")));
    }
    known.remove(name);
    if git_url(&reg.source).is_some() {
        let _ = std::fs::remove_dir_all(&reg.install_location);
    }
    save_marketplaces(plugins_dir, &known)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::file_plugins::registry::{MarketplaceSource, load_marketplaces};
    use crate::file_plugins::test_fixtures::{
        TempRoot, commit_all, path_as_url, write_marketplace_tree,
    };

    #[test]
    fn add_local_marketplace_registers_without_copying() {
        let pd = TempRoot::new();
        let market = TempRoot::new();
        write_marketplace_tree(market.path());
        let reg = add_marketplace(
            pd.path(),
            MarketplaceSource::Local {
                path: market.path().to_path_buf(),
            },
        )
        .unwrap();
        assert_eq!(reg.install_location, market.path());
        assert_eq!(
            reg.source,
            MarketplaceSource::Local {
                path: market.path().to_path_buf()
            }
        );
        let known = load_marketplaces(pd.path()).unwrap();
        assert!(known.contains_key("demo-market"));
    }

    #[test]
    fn add_git_marketplace_clones_and_uses_manifest_name() {
        let pd = TempRoot::new();
        let repo = TempRoot::new();
        write_marketplace_tree(repo.path());
        let sha = commit_all(repo.path(), "init");
        let reg = add_marketplace(
            pd.path(),
            MarketplaceSource::Git {
                url: path_as_url(repo.path()),
            },
        )
        .unwrap();
        assert_eq!(
            reg.install_location,
            pd.path().join("marketplaces").join("demo-market")
        );
        assert!(
            reg.install_location
                .join(".plugin")
                .join("marketplace.json")
                .exists()
        );
        assert_eq!(
            head_sha(&reg.install_location).as_deref(),
            Some(sha.as_str())
        );
    }

    #[test]
    fn add_duplicate_marketplace_is_rejected() {
        let pd = TempRoot::new();
        let market = TempRoot::new();
        write_marketplace_tree(market.path());
        let source = MarketplaceSource::Local {
            path: market.path().to_path_buf(),
        };
        add_marketplace(pd.path(), source.clone()).unwrap();
        let e = add_marketplace(pd.path(), source).unwrap_err();
        assert!(e.message.contains("已存在"));
    }

    #[test]
    fn add_marketplace_requires_manifest() {
        let pd = TempRoot::new();
        let bare = TempRoot::new();
        let e = add_marketplace(
            pd.path(),
            MarketplaceSource::Local {
                path: bare.path().to_path_buf(),
            },
        )
        .unwrap_err();
        assert!(e.message.contains("清单"));
    }

    #[test]
    fn update_git_marketplace_picks_up_new_commit() {
        let pd = TempRoot::new();
        let repo = TempRoot::new();
        write_marketplace_tree(repo.path());
        commit_all(repo.path(), "init");
        add_marketplace(
            pd.path(),
            MarketplaceSource::Git {
                url: path_as_url(repo.path()),
            },
        )
        .unwrap();
        // 升级插件版本并提交
        let manifest = repo
            .path()
            .join("plugins")
            .join("local-one")
            .join(".plugin")
            .join("plugin.json");
        std::fs::write(
            &manifest,
            r#"{"name":"local-one","description":"演示插件","version":"1.1.0"}"#,
        )
        .unwrap();
        commit_all(repo.path(), "bump");
        let updated = update_marketplace(pd.path(), Some("demo-market")).unwrap();
        assert_eq!(updated, vec!["demo-market".to_string()]);
        let clone = pd.path().join("marketplaces").join("demo-market");
        let text = std::fs::read_to_string(
            clone
                .join("plugins")
                .join("local-one")
                .join(".plugin")
                .join("plugin.json"),
        )
        .unwrap();
        assert!(text.contains("1.1.0"));
    }

    #[test]
    fn update_unknown_marketplace_is_rejected() {
        let pd = TempRoot::new();
        let e = update_marketplace(pd.path(), Some("nope")).unwrap_err();
        assert!(e.message.contains("未登记市场"));
    }

    #[test]
    fn update_local_marketplace_revalidates_manifest() {
        let pd = TempRoot::new();
        let market = TempRoot::new();
        write_marketplace_tree(market.path());
        add_marketplace(
            pd.path(),
            MarketplaceSource::Local {
                path: market.path().to_path_buf(),
            },
        )
        .unwrap();
        let updated = update_marketplace(pd.path(), Some("demo-market")).unwrap();
        assert_eq!(updated, vec!["demo-market".to_string()]);
    }

    #[test]
    fn remove_git_marketplace_deletes_clone_and_registration() {
        let pd = TempRoot::new();
        let repo = TempRoot::new();
        write_marketplace_tree(repo.path());
        commit_all(repo.path(), "init");
        let reg = add_marketplace(
            pd.path(),
            MarketplaceSource::Git {
                url: path_as_url(repo.path()),
            },
        )
        .unwrap();
        remove_marketplace(pd.path(), "demo-market").unwrap();
        assert!(!reg.install_location.exists());
        assert!(load_marketplaces(pd.path()).unwrap().is_empty());
    }

    #[test]
    fn remove_local_marketplace_keeps_source_dir() {
        let pd = TempRoot::new();
        let market = TempRoot::new();
        write_marketplace_tree(market.path());
        add_marketplace(
            pd.path(),
            MarketplaceSource::Local {
                path: market.path().to_path_buf(),
            },
        )
        .unwrap();
        remove_marketplace(pd.path(), "demo-market").unwrap();
        assert!(market.path().exists());
        assert!(load_marketplaces(pd.path()).unwrap().is_empty());
    }

    #[test]
    fn remove_marketplace_with_installed_plugins_is_rejected() {
        let pd = TempRoot::new();
        let repo = TempRoot::new();
        write_marketplace_tree(repo.path());
        commit_all(repo.path(), "init");
        add_marketplace(
            pd.path(),
            MarketplaceSource::Git {
                url: path_as_url(repo.path()),
            },
        )
        .unwrap();
        super::super::install::install_plugin(pd.path(), "local-one@demo-market").unwrap();
        let e = remove_marketplace(pd.path(), "demo-market").unwrap_err();
        assert!(e.message.contains("已安装"));
        assert!(
            load_marketplaces(pd.path())
                .unwrap()
                .contains_key("demo-market")
        );
    }
}
