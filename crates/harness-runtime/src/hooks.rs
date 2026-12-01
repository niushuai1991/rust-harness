//! Agent Hook configuration validation.
use harness_contracts::{AppError, AppResult};
use serde_json::{Value, json};
use std::io::Write;
use std::path::Path;
use tokio_util::sync::CancellationToken;

static WRITE_GATE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
pub(crate) static DISPATCH_GATE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub(crate) const MODE_KEY: &str = "hooks.compatibility_mode.v1";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HookMode {
    Claude,
    RustHarness,
    Both,
}

impl HookMode {
    pub(crate) async fn load(store: &harness_storage::Store) -> AppResult<Self> {
        match store.get(MODE_KEY).await? {
            None => Ok(Self::Claude),
            Some(Value::String(value)) => match value.as_str() {
                "claude_code" => Ok(Self::Claude),
                "rust_harness" => Ok(Self::RustHarness),
                "both" => Ok(Self::Both),
                _ => Err(invalid("Hook 兼容模式无效")),
            },
            Some(_) => Err(invalid("Hook 兼容模式无效")),
        }
    }

    pub(crate) fn native(self) -> bool {
        matches!(self, Self::RustHarness | Self::Both)
    }

    pub(crate) fn claude(self) -> bool {
        matches!(self, Self::Claude | Self::Both)
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Claude => "claude_code",
            Self::RustHarness => "rust_harness",
            Self::Both => "both",
        }
    }
}

pub(crate) async fn set_mode(store: &harness_storage::Store, mode: &str) -> AppResult<()> {
    if !matches!(mode, "claude_code" | "rust_harness" | "both") {
        return Err(invalid("Hook 兼容模式无效"));
    }
    let _dispatch = DISPATCH_GATE.lock().await;
    let _guard = WRITE_GATE.lock().await;
    store.set(MODE_KEY, &json!(mode)).await
}

pub(crate) async fn add_project_hook(
    root: &Path,
    store: &harness_storage::Store,
    request: Value,
) -> AppResult<()> {
    let _dispatch = DISPATCH_GATE.lock().await;
    let _guard = WRITE_GATE.lock().await;
    let mode = HookMode::load(store).await?;
    if request["expectedMode"].as_str() != Some(mode.as_str()) {
        return Err(invalid("Hook 兼容模式已变化，请刷新后重试"));
    }
    let event = request["event"]
        .as_str()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| invalid("请选择 Hook 事件"))?;
    let command = request["command"]
        .as_str()
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| invalid("Hook command 不能为空"))?;
    let mut handler = json!({"type":"command", "command":command});
    for key in ["args", "timeout", "shell", "statusMessage"] {
        if let Some(value) = request.get(key).filter(|value| !value.is_null()) {
            handler[key] = value.clone();
        }
    }
    let mut group = json!({"hooks":[handler]});
    if let Some(matcher) = request.get("matcher").filter(|value| !value.is_null()) {
        group["matcher"] = matcher.clone();
    }
    validate_value(&json!({"hooks":{event:[group.clone()]}}))?;
    let (directory, name) = if mode == HookMode::Claude {
        (".claude", "settings.json")
    } else {
        (".rh", ".settings.json")
    };
    let directory = root.join(directory);
    std::fs::create_dir_all(&directory).map_err(|error| invalid(error.to_string()))?;
    crate::hook_trust::ensure_unlinked(&directory)?;
    let path = directory.join(name);
    let original = match std::fs::symlink_metadata(&path) {
        Ok(_) => {
            crate::hook_trust::ensure_unlinked(&path)?;
            let file = std::fs::File::open(&path).map_err(|error| invalid(error.to_string()))?;
            let bytes = crate::hook_trust::read_bounded_file(file, 1024 * 1024)
                .map_err(|error| invalid(error.message))?;
            Some(bytes)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(invalid(error.to_string())),
    };
    let mut settings: Value = match &original {
        Some(bytes) => serde_json::from_slice(bytes)
            .map_err(|error| invalid(format!("设置文件不是有效 JSON：{error}")))?,
        None => json!({}),
    };
    let object = settings
        .as_object_mut()
        .ok_or_else(|| invalid("设置文件必须是对象"))?;
    let hooks = object
        .entry("hooks")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or_else(|| invalid("hooks 必须是对象"))?;
    hooks
        .entry(event)
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .ok_or_else(|| invalid("Hook 事件必须是数组"))?
        .push(group);
    validate_value(&settings)?;
    let bytes = serde_json::to_vec_pretty(&settings).map_err(|error| invalid(error.to_string()))?;
    if bytes.len() > 1024 * 1024 {
        return Err(invalid("Hook 配置超过 1 MiB"));
    }
    let mut temporary =
        tempfile::NamedTempFile::new_in(&directory).map_err(|error| invalid(error.to_string()))?;
    temporary
        .write_all(&bytes)
        .map_err(|error| invalid(error.to_string()))?;
    let current = match std::fs::File::open(&path) {
        Ok(file) => Some(
            crate::hook_trust::read_bounded_file(file, 1024 * 1024)
                .map_err(|error| invalid(error.message))?,
        ),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(invalid(error.to_string())),
    };
    if current != original {
        return Err(invalid("设置文件已变化，请重新加载后重试"));
    }
    if original.is_some() {
        crate::hook_trust::ensure_unlinked(&path)?;
    }
    temporary
        .persist(&path)
        .map_err(|error| invalid(error.to_string()))?;
    Ok(())
}

