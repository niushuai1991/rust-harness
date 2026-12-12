//! 安装登记与市场登记文件。
//!
//! `<数据目录>/plugins/` 下两个 JSON 登记文件：
//! - `installed_plugins.json`：v2 结构，键 `插件名@市场名` → 条目数组（多 scope 并存）；
//!   遇到 v1 结构（条目为单对象、无 version 字段）加载时迁移为 v2。
//! - `known_marketplaces.json`：市场名 → 来源与本地克隆位置。
//!
//! 无法识别的格式（version 高于已知）直接报错，调用方保持文件原样。

use harness_contracts::{AppError, AppResult};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const INSTALLED_FILE: &str = "installed_plugins.json";
pub const MARKETPLACES_FILE: &str = "known_marketplaces.json";
pub const REGISTRY_VERSION: u32 = 2;

const REGISTRY_ERROR: &str = "FILE_PLUGIN_REGISTRY";

fn err(msg: impl Into<String>) -> AppError {
    AppError::new(REGISTRY_ERROR, msg.into())
}

/// 安装 scope。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InstalledScope {
    User,
    Project,
}

/// 单个已安装插件条目（版本化缓存内的一个副本）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledEntry {
    pub scope: InstalledScope,
    pub install_path: PathBuf,
    pub version: String,
    pub installed_at: String,
    pub last_updated: String,
    #[serde(default)]
    pub git_commit_sha: Option<String>,
}

/// 安装登记文件（v2）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InstalledRegistry {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default)]
    pub plugins: BTreeMap<String, Vec<InstalledEntry>>,
}

impl Default for InstalledRegistry {
    fn default() -> Self {
        Self {
            version: REGISTRY_VERSION,
            plugins: BTreeMap::new(),
        }
    }
}

fn default_version() -> u32 {
    REGISTRY_VERSION
}

/// 市场来源。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "source", rename_all = "lowercase")]
pub enum MarketplaceSource {
    Github { repo: String },
    Git { url: String },
    Local { path: PathBuf },
}

/// 市场登记条目。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarketplaceRegistration {
    pub source: MarketplaceSource,
    pub install_location: PathBuf,
    pub last_updated: String,
}

/// 已知市场表（市场名 → 登记）。
pub type KnownMarketplaces = BTreeMap<String, MarketplaceRegistration>;

impl InstalledRegistry {
    /// 从登记文件加载；文件缺失返回空 v2。返回 `(登记, 是否发生 v1 迁移)`。
    pub fn load(plugins_dir: &Path) -> AppResult<(Self, bool)> {
        let path = plugins_dir.join(INSTALLED_FILE);
        let raw = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok((Self::default(), false));
            }
            Err(e) => return Err(err(format!("读取登记文件失败: {e}"))),
        };
        let value: serde_json::Value =
            serde_json::from_str(&raw).map_err(|e| err(format!("登记文件 JSON 无效: {e}")))?;
        Self::load_from_value(value)
    }

    /// 从 JSON 值加载（含 v1 迁移），便于测试与上层复用。
    pub fn load_from_value(value: serde_json::Value) -> AppResult<(Self, bool)> {
        let obj = value
            .as_object()
            .ok_or_else(|| err("登记文件必须是 JSON 对象"))?;
        let version = obj.get("version").and_then(|v| v.as_u64());
        if let Some(v) = version.filter(|v| *v > REGISTRY_VERSION as u64) {
            {
                return Err(err(format!(
                    "登记文件 version {v} 高于本程序可识别的 {REGISTRY_VERSION}，保持原样不迁移"
                )));
            }
        }
        // v1（缺 version 或 version=1）：条目可能是单对象，统一转为数组。
        let migrated = version.map(|v| v < REGISTRY_VERSION as u64).unwrap_or(true);
        let mut value = value;
        if migrated {
            if let Some(plugins) = value.get_mut("plugins").and_then(|p| p.as_object_mut()) {
                for entry in plugins.values_mut() {
                    if entry.is_object() {
                        let old = std::mem::replace(entry, serde_json::Value::Null);
                        *entry = serde_json::Value::Array(vec![old]);
                    }
                }
            }
            if let Some(obj) = value.as_object_mut() {
                obj.insert(
                    "version".to_string(),
                    serde_json::Value::from(REGISTRY_VERSION),
                );
            }
        }
        // scope 先行校验，错误信息直接指向字段。
        if let Some(plugins) = value.get("plugins").and_then(|p| p.as_object()) {
            for (id, entries) in plugins {
                for entry in entries.as_array().into_iter().flatten() {
                    match entry.get("scope").and_then(|v| v.as_str()) {
                        Some("user") | Some("project") => {}
                        other => {
                            return Err(err(format!(
                                "插件 {id} 的 scope 无效: {}",
                                other.unwrap_or("<缺失>")
                            )));
                        }
                    }
                }
            }
        }
        let reg: Self =
            serde_json::from_value(value).map_err(|e| err(format!("登记文件结构无效: {e}")))?;
        Ok((reg, migrated))
    }

    /// 以 v2 结构写回登记文件。
    pub fn save(&self, plugins_dir: &Path) -> AppResult<()> {
        std::fs::create_dir_all(plugins_dir).map_err(|e| err(format!("创建插件目录失败: {e}")))?;
        let text = serde_json::to_string_pretty(self)
            .map_err(|e| err(format!("登记文件序列化失败: {e}")))?;
        std::fs::write(plugins_dir.join(INSTALLED_FILE), format!("{text}\n"))
            .map_err(|e| err(format!("写入登记文件失败: {e}")))?;
        Ok(())
    }

    /// 登记某插件安装条目（追加到该 id 的条目数组）。
    pub fn record(&mut self, id: impl Into<String>, entry: InstalledEntry) {
        self.plugins.entry(id.into()).or_default().push(entry);
    }
}

