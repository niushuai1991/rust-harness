//! 插件与市场清单模型及解析。
//!
//! 插件清单位于插件根目录 `.plugin/plugin.json`；市场清单位于市场仓库
//! `.plugin/marketplace.json`。name 一律 kebab-case；未知字段容忍；组件
//! 声明可给路径（单值或数组），内联定义在后续阶段支持。

use harness_contracts::{AppError, AppResult};
use serde::{Deserialize, Serialize};

pub const MANIFEST_ERROR: &str = "FILE_PLUGIN_MANIFEST";

fn err(msg: impl Into<String>) -> AppError {
    AppError::new(MANIFEST_ERROR, msg.into())
}

/// 单路径或路径数组（清单组件声明的通用形状）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum OneOrMany {
    One(String),
    Many(Vec<String>),
}

impl OneOrMany {
    pub fn to_vec(&self) -> Vec<String> {
        match self {
            Self::One(s) => vec![s.clone()],
            Self::Many(v) => v.clone(),
        }
    }
}

/// 清单 `lspServers` 条目：形状同 `LspServerConfig`（不含 id，id 由注入层派生）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct LspServerDeclaration {
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub extensions: Vec<String>,
}

/// 插件清单（`.plugin/plugin.json`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct PluginManifest {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub author: Option<serde_json::Value>,
    #[serde(default)]
    pub homepage: Option<String>,
    #[serde(default)]
    pub repository: Option<String>,
    #[serde(default)]
    pub license: Option<String>,
    #[serde(default)]
    pub keywords: Vec<String>,
    #[serde(default)]
    pub commands: Option<OneOrMany>,
    #[serde(default)]
    pub agents: Option<OneOrMany>,
    #[serde(default)]
    pub skills: Option<OneOrMany>,
    #[serde(default)]
    pub lsp_servers: Option<Vec<LspServerDeclaration>>,
}

/// 市场清单（`.plugin/marketplace.json`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct MarketplaceManifest {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub owner: Option<serde_json::Value>,
    #[serde(default)]
    pub plugins: Vec<MarketplaceEntry>,
    #[serde(default)]
    pub metadata: Option<MarketplaceMetadata>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct MarketplaceMetadata {
    #[serde(default)]
    pub plugin_root: Option<String>,
}

/// 市场条目的插件来源。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub enum PluginSource {
    /// 相对市场仓库根（或 `metadata.pluginRoot`）的插件目录路径。
    Relative(String),
    Git(GitSource),
    Local(LocalSource),
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GitSource {
    pub url: String,
    pub sha: Option<String>,
    pub r#ref: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LocalSource {
    pub path: String,
}

/// 市场清单中的一个插件条目。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MarketplaceEntry {
    pub name: String,
    pub description: Option<String>,
    pub source: PluginSource,
    /// true 时要求插件带 `.plugin/plugin.json`，否则允许无清单退化。
    pub strict: bool,
}

/// kebab-case 标识：小写字母数字与连字符，不以连字符开头或结尾，无连续连字符。
pub fn is_kebab_case(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !name.starts_with('-')
        && !name.ends_with('-')
        && !name.contains("--")
}

impl PluginManifest {
    pub fn parse(text: &str) -> AppResult<Self> {
        let manifest: Self =
            serde_json::from_str(text).map_err(|e| err(format!("清单 JSON 无效: {e}")))?;
        manifest.validate()?;
        Ok(manifest)
    }

    pub fn validate(&self) -> AppResult<()> {
        match self.name.as_deref() {
            None => Err(err("清单缺少 name")),
            Some(name) if !is_kebab_case(name) => {
                Err(err(format!("清单 name \"{name}\" 不是 kebab-case 标识")))
            }
            Some(_) => Ok(()),
        }
    }
}

impl MarketplaceManifest {
    pub fn parse(text: &str) -> AppResult<Self> {
        let manifest: Self =
            serde_json::from_str(text).map_err(|e| err(format!("市场清单 JSON 无效: {e}")))?;
        manifest.validate()?;
        Ok(manifest)
    }

    pub fn validate(&self) -> AppResult<()> {
        match self.name.as_deref() {
            None => Err(err("市场清单缺少 name")),
            Some(name) if !is_kebab_case(name) => Err(err(format!(
                "市场清单 name \"{name}\" 不是 kebab-case 标识"
            ))),
            Some(_) => Ok(()),
        }?;
        for entry in &self.plugins {
            if !is_kebab_case(&entry.name) {
                return Err(err(format!(
                    "市场条目 name \"{}\" 不是 kebab-case 标识",
                    entry.name
                )));
            }
        }
        Ok(())
    }
}

