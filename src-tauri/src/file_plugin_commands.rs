//! 文件插件管理的桌面命令层：安装登记、市场管理、启用状态与插件命令展开。
//! 逻辑都在 harness-runtime 的 file_plugins 模块，这里只做参数装配与包装；
//! 返回值统一用 JsonPayload（字段与前端手写 types.ts 镜像）。
use harness_contracts::*;
use harness_runtime::Runtime;
use std::{path::Path, path::PathBuf, sync::Arc};

type Backend<'a> = tauri::State<'a, Arc<Runtime>>;

fn plugins_dir(state: &Runtime) -> PathBuf {
    state.workspaces.data_dir().join("plugins")
}

fn workspace_source_path(state: &Runtime, workspace_id: &str) -> AppResult<PathBuf> {
    Ok(PathBuf::from(state.workspaces.get(workspace_id)?.source_path))
}

/// 已安装插件行：enabled 三态（true/false/null=用户层启用表未声明）。
fn plugin_row(
    plugins_dir: &Path,
    enabled: &std::collections::BTreeMap<String, bool>,
    id: &str,
    entry: &harness_runtime::file_plugins::registry::InstalledEntry,
) -> serde_json::Value {
    let version_dir = plugins_dir.join(&entry.install_path);
    let description = std::fs::read_to_string(version_dir.join(".plugin").join("plugin.json"))
        .ok()
        .and_then(|text| harness_runtime::file_plugins::manifest::PluginManifest::parse(&text).ok())
        .and_then(|manifest| manifest.description);
    serde_json::json!({
        "id": id,
        "version": entry.version,
        "enabled": enabled.get(id),
        "installPath": entry.install_path.display().to_string(),
        "description": description,
    })
}

#[tauri::command]
#[specta::specta]
pub async fn file_plugin_list(state: Backend<'_>) -> AppResult<Vec<JsonPayload>> {
    let state = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        let data_dir = state.workspaces.data_dir().to_path_buf();
        let plugins_dir = data_dir.join("plugins");
        let (registry, _) =
            harness_runtime::file_plugins::registry::InstalledRegistry::load(&plugins_dir)?;
        // 管理页展示用户层声明（设置页是全局入口，不带项目上下文）；
        // 项目层 `.rh/.settings.json` 覆盖只影响会话内的有效启用集。
        let layer =
            harness_runtime::file_plugins::enabled::read_enabled_layer(&data_dir.join("settings.json"));
        let enabled = harness_runtime::file_plugins::enabled::merge_enabled_plugins(&[&layer]);
        Ok(registry
            .plugins
            .iter()
            .filter_map(|(id, entries)| entries.first().map(|entry| (id, entry)))
            .map(|(id, entry)| JsonPayload(plugin_row(&plugins_dir, &enabled, id, entry)))
            .collect())
    })
    .await
    .map_err(|e| AppError::new("DESKTOP", e.to_string()))?
}

#[tauri::command]
#[specta::specta]
pub async fn file_plugin_set_enabled(
    state: Backend<'_>,
    spec: String,
    enabled: bool,
) -> AppResult<()> {
    let state = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        // 启用时要求已安装；禁用允许（分层声明，登记缺失只是不生效）。
        if enabled {
            let (registry, _) = harness_runtime::file_plugins::registry::InstalledRegistry::load(
                &plugins_dir(&state),
            )?;
            if !registry.plugins.contains_key(&spec) {
                return Err(AppError::new(
                    "FILE_PLUGIN_INSTALL",
                    format!("插件 {spec} 未安装"),
                ));
            }
        }
        harness_runtime::file_plugins::enabled::set_user_enabled_flag(
            state.workspaces.data_dir(),
            &spec,
            enabled,
        )
    })
    .await
    .map_err(|e| AppError::new("DESKTOP", e.to_string()))?
}

#[tauri::command]
#[specta::specta]
pub async fn file_plugin_install(state: Backend<'_>, spec: String) -> AppResult<()> {
    let state = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        let plugins_dir = plugins_dir(&state);
        let entry = harness_runtime::file_plugins::install::install_plugin(&plugins_dir, &spec)?;
        harness_runtime::file_plugins::enabled::set_user_enabled_flag(
            state.workspaces.data_dir(),
            &spec,
            true,
        )?;
        tracing::info!(plugin = %spec, version = %entry.version, "桌面安装文件插件");
        Ok(())
    })
    .await
    .map_err(|e| AppError::new("DESKTOP", e.to_string()))?
}

#[tauri::command]
#[specta::specta]
pub async fn file_plugin_uninstall(state: Backend<'_>, spec: String) -> AppResult<()> {
    let state = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        let plugins_dir = plugins_dir(&state);
        harness_runtime::file_plugins::install::uninstall_plugin(&plugins_dir, &spec)?;
        harness_runtime::file_plugins::enabled::set_user_enabled_flag(
            state.workspaces.data_dir(),
            &spec,
            false,
        )
    })
    .await
    .map_err(|e| AppError::new("DESKTOP", e.to_string()))?
}