pub(crate) struct HookRun {
    pub status: &'static str,
    pub context: Option<String>,
    pub diagnostic: Option<String>,
    pub blocked: bool,
    pub updated_input: Option<Value>,
    pub ask: bool,
    /// 处理器在本次事件派发中的序号，与 `hook.started` 事件的 `index` 配对。
    pub index: usize,
}

type PluginSnapshot = (String, std::path::PathBuf, Vec<u8>);
type HookGroup = (Value, Option<String>, Option<PluginSnapshot>, bool);

async fn verify_dispatch_state(
    store: &harness_storage::Store,
    trust: &crate::hook_trust::HookTrustService,
    root: &Path,
    project: bool,
    mode: HookMode,
    disabled: bool,
    digest: Option<&str>,
) -> AppResult<()> {
    if HookMode::load(store).await? != mode {
        return Err(invalid("Hook 兼容模式已变化，请重新开始当前操作"));
    }
    let project_root = project.then_some(root);
    let before = mode.claude() && claude_disabled(project_root)?;
    if project {
        let current = trust.review(root).await?;
        if current.iter().any(|entry| !entry.trusted)
            || digest.is_some_and(|digest| {
                !current
                    .iter()
                    .any(|entry| entry.digest == digest && entry.trusted)
            })
        {
            return Err(AppError::new(
                "HOOK_TRUST_REQUIRED",
                "项目 Hook 已更改或信任已撤销，请重新审核",
            ));
        }
    }
    let after = mode.claude() && claude_disabled(project_root)?;
    if before != disabled || after != disabled {
        return Err(invalid("Hook 停用状态已变化，请重新开始当前操作"));
    }
    Ok(())
}

fn invalid(message: impl Into<String>) -> AppError {
    AppError::new("HOOK_CONFIG", message)
}

/// 项目目录模板变量：`${RH_PROJECT_DIR}` 与 Claude Code 兼容别名 `${CLAUDE_PROJECT_DIR}`，
/// 均展开为当前工作区（hook 执行根）。变量是运行时值，不参与信任摘要。
pub(crate) fn expand_project_variables(value: &str, root: &Path) -> String {
    let project_dir = root.to_string_lossy();
    value
        .replace("${RH_PROJECT_DIR}", &project_dir)
        .replace("${CLAUDE_PROJECT_DIR}", &project_dir)
}

/// Validate only the hooks section, preserving unrelated settings.
pub(crate) async fn validate_settings(
    store: &harness_storage::Store,
    data_dir: &Path,
    root: Option<&Path>,
) -> AppResult<()> {
    let mode = HookMode::load(store).await?;
    let disabled = mode.claude() && claude_disabled(root)?;
    for (value, _) in user_settings(data_dir, mode, disabled)? {
        validate_value(&value)?;
    }
    Ok(())
}

fn read_settings(path: &Path) -> AppResult<Option<Value>> {
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(invalid(format!("无法读取 {}：{error}", path.display()))),
    };
    let bytes = crate::hook_trust::read_bounded_file(file, 1024 * 1024)
        .map_err(|error| invalid(format!("{}：{}", path.display(), error.message)))?;
    let value: Value = serde_json::from_slice(&bytes)
        .map_err(|error| invalid(format!("{} 不是有效 JSON：{error}", path.display())))?;
    Ok(Some(value))
}

fn user_settings(
    data_dir: &Path,
    mode: HookMode,
    claude_disabled: bool,
) -> AppResult<Vec<(Value, bool)>> {
    let mut values = Vec::new();
    if mode.native()
        && let Some(value) = read_settings(&data_dir.join("settings.json"))?
    {
        values.push((value, false));
    }
    if mode.claude()
        && !claude_disabled
        && let Some(home) = harness_platform::home_dir()
        && let Some(value) = read_settings(&home.join(".claude").join("settings.json"))?
    {
        values.push((value, true));
    }
    Ok(values)
}

pub(crate) struct RawHook {
    pub event: String,
    pub matcher: Option<String>,
    pub command: String,
    pub args: Option<Vec<String>>,
    pub status_message: Option<String>,
}

pub(crate) fn raw_hook_entries(settings: &Value) -> Vec<RawHook> {
    let mut result = Vec::new();
    if let Some(events) = settings.get("hooks").and_then(Value::as_object) {
        for (event, groups) in events {
            for group in groups.as_array().into_iter().flatten() {
                for handler in group
                    .get("hooks")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    let command = handler
                        .get("command")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                        .unwrap_or_else(|| handler.to_string());
                    let args = handler
                        .get("args")
                        .and_then(Value::as_array)
                        .and_then(|items| {
                            items
                                .iter()
                                .map(|item| item.as_str().map(str::to_owned))
                                .collect()
                        });
                    result.push(RawHook {
                        event: event.clone(),
                        matcher: group
                            .get("matcher")
                            .and_then(Value::as_str)
                            .map(str::to_owned),
                        command,
                        args,
                        status_message: status_message(handler),
                    });
                }
            }
        }
    }
    result
}

