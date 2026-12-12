//! 启用插件的运行时视图：登记 + 启用合并 → 版本目录（写占用标记）+ 清单。
//!
//! 技能根、斜杠命令、Hook、MCP、LSP 注入都以 `ActivePlugin` 列表为输入。

use super::components::{PluginCommand, discover_commands, skill_roots};
use super::enabled::effective_enabled_plugins;
use super::manifest::PluginManifest;
use super::registry::{InstalledRegistry, InstalledScope};
use super::sweep::mark_in_use;
use harness_contracts::{AppError, AppResult};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const ACTIVE_ERROR: &str = "FILE_PLUGIN_ACTIVE";

/// 一个启用的文件插件（指向版本化缓存中的实际副本）。
#[derive(Debug, Clone, PartialEq)]
pub struct ActivePlugin {
    /// `插件名@市场名`。
    pub id: String,
    pub name: String,
    /// 版本化缓存中的绝对路径。
    pub version_dir: PathBuf,
    /// 缓存内清单；无清单退化为空清单（name 取 id 前缀）。
    pub manifest: PluginManifest,
}

fn err(msg: impl Into<String>) -> AppError {
    AppError::new(ACTIVE_ERROR, msg.into())
}

fn read_cache_manifest(version_dir: &Path) -> AppResult<PluginManifest> {
    let path = version_dir.join(".plugin").join("plugin.json");
    if path.exists() {
        let text =
            std::fs::read_to_string(&path).map_err(|e| err(format!("读取插件清单失败: {e}")))?;
        PluginManifest::parse(&text)
    } else {
        Ok(PluginManifest::default())
    }
}

