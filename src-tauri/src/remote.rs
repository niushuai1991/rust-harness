//! 手机远程控制桌面侧装配：桥接宿主实现、状态快照与命令回环通道。
//!
//! 命令回环：桥接收到手机 cmd → emit `remote-cmd-request` 给桌面 WebView →
//! 前端执行真实 Tauri 命令 → invoke [`remote_cmd_result`] 回传结果 → 桥接回手机。
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use harness_contracts::{AppError, AppResult, LiveEvent};
use harness_remote::{BridgeState, RemoteConfig, RemoteHost};
use harness_remote_protocol::CmdError;
use harness_runtime::Runtime;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::{oneshot, watch};

/// 命令回环登记表：reqId -> 结果回传通道。
type PendingCmds = Arc<Mutex<HashMap<u64, oneshot::Sender<Result<serde_json::Value, CmdError>>>>>;

const KV_SERVER_URL: &str = "remote.server_url";
const KV_ENABLED: &str = "remote.enabled";
const KV_TOKEN: &str = "remote.room_token";
/// 命令回环超时：会话发送等长命令等到回合结束才返回，给足余量。
const CMD_RESULT_TIMEOUT: Duration = Duration::from_secs(30 * 60);

/// 设置页消费的状态快照（Tauri 事件 `remote-state` 与 `remote_status` 命令共用）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, specta::Type)]
#[serde(
    tag = "state",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum RemoteStatus {
    Disabled,
    Connecting {
        server: String,
    },
    WaitingPair {
        server: String,
        pair_code: String,
        qr: String,
    },
    Paired {
        server: String,
        phone_online: bool,
        qr: String,
    },
    Reconnecting {
        server: String,
        attempt: u32,
    },
    Error {
        server: String,
        message: String,
    },
}

/// 命令回环结果负载（前端 invoke `remote_cmd_result` 传入）。
#[derive(Debug, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct CmdResultPayload {
    pub req_id: u64,
    pub ok: bool,
    #[specta(type = Option<serde_json::Value>)]
    pub result: Option<serde_json::Value>,
    #[specta(type = Option<CmdErrorPayload>)]
    pub error: Option<CmdErrorPayload>,
}

/// 命令层错误的可导出镜像。
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct CmdErrorPayload {
    pub code: String,
    pub message: String,
}

impl From<CmdErrorPayload> for CmdError {
    fn from(payload: CmdErrorPayload) -> Self {
        Self {
            code: payload.code,
            message: payload.message,
        }
    }
}

impl From<CmdError> for CmdErrorPayload {
    fn from(error: CmdError) -> Self {
        Self {
            code: error.code,
            message: error.message,
        }
    }
}

fn status_from(state: BridgeState) -> RemoteStatus {
    let qr = |server: &str, pair_code: &str| {
        format!("{}/pair/{pair_code}", server.trim_end_matches('/'))
    };
    match state {
        BridgeState::Disabled => RemoteStatus::Disabled,
        BridgeState::Connecting { server } => RemoteStatus::Connecting { server },
        BridgeState::WaitingPair { server, pair_code } => RemoteStatus::WaitingPair {
            qr: qr(&server, &pair_code),
            server,
            pair_code,
        },
        BridgeState::Paired {
            server,
            phone_online,
        } => RemoteStatus::Paired {
            qr: String::new(),
            server,
            phone_online,
        },
        BridgeState::Reconnecting { server, attempt } => {
            RemoteStatus::Reconnecting { server, attempt }
        }
        BridgeState::Error { server, message } => RemoteStatus::Error { server, message },
    }
}

/// 桌面端共享状态：配置下发、状态快照与命令回环登记表。
pub struct RemoteManager {
    config_tx: watch::Sender<RemoteConfig>,
    status_rx: watch::Receiver<BridgeState>,
    pending: PendingCmds,
}

impl RemoteManager {
    pub fn status(&self) -> RemoteStatus {
        status_from(self.status_rx.borrow().clone())
    }

    /// 保存配置并唤醒桥接（enabled=false 时桥接进入 Disabled）。
    pub async fn configure(
        &self,
        runtime: &Arc<Runtime>,
        server_url: String,
        enabled: bool,
    ) -> AppResult<()> {
        runtime
            .store
            .set(KV_SERVER_URL, &serde_json::json!(server_url))
            .await?;
        runtime
            .store
            .set(KV_ENABLED, &serde_json::json!(enabled))
            .await?;
        self.config_tx.send_modify(|config| {
            config.server_url = server_url;
            config.enabled = enabled;
        });
        Ok(())
    }

    /// 重置配对：清除房间 token 并触发桥接重连（新配对码）。
    pub async fn reset_pairing(&self, runtime: &Arc<Runtime>) -> AppResult<()> {
        runtime
            .store
            .set(KV_TOKEN, &serde_json::Value::Null)
            .await?;
        self.config_tx.send_modify(|_| {});
        Ok(())
    }

    /// 完成一次命令回环。
    pub fn complete_cmd(&self, payload: CmdResultPayload) -> AppResult<()> {
        let sender = self
            .pending
            .lock()
            .expect("remote pending poisoned")
            .remove(&payload.req_id);
        match sender {
            Some(sender) => {
                let result = if payload.ok {
                    Ok(payload.result.unwrap_or(serde_json::Value::Null))
                } else {
                    Err(payload
                        .error
                        .map(CmdError::from)
                        .unwrap_or_else(|| CmdError::new("DESKTOP", "未知错误")))
                };
                let _ = sender.send(result);
                Ok(())
            }
            None => Err(AppError::new(
                "REMOTE_CMD_GONE",
                format!("命令回环请求 {} 已超时或连接已重置", payload.req_id),
            )),
        }
    }

