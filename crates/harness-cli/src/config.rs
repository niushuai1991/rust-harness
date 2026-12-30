//! `harness config`：用户配置键的读取与保存（settings KV 白名单）。
//!
//! 白名单外的键在入口处一律拒绝（内部状态与凭据类键不开放，拒绝与键是否有值
//! 无关）；`app.proxy` 与 `remote.server_url` 的 URL 含认证信息时仅显示打码，
//! 存储保留真实值（运行时连接需要）。
use crate::manage;
use harness_contracts::{AppError, AppResult, ApprovalPolicy, ProxySettings};
use harness_runtime::Runtime;
use serde_json::{Value, json};
use std::sync::Arc;

/// 白名单键与说明（顺序即 list 输出顺序，`--describe` 用作行尾注释）；
/// 新增键须确认不含凭据。
const KEYS: &[(&str, &str)] = &[
    (
        "cli.default_model",
        "run/ACP 未指定模型时的默认模型 ID（models default 同键）",
    ),
    (
        "cli.default_effort",
        "默认推理档位，无效值按所选模型档位回落",
    ),
    (
        "cli.default_preset",
        "run/ACP 未指定预设时的默认预设 ID（presets default 同键）",
    ),
    (
        "app.default_approval_mode",
        "默认权限模式 ask|edit|auto|never|guarded（缺省 ask）",
    ),
    (
        "app.token_budget_limit",
        "每条用户消息的 Token 预算上限（缺省 1000000）",
    ),
    ("app.tool_concurrency", "工具批次并发调度开关（缺省 true）"),
    ("app.tool_concurrency_limit", "工具并发上限 1–16（缺省 8）"),
    (
        "app.tool_timeout_secs",
        "工具执行时限秒数 5–3600（缺省 120）",
    ),
    ("app.auto_memory", "工作区自动记忆开关（缺省 true）"),
    ("app.auto_compaction", "请求前自动压缩开关（缺省 true）"),
    (
        "app.http_connection_reuse",
        "模型请求 HTTP 连接复用开关（缺省 true）",
    ),
    (
        "app.proxy",
        "代理设置 {\"mode\":\"direct|system|custom\",\"url\"}（缺省跟随系统）",
    ),
    (
        "hooks.compatibility_mode.v1",
        "Hook 兼容模式 claude_code|rust_harness|both（缺省 claude_code）",
    ),
    (
        "remote.server_url",
        "服务模式中转地址（serve --relay 同键）",
    ),
];

/// 与 src-tauri/src/commands.rs 重复的键常量；改动需两处同步。
const APPROVAL_MODE_KEY: &str = "app.default_approval_mode";
/// 与 serve.rs/src-tauri/src/remote.rs 重复的键常量；改动需多处同步。
const SERVER_URL_KEY: &str = "remote.server_url";

#[derive(Debug, clap::Args)]
pub struct ConfigArgs {
    #[command(subcommand)]
    pub cmd: ConfigCmd,
}

#[derive(Debug, clap::Subcommand)]
pub enum ConfigCmd {
    /// 列出已设置的配置键（--all 含未设置键，--describe 追加说明注释）
    List {
        /// 包含未设置的键（显示生效缺省值）
        #[arg(long)]
        all: bool,
        /// 行尾追加 # 说明注释（含未设置标记）
        #[arg(long)]
        describe: bool,
    },
    /// 读取一个配置键的当前值（标量为裸值，未设置的键输出空行）
    Get {
        /// 配置键
        key: String,
    },
    /// 保存一个配置键（值先按 JSON 解析，失败按字符串字面量）
    Set {
        /// 配置键
        key: String,
        /// 值（true/false、数字、JSON 对象或字符串）
        value: String,
    },
    /// 清除一个配置键（删除存储行，读端恢复缺省）
    Unset {
        /// 配置键
        key: String,
    },
}

pub async fn execute(runtime: Arc<Runtime>, args: ConfigArgs) -> AppResult<()> {
    match args.cmd {
        ConfigCmd::List { all, describe } => list(&runtime, all, describe).await,
        ConfigCmd::Get { key } => get(&runtime, &key).await,
        ConfigCmd::Set { key, value } => {
            let parsed = parse_value(&value);
            set_value(&runtime, &key, &parsed).await?;
            println!("已设置 {key}");
            Ok(())
        }
        ConfigCmd::Unset { key } => {
            ensure_whitelisted(&key)?;
            runtime.store.unset(&key).await?;
            println!("已清除 {key}");
            Ok(())
        }
    }
}

async fn list(runtime: &Arc<Runtime>, all: bool, describe: bool) -> AppResult<()> {
    for (key, description) in KEYS {
        let stored = stored_value(runtime, key).await?;
        if !all && stored.is_none() {
            continue;
        }
        let is_unset = stored.is_none();
        let value = match stored {
            Some(value) => value,
            None => effective_value(runtime, key).await?,
        };
        let line = if describe {
            let note = if is_unset {
                format!("未设置；{description}")
            } else {
                (*description).to_owned()
            };
            format!("{key}={}  # {note}", display_value(key, &value))
        } else {
            format!("{key}={}", display_value(key, &value))
        };
        println!("{line}");
    }
    Ok(())
}