impl PluginSource {
    pub fn from_value(value: &serde_json::Value) -> AppResult<Self> {
        if let Some(path) = value.as_str() {
            return Ok(Self::Relative(path.to_string()));
        }
        let obj = value
            .as_object()
            .ok_or_else(|| err(format!("插件来源必须是字符串或对象: {value}")))?;
        let tag = obj.get("source").and_then(|v| v.as_str());
        let sha = || obj.get("sha").and_then(|v| v.as_str()).map(str::to_string);
        let git_ref = || obj.get("ref").and_then(|v| v.as_str()).map(str::to_string);
        match tag {
            Some("git") | Some("url") => {
                let url = obj
                    .get("url")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| err("git 来源缺少 url"))?;
                Ok(Self::Git(GitSource {
                    url: url.to_string(),
                    sha: sha(),
                    r#ref: git_ref(),
                }))
            }
            Some("github") => {
                let repo = obj
                    .get("repo")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| err("github 来源缺少 repo"))?;
                Ok(Self::Git(GitSource {
                    url: format!("https://github.com/{repo}.git"),
                    sha: sha(),
                    r#ref: git_ref(),
                }))
            }
            Some("local") | Some("directory") | Some("file") => {
                let path = obj
                    .get("path")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| err("本地来源缺少 path"))?;
                Ok(Self::Local(LocalSource {
                    path: path.to_string(),
                }))
            }
            Some(other) => Err(err(format!("不支持的插件来源 {other}"))),
            None if obj.contains_key("url") => Ok(Self::Git(GitSource {
                url: obj
                    .get("url")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| err("git 来源缺少 url"))?
                    .to_string(),
                sha: sha(),
                r#ref: git_ref(),
            })),
            None if obj.contains_key("path") => Ok(Self::Local(LocalSource {
                path: obj
                    .get("path")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| err("本地来源缺少 path"))?
                    .to_string(),
            })),
            None => Err(err(format!("无法识别的插件来源: {value}"))),
        }
    }
}

impl<'de> Deserialize<'de> for PluginSource {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = serde_json::Value::deserialize(deserializer)?;
        Self::from_value(&value).map_err(serde::de::Error::custom)
    }
}

impl<'de> Deserialize<'de> for MarketplaceEntry {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Raw {
            name: String,
            #[serde(default)]
            description: Option<String>,
            source: PluginSource,
            #[serde(default)]
            strict: bool,
        }
        let raw = Raw::deserialize(deserializer)?;
        Ok(Self {
            name: raw.name,
            description: raw.description,
            source: raw.source,
            strict: raw.strict,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kebab_case_accepts_and_rejects() {
        assert!(is_kebab_case("superpowers"));
        assert!(is_kebab_case("pyright-lsp"));
        assert!(is_kebab_case("a1-b2"));
        assert!(!is_kebab_case(""));
        assert!(!is_kebab_case("Foo"));
        assert!(!is_kebab_case("my plugin"));
        assert!(!is_kebab_case("my_plugin"));
        assert!(!is_kebab_case("-lead"));
        assert!(!is_kebab_case("trail-"));
        assert!(!is_kebab_case("a--b"));
    }

    #[test]
    fn plugin_manifest_full_parse() {
        let text = r#"{
            "name": "demo-plugin",
            "description": "演示",
            "version": "1.2.3",
            "author": {"name": "某人"},
            "keywords": ["tdd", "demo"],
            "commands": "custom-commands",
            "skills": ["skills-a", "skills-b"]
        }"#;
        let m = PluginManifest::parse(text).expect("应解析成功");
        assert_eq!(m.name.as_deref(), Some("demo-plugin"));
        assert_eq!(m.version.as_deref(), Some("1.2.3"));
        assert_eq!(m.keywords, vec!["tdd", "demo"]);
        assert_eq!(m.commands, Some(OneOrMany::One("custom-commands".into())));
        assert_eq!(
            m.skills,
            Some(OneOrMany::Many(vec!["skills-a".into(), "skills-b".into()]))
        );
    }

    #[test]
    fn plugin_manifest_parses_lsp_servers() {
        let text = r#"{
            "name": "lsp-plugin",
            "lspServers": [
                {"command": "${RH_PLUGIN_ROOT}/bin/ra.exe", "args": ["--log"], "extensions": ["rs"]},
                {"command": "pyright-langserver", "extensions": ["py", "pyi"]}
            ]
        }"#;
        let m = PluginManifest::parse(text).expect("应解析成功");
        let servers = m.lsp_servers.expect("lspServers 应有值");
        assert_eq!(servers.len(), 2);
        assert_eq!(servers[0].command, "${RH_PLUGIN_ROOT}/bin/ra.exe");
        assert_eq!(servers[0].args, vec!["--log"]);
        assert_eq!(servers[0].extensions, vec!["rs"]);
        assert_eq!(servers[1].command, "pyright-langserver");
        assert!(servers[1].args.is_empty());
        assert_eq!(servers[1].extensions, vec!["py", "pyi"]);
    }