    fn register_pending(&self) -> (u64, oneshot::Receiver<Result<serde_json::Value, CmdError>>) {
        static NEXT_ID: AtomicU64 = AtomicU64::new(1);
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.pending
            .lock()
            .expect("remote pending poisoned")
            .insert(id, tx);
        (id, rx)
    }
}

struct DesktopHost {
    runtime: Arc<Runtime>,
    app: AppHandle,
    manager: Arc<RemoteManager>,
    config_rx: watch::Receiver<RemoteConfig>,
    status_tx: watch::Sender<BridgeState>,
}

#[async_trait::async_trait]
impl RemoteHost for DesktopHost {
    fn device_name(&self) -> String {
        std::env::var("COMPUTERNAME").unwrap_or_else(|_| "Rust Harness 桌面".into())
    }

    fn config_watch(&self) -> watch::Receiver<RemoteConfig> {
        self.config_rx.clone()
    }

    fn events(&self) -> tokio::sync::broadcast::Receiver<LiveEvent> {
        self.runtime.subscribe()
    }

    async fn load_token(&self) -> Option<String> {
        self.runtime
            .store
            .get(KV_TOKEN)
            .await
            .ok()
            .flatten()
            .and_then(|value| value.as_str().map(str::to_string))
    }

    async fn store_token(&self, token: Option<&str>) {
        let value = token.map(|token| serde_json::Value::String(token.to_string()));
        let _ = self
            .runtime
            .store
            .set(KV_TOKEN, &value.unwrap_or(serde_json::Value::Null))
            .await;
    }

    async fn execute_cmd(
        &self,
        name: String,
        params: serde_json::Value,
    ) -> Result<serde_json::Value, CmdError> {
        let (req_id, rx) = self.manager.register_pending();
        let payload = serde_json::json!({ "reqId": req_id, "name": name, "params": params });
        if self
            .app
            .emit_to("main", "remote-cmd-request", payload)
            .is_err()
        {
            self.manager
                .pending
                .lock()
                .expect("remote pending poisoned")
                .remove(&req_id);
            return Err(CmdError::new(
                "DESKTOP_FRONTEND_GONE",
                "桌面窗口已关闭，无法执行远程命令",
            ));
        }
        match tokio::time::timeout(CMD_RESULT_TIMEOUT, rx).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err(CmdError::new(
                "DESKTOP_FRONTEND_GONE",
                "桌面窗口已关闭或页面重载，命令结果丢失",
            )),
            Err(_) => Err(CmdError::new(
                "TIMEOUT",
                format!("命令 {name} 长时间未返回结果"),
            )),
        }
    }

    fn report_state(&self, state: BridgeState) {
        let _ = self.status_tx.send(state.clone());
        let _ = self.app.emit_to("main", "remote-state", status_from(state));
    }
}

/// 装配：读 KV 配置、启动桥接任务并注册共享状态。
pub fn install(app: &AppHandle, runtime: Arc<Runtime>) -> tauri::Result<()> {
    let app_for_config = app.clone();
    let runtime_for_config = runtime.clone();
    let (config_tx, config_rx) = tauri::async_runtime::block_on(async move {
        let server_url = runtime_for_config
            .store
            .get(KV_SERVER_URL)
            .await
            .ok()
            .flatten()
            .and_then(|value| value.as_str().map(str::to_string))
            .unwrap_or_default();
        let enabled = runtime_for_config
            .store
            .get(KV_ENABLED)
            .await
            .ok()
            .flatten()
            .and_then(|value| value.as_bool())
            .unwrap_or(false);
        watch::channel(RemoteConfig {
            server_url,
            enabled,
        })
    });
    let (status_tx, status_rx) = watch::channel(BridgeState::Disabled);
    let manager = Arc::new(RemoteManager {
        config_tx,
        status_rx,
        pending: Arc::new(Mutex::new(HashMap::new())),
    });
    let host = Arc::new(DesktopHost {
        runtime,
        app: app_for_config,
        manager: manager.clone(),
        config_rx,
        status_tx,
    });
    harness_remote::spawn(host);
    app.manage(manager);
    Ok(())
}

// ===== 桌面命令（注册于 commands::builder）=====

type ManagerState<'a> = tauri::State<'a, Arc<RemoteManager>>;
type BackendState<'a> = tauri::State<'a, Arc<Runtime>>;

/// 当前桥接状态（设置页「手机连接」徽标与二维码弹窗）。
#[tauri::command]
#[specta::specta]
pub async fn remote_status(manager: ManagerState<'_>) -> AppResult<RemoteStatus> {
    Ok(manager.status())
}

/// 保存远程配置（服务器地址与启用开关），立即生效。
#[tauri::command]
#[specta::specta]
pub async fn remote_configure(
    runtime: BackendState<'_>,
    manager: ManagerState<'_>,
    server_url: String,
    enabled: bool,
) -> AppResult<()> {
    manager
        .configure(runtime.inner(), server_url, enabled)
        .await
}

/// 重置配对：清除房间 token，桥接重连后生成新配对码。
#[tauri::command]
#[specta::specta]
pub async fn remote_pair_reset(
    runtime: BackendState<'_>,
    manager: ManagerState<'_>,
) -> AppResult<()> {
    manager.reset_pairing(runtime.inner()).await
}

/// 命令回环结果回传（桌面前端执行 `remote-cmd-request` 后调用）。
#[tauri::command]
#[specta::specta]
pub async fn remote_cmd_result(
    manager: ManagerState<'_>,
    payload: CmdResultPayload,
) -> AppResult<()> {
    manager.complete_cmd(payload)
}