async fn get(runtime: &Arc<Runtime>, key: &str) -> AppResult<()> {
    ensure_whitelisted(key)?;
    let value = match stored_value(runtime, key).await? {
        Some(value) => value,
        None => effective_value(runtime, key).await?,
    };
    println!("{}", display_value(key, &value));
    Ok(())
}

/// 已设置判定：存储有值且非 Null（历史 `models default --clear` 等入口写
/// Null 表示清除，视为未设置；`config unset` 直接删除行）。
async fn stored_value(runtime: &Arc<Runtime>, key: &str) -> AppResult<Option<Value>> {
    Ok(runtime
        .store
        .get(key)
        .await?
        .filter(|value| !value.is_null()))
}

/// 未设置键的缺省回落值：直接调 Runtime 读取方法，与桌面端读取路径一致。
async fn effective_value(runtime: &Arc<Runtime>, key: &str) -> AppResult<Value> {
    Ok(match key {
        "cli.default_model" => optional_string(manage::current_default_model(runtime).await?),
        "cli.default_effort" => optional_string(manage::current_default_effort(runtime).await?),
        "cli.default_preset" => optional_string(manage::current_default_preset(runtime).await?),
        "app.default_approval_mode" => {
            let raw = runtime
                .store
                .get(APPROVAL_MODE_KEY)
                .await?
                .and_then(|value| value.as_str().map(str::to_owned))
                .unwrap_or_else(|| "ask".into());
            json!(
                ApprovalPolicy::parse(&raw)
                    .ok_or_else(|| AppError::new(
                        "APPROVAL_MODE",
                        format!("权限模式 {raw} 不受支持")
                    ))?
                    .as_str()
            )
        }
        "app.token_budget_limit" => json!(runtime.token_budget_limit().await?),
        "app.tool_concurrency" => json!(runtime.tool_concurrency_enabled().await?),
        "app.tool_concurrency_limit" => json!(runtime.tool_concurrency_limit().await?),
        "app.tool_timeout_secs" => json!(runtime.tool_timeout_secs().await?),
        "app.auto_memory" => json!(runtime.auto_memory_enabled().await?),
        "app.auto_compaction" => json!(runtime.auto_compaction_enabled().await?),
        "app.http_connection_reuse" => json!(runtime.models.http_connection_reuse().await),
        "app.proxy" => serde_json::to_value(runtime.models.proxy_settings().await?)
            .map_err(|e| AppError::new("CONFIG", e.to_string()))?,
        "hooks.compatibility_mode.v1" => json!(runtime.hook_compatibility_mode().await?),
        "remote.server_url" => optional_string(
            runtime
                .store
                .get(SERVER_URL_KEY)
                .await?
                .and_then(|value| value.as_str().map(str::to_owned)),
        ),
        _ => return Err(unknown_key(key)),
    })
}

/// 保存分发：按键走既有校验入口（与桌面端保存路径一致），不新写校验。
async fn set_value(runtime: &Arc<Runtime>, key: &str, value: &Value) -> AppResult<()> {
    ensure_whitelisted(key)?;
    match key {
        "cli.default_model" => {
            let id = as_string(key, value)?;
            manage::ensure_model_exists(&runtime.models.list_models().await?, &id)?;
            runtime
                .store
                .set(manage::DEFAULT_MODEL_KEY, &json!(id))
                .await
        }
        "cli.default_effort" => {
            let effort = as_string(key, value)?;
            runtime
                .store
                .set(manage::DEFAULT_EFFORT_KEY, &json!(effort))
                .await
        }
        "cli.default_preset" => {
            let id = as_string(key, value)?;
            runtime.presets.resolve(&id).await?;
            runtime
                .store
                .set(manage::DEFAULT_PRESET_KEY, &json!(id))
                .await
        }
        "app.default_approval_mode" => {
            let mode = as_string(key, value)?;
            let policy = ApprovalPolicy::parse(&mode).ok_or_else(|| {
                AppError::new(
                    "APPROVAL_MODE",
                    format!("权限模式 {mode} 不受支持。可用：ask|edit|auto|never|guarded"),
                )
            })?;
            runtime
                .store
                .set(APPROVAL_MODE_KEY, &json!(policy.as_str()))
                .await
        }
        "app.token_budget_limit" => {
            let limit = as_u64(key, value)?;
            runtime.set_token_budget_limit(limit).await
        }
        "app.tool_concurrency" => {
            let enabled = as_bool(key, value)?;
            runtime.set_tool_concurrency(enabled).await
        }
        "app.tool_concurrency_limit" => {
            let limit = as_u64(key, value)?;
            let limit = u32::try_from(limit).map_err(|_| type_error(key, "非负整数（1–16）"))?;
            runtime.set_tool_concurrency_limit(limit).await
        }
        "app.tool_timeout_secs" => {
            let secs = as_u64(key, value)?;
            runtime.set_tool_timeout_secs(secs).await
        }
        "app.auto_memory" => {
            let enabled = as_bool(key, value)?;
            runtime.set_auto_memory(enabled).await
        }
        "app.auto_compaction" => {
            let enabled = as_bool(key, value)?;
            runtime.set_auto_compaction(enabled).await
        }
        "app.http_connection_reuse" => {
            let enabled = as_bool(key, value)?;
            runtime.models.set_http_connection_reuse(enabled).await
        }
        "app.proxy" => {
            let settings: ProxySettings = serde_json::from_value(value.clone()).map_err(|e| {
                AppError::new(
                    "CONFIG_INVALID",
                    format!("app.proxy 需要 {{\"mode\":\"direct|system|custom\",\"url\":...}} JSON 对象：{e}"),
                )
            })?;
            runtime.models.set_proxy_settings(settings).await
        }
        "hooks.compatibility_mode.v1" => {
            let mode = as_string(key, value)?;
            runtime.set_hook_compatibility_mode(&mode).await
        }
        "remote.server_url" => {
            let url = as_string(key, value)?;
            runtime.store.set(SERVER_URL_KEY, &json!(url)).await
        }
        _ => Err(unknown_key(key)),
    }
}