fn market_row(
    name: &str,
    reg: &harness_runtime::file_plugins::registry::MarketplaceRegistration,
) -> serde_json::Value {
    use harness_runtime::file_plugins::registry::MarketplaceSource;
    let source_label = match &reg.source {
        MarketplaceSource::Github { repo } => format!("github:{repo}"),
        MarketplaceSource::Git { url } => format!("git:{url}"),
        MarketplaceSource::Local { path } => format!("local:{}", path.display()),
    };
    serde_json::json!({
        "name": name,
        "sourceLabel": source_label,
        "location": reg.install_location.display().to_string(),
        "lastUpdated": reg.last_updated,
    })
}

#[tauri::command]
#[specta::specta]
pub async fn file_plugin_market_list(state: Backend<'_>) -> AppResult<Vec<JsonPayload>> {
    let state = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        let known =
            harness_runtime::file_plugins::registry::load_marketplaces(&plugins_dir(&state))?;
        Ok(known
            .iter()
            .map(|(name, reg)| JsonPayload(market_row(name, reg)))
            .collect())
    })
    .await
    .map_err(|e| AppError::new("DESKTOP", e.to_string()))?
}

#[tauri::command]
#[specta::specta]
pub async fn file_plugin_market_add(state: Backend<'_>, source: String) -> AppResult<String> {
    let state = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        let src = harness_runtime::file_plugins::marketplace::parse_market_source(&source)?;
        let reg = harness_runtime::file_plugins::marketplace::add_marketplace(
            &plugins_dir(&state),
            src,
        )?;
        // add_marketplace 拒绝同名市场，登记表里按 install_location 反查市场名。
        let known = harness_runtime::file_plugins::registry::load_marketplaces(&plugins_dir(&state))?;
        Ok(known
            .iter()
            .find(|(_, entry)| entry.install_location == reg.install_location)
            .map(|(name, _)| name.clone())
            .unwrap_or_default())
    })
    .await
    .map_err(|e| AppError::new("DESKTOP", e.to_string()))?
}

#[tauri::command]
#[specta::specta]
pub async fn file_plugin_market_update(
    state: Backend<'_>,
    name: Option<String>,
) -> AppResult<Vec<String>> {
    let state = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        harness_runtime::file_plugins::marketplace::update_marketplace(
            &plugins_dir(&state),
            name.as_deref(),
        )
    })
    .await
    .map_err(|e| AppError::new("DESKTOP", e.to_string()))?
}

#[tauri::command]
#[specta::specta]
pub async fn file_plugin_market_remove(state: Backend<'_>, name: String) -> AppResult<()> {
    let state = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        harness_runtime::file_plugins::marketplace::remove_marketplace(
            &plugins_dir(&state),
            &name,
        )
    })
    .await
    .map_err(|e| AppError::new("DESKTOP", e.to_string()))?
}

#[tauri::command]
#[specta::specta]
pub async fn file_plugin_market_entries(
    state: Backend<'_>,
    market: String,
) -> AppResult<Vec<JsonPayload>> {
    let state = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        let entries = harness_runtime::file_plugins::marketplace::marketplace_entries(
            &plugins_dir(&state),
            &market,
        )?;
        let rows: Vec<serde_json::Value> = entries
            .into_iter()
            .map(|entry| {
                serde_json::to_value(entry)
                    .map_err(|e| AppError::new("DESKTOP", format!("市场条目序列化失败: {e}")))
            })
            .collect::<AppResult<Vec<_>>>()?;
        Ok(rows.into_iter().map(JsonPayload).collect())
    })
    .await
    .map_err(|e| AppError::new("DESKTOP", e.to_string()))?
}

/// 当前项目生效的插件斜杠命令（composer 补全菜单数据源）。
#[tauri::command]
#[specta::specta]
pub async fn file_plugin_commands(
    state: Backend<'_>,
    workspace_id: String,
) -> AppResult<Vec<JsonPayload>> {
    let state = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        let data_dir = state.workspaces.data_dir().to_path_buf();
        let root = workspace_source_path(&state, &workspace_id)?;
        let commands = harness_runtime::file_plugins::active::active_commands(
            &data_dir,
            Some(Path::new(&root)),
        )?;
        Ok(commands
            .into_iter()
            .map(|command| {
                JsonPayload(serde_json::json!({
                    "plugin": command.plugin,
                    "name": command.name,
                    "fullName": command.full_name,
                    "description": command.description,
                }))
            })
            .collect())
    })
    .await
    .map_err(|e| AppError::new("DESKTOP", e.to_string()))?
}

/// `/插件名:命令名 参数` 展开为提示词；未命中返回 null（调用方按普通消息发送）。
#[tauri::command]
#[specta::specta]
pub async fn file_plugin_expand(
    state: Backend<'_>,
    workspace_id: String,
    input: String,
) -> AppResult<Option<String>> {
    let state = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        let data_dir = state.workspaces.data_dir().to_path_buf();
        let root = workspace_source_path(&state, &workspace_id)?;
        harness_runtime::file_plugins::active::expand_active_command(
            &data_dir,
            Some(Path::new(&root)),
            &input,
        )
    })
    .await
    .map_err(|e| AppError::new("DESKTOP", e.to_string()))?
}