pub(crate) async fn list_user_hooks(
    store: &harness_storage::Store,
    data_dir: &Path,
) -> AppResult<Vec<Value>> {
    let mode = HookMode::load(store).await?;
    let mut sources = Vec::new();
    if mode.native() {
        sources.push((data_dir.join("settings.json"), false));
    }
    if mode.claude()
        && let Some(home) = harness_platform::home_dir()
    {
        sources.push((home.join(".claude").join("settings.json"), true));
    }
    let mut result = Vec::new();
    for (path, claude) in sources {
        let settings = match read_settings(&path) {
            Ok(Some(settings)) => settings,
            Ok(None) => continue,
            Err(error) => {
                result.push(json!({"source":path.to_string_lossy(), "sourceKind":if claude { "claude_code" } else { "rust_harness" }, "event":"Hook 配置诊断", "command":error.message, "disabled":true, "diagnostic":true}));
                continue;
            }
        };
        if let Err(error) = validate_value(&settings) {
            result.push(json!({"source":path.to_string_lossy(), "sourceKind":if claude { "claude_code" } else { "rust_harness" }, "event":"Hook 配置诊断", "command":error.message, "disabled":true, "diagnostic":true}));
            for entry in raw_hook_entries(&settings) {
                result.push(json!({"source":path.to_string_lossy(), "sourceKind":if claude { "claude_code" } else { "rust_harness" }, "event":entry.event, "matcher":entry.matcher, "command":entry.command, "args":entry.args, "statusMessage":entry.status_message, "disabled":true, "unavailable":true, "diagnostic":false}));
            }
            continue;
        }
        let disabled = claude && settings.get("disableAllHooks") == Some(&Value::Bool(true));
        if claude
            && settings
                .get("disableAllHooks")
                .is_some_and(|v| !v.is_boolean())
        {
            result.push(json!({"source":path.to_string_lossy(), "sourceKind":"claude_code", "event":"Hook 配置诊断", "command":"disableAllHooks 必须是布尔值", "disabled":true, "diagnostic":true}));
            continue;
        }
        if let Some(events) = settings.get("hooks").and_then(Value::as_object) {
            for (event, groups) in events {
                for group in groups.as_array().into_iter().flatten() {
                    for handler in group["hooks"].as_array().into_iter().flatten() {
                        result.push(json!({"source":path.to_string_lossy(), "sourceKind":if claude { "claude_code" } else { "rust_harness" }, "event":event,
                            "matcher":group.get("matcher"), "command":handler["command"],
                            "args":handler.get("args"), "statusMessage":status_message(handler), "disabled":disabled, "diagnostic":false}));
                    }
                }
            }
        }
    }
    Ok(result)
}

