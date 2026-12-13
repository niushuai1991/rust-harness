//! 启用插件的运行时视图：登记 + 启用合并 → 版本目录（写占用标记）+ 清单。
//!
//! 技能根、斜杠命令、Hook、MCP、LSP 注入都以 `ActivePlugin` 列表为输入。

use super::components::{PluginCommand, discover_commands, skill_roots};
use super::enabled::effective_enabled_plugins;
use super::manifest::PluginManifest;
use super::registry::{InstalledRegistry, InstalledScope};
use super::sweep::mark_in_use;
use harness_contracts::{AppError, AppResult, LspServerConfig};
use std::collections::{BTreeMap, BTreeSet};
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

/// 启用插件的 LSP 服务器声明（清单 `lspServers`）。
///
/// 服务器 id 为 `plugin-<插件>-<服务器名>`（LSP 连接层校验只允许小写字母数字与
/// 连字符，不用 MCP 的下划线形态），服务器名从命令可执行文件名派生（末段路径、
/// 去 `.exe`/`.cmd`/`.bat` 扩展名）；`${RH_PLUGIN_ROOT}` 在命令与参数中替换为版本
/// 目录。空命令、空扩展名或派生名空的服务器跳过；id 跨插件去重，后声明同名 id
/// 的插件服务器跳过（active_plugins 已按插件 id 排序，先到先得）。
pub fn active_lsp_configs(
    data_dir: &Path,
    workspace_root: Option<&Path>,
) -> AppResult<Vec<LspServerConfig>> {
    let mut out = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for plugin in active_plugins(data_dir, workspace_root)? {
        let Some(declarations) = &plugin.manifest.lsp_servers else {
            continue;
        };
        let root_text = plugin.version_dir.to_string_lossy().replace('\\', "/");
        let subst = |s: &str| s.replace("${RH_PLUGIN_ROOT}", &root_text);
        for declaration in declarations {
            if declaration.command.trim().is_empty() || declaration.extensions.is_empty() {
                continue;
            }
            let Some(stem) = lsp_server_name(&declaration.command) else {
                continue;
            };
            let id = format!("plugin-{}-{}", plugin.name, stem);
            if !seen.insert(id.clone()) {
                tracing::warn!(plugin = %plugin.id, server = %id, "LSP 服务器 id 冲突，跳过");
                continue;
            }
            out.push(LspServerConfig {
                id,
                command: subst(&declaration.command),
                args: declaration.args.iter().map(|a| subst(a)).collect(),
                extensions: declaration.extensions.clone(),
                initialization_options: serde_json::Value::Null,
            });
        }
    }
    Ok(out)
}

/// 从命令派生 LSP 服务器名：取路径末段，去常见可执行扩展名，非法字符替换为 `-`。
fn lsp_server_name(command: &str) -> Option<String> {
    let last = command.split(['/', '\\']).next_back()?;
    let stem = last
        .strip_suffix(".exe")
        .or_else(|| last.strip_suffix(".cmd"))
        .or_else(|| last.strip_suffix(".bat"))
        .unwrap_or(last);
    let sanitized: String = stem
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '-') {
                c
            } else {
                '-'
            }
        })
        .collect();
    let sanitized = sanitized.trim_matches('-').to_string();
    if sanitized.is_empty() {
        None
    } else {
        Some(sanitized)
    }
}

/// 合并用户配置与插件 LSP 服务器：用户（内置）配置按扩展名优先，插件服务器只增不覆盖——
/// 与既有扩展名冲突的插件扩展名被逐个过滤，过滤后无扩展名的插件服务器丢弃；
/// 插件服务器之间按传入顺序先到先得。
pub fn merge_lsp_servers(
    mut servers: Vec<LspServerConfig>,
    plugin_servers: Vec<LspServerConfig>,
) -> Vec<LspServerConfig> {
    let mut covered: BTreeSet<String> = servers
        .iter()
        .flat_map(|s| s.extensions.iter().map(|e| e.to_ascii_lowercase()))
        .collect();
    for mut server in plugin_servers {
        server
            .extensions
            .retain(|e| !covered.contains(&e.to_ascii_lowercase()));
        if server.extensions.is_empty() {
            continue;
        }
        covered.extend(server.extensions.iter().cloned());
        servers.push(server);
    }
    servers
}