/// set 的值解析：优先按 JSON 解析（true/false、数字、对象、数组），
/// 解析失败按字符串字面量（与 shell 传参习惯一致）。
fn parse_value(raw: &str) -> Value {
    serde_json::from_str(raw).unwrap_or_else(|_| Value::String(raw.to_owned()))
}

fn ensure_whitelisted(key: &str) -> AppResult<()> {
    if KEYS.iter().any(|(known, _)| *known == key) {
        Ok(())
    } else {
        Err(unknown_key(key))
    }
}

fn unknown_key(key: &str) -> AppError {
    let keys = KEYS
        .iter()
        .map(|(known, _)| *known)
        .collect::<Vec<_>>()
        .join(", ");
    AppError::new(
        "CONFIG_UNKNOWN_KEY",
        format!("未知配置键 {key}（内部状态与凭据类键不开放）。可用键：{keys}"),
    )
}

fn type_error(key: &str, expected: &str) -> AppError {
    AppError::new("CONFIG_INVALID", format!("{key} 需要 {expected} 类型的值"))
}

fn as_string(key: &str, value: &Value) -> AppResult<String> {
    value
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| type_error(key, "字符串"))
}

fn as_bool(key: &str, value: &Value) -> AppResult<bool> {
    value
        .as_bool()
        .ok_or_else(|| type_error(key, "布尔（true/false）"))
}

fn as_u64(key: &str, value: &Value) -> AppResult<u64> {
    value.as_u64().ok_or_else(|| type_error(key, "非负整数"))
}

fn optional_string(value: Option<String>) -> Value {
    match value {
        Some(text) => json!(text),
        None => Value::Null,
    }
}

/// 值的显示形式：先按键脱敏（存储不受影响），再标量裸值化——字符串去引号、
/// null 为空串，数字/布尔原样；对象与数组显示紧凑 JSON。list 与 get 共用。
fn display_value(key: &str, value: &Value) -> String {
    let masked = match key {
        "app.proxy" => {
            let mut display = value.clone();
            if let Some(url) = display.get("url").and_then(Value::as_str) {
                display["url"] = json!(mask_url_userinfo(url));
            }
            display
        }
        "remote.server_url" => match value.as_str() {
            Some(url) => json!(mask_url_userinfo(url)),
            None => value.clone(),
        },
        _ => value.clone(),
    };
    match &masked {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        _ => masked.to_string(),
    }
}

/// 把 `scheme://user:pass@host` 的 userinfo 段替换为 `***`。
/// userinfo 不含 `/`（RFC 3986），`@` 只在 authority 段内匹配，路径中的
/// `@`（如 `http://host/a@b`）不会触发打码。
fn mask_url_userinfo(url: &str) -> String {
    let Some(scheme_end) = url.find("://") else {
        return url.to_owned();
    };
    let after_scheme = &url[scheme_end + 3..];
    let authority_len = after_scheme.find('/').unwrap_or(after_scheme.len());
    let authority = &after_scheme[..authority_len];
    let Some(at) = authority.find('@') else {
        return url.to_owned();
    };
    format!("{}***{}", &url[..scheme_end + 3], &after_scheme[at..])
}

#[cfg(test)]
mod tests {
    use super::mask_url_userinfo;

    #[test]
    fn masks_userinfo_and_keeps_plain_urls() {
        assert_eq!(
            mask_url_userinfo("http://user:secret@127.0.0.1:7890"),
            "http://***@127.0.0.1:7890"
        );
        assert_eq!(
            mask_url_userinfo("socks5://token@relay.example.com"),
            "socks5://***@relay.example.com"
        );
        assert_eq!(
            mask_url_userinfo("http://127.0.0.1:7890"),
            "http://127.0.0.1:7890"
        );
        assert_eq!(
            mask_url_userinfo("http://host/a@b"),
            "http://host/a@b",
            "路径中的 @ 不是 userinfo"
        );
        assert_eq!(mask_url_userinfo("not a url"), "not a url");
    }
}