/// 加载市场登记；文件缺失返回空表。
pub fn load_marketplaces(plugins_dir: &Path) -> AppResult<KnownMarketplaces> {
    let path = plugins_dir.join(MARKETPLACES_FILE);
    let raw = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(e) => return Err(err(format!("读取市场登记失败: {e}"))),
    };
    serde_json::from_str(&raw).map_err(|e| err(format!("市场登记 JSON 无效: {e}")))
}

/// 写回市场登记文件。
pub fn save_marketplaces(plugins_dir: &Path, known: &KnownMarketplaces) -> AppResult<()> {
    std::fs::create_dir_all(plugins_dir).map_err(|e| err(format!("创建插件目录失败: {e}")))?;
    let text =
        serde_json::to_string_pretty(known).map_err(|e| err(format!("市场登记序列化失败: {e}")))?;
    std::fs::write(plugins_dir.join(MARKETPLACES_FILE), format!("{text}\n"))
        .map_err(|e| err(format!("写入市场登记失败: {e}")))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn v2_value() -> serde_json::Value {
        json!({
            "version": 2,
            "plugins": {
                "demo@m1": [{
                    "scope": "user",
                    "installPath": "cache/m1/demo/1.0.0",
                    "version": "1.0.0",
                    "installedAt": "2026-12-12T00:00:00Z",
                    "lastUpdated": "2026-12-12T00:00:00Z",
                    "gitCommitSha": "abc123"
                }]
            }
        })
    }

    #[test]
    fn load_missing_returns_empty_v2_without_migration() {
        let tmp = tempfile::tempdir().unwrap();
        let (reg, migrated) = InstalledRegistry::load(tmp.path()).unwrap();
        assert!(!migrated);
        assert_eq!(reg.version, REGISTRY_VERSION);
        assert!(reg.plugins.is_empty());
    }

    #[test]
    fn v2_roundtrip_preserves_entries() {
        let tmp = tempfile::tempdir().unwrap();
        let (reg, migrated) = InstalledRegistry::load_from_value(v2_value()).unwrap();
        assert!(!migrated);
        reg.save(tmp.path()).unwrap();
        let (reloaded, migrated2) = InstalledRegistry::load(tmp.path()).unwrap();
        assert!(!migrated2);
        assert_eq!(reg, reloaded);
        let entry = &reloaded.plugins["demo@m1"][0];
        assert_eq!(entry.scope, InstalledScope::User);
        assert_eq!(entry.version, "1.0.0");
        assert_eq!(entry.git_commit_sha.as_deref(), Some("abc123"));
    }

    #[test]
    fn v1_single_object_entries_migrate_to_arrays() {
        let v1 = json!({
            "version": 1,
            "plugins": {
                "legacy@m1": {
                    "scope": "user",
                    "installPath": "cache/m1/legacy/0.1.0",
                    "version": "0.1.0",
                    "installedAt": "2026-01-01T00:00:00Z",
                    "lastUpdated": "2026-01-01T00:00:00Z"
                }
            }
        });
        let (reg, migrated) = InstalledRegistry::load_from_value(v1).unwrap();
        assert!(migrated);
        assert_eq!(reg.version, REGISTRY_VERSION);
        let entries = &reg.plugins["legacy@m1"];
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].version, "0.1.0");
        assert_eq!(entries[0].git_commit_sha, None);
    }

    #[test]
    fn missing_version_field_is_treated_as_v1() {
        let v1 = json!({ "plugins": {} });
        let (reg, migrated) = InstalledRegistry::load_from_value(v1).unwrap();
        assert!(migrated);
        assert_eq!(reg.version, REGISTRY_VERSION);
        assert!(reg.plugins.is_empty());
    }

    #[test]
    fn unknown_version_is_rejected() {
        let v3 = json!({ "version": 3, "plugins": {} });
        let e = InstalledRegistry::load_from_value(v3).unwrap_err();
        assert!(e.message.contains("version"));
    }

    #[test]
    fn invalid_scope_is_rejected() {
        let bad = json!({
            "version": 2,
            "plugins": { "x@m": [{ "scope": "org", "installPath": "p", "version": "1",
                "installedAt": "t", "lastUpdated": "t" }] }
        });
        let e = InstalledRegistry::load_from_value(bad).unwrap_err();
        assert!(e.message.contains("scope"));
    }

    #[test]
    fn record_appends_and_keeps_other_ids() {
        let mut reg = InstalledRegistry::default();
        reg.record(
            "a@m",
            InstalledEntry {
                scope: InstalledScope::User,
                install_path: PathBuf::from("cache/m/a/1"),
                version: "1".into(),
                installed_at: "t1".into(),
                last_updated: "t1".into(),
                git_commit_sha: None,
            },
        );
        reg.record(
            "a@m",
            InstalledEntry {
                scope: InstalledScope::Project,
                install_path: PathBuf::from("cache/m/a/1"),
                version: "1".into(),
                installed_at: "t2".into(),
                last_updated: "t2".into(),
                git_commit_sha: None,
            },
        );
        assert_eq!(reg.plugins["a@m"].len(), 2);
    }

    #[test]
    fn marketplaces_roundtrip_all_source_kinds() {
        let tmp = tempfile::tempdir().unwrap();
        let mut known: KnownMarketplaces = BTreeMap::new();
        known.insert(
            "m-github".into(),
            MarketplaceRegistration {
                source: MarketplaceSource::Github {
                    repo: "org/plugins".into(),
                },
                install_location: PathBuf::from("marketplaces/m-github"),
                last_updated: "t".into(),
            },
        );
        known.insert(
            "m-git".into(),
            MarketplaceRegistration {
                source: MarketplaceSource::Git {
                    url: "https://example.com/m.git".into(),
                },
                install_location: PathBuf::from("marketplaces/m-git"),
                last_updated: "t".into(),
            },
        );
        known.insert(
            "m-local".into(),
            MarketplaceRegistration {
                source: MarketplaceSource::Local {
                    path: PathBuf::from("D:/repos/m"),
                },
                install_location: PathBuf::from("D:/repos/m"),
                last_updated: "t".into(),
            },
        );
        save_marketplaces(tmp.path(), &known).unwrap();
        let reloaded = load_marketplaces(tmp.path()).unwrap();
        assert_eq!(known, reloaded);
        match &reloaded["m-github"].source {
            MarketplaceSource::Github { repo } => assert_eq!(repo, "org/plugins"),
            other => panic!("m-github 来源形状错误: {other:?}"),
        }
    }

    #[test]
    fn marketplaces_missing_returns_empty() {
        let tmp = tempfile::tempdir().unwrap();
        let known = load_marketplaces(tmp.path()).unwrap();
        assert!(known.is_empty());
    }
}
