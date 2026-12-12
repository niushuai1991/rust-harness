//! 市场管理：添加（克隆/登记）、更新、移除。
//!
//! git 来源克隆到 `<数据目录>/plugins/marketplaces/<市场名>/`；本地来源只登记
//! 不复制。同名市场已存在时拒绝，走 update 更新。

use super::git_util::run_git;
use super::manifest::{MarketplaceManifest, PluginSource};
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
    if let Some(commit) = checkout {
        run_git(&["clone", url, &target.to_string_lossy()], None)?;
        run_git(&["checkout", commit], Some(target))?;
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

/// 解析市场来源描述：存在的本地目录 → Local；git 地址形态 → Git；
/// `owner/repo`（不含冒号的路径对）→ Github。无法识别时报错。
/// CLI `marketplace add` 与桌面添加市场共用。
pub fn parse_market_source(source: &str) -> AppResult<MarketplaceSource> {
    let path = std::path::Path::new(source);
    if path.is_dir() {
        return Ok(MarketplaceSource::Local {
            path: path.to_path_buf(),
        });
    }
    if source.ends_with(".git")
        || source.starts_with("http://")
        || source.starts_with("https://")
        || source.starts_with("git@")
    {
        return Ok(MarketplaceSource::Git {
            url: source.to_string(),
        });
    }
    if !source.contains(':') && source.split('/').count() == 2 {
        return Ok(MarketplaceSource::Github {
            repo: source.to_string(),
        });
    }
    Err(err(
        "无法识别的市场来源：应为本地目录、git 地址或 owner/repo",
    ))
}

/// 市场条目视图（桌面与 CLI 浏览市场用）。
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MarketplaceEntryInfo {
    pub name: String,
    pub description: Option<String>,
    /// 人读来源标签：`market:<路径>` / `git:<url>[@sha]` / `local:<路径>`。
    pub source_label: String,
    /// true 时安装要求插件带 `.plugin/plugin.json`。
    pub strict: bool,
    /// 该插件（`<名>@<市场>`）是否已在安装登记中。
    pub installed: bool,
    /// 已安装时的版本（取首个登记条目）。
    pub installed_version: Option<String>,
}

/// 浏览某市场的插件条目：解析市场清单并对照安装登记标记安装状态。
pub fn marketplace_entries(
    plugins_dir: &Path,
    market: &str,
) -> AppResult<Vec<MarketplaceEntryInfo>> {
    let known = load_marketplaces(plugins_dir)?;
    let reg = known
        .get(market)
        .ok_or_else(|| err(format!("未登记市场 {market}")))?;
    let manifest = read_marketplace_manifest(&reg.install_location)?;
    let installed = InstalledRegistry::load(plugins_dir)?.0;
    let base = manifest
        .metadata
        .as_ref()
        .and_then(|m| m.plugin_root.clone())
        .unwrap_or_default();
    Ok(manifest
        .plugins
        .iter()
        .map(|entry| {
            let source_label = match &entry.source {
                PluginSource::Relative(p) => {
                    if base.is_empty() {
                        format!("market:{p}")
                    } else {
                        format!(
                            "market:{}/{}",
                            base.trim_end_matches('/'),
                            p.trim_start_matches('/')
                        )
                    }
                }
                PluginSource::Git(g) => match &g.sha {
                    Some(sha) => format!("git:{}@{sha}", g.url),
                    None => format!("git:{}", g.url),
                },
                PluginSource::Local(l) => format!("local:{}", l.path),
            };
            let installed_version = installed
                .plugins
                .get(&format!("{}@{market}", entry.name))
                .and_then(|entries| entries.first())
                .map(|e| e.version.clone());
            MarketplaceEntryInfo {
                name: entry.name.clone(),
                description: entry.description.clone(),
                source_label,
                strict: entry.strict,
                installed: installed_version.is_some(),
                installed_version,
            }
        })
        .collect())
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

    #[test]
    fn marketplace_entries_lists_labels_and_installed_state() {
        let pd = TempRoot::new();
        let repo = TempRoot::new();
        write_marketplace_tree(repo.path());
        commit_all(repo.path(), "init");
        add_marketplace(
            pd.path(),
            MarketplaceSource::Local {
                path: repo.path().to_path_buf(),
            },
        )
        .unwrap();
        // pluginRoot 与 relative 路径拼接成完整来源标签
        let rooted = TempRoot::new();
        std::fs::create_dir_all(rooted.path().join(".plugin")).unwrap();
        std::fs::write(
            rooted.path().join(".plugin").join("marketplace.json"),
            r#"{"name":"rooted-market","metadata":{"pluginRoot":"./pkg"},"plugins":[{"name":"inner","source":"inner-plugin"}]}"#,
        )
        .unwrap();
        add_marketplace(
            pd.path(),
            MarketplaceSource::Local {
                path: rooted.path().to_path_buf(),
            },
        )
        .unwrap();

        let entries = marketplace_entries(pd.path(), "demo-market").unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "local-one");
        assert_eq!(entries[0].description.as_deref(), Some("相对路径插件"));
        assert_eq!(entries[0].source_label, "market:./plugins/local-one");
        assert!(!entries[0].installed);
        assert_eq!(entries[0].installed_version, None);
        assert!(!entries[0].strict, "非 strict 条目缺省");

        let rooted_entries = marketplace_entries(pd.path(), "rooted-market").unwrap();
        assert_eq!(rooted_entries.len(), 1);
        assert_eq!(rooted_entries[0].source_label, "market:./pkg/inner-plugin");

        // 安装后条目标记已安装与版本
        super::super::install::install_plugin(pd.path(), "local-one@demo-market").unwrap();
        let entries = marketplace_entries(pd.path(), "demo-market").unwrap();
        assert!(entries[0].installed);
        assert_eq!(entries[0].installed_version.as_deref(), Some("1.0.0"));

        let e = marketplace_entries(pd.path(), "nope").unwrap_err();
        assert!(e.message.contains("未登记市场"));
    }

    #[test]
    fn marketplace_entries_label_git_and_local_sources() {
        let pd = TempRoot::new();
        let market = TempRoot::new();
        std::fs::create_dir_all(market.path().join(".plugin")).unwrap();
        std::fs::write(
            market.path().join(".plugin").join("marketplace.json"),
            r#"{"name":"mixed-market","plugins":[
                {"name":"git-one","source":{"source":"git","url":"https://example.com/x.git","sha":"abc123"}},
                {"name":"hub-one","source":{"source":"github","repo":"org/repo"}},
                {"name":"dir-one","source":{"source":"local","path":"C:/plugins/dir-one"}}
            ]}"#,
        )
        .unwrap();
        add_marketplace(
            pd.path(),
            MarketplaceSource::Local {
                path: market.path().to_path_buf(),
            },
        )
        .unwrap();
        let entries = marketplace_entries(pd.path(), "mixed-market").unwrap();
        let labels: Vec<&str> = entries.iter().map(|e| e.source_label.as_str()).collect();
        assert_eq!(
            labels,
            vec![
                "git:https://example.com/x.git@abc123",
                "git:https://github.com/org/repo.git",
                "local:C:/plugins/dir-one"
            ]
        );
    }

    #[test]
    fn parse_market_source_accepts_local_git_and_github_shapes() {
        let dir = TempRoot::new();
        std::fs::create_dir_all(dir.path().join(".plugin")).unwrap();
        std::fs::write(
            dir.path().join(".plugin").join("marketplace.json"),
            r#"{"name":"local-dir"}"#,
        )
        .unwrap();
        // 存在的本地目录 → Local
        match parse_market_source(dir.path().to_string_lossy().as_ref()).unwrap() {
            MarketplaceSource::Local { path } => assert_eq!(path, dir.path()),
            other => panic!("目录应解析为 Local: {other:?}"),
        }
        // git URL 与 owner/repo 形态
        assert_eq!(
            parse_market_source("https://example.com/m.git").unwrap(),
            MarketplaceSource::Git {
                url: "https://example.com/m.git".into()
            }
        );
        assert_eq!(
            parse_market_source("git@github.com:org/repo.git").unwrap(),
            MarketplaceSource::Git {
                url: "git@github.com:org/repo.git".into()
            }
        );
        assert_eq!(
            parse_market_source("org/repo").unwrap(),
            MarketplaceSource::Github {
                repo: "org/repo".into()
            }
        );
        // 无法识别的形态报错
        let e = parse_market_source("not a source").unwrap_err();
        assert!(e.message.contains("无法识别的市场来源"));
    }
}