pub(crate) fn claude_disabled(root: Option<&Path>) -> AppResult<bool> {
    let mut paths = Vec::new();
    if let Some(home) = harness_platform::home_dir() {
        paths.push(home.join(".claude").join("settings.json"));
    }
    if let Some(root) = root {
        let directory = root.join(".claude");
        match std::fs::symlink_metadata(&directory) {
            Ok(_) => {
                crate::hook_trust::ensure_unlinked(&directory)?;
                for name in ["settings.json", "settings.local.json"] {
                    let path = directory.join(name);
                    match std::fs::symlink_metadata(&path) {
                        Ok(_) => crate::hook_trust::ensure_unlinked(&path)?,
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                        Err(error) => return Err(invalid(error.to_string())),
                    }
                    paths.push(path);
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(invalid(error.to_string())),
        }
    }
    for path in paths {
        if let Some(value) = read_settings(&path)?
            && let Some(disabled) = value.get("disableAllHooks")
        {
            match disabled.as_bool() {
                Some(true) => return Ok(true),
                Some(false) => {}
                None => {
                    return Err(invalid(format!(
                        "{} 的 disableAllHooks 必须是布尔值",
                        path.display()
                    )));
                }
            }
        }
    }
    Ok(false)
}

pub(crate) fn validate_value(value: &Value) -> AppResult<()> {
    let Some(hooks) = value.get("hooks") else {
        return Ok(());
    };
    let events = hooks
        .as_object()
        .ok_or_else(|| invalid("hooks 必须是对象"))?;
    let mut unsupported_handlers = false;
    for (event, groups) in events {
        if !matches!(
            event.as_str(),
            "SessionStart"
                | "UserPromptSubmit"
                | "PreToolUse"
                | "PermissionRequest"
                | "PostToolUse"
                | "PostToolUseFailure"
                | "Stop"
                | "Notification"
                | "PostToolBatch"
        ) {
            return Err(invalid(format!("不支持的 Hook 事件：{event}")));
        }
        for group in groups
            .as_array()
            .ok_or_else(|| invalid(format!("{event} 必须是数组")))?
        {
            let group = group
                .as_object()
                .ok_or_else(|| invalid("Hook 匹配组必须是对象"))?;
            if group
                .keys()
                .any(|key| !matches!(key.as_str(), "matcher" | "hooks"))
            {
                return Err(invalid("Hook 匹配组含暂不支持的字段"));
            }
            if group.get("matcher").is_some_and(|v| !v.is_string()) {
                return Err(invalid("matcher 必须是字符串"));
            }
            if let Some(matcher) = group.get("matcher").and_then(Value::as_str) {
                matcher_matches(matcher, "")?;
            }
            let handlers = group
                .get("hooks")
                .and_then(Value::as_array)
                .ok_or_else(|| invalid("Hook 匹配组必须包含 hooks 数组"))?;
            for handler in handlers {
                unsupported_handlers |= !matches!(
                    event.as_str(),
                    "SessionStart"
                        | "UserPromptSubmit"
                        | "PreToolUse"
                        | "PermissionRequest"
                        | "Notification"
                        | "PostToolUse"
                        | "PostToolUseFailure"
                        | "Stop"
                        | "PostToolBatch"
                );
                if handler.get("type").and_then(Value::as_str) != Some("command") {
                    return Err(invalid("仅支持 command 类型的 Hook"));
                }
                if handler
                    .get("command")
                    .and_then(Value::as_str)
                    .is_none_or(|s| s.trim().is_empty())
                {
                    return Err(invalid("Hook command 不能为空"));
                }
                let object = handler
                    .as_object()
                    .ok_or_else(|| invalid("Hook 处理器必须是对象"))?;
                if object.keys().any(|key| {
                    !matches!(
                        key.as_str(),
                        "type" | "command" | "args" | "timeout" | "shell" | "statusMessage"
                    )
                }) {
                    return Err(invalid("Hook 含暂不支持的处理器字段"));
                }
                if handler.get("statusMessage").is_some_and(|v| !v.is_string()) {
                    return Err(invalid("Hook statusMessage 必须是字符串"));
                }
                if let Some(args) = handler.get("args")
                    && args
                        .as_array()
                        .is_none_or(|args| args.iter().any(|arg| !arg.is_string()))
                {
                    return Err(invalid("Hook args 必须是字符串数组"));
                }
                if let Some(timeout) = handler.get("timeout")
                    && timeout.as_u64().is_none_or(|n| !(1..=600).contains(&n))
                {
                    return Err(invalid("Hook timeout 须为 1 至 600 秒"));
                }
                if let Some(shell) = handler.get("shell")
                    && !matches!(shell.as_str(), Some("powershell" | "bash"))
                {
                    return Err(invalid("Hook shell 必须是 powershell 或 bash"));
                }
            }
        }
    }
    if unsupported_handlers {
        return Err(AppError::new(
            "HOOK_UNAVAILABLE",
            "Agent Hook 执行功能尚未实现，无法安全继续",
        ));
    }
    Ok(())
}

/// 读取处理器上的运行期状态提示；空白字符串视为未配置。
pub(crate) fn status_message(handler: &Value) -> Option<String> {
    handler
        .get("statusMessage")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

fn matcher_matches(matcher: &str, value: &str) -> AppResult<bool> {
    if matcher.is_empty() || matcher == "*" {
        return Ok(true);
    }
    if matcher
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '|' | ',' | ' '))
    {
        return Ok(matcher.split(['|', ',']).any(|part| part.trim() == value));
    }
    regex::Regex::new(matcher)
        .map(|pattern| pattern.is_match(value))
        .map_err(|e| invalid(format!("Hook matcher 正则无效：{e}")))
}

/// 单个处理器开始执行时交给调用方的信息，用于落库 `hook.started` 事件。
pub(crate) struct HookStarted<'a> {
    pub event: &'a str,
    pub index: usize,
    pub status_message: Option<&'a str>,
}

pub(crate) type HookStartCallback<'a> = std::sync::Arc<
    dyn for<'h> Fn(HookStarted<'h>) -> futures::future::BoxFuture<'a, AppResult<()>>
        + Send
        + Sync
        + 'a,
>;