/// 启用插件版本目录下的 `bin/` 目录合集（按插件 id 排序）。
///
/// 返回前对每个 bin 目录幂等授予 World 只读+执行：沙箱受限令牌不含用户 SID，
/// 数据目录默认 ACL 不放行沙箱进程；不授权时沙箱会话无法执行插件可执行文件。
/// 授权失败记录告警并跳过该目录。
pub fn active_plugin_bin_dirs(
    data_dir: &Path,
    workspace_root: Option<&Path>,
) -> AppResult<Vec<PathBuf>> {
    let mut out = Vec::new();
    for plugin in active_plugins(data_dir, workspace_root)? {
        let bin = plugin.version_dir.join("bin");
        if !bin.is_dir() {
            continue;
        }
        match harness_platform::ensure_world_read_execute(&bin) {
            Ok(()) => out.push(bin),
            Err(error) => {
                tracing::warn!(plugin = %plugin.id, error = %error, "插件 bin 目录授权失败，跳过");
            }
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
    fn active_lsp_configs_substitutes_root_and_derives_ids() {
        let data = tempfile::tempdir().unwrap();
        let dir = build_cache(data.path(), "m1", "demo", "1.0.0");
        std::fs::write(
            dir.join(".plugin").join("plugin.json"),
            r#"{"name":"demo","lspServers":[
                {"command":"${RH_PLUGIN_ROOT}/bin/ra.exe","args":["--log"],"extensions":["rs"]},
                {"command":"srv","extensions":["go"]},
                {"command":"  ","extensions":["py"]},
                {"command":"x","extensions":[]}
            ]}"#,
        )
        .unwrap();
        let mut registry = InstalledRegistry::default();
        registry.record("demo@m1", entry("cache/m1/demo/1.0.0"));
        registry.save(&data.path().join("plugins")).unwrap();
        enable(data.path(), "demo@m1");
        let servers = active_lsp_configs(data.path(), None).unwrap();
        assert_eq!(servers.len(), 2, "空命令与空扩展名跳过");
        assert_eq!(servers[0].id, "plugin-demo-ra");
        assert!(
            servers[0].command.ends_with("/bin/ra.exe"),
            "{}",
            servers[0].command
        );
        assert_eq!(servers[0].args, vec!["--log".to_string()]);
        assert_eq!(servers[0].extensions, vec!["rs".to_string()]);
        assert_eq!(servers[1].id, "plugin-demo-srv");
        assert_eq!(servers[1].command, "srv");
    }

    #[test]
    fn active_lsp_configs_dedupes_ids_across_plugins() {
        let data = tempfile::tempdir().unwrap();
        let first = build_cache(data.path(), "m1", "demo", "1.0.0");
        let second = build_cache(data.path(), "m2", "demo", "2.0.0");
        for dir in [&first, &second] {
            std::fs::write(
                dir.join(".plugin").join("plugin.json"),
                r#"{"name":"demo","lspServers":[{"command":"srv","extensions":["go"]}]}"#,
            )
            .unwrap();
        }
        let mut registry = InstalledRegistry::default();
        registry.record("demo@m1", entry("cache/m1/demo/1.0.0"));
        registry.record("demo@m2", entry("cache/m2/demo/2.0.0"));
        registry.save(&data.path().join("plugins")).unwrap();
        std::fs::write(
            data.path().join("settings.json"),
            r#"{"enabledPlugins": {"demo@m1": true, "demo@m2": true}}"#,
        )
        .unwrap();
        let servers = active_lsp_configs(data.path(), None).unwrap();
        assert_eq!(servers.len(), 1, "同名插件声明同一服务器时后到者跳过");
        assert_eq!(servers[0].id, "plugin-demo-srv");
    }

    #[test]
    fn merge_lsp_servers_builtin_priority_and_additive() {
        let user = vec![LspServerConfig {
            id: "rust-analyzer".into(),
            command: "rust-analyzer".into(),
            args: vec![],
            extensions: vec!["rs".into()],
            initialization_options: serde_json::Value::Null,
        }];
        let plugin = vec![
            LspServerConfig {
                id: "plugin_demo_a".into(),
                command: "a".into(),
                args: vec![],
                extensions: vec!["rs".into(), "go".into()],
                initialization_options: serde_json::Value::Null,
            },
            LspServerConfig {
                id: "plugin_demo_b".into(),
                command: "b".into(),
                args: vec![],
                extensions: vec!["rs".into()],
                initialization_options: serde_json::Value::Null,
            },
        ];
        let merged = merge_lsp_servers(user, plugin);
        assert_eq!(merged.len(), 2, "全冲突的插件服务器被丢弃");
        assert_eq!(merged[0].id, "rust-analyzer");
        assert_eq!(merged[1].id, "plugin_demo_a");
        assert_eq!(
            merged[1].extensions,
            vec!["go".to_string()],
            "冲突扩展名逐个过滤"
        );
    }

    #[test]
    fn plugin_lsp_servers_fill_gaps_in_declaration_order() {
        let user = vec![];
        let plugin = vec![
            LspServerConfig {
                id: "plugin_a_s".into(),
                command: "a".into(),
                args: vec![],
                extensions: vec!["go".into()],
                initialization_options: serde_json::Value::Null,
            },
            LspServerConfig {
                id: "plugin_b_s".into(),
                command: "b".into(),
                args: vec![],
                extensions: vec!["go".into()],
                initialization_options: serde_json::Value::Null,
            },
        ];
        let merged = merge_lsp_servers(user, plugin);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].id, "plugin_a_s", "插件之间先到先得");
    }

    #[test]
    fn active_plugin_bin_dirs_collects_and_grants() {
        let data = tempfile::tempdir().unwrap();
        let dir = build_cache(data.path(), "m1", "demo", "1.0.0");
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        std::fs::write(dir.join("bin").join("tool.cmd"), "@echo off").unwrap();
        let mut registry = InstalledRegistry::default();
        registry.record("demo@m1", entry("cache/m1/demo/1.0.0"));
        registry.save(&data.path().join("plugins")).unwrap();
        enable(data.path(), "demo@m1");
        let dirs = active_plugin_bin_dirs(data.path(), None).unwrap();
        assert_eq!(dirs.len(), 1);
        assert!(dirs[0].ends_with("bin"));
        // 无 bin 目录的插件不产出条目
        let data2 = tempfile::tempdir().unwrap();
        build_cache(data2.path(), "m1", "demo", "1.0.0");
        let mut registry2 = InstalledRegistry::default();
        registry2.record("demo@m1", entry("cache/m1/demo/1.0.0"));
        registry2.save(&data2.path().join("plugins")).unwrap();
        enable(data2.path(), "demo@m1");
        assert!(
            active_plugin_bin_dirs(data2.path(), None)
                .unwrap()
                .is_empty()
        );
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