    #[test]
    fn plugin_manifest_requires_kebab_name() {
        let missing = PluginManifest::parse(r#"{"description": "无名字"}"#).unwrap_err();
        assert!(missing.message.contains("name"));
        let upper = PluginManifest::parse(r#"{"name": "MyPlugin"}"#).unwrap_err();
        assert!(upper.message.contains("kebab-case"));
        let empty = PluginManifest::parse("{}").unwrap_err();
        assert!(empty.message.contains("name"));
    }

    #[test]
    fn plugin_manifest_tolerates_unknown_fields() {
        let m = PluginManifest::parse(r#"{"name": "future-proof", "futureField": 1}"#)
            .expect("未知字段应容忍");
        assert_eq!(m.name.as_deref(), Some("future-proof"));
    }

    #[test]
    fn plugin_manifest_rejects_invalid_json() {
        let e = PluginManifest::parse("{ not json").unwrap_err();
        assert!(e.message.contains("JSON"));
    }

    #[test]
    fn one_or_many_to_vec() {
        assert_eq!(OneOrMany::One("a".into()).to_vec(), vec!["a"]);
        assert_eq!(
            OneOrMany::Many(vec!["a".into(), "b".into()]).to_vec(),
            vec!["a", "b"]
        );
    }

    #[test]
    fn marketplace_full_parse() {
        let text = r#"{
            "name": "demo-market",
            "owner": {"name": "某人"},
            "metadata": {"pluginRoot": "./plugins"},
            "plugins": [
                {"name": "local-one", "source": "./plugins/local-one"},
                {"name": "git-one", "source": {"source": "git", "url": "https://example.com/x.git", "sha": "abc123"}, "strict": true},
                {"name": "url-one", "source": {"source": "url", "url": "https://example.com/y.git"}},
                {"name": "hub-one", "source": {"source": "github", "repo": "org/repo"}},
                {"name": "dir-one", "source": {"source": "local", "path": "C:/plugins/dir-one"}}
            ]
        }"#;
        let m = MarketplaceManifest::parse(text).expect("应解析成功");
        assert_eq!(m.name.as_deref(), Some("demo-market"));
        assert_eq!(
            m.metadata.as_ref().and_then(|x| x.plugin_root.clone()),
            Some("./plugins".into())
        );
        assert_eq!(m.plugins.len(), 5);
        assert!(
            matches!(m.plugins[0].source, PluginSource::Relative(ref p) if p == "./plugins/local-one")
        );
        match &m.plugins[1].source {
            PluginSource::Git(g) => {
                assert_eq!(g.url, "https://example.com/x.git");
                assert_eq!(g.sha.as_deref(), Some("abc123"));
            }
            other => panic!("git-one 应为 Git 来源，实际 {other:?}"),
        }
        assert!(m.plugins[1].strict);
        assert!(matches!(m.plugins[2].source, PluginSource::Git(_)));
        match &m.plugins[3].source {
            PluginSource::Git(g) => assert_eq!(g.url, "https://github.com/org/repo.git"),
            other => panic!("hub-one 应转换为 GitHub git 地址，实际 {other:?}"),
        }
        assert!(matches!(m.plugins[4].source, PluginSource::Local(_)));
        assert!(!m.plugins[0].strict, "strict 默认 false");
    }

    #[test]
    fn marketplace_rejects_unsupported_sources() {
        for (tag, text) in [
            (
                "npm",
                r#"{"name": "npm-one", "source": {"source": "npm", "package": "some-pkg"}}"#,
            ),
            (
                "git-subdir",
                r#"{"name": "sub-one", "source": {"source": "git-subdir", "url": "https://x.git", "path": "plugins/a"}}"#,
            ),
        ] {
            let e = MarketplaceManifest::parse(&format!(r#"{{"name": "m", "plugins": [{text}]}}"#))
                .unwrap_err();
            assert!(
                e.message.contains(tag),
                "应拒绝来源 {tag}，实际: {}",
                e.message
            );
        }
    }

    #[test]
    fn marketplace_requires_kebab_names() {
        let e = MarketplaceManifest::parse(
            r#"{"name": "m", "plugins": [{"name": "Bad Name", "source": "./p"}]}"#,
        )
        .unwrap_err();
        assert!(e.message.contains("kebab-case"));
        let e2 =
            MarketplaceManifest::parse(r#"{"name": "Bad Market", "plugins": []}"#).unwrap_err();
        assert!(e2.message.contains("kebab-case"));
    }

    #[test]
    fn marketplace_tolerates_missing_optional_fields() {
        let m = MarketplaceManifest::parse(r#"{"name": "minimal"}"#).expect("应解析成功");
        assert!(m.plugins.is_empty());
        assert!(m.metadata.is_none());
    }
}
