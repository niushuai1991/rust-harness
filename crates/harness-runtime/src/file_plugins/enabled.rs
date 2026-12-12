//! 启用状态：分层 settings 的 `enabledPlugins` 合并与安装登记核对。
//!
//! 层序：数据目录 `settings.json` → 项目根 `.rh/.settings.json`，后层覆盖
//! 前层；键为 `插件名@市场名`（两段 kebab-case），值为布尔；非法键与非布尔
//! 值忽略（fail-open）。合并结果与安装登记核对，未安装项剔除并单独返回。

use super::manifest::is_kebab_case;
use super::registry::InstalledRegistry;
use harness_contracts::{AppError, AppResult};
use std::collections::BTreeMap;
use std::path::Path;

pub const ENABLED_KEY: &str = "enabledPlugins";
pub const ENABLED_ERROR: &str = "FILE_PLUGIN_ENABLED";

fn err(msg: impl Into<String>) -> AppError {
    AppError::new(ENABLED_ERROR, msg.into())
}

/// 键必须是 `<插件名>@<市场名>`，两段均 kebab-case。
pub fn is_plugin_id(id: &str) -> bool {
    match id.split_once('@') {
        Some((name, market)) => is_kebab_case(name) && is_kebab_case(market),
        None => false,
    }
}

/// 依序合并各层 `enabledPlugins` 表（每层即 `{ "name@market": bool }`，后层覆盖前层）。
pub fn merge_enabled_plugins(layers: &[&serde_json::Value]) -> BTreeMap<String, bool> {
    let mut out = BTreeMap::new();
    for layer in layers {
        let Some(table) = layer.as_object() else {
            continue;
        };
        for (id, flag) in table {
            if !is_plugin_id(id) {
                continue;
            }
            let Some(flag) = flag.as_bool() else {
                continue;
            };
            out.insert(id.clone(), flag);
        }
    }
    out
}

/// 读取一个 settings JSON 文件的 `enabledPlugins` 层；文件或字段缺失返回空对象。
pub fn read_enabled_layer(path: &Path) -> serde_json::Value {
    match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str::<serde_json::Value>(&text)
            .unwrap_or(serde_json::json!({}))
            .get(ENABLED_KEY)
            .cloned()
            .unwrap_or(serde_json::json!({})),
        Err(_) => serde_json::json!({}),
    }
}

/// 有效启用集：数据目录层 → 项目层依次合并，再与安装登记核对。
/// 返回 `(有效启用集, 启用了但未安装的插件列表)`。
pub fn effective_enabled_plugins(
    data_dir: &Path,
    workspace_root: Option<&Path>,
    registry: &InstalledRegistry,
) -> AppResult<(BTreeMap<String, bool>, Vec<String>)> {
    let data_layer = read_enabled_layer(&data_dir.join("settings.json"));
    let project_layer = workspace_root
        .map(|root| read_enabled_layer(&root.join(".rh").join(".settings.json")))
        .unwrap_or(serde_json::json!({}));
    let merged = merge_enabled_plugins(&[&data_layer, &project_layer]);
    let mut enabled = BTreeMap::new();
    let mut missing = Vec::new();
    for (id, flag) in merged {
        if registry.plugins.contains_key(&id) {
            enabled.insert(id, flag);
        } else {
            missing.push(id);
        }
    }
    missing.sort();
    Ok((enabled, missing))
}