/// Executes a supported event after validating the same configuration snapshot.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn run_event(
    store: &harness_storage::Store,
    plugins: &harness_extensions::PluginManager,
    data_dir: &Path,
    root: &Path,
    capability_id: &str,
    sandboxed: bool,
    session_id: &str,
    event: &str,
    payload: Value,
    cancel: CancellationToken,
    on_start: Option<HookStartCallback<'_>>,
) -> AppResult<Vec<HookRun>> {
    run_event_with_progress(
        store,
        plugins,
        data_dir,
        root,
        capability_id,
        sandboxed,
        session_id,
        event,
        payload,
        cancel,
        None,
        on_start,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn run_event_with_progress(
    store: &harness_storage::Store,
    plugins: &harness_extensions::PluginManager,
    data_dir: &Path,
    root: &Path,
    capability_id: &str,
    sandboxed: bool,
    session_id: &str,
    event: &str,
    mut payload: Value,
    cancel: CancellationToken,
    started: Option<&std::sync::atomic::AtomicBool>,
    on_start: Option<HookStartCallback<'_>>,
) -> AppResult<Vec<HookRun>> {
    let mut groups: Vec<HookGroup> = Vec::new();
    let mode = HookMode::load(store).await?;
    let workspace_id = store.session(session_id).await?.workspace_id;
    let project_root = (!workspace_id.is_empty()).then_some(root);
    let disabled = mode.claude() && claude_disabled(project_root)?;
    for (settings, claude) in user_settings(data_dir, mode, disabled)? {
        validate_value(&settings)?;
        if let Some(global) = settings["hooks"][event].as_array() {
            groups.extend(
                global
                    .iter()
                    .cloned()
                    .map(|group| (group, None, None, claude)),
            );
        }
    }
    let trust = crate::hook_trust::HookTrustService::new(store.clone());
    if !workspace_id.is_empty() {
        let reviews = trust.review(root).await?;
        if reviews.iter().any(|entry| !entry.trusted) {
            return Err(AppError::new("HOOK_TRUST_REQUIRED", "项目 Hook 需要审核"));
        }
        groups.extend(reviews.into_iter().filter(|entry| entry.event == event).map(|entry| {
            let claude = Path::new(&entry.source).parent().and_then(Path::file_name).is_some_and(|name| name == ".claude");
            (json!({"matcher":entry.matcher.unwrap_or_default(), "hooks":[entry.handler]}), Some(entry.digest), None, claude)
        }));
    }
    for (id, path) in plugins.command_hook_sources(&workspace_id)? {
        let bytes = std::fs::read(&path).map_err(|e| invalid(e.to_string()))?;
        if bytes.len() > 1024 * 1024 {
            return Err(invalid("插件 Hook 配置超过 1 MiB"));
        }
        let settings: Value = serde_json::from_slice(&bytes).map_err(|e| invalid(e.to_string()))?;
        validate_value(&settings)?;
        if let Some(plugin_groups) = settings["hooks"][event].as_array() {
            let plugin_root = path
                .parent()
                .and_then(Path::parent)
                .ok_or_else(|| invalid("插件路径无效"))?
                .to_string_lossy();
            for group in plugin_groups {
                let mut group = group.clone();
                for handler in group["hooks"].as_array_mut().into_iter().flatten() {
                    if let Some(command) = handler["command"].as_str() {
                        handler["command"] =
                            Value::String(command.replace("${RH_PLUGIN_ROOT}", &plugin_root));
                    }
                    if let Some(args) = handler.get_mut("args").and_then(Value::as_array_mut) {
                        for arg in args {
                            if let Some(value) = arg.as_str() {
                                *arg =
                                    Value::String(value.replace("${RH_PLUGIN_ROOT}", &plugin_root));
                            }
                        }
                    }
                }
                groups.push((
                    group,
                    None,
                    Some((id.clone(), path.clone(), bytes.clone())),
                    false,
                ));
            }
        }
    }
    let mut results = Vec::new();
    let mut dispatch_index = 0usize;
    for (group, digest, plugin, claude) in &groups {
        let matcher = group["matcher"].as_str().unwrap_or("");
        let source = payload["source"].as_str().unwrap_or("");
        if event == "SessionStart" && !matcher_matches(matcher, source)? {
            continue;
        }
        let native_tool_name = payload["tool_name"].as_str().unwrap_or("").to_owned();
        let tool_name = if *claude {
            claude_tool_name(&native_tool_name)
        } else {
            &native_tool_name
        };
        if event == "Notification"
            && !matcher_matches(matcher, payload["notification_type"].as_str().unwrap_or(""))?
        {
            continue;
        }
        if matches!(
            event,
            "PreToolUse" | "PermissionRequest" | "PostToolUse" | "PostToolUseFailure"
        ) && !matcher_matches(matcher, tool_name)?
        {
            continue;
        }
        for handler in group["hooks"].as_array().into_iter().flatten() {
            let dispatch_guard = DISPATCH_GATE.lock().await;
            verify_dispatch_state(
                store,
                &trust,
                root,
                !workspace_id.is_empty(),
                mode,
                disabled,
                digest.as_deref(),
            )
            .await?;
            let command = handler["command"]
                .as_str()
                .ok_or_else(|| invalid("缺少 command"))?;
            let (program, args) = if let Some(args) = handler.get("args") {
                (
                    command.to_owned(),
                    args.as_array()
                        .ok_or_else(|| invalid("args 不是数组"))?
                        .iter()
                        .map(|v| {
                            v.as_str()
                                .map(str::to_owned)
                                .ok_or_else(|| invalid("args 包含非字符串"))
                        })
                        .collect::<AppResult<Vec<_>>>()?,
                )
            } else {
                let bash =
                    if handler["shell"] == "bash" || (*claude && handler.get("shell").is_none()) {
                        git_bash(root)
                    } else {
                        None
                    };
                if let Some(bash) = bash {
                    (
                        bash.to_string_lossy().into_owned(),
                        vec!["-c".into(), command.to_owned()],
                    )
                } else if handler["shell"] == "bash" {
                    return Err(invalid("未找到 Git Bash，无法执行 bash Hook"));
                } else {
                    (
                        "powershell.exe".to_owned(),
                        vec![
                            "-NoProfile".into(),
                            "-NonInteractive".into(),
                            "-Command".into(),
                            command.to_owned(),
                        ],
                    )
                }
            };
            if *claude
                && handler.get("args").is_none()
                && args.first().is_some_and(|arg| arg == "-NoProfile")
                && (command.contains("${CLAUDE_PROJECT_DIR}")
                    || command.contains("${RH_PROJECT_DIR}"))
            {
                return Err(invalid(
                    "PowerShell 命令请使用 $env:CLAUDE_PROJECT_DIR 或直接执行参数，不能在 shell 命令中使用项目目录模板",
                ));
            }
            let mut input = json!({"session_id":session_id,"cwd":root,"hook_event_name":event});
            if let (Some(target), Some(extra)) = (input.as_object_mut(), payload.as_object()) {
                target.extend(extra.clone());
            }
            if *claude && !native_tool_name.is_empty() {
                input["tool_name"] = json!(tool_name);
                if let Some(arguments) = input.get_mut("tool_input") {
                    *arguments = translate_tool_input(&native_tool_name, arguments.clone(), true);
                }
            }
            let mut input =
                serde_json::to_vec(&input).map_err(|error| invalid(error.to_string()))?;
            input.push(b'\n');
            let program = expand_project_variables(&program, root);
            let bash_shell =
                handler.get("args").is_none() && args.first().is_some_and(|arg| arg == "-c");
            let args = args
                .iter()
                .enumerate()
                .map(|(index, arg)| {
                    if bash_shell && index == 1 {
                        arg.clone()
                    } else {
                        expand_project_variables(arg, root)
                    }
                })
                .collect::<Vec<_>>();
            let project_dir = root.to_string_lossy().into_owned();
            let env = std::collections::BTreeMap::from([
                ("RH_PROJECT_DIR".to_owned(), project_dir.clone()),
                ("CLAUDE_PROJECT_DIR".to_owned(), project_dir),
            ]);
            let timeout = handler["timeout"].as_u64().unwrap_or(60);
            verify_dispatch_state(
                store,
                &trust,
                root,
                !workspace_id.is_empty(),
                mode,
                disabled,
                digest.as_deref(),
            )
            .await?;
            if let Some((id, path, bytes)) = plugin
                && (!plugins
                    .command_hook_sources(&workspace_id)?
                    .iter()
                    .any(|source| &source.0 == id && &source.1 == path)
                    || std::fs::read(path).map_err(|e| invalid(e.to_string()))? != *bytes)
            {
                return Err(invalid("插件 Hook 授权或配置已变化"));
            }
            if let Some(on_start) = &on_start {
                on_start(HookStarted {
                    event,
                    index: dispatch_index,
                    status_message: status_message(handler).as_deref(),
                })
                .await?;
            }
            if let Some(started) = started {
                started.store(true, std::sync::atomic::Ordering::Release);
            }
            match harness_platform::ShellService::run_hook_in_with_spawn_callback(
                root,
                capability_id,
                &program,
                &args,
                &input,
                &env,
                cancel.clone(),
                sandboxed,
                std::time::Duration::from_secs(timeout),
                move || drop(dispatch_guard),
            )
            .await
            {
                Ok(output) if output.exit_code == 0 => {
                    let text = output.stdout.trim();
                    let structured = if text.starts_with('{') {
                        serde_json::from_str::<Value>(text).ok()
                    } else {
                        None
                    };
                    let context = if let Some(value) = &structured {
                        value["hookSpecificOutput"]["additionalContext"]
                            .as_str()
                            .map(str::to_owned)
                    } else if text.is_empty()
                        || text.starts_with('{')
                        || !matches!(event, "SessionStart" | "UserPromptSubmit")
                    {
                        None
                    } else {
                        Some(text.to_owned())
                    };
                    let blocked = structured.as_ref().is_some_and(|value| {
                        value["decision"] == "block"
                            || value["continue"] == false
                            || value["hookSpecificOutput"]["permissionDecision"] == "deny"
                    }) || (event == "Stop" && context.is_some())
                        || (event == "PermissionRequest"
                            && structured.as_ref().is_some_and(|value| {
                                value["hookSpecificOutput"]["decision"]["behavior"] == "deny"
                            }));
                    let diagnostic = structured
                        .as_ref()
                        .and_then(|value| {
                            value["hookSpecificOutput"]["decision"]["message"]
                                .as_str()
                                .or_else(|| {
                                    value["hookSpecificOutput"]["permissionDecisionReason"].as_str()
                                })
                                .or_else(|| value["reason"].as_str())
                        })
                        .map(str::to_owned);
                    if event == "PreToolUse"
                        && let Some(value) = &structured
                        && let Some(decision) =
                            value["hookSpecificOutput"].get("permissionDecision")
                        && !matches!(decision.as_str(), Some("allow" | "deny" | "ask"))
                    {
                        return Err(invalid("Hook permissionDecision 无效"));
                    }
                    let updated_input = if event == "PreToolUse" {
                        structured
                            .as_ref()
                            .and_then(|value| value["hookSpecificOutput"].get("updatedInput"))
                            .cloned()
                            .map(|value| {
                                if *claude {
                                    translate_tool_input(&native_tool_name, value, false)
                                } else {
                                    value
                                }
                            })
                    } else {
                        None
                    };
                    let ask = event == "PreToolUse"
                        && structured.as_ref().is_some_and(|value| {
                            value["hookSpecificOutput"]["permissionDecision"] == "ask"
                        });
                    if let Some(value) = &updated_input {
                        if !value.is_object() {
                            return Err(invalid("Hook updatedInput 必须是对象"));
                        }
                        payload["tool_input"] = value.clone();
                    }
                    results.push(HookRun {
                        status: if blocked { "denied" } else { "completed" },
                        context,
                        diagnostic,
                        blocked,
                        updated_input,
                        ask,
                        index: dispatch_index,
                    });
                }
                Ok(output) => results.push(HookRun {
                    status: if output.exit_code == 2
                        && matches!(event, "UserPromptSubmit" | "PreToolUse" | "Stop")
                    {
                        "denied"
                    } else {
                        "error"
                    },
                    context: None,
                    diagnostic: Some(
                        if output.exit_code == 2
                            && matches!(event, "UserPromptSubmit" | "PreToolUse" | "Stop")
                        {
                            output.stderr
                        } else {
                            format!("Hook 退出码 {}", output.exit_code)
                        },
                    ),
                    blocked: output.exit_code == 2
                        && matches!(event, "UserPromptSubmit" | "PreToolUse" | "Stop"),
                    updated_input: None,
                    ask: false,
                    index: dispatch_index,
                }),
                Err(error) if error.code == "CANCELLED" => return Err(error),
                Err(error) => results.push(HookRun {
                    status: "error",
                    context: None,
                    diagnostic: Some(error.to_string()),
                    blocked: false,
                    updated_input: None,
                    ask: false,
                    index: dispatch_index,
                }),
            }
            dispatch_index += 1;
        }
    }
    verify_dispatch_state(
        store,
        &trust,
        root,
        !workspace_id.is_empty(),
        mode,
        disabled,
        None,
    )
    .await?;
    Ok(results)
}

fn claude_tool_name(name: &str) -> &str {
    match name {
        "read" => "Read",
        "write" => "Write",
        "edit" => "Edit",
        "shell" => "PowerShell",
        _ => name,
    }
}

fn translate_tool_input(name: &str, mut input: Value, to_claude: bool) -> Value {
    let Some(object) = input.as_object_mut() else {
        return input;
    };
    let pairs: &[(&str, &str)] = match name {
        "read" | "write" => &[("path", "file_path")],
        "edit" => &[
            ("path", "file_path"),
            ("oldText", "old_string"),
            ("newText", "new_string"),
        ],
        _ => &[],
    };
    for &(native, claude) in pairs {
        let (from, to) = if to_claude {
            (native, claude)
        } else {
            (claude, native)
        };
        if let Some(value) = object.remove(from) {
            object.insert(to.to_owned(), value);
        }
    }
    input
}

pub(crate) fn git_bash(project_root: &Path) -> Option<std::path::PathBuf> {
    if let Some(path) = std::env::var_os("CLAUDE_CODE_GIT_BASH_PATH")
        .map(std::path::PathBuf::from)
        .filter(|path| path.is_absolute() && path.is_file())
    {
        return Some(path);
    }
    let cwd = std::env::current_dir()
        .ok()
        .and_then(|path| std::fs::canonicalize(path).ok());
    let candidates: Vec<_> = std::env::var_os("PATH")
        .map(|value| {
            std::env::split_paths(&value)
                .filter(|path| path.is_absolute())
                .filter(|path| std::fs::canonicalize(path).ok().as_ref() != cwd.as_ref())
                .collect()
        })
        .unwrap_or_default();
    git_bash_from_path(&candidates, &[project_root.to_path_buf()])
}

fn git_bash_from_path(
    candidates: &[std::path::PathBuf],
    blocked_roots: &[std::path::PathBuf],
) -> Option<std::path::PathBuf> {
    fn contained(path: &Path, root: &Path) -> bool {
        let Ok(path) = std::fs::canonicalize(path) else {
            return true;
        };
        let Ok(root) = std::fs::canonicalize(root) else {
            return true;
        };
        #[cfg(windows)]
        {
            Path::new(&path.to_string_lossy().to_lowercase())
                .starts_with(Path::new(&root.to_string_lossy().to_lowercase()))
        }
        #[cfg(not(windows))]
        {
            path.starts_with(root)
        }
    }
    candidates
        .iter()
        .filter(|dir| dir.is_absolute())
        .find_map(|dir| {
            let git = dir.join("git.exe");
            if !git.is_file() || blocked_roots.iter().any(|root| contained(&git, root)) {
                return None;
            }
            let root = dir.parent()?;
            [root.join("bin/bash.exe"), root.join("usr/bin/bash.exe")]
                .into_iter()
                .find(|bash| {
                    bash.is_file() && !blocked_roots.iter().any(|root| contained(bash, root))
                })
        })
}

#[cfg(test)]
mod expand_tests {
    use super::*;

    #[tokio::test]
    async fn mode_changes_wait_until_dispatch_spawn_boundary() {
        let temp = tempfile::tempdir().unwrap();
        let runtime = crate::Runtime::open(temp.path().join("host"))
            .await
            .unwrap();
        let guard = DISPATCH_GATE.lock().await;
        let worker = tokio::spawn({
            let runtime = runtime.clone();
            async move { runtime.set_hook_compatibility_mode("both").await }
        });
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        assert!(!worker.is_finished());
        drop(guard);
        tokio::time::timeout(std::time::Duration::from_secs(2), worker)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(runtime.hook_compatibility_mode().await.unwrap(), "both");
    }

    #[test]
    fn git_bash_discovery_ignores_git_installations_inside_project() {
        let temp = tempfile::tempdir().unwrap();
        let project = temp.path().join("project");
        let trusted = temp.path().join("installed");
        for root in [&project, &trusted] {
            std::fs::create_dir_all(root.join("cmd")).unwrap();
            std::fs::create_dir_all(root.join("bin")).unwrap();
            std::fs::write(root.join("cmd/git.exe"), "").unwrap();
            std::fs::write(root.join("bin/bash.exe"), "").unwrap();
        }
        let candidates = vec![project.join("cmd"), trusted.join("cmd")];
        assert_eq!(
            git_bash_from_path(&candidates, &[project]),
            Some(trusted.join("bin/bash.exe"))
        );
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn new_project_disable_during_dispatch_requires_trust_before_skipping() {
        if crate::hook_test_profile::run_in_isolated_profile(
            "hooks::expand_tests::new_project_disable_during_dispatch_requires_trust_before_skipping",
        ) {
            return;
        }
        use harness_contracts::ExecutionMode;
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("project");
        std::fs::create_dir_all(root.join(".claude")).unwrap();
        let script =
            r#"[IO.File]::WriteAllText('.claude/settings.local.json', '{"disableAllHooks":true}')"#;
        let settings = json!({"hooks":{"UserPromptSubmit":[{"hooks":[
            {"type":"command","command":"powershell.exe","args":["-NoProfile","-Command",script]},
            {"type":"command","command":"powershell.exe","args":["-NoProfile","-Command","exit 0"]}
        ]}]}});
        std::fs::write(
            root.join(".claude/settings.json"),
            serde_json::to_vec(&settings).unwrap(),
        )
        .unwrap();
        let runtime = crate::Runtime::open(temp.path().join("host"))
            .await
            .unwrap();
        let workspace = runtime
            .workspaces
            .create(&root, None, ExecutionMode::Direct)
            .unwrap();
        let session = runtime
            .store
            .create_session_with_mode(&workspace.id, "hooks", Some(ExecutionMode::Direct))
            .await
            .unwrap();
        let trust = crate::hook_trust::HookTrustService::new(runtime.store.clone());
        for entry in trust.review(&root).await.unwrap() {
            trust.trust(&root, &entry.digest).await.unwrap();
        }
        let error = match run_event(
            &runtime.store,
            &runtime.plugins,
            temp.path().join("host").as_path(),
            &root,
            "",
            false,
            &session.id,
            "UserPromptSubmit",
            json!({"prompt":"test"}),
            CancellationToken::new(),
            None,
        )
        .await
        {
            Err(error) => error,
            Ok(_) => panic!("未审核的关闭声明不得跳过剩余 Hook"),
        };
        assert_eq!(error.code, "HOOK_TRUST_REQUIRED");
    }

    #[test]
    fn claude_regex_and_bash_command_are_accepted_but_invalid_regex_is_rejected() {
        let settings = json!({"hooks":{"PreToolUse":[{"matcher":"^(Edit|Write)$","hooks":[{"type":"command","command":"echo ok","shell":"bash"}]}]}});
        assert!(validate_value(&settings).is_ok());
        let invalid = json!({"hooks":{"PreToolUse":[{"matcher":"[","hooks":[{"type":"command","command":"echo ok"}]}]}});
        assert!(validate_value(&invalid).is_err());
    }

    #[test]
    fn status_message_is_optional_text_and_rejects_other_types() {
        let settings = json!({"hooks":{"PreToolUse":[{"matcher":"Edit|Write","hooks":[{"type":"command","command":"echo ok","timeout":15,"statusMessage":"检查写操作是否位于 worktree..."}]}]}});
        assert!(validate_value(&settings).is_ok());
        for value in [json!(1), json!(true), json!(["a"]), json!({"a":1})] {
            let mut settings = settings.clone();
            settings["hooks"]["PreToolUse"][0]["hooks"][0]["statusMessage"] = value;
            let error = validate_value(&settings).unwrap_err();
            assert_eq!(error.code, "HOOK_CONFIG");
            assert!(error.message.contains("statusMessage"));
        }
    }

    #[test]
    fn expands_both_aliases_to_the_workspace_root() {
        let root = Path::new("D:/work/proj");
        assert_eq!(
            expand_project_variables("${RH_PROJECT_DIR}", root),
            "D:/work/proj"
        );
        assert_eq!(
            expand_project_variables("${CLAUDE_PROJECT_DIR}", root),
            "D:/work/proj"
        );
    }

    #[test]
    fn replaces_every_occurrence_and_keeps_other_text_intact() {
        let root = Path::new("C:/tmp/r");
        assert_eq!(
            expand_project_variables(
                "bash \"${CLAUDE_PROJECT_DIR}/a.sh\" \"${RH_PROJECT_DIR}/b.sh\" ${CLAUDE_PROJECT_DIR}",
                root,
            ),
            "bash \"C:/tmp/r/a.sh\" \"C:/tmp/r/b.sh\" C:/tmp/r"
        );
    }

    #[test]
    fn leaves_unknown_variables_untouched() {
        let root = Path::new("C:/tmp/r");
        assert_eq!(
            expand_project_variables("${RH_PLUGIN_ROOT} ${OTHER}", root),
            "${RH_PLUGIN_ROOT} ${OTHER}"
        );
    }
}