/// 当前生效的启用插件列表：启用状态分层合并 → 与登记核对 → 版本目录写占用标记。
/// 登记缺失、缓存目录缺失、清单非法（strict 才报错）均跳过不阻塞。
pub fn active_plugins(
    data_dir: &Path,
    workspace_root: Option<&Path>,
) -> AppResult<Vec<ActivePlugin>> {
    let plugins_dir = data_dir.join("plugins");
    let (registry, _) = InstalledRegistry::load(&plugins_dir)?;
    let (enabled, _) = effective_enabled_plugins(data_dir, workspace_root, &registry)?;
    let mut out = Vec::new();
    for (id, flag) in &enabled {
        if !flag {
            continue;
        }
        let Some(entries) = registry.plugins.get(id) else {
            continue;
        };
        let Some(entry) = entries
            .iter()
            .find(|e| e.scope == InstalledScope::User)
            .or_else(|| entries.first())
        else {
            continue;
        };
        let version_dir = plugins_dir.join(&entry.install_path);
        if !version_dir.is_dir() {
            continue;
        }
        let _ = mark_in_use(&version_dir);
        let manifest = read_cache_manifest(&version_dir)?;
        let name = id.split('@').next().unwrap_or(id).to_string();
        out.push(ActivePlugin {
            id: id.clone(),
            name,
            version_dir,
            manifest,
        });
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(out)
}

/// 启用插件的技能根目录合集。
pub fn active_skill_roots(
    data_dir: &Path,
    workspace_root: Option<&Path>,
) -> AppResult<Vec<PathBuf>> {
    let mut roots = Vec::new();
    for plugin in active_plugins(data_dir, workspace_root)? {
        roots.extend(skill_roots(&plugin.version_dir, &plugin.manifest));
    }
    Ok(roots)
}

/// 插件提供的 MCP 服务器（`.mcp.json`，标准 `mcpServers` 表）。
/// 服务器 id 为 `plugin_<插件>_<服务器>`；`${RH_PLUGIN_ROOT}` 替换为版本目录。
/// 非法 id 的服务器跳过；仅支持 stdio 与 streamable-http。
pub fn active_mcp_configs(
    data_dir: &Path,
    workspace_root: Option<&Path>,
) -> AppResult<Vec<crate::mcp_config::McpServerConfig>> {
    use crate::mcp_config::{McpServerConfig, McpTransport, McpValue};
    let mut out = Vec::new();
    for plugin in active_plugins(data_dir, workspace_root)? {
        let file = plugin.version_dir.join(".mcp.json");
        let Ok(text) = std::fs::read_to_string(&file) else {
            continue;
        };
        let value: serde_json::Value = match serde_json::from_str(&text) {
            Ok(v) => v,
            Err(e) => {
                tracing::warn!(plugin = %plugin.id, error = %e, "插件 .mcp.json 解析失败，跳过");
                continue;
            }
        };
        let Some(table) = value.get("mcpServers").and_then(|v| v.as_object()) else {
            continue;
        };
        let root_text = plugin.version_dir.to_string_lossy().replace('\\', "/");
        let subst = |s: &str| s.replace("${RH_PLUGIN_ROOT}", &root_text);
        for (server, spec) in table {
            let id = format!("plugin_{}_{}", plugin.name, server);
            if !crate::mcp_config::valid_server_id(&id) {
                tracing::warn!(plugin = %plugin.id, server = %server, "MCP 服务器 id 非法，跳过");
                continue;
            }
            let is_http = spec.get("type").and_then(|v| v.as_str()) == Some("http")
                || spec.get("url").is_some_and(|v| v.is_string());
            let transport = if is_http {
                let Some(url) = spec.get("url").and_then(|v| v.as_str()) else {
                    continue;
                };
                McpTransport::StreamableHttp {
                    url: subst(url),
                    headers: BTreeMap::new(),
                }
            } else {
                let Some(command) = spec.get("command").and_then(|v| v.as_str()) else {
                    continue;
                };
                McpTransport::Stdio {
                    command: subst(command),
                    args: spec
                        .get("args")
                        .and_then(|v| v.as_array())
                        .map(|a| a.iter().filter_map(|v| v.as_str().map(subst)).collect())
                        .unwrap_or_default(),
                    cwd: None,
                    env: spec
                        .get("env")
                        .and_then(|v| v.as_object())
                        .map(|m| {
                            m.iter()
                                .filter_map(|(k, v)| {
                                    v.as_str().map(|s| (k.clone(), McpValue::Literal(subst(s))))
                                })
                                .collect()
                        })
                        .unwrap_or_default(),
                }
            };
            out.push(McpServerConfig {
                id,
                enabled: true,
                transport,
                startup_timeout_secs: 30,
                tool_timeout_secs: 60,
                enabled_tools: None,
                disabled_tools: Vec::new(),
            });
        }
    }
    Ok(out)
}

/// 启用插件的斜杠命令合集（`插件名:命令名`）。
pub fn active_commands(
    data_dir: &Path,
    workspace_root: Option<&Path>,
) -> AppResult<Vec<PluginCommand>> {
    let mut out = Vec::new();
    for plugin in active_plugins(data_dir, workspace_root)? {
        out.extend(discover_commands(
            &plugin.version_dir,
            &plugin.manifest,
            &plugin.name,
        ));
    }
    Ok(out)
}

/// `/插件名:命令名 参数` 展开为提示词正文；形状不符或未命中返回 `None`，
/// 由调用方按普通消息处理。CLI REPL 与桌面发送共用此展开语义。
pub fn expand_active_command(
    data_dir: &Path,
    workspace_root: Option<&Path>,
    input: &str,
) -> AppResult<Option<String>> {
    let trimmed = input.trim();
    if !trimmed.starts_with('/') {
        return Ok(None);
    }
    let mut parts = trimmed[1..].splitn(2, char::is_whitespace);
    let name = parts.next().unwrap_or_default().trim_end();
    if !name.contains(':') {
        return Ok(None);
    }
    let args = parts.next().unwrap_or("");
    let command = active_commands(data_dir, workspace_root)?
        .into_iter()
        .find(|c| c.full_name == name);
    let Some(command) = command else {
        return Ok(None);
    };
    Ok(Some(super::components::expand_command(
        &command.content,
        args,
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::file_plugins::registry::{InstalledEntry, InstalledScope};

    fn entry(install_path: &str) -> InstalledEntry {
        InstalledEntry {
            scope: InstalledScope::User,
            install_path: install_path.into(),
            version: "1.0.0".into(),
            installed_at: "t".into(),
            last_updated: "t".into(),
            git_commit_sha: None,
        }
    }

    /// 建一个带清单+技能+命令的插件缓存目录。
    fn build_cache(data_dir: &Path, market: &str, name: &str, version: &str) -> PathBuf {
        let dir = data_dir
            .join("plugins")
            .join("cache")
            .join(market)
            .join(name)
            .join(version);
        std::fs::create_dir_all(dir.join(".plugin")).unwrap();
        std::fs::create_dir_all(dir.join("skills").join("alpha")).unwrap();
        std::fs::create_dir_all(dir.join("commands")).unwrap();
        std::fs::write(
            dir.join(".plugin").join("plugin.json"),
            format!(r#"{{"name":"{name}","description":"演示","version":"{version}"}}"#),
        )
        .unwrap();
        std::fs::write(
            dir.join("skills").join("alpha").join("SKILL.md"),
            "---\nname: alpha\ndescription: 示例\n---\n正文",
        )
        .unwrap();
        std::fs::write(
            dir.join("commands").join("greet.md"),
            "---\ndescription: 问候\n---\n你好 $ARGUMENTS",
        )
        .unwrap();
        dir
    }

    fn enable(data_dir: &Path, id: &str) {
        std::fs::write(
            data_dir.join("settings.json"),
            format!(r#"{{"enabledPlugins": {{"{id}": true}}}}"#),
        )
        .unwrap();
    }

    #[test]
    fn active_plugins_resolves_enabled_and_marks_in_use() {
        let data = tempfile::tempdir().unwrap();
        let dir = build_cache(data.path(), "m1", "demo", "1.0.0");
        let mut registry = InstalledRegistry::default();
        registry.record("demo@m1", entry("cache/m1/demo/1.0.0"));
        registry.save(&data.path().join("plugins")).unwrap();
        enable(data.path(), "demo@m1");

        let active = active_plugins(data.path(), None).unwrap();
        assert_eq!(active.len(), 1);
        assert_eq!(active[0].id, "demo@m1");
        assert_eq!(active[0].name, "demo");
        assert_eq!(active[0].manifest.version.as_deref(), Some("1.0.0"));
        assert!(
            dir.join(".in_use")
                .join(std::process::id().to_string())
                .exists()
        );
    }

    #[test]
    fn disabled_plugins_are_excluded() {
        let data = tempfile::tempdir().unwrap();
        build_cache(data.path(), "m1", "demo", "1.0.0");
        let mut registry = InstalledRegistry::default();
        registry.record("demo@m1", entry("cache/m1/demo/1.0.0"));
        registry.save(&data.path().join("plugins")).unwrap();
        std::fs::write(
            data.path().join("settings.json"),
            r#"{"enabledPlugins": {"demo@m1": false}}"#,
        )
        .unwrap();
        let active = active_plugins(data.path(), None).unwrap();
        assert!(active.is_empty());
    }

    #[test]
    fn missing_cache_dir_is_skipped() {
        let data = tempfile::tempdir().unwrap();
        let mut registry = InstalledRegistry::default();
        registry.record("ghost@m1", entry("cache/m1/ghost/1.0.0"));
        registry.save(&data.path().join("plugins")).unwrap();
        enable(data.path(), "ghost@m1");
        let active = active_plugins(data.path(), None).unwrap();
        assert!(active.is_empty());
    }

    #[test]
    fn skill_roots_and_commands_aggregate() {
        let data = tempfile::tempdir().unwrap();
        build_cache(data.path(), "m1", "demo", "1.0.0");
        let mut registry = InstalledRegistry::default();
        registry.record("demo@m1", entry("cache/m1/demo/1.0.0"));
        registry.save(&data.path().join("plugins")).unwrap();
        enable(data.path(), "demo@m1");

        let roots = active_skill_roots(data.path(), None).unwrap();
        assert_eq!(roots.len(), 1);
        assert!(roots[0].join("alpha").join("SKILL.md").exists());

        let cmds = active_commands(data.path(), None).unwrap();
        assert_eq!(cmds.len(), 1);
        assert_eq!(cmds[0].full_name, "demo:greet");
    }

    #[test]
    fn active_mcp_configs_parses_stdio_and_substitutes_root() {
        use crate::mcp_config::McpTransport;
        let data = tempfile::tempdir().unwrap();
        let dir = build_cache(data.path(), "m1", "demo", "1.0.0");
        std::fs::write(
            dir.join(".mcp.json"),
            r#"{"mcpServers":{"srv":{"command":"${RH_PLUGIN_ROOT}/bin/srv.exe","args":["--x"],"env":{"K":"v"}}}}"#,
        )
        .unwrap();
        let mut registry = InstalledRegistry::default();
        registry.record("demo@m1", entry("cache/m1/demo/1.0.0"));
        registry.save(&data.path().join("plugins")).unwrap();
        enable(data.path(), "demo@m1");
        let servers = active_mcp_configs(data.path(), None).unwrap();
        assert_eq!(servers.len(), 1);
        assert_eq!(servers[0].id, "plugin_demo_srv");
        match &servers[0].transport {
            McpTransport::Stdio {
                command, args, env, ..
            } => {
                assert!(command.ends_with("/bin/srv.exe"), "{command}");
                assert_eq!(args, &vec!["--x".to_string()]);
                assert_eq!(env.len(), 1);
            }
            other => panic!("stdio expected: {other:?}"),
        }
    }

    #[test]
    fn active_mcp_configs_skips_bad_ids() {
        let data = tempfile::tempdir().unwrap();
        let dir = build_cache(data.path(), "m1", "demo", "1.0.0");
        std::fs::write(
            dir.join(".mcp.json"),
            r#"{"mcpServers":{"Bad Name":{"command":"x"}}}"#,
        )
        .unwrap();
        let mut registry = InstalledRegistry::default();
        registry.record("demo@m1", entry("cache/m1/demo/1.0.0"));
        registry.save(&data.path().join("plugins")).unwrap();
        enable(data.path(), "demo@m1");
        let servers = active_mcp_configs(data.path(), None).unwrap();
        assert!(servers.is_empty(), "invalid ids skipped");
    }

    #[test]
    fn no_manifest_cache_degrades_with_empty_manifest() {
        let data = tempfile::tempdir().unwrap();
        let dir = data
            .path()
            .join("plugins")
            .join("cache")
            .join("m1")
            .join("bare")
            .join("0");
        std::fs::create_dir_all(dir.join("skills").join("beta")).unwrap();
        std::fs::write(
            dir.join("skills").join("beta").join("SKILL.md"),
            "---\nname: beta\n---\n正文",
        )
        .unwrap();
        let mut registry = InstalledRegistry::default();
        registry.record("bare@m1", entry("cache/m1/bare/0"));
        registry.save(&data.path().join("plugins")).unwrap();
        enable(data.path(), "bare@m1");
        let active = active_plugins(data.path(), None).unwrap();
        assert_eq!(active.len(), 1);
        assert_eq!(active[0].name, "bare");
        assert_eq!(active[0].manifest.name, None);
        let roots = active_skill_roots(data.path(), None).unwrap();
        assert_eq!(roots.len(), 1);
    }

    #[test]
    fn expand_active_command_matches_full_name_and_args() {
        let data = tempfile::tempdir().unwrap();
        build_cache(data.path(), "m1", "demo", "1.0.0");
        let mut registry = InstalledRegistry::default();
        registry.record("demo@m1", entry("cache/m1/demo/1.0.0"));
        registry.save(&data.path().join("plugins")).unwrap();
        enable(data.path(), "demo@m1");
        let expand = |input: &str| expand_active_command(data.path(), None, input).unwrap();
        assert_eq!(expand("/demo:greet 世界").as_deref(), Some("你好 世界"));
        assert_eq!(expand("/demo:greet").unwrap().trim_end(), "你好");
        assert_eq!(expand("/demo:missing x"), None, "未命中命令返回 None");
        assert_eq!(expand("/other"), None, "无冒号不是插件命令");
        assert_eq!(expand("普通消息"), None, "非斜杠输入返回 None");
        // 禁用插件后命令不再展开
        std::fs::write(
            data.path().join("settings.json"),
            r#"{"enabledPlugins": {"demo@m1": false}}"#,
        )
        .unwrap();
        assert_eq!(expand("/demo:greet x"), None);
    }
}