/// 把用户层（数据目录 `settings.json`）的 `enabledPlugins` 中某插件置为指定
/// 布尔；其他字段与既有键保留，文件缺失时创建。桌面启停与 CLI enable/disable
/// 共用此写回语义。
pub fn set_user_enabled_flag(data_dir: &Path, id: &str, enabled: bool) -> AppResult<()> {
    if !is_plugin_id(id) {
        return Err(err(format!("插件标识无效: {id}（应为 插件名@市场名）")));
    }
    let path = data_dir.join("settings.json");
    let mut settings: serde_json::Value = match std::fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str(&text)
            .map_err(|e| err(format!("settings.json 不是有效 JSON: {e}")))?,
        Err(_) => serde_json::json!({}),
    };
    let object = settings
        .as_object_mut()
        .ok_or_else(|| err("settings.json 必须是 JSON 对象"))?;
    let table = object
        .entry(ENABLED_KEY)
        .or_insert_with(|| serde_json::json!({}));
    table
        .as_object_mut()
        .ok_or_else(|| err("enabledPlugins 必须是 JSON 对象"))?
        .insert(id.to_string(), serde_json::Value::from(enabled));
    let bytes = serde_json::to_vec_pretty(&settings)
        .map_err(|e| err(format!("settings.json 序列化失败: {e}")))?;
    std::fs::create_dir_all(data_dir).map_err(|e| err(format!("创建数据目录失败: {e}")))?;
    std::fs::write(&path, bytes).map_err(|e| err(format!("写入 settings.json 失败: {e}")))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn plugin_id_shape() {
        assert!(is_plugin_id("demo@m1"));
        assert!(is_plugin_id("pyright-lsp@official-market"));
        assert!(!is_plugin_id("demo"));
        assert!(!is_plugin_id("Bad@m1"));
        assert!(!is_plugin_id("demo@M1"));
        assert!(!is_plugin_id("@m1"));
        assert!(!is_plugin_id("a@b@c"));
    }

    #[test]
    fn merge_later_layers_override() {
        let l1 = json!({"a@m1": true, "b@m1": true, "junk": true, "bad key@m": "x"});
        let l2 = json!({"a@m1": false, "c@m2": true});
        let merged = merge_enabled_plugins(&[&l1, &l2]);
        assert_eq!(merged.get("a@m1"), Some(&false), "后层覆盖前层");
        assert_eq!(merged.get("b@m1"), Some(&true));
        assert_eq!(merged.get("c@m2"), Some(&true));
        assert!(!merged.contains_key("junk"), "非法键忽略");
        assert_eq!(merged.len(), 3);
    }

    #[test]
    fn merge_missing_field_is_empty() {
        let merged = merge_enabled_plugins(&[&json!({"other": 1}), &json!({})]);
        assert!(merged.is_empty());
    }

    #[test]
    fn read_layer_handles_missing_file_and_field() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(
            read_enabled_layer(&tmp.path().join("settings.json")),
            json!({})
        );
        let file = tmp.path().join("settings.json");
        std::fs::write(&file, r#"{"other": 1}"#).unwrap();
        assert_eq!(read_enabled_layer(&file), json!({}));
        std::fs::write(&file, r#"{"enabledPlugins": {"a@m": true}}"#).unwrap();
        assert_eq!(read_enabled_layer(&file), json!({"a@m": true}));
    }

    #[test]
    fn effective_merges_project_over_data_dir_and_reconciles() {
        let data = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join(".rh")).unwrap();
        std::fs::write(
            data.path().join("settings.json"),
            r#"{"enabledPlugins": {"a@m": true, "b@m": true, "ghost@m": true}}"#,
        )
        .unwrap();
        std::fs::write(
            root.path().join(".rh").join(".settings.json"),
            r#"{"enabledPlugins": {"a@m": false}}"#,
        )
        .unwrap();
        let mut registry = InstalledRegistry::default();
        registry.record("a@m", sample_entry());
        registry.record("b@m", sample_entry());
        let (enabled, missing) =
            effective_enabled_plugins(data.path(), Some(root.path()), &registry).unwrap();
        assert_eq!(enabled.get("a@m"), Some(&false), "项目层覆盖");
        assert_eq!(enabled.get("b@m"), Some(&true));
        assert_eq!(missing, vec!["ghost@m".to_string()], "未安装项剔除并返回");
        assert!(!enabled.contains_key("ghost@m"));
    }

    #[test]
    fn effective_works_without_workspace_root() {
        let data = tempfile::tempdir().unwrap();
        std::fs::write(
            data.path().join("settings.json"),
            r#"{"enabledPlugins": {"a@m": true}}"#,
        )
        .unwrap();
        let registry = InstalledRegistry::default();
        let (enabled, missing) = effective_enabled_plugins(data.path(), None, &registry).unwrap();
        assert!(enabled.is_empty(), "未安装项不进有效启用集");
        assert_eq!(missing, vec!["a@m".to_string()]);
    }

    #[test]
    fn set_user_enabled_flag_creates_updates_and_preserves_fields() {
        let tmp = tempfile::tempdir().unwrap();
        // 文件缺失时创建并写入
        set_user_enabled_flag(tmp.path(), "a@m", true).unwrap();
        assert_eq!(
            read_enabled_layer(&tmp.path().join("settings.json")),
            json!({"a@m": true})
        );
        // 覆盖既有键，保留其他字段与键
        std::fs::write(
            tmp.path().join("settings.json"),
            r#"{"cli":{"x":1},"enabledPlugins":{"a@m":true,"b@m":false}}"#,
        )
        .unwrap();
        set_user_enabled_flag(tmp.path(), "a@m", false).unwrap();
        let value: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(tmp.path().join("settings.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(value["enabledPlugins"]["a@m"], json!(false));
        assert_eq!(value["enabledPlugins"]["b@m"], json!(false));
        assert_eq!(value["cli"]["x"], json!(1));
        // 非法标识报错
        let e = set_user_enabled_flag(tmp.path(), "bad id", true).unwrap_err();
        assert!(e.message.contains("插件标识"));
        // settings.json 非对象报错
        std::fs::write(tmp.path().join("settings.json"), "[]").unwrap();
        let e2 = set_user_enabled_flag(tmp.path(), "a@m", true).unwrap_err();
        assert!(e2.message.contains("settings.json"));
    }

    fn sample_entry() -> super::super::registry::InstalledEntry {
        super::super::registry::InstalledEntry {
            scope: super::super::registry::InstalledScope::User,
            install_path: "cache/m/a/1".into(),
            version: "1".into(),
            installed_at: "t".into(),
            last_updated: "t".into(),
            git_commit_sha: None,
        }
    }
}
