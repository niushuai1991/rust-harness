//! 手机远程控制桌面侧装配：桥接宿主实现、状态快照与命令回环通道。
//!
//! 命令回环：桥接收到手机 cmd → emit `remote-cmd-request` 给桌面 WebView →
//! 前端执行真实 Tauri 命令 → invoke [`remote_cmd_result`] 回传结果 → 桥接回手机。
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use harness_contracts::{AppError, AppResult, LiveEvent};
use harness_remote::{AuditEntry, AuditKind, BridgeState, RemoteConfig, RemoteHost};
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
const KV_WHITELIST: &str = "remote.cmd_whitelist";
/// 远程审计日志（JSONL，追加写）。
const AUDIT_FILE: &str = "remote-audit.jsonl";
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

/// 设置页消费的审计记录（`remote_audit_list` 返回）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct AuditRecord {
    /// Unix 毫秒时间戳。
    pub time: u64,
    /// 条目类型：cmd / pair / phone-online / phone-offline / room-gone / dist-push。
    pub kind: String,
    pub name: Option<String>,
    pub ok: Option<bool>,
    pub code: Option<String>,
    pub detail: String,
}

impl From<AuditEntry> for AuditRecord {
    fn from(entry: AuditEntry) -> Self {
        let kind = match entry.kind {
            AuditKind::Cmd => "cmd",
            AuditKind::Pair => "pair",
            AuditKind::PhoneOnline => "phone-online",
            AuditKind::PhoneOffline => "phone-offline",
            AuditKind::RoomGone => "room-gone",
            AuditKind::DistPush => "dist-push",
        };
        Self {
            time: entry.time,
            kind: kind.into(),
            name: entry.name,
            ok: entry.ok,
            code: entry.code,
            detail: entry.detail,
        }
    }
}

/// 追加一条审计记录到 JSONL 日志。
async fn append_audit(path: &Path, entry: &AuditEntry) -> std::io::Result<()> {
    use tokio::io::AsyncWriteExt;
    let line = serde_json::to_string(entry)
        .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
    let mut file = tokio::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .await?;
    file.write_all(line.as_bytes()).await?;
    file.write_all(b"\n").await?;
    Ok(())
}

/// 读取日志尾部的 limit 条审计记录；文件缺失返回空，损坏行跳过。
async fn read_audit_tail(path: &Path, limit: usize) -> std::io::Result<Vec<AuditEntry>> {
    let text = match tokio::fs::read_to_string(path).await {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(err),
    };
    let mut entries = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Ok(entry) = serde_json::from_str::<AuditEntry>(line) {
            entries.push(entry);
        }
    }
    let start = entries.len().saturating_sub(limit);
    Ok(entries.split_off(start))
}

/// 读 KV 里的命令白名单；缺失或损坏时按空清单（不限制）处理。
async fn load_whitelist(runtime: &Runtime) -> Vec<String> {
    runtime
        .store
        .get(KV_WHITELIST)
        .await
        .ok()
        .flatten()
        .and_then(|value| serde_json::from_value::<Vec<String>>(value).ok())
        .unwrap_or_default()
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

    /// 保存命令白名单（空 = 不限制）并下发桥接。
    pub async fn save_whitelist(
        &self,
        runtime: &Arc<Runtime>,
        whitelist: Vec<String>,
    ) -> AppResult<()> {
        let cleaned: Vec<String> = whitelist
            .into_iter()
            .map(|name| name.trim().to_string())
            .filter(|name| !name.is_empty())
            .collect();
        runtime
            .store
            .set(KV_WHITELIST, &serde_json::json!(cleaned))
            .await?;
        self.config_tx.send_modify(|config| {
            config.cmd_whitelist = cleaned;
        });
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

/// 构建期嵌入的 dist 归档（`build.rs` 打包仓库根 `dist/` 到 OUT_DIR）。
///
/// 空归档表示构建时未跑 `npm run build`（纯 cargo 构建），此时返回 None
/// 跳过推送；归档字节内嵌进 exe，手机页面版本与桌面构建天然同源。
fn embedded_dist_bundle() -> Option<harness_remote::DistBundle> {
    const EMPTY: &[u8] = b"";
    let bytes: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/dist-bundle.tar.gz"));
    (bytes.len() > EMPTY.len()).then(|| harness_remote::DistBundle {
        version: env!("CARGO_PKG_VERSION").into(),
        bytes: bytes.to_vec(),
    })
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

    async fn audit(&self, entry: AuditEntry) {
        let path = self.runtime.workspaces.data_dir().join(AUDIT_FILE);
        if let Err(err) = append_audit(&path, &entry).await {
            tracing::warn!("远程审计写入失败：{err}");
        }
    }

    fn dist_bundle(&self) -> Option<harness_remote::DistBundle> {
        embedded_dist_bundle()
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
        let cmd_whitelist = load_whitelist(&runtime_for_config).await;
        watch::channel(RemoteConfig {
            server_url,
            enabled,
            cmd_whitelist,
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
    // setup 回调在主线程同步上下文执行，桥接任务须经 tauri 运行时启动，
    // 否则 spawn 因无 tokio 运行时上下文失败（曾致启动即闪退）。
    tauri::async_runtime::spawn(async move {
        if let Err(error) = harness_remote::spawn(host) {
            tracing::error!("远程桥接任务启动失败：{error}");
        }
    });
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

/// 手机常驻连接地址（`<server>/connect/<token>`）；未配对或未配置服务器时为空。
#[tauri::command]
#[specta::specta]
pub async fn remote_pair_link_get(runtime: BackendState<'_>) -> AppResult<String> {
    let token = runtime
        .store
        .get(KV_TOKEN)
        .await
        .ok()
        .flatten()
        .and_then(|value| value.as_str().map(str::to_string))
        .unwrap_or_default();
    let server = runtime
        .store
        .get(KV_SERVER_URL)
        .await
        .ok()
        .flatten()
        .and_then(|value| value.as_str().map(str::to_string))
        .unwrap_or_default();
    Ok(pair_link(&server, &token))
}

/// 拼「手机连接地址」；服务器或令牌缺失时为空（前端隐藏入口）。
fn pair_link(server: &str, token: &str) -> String {
    let server = server.trim().trim_end_matches('/');
    if server.is_empty() || token.is_empty() {
        return String::new();
    }
    format!("{server}/connect/{token}")
}

/// 当前命令白名单（空 = 不限制；设置页回填用）。
#[tauri::command]
#[specta::specta]
pub async fn remote_whitelist_get(runtime: BackendState<'_>) -> AppResult<Vec<String>> {
    Ok(load_whitelist(runtime.inner()).await)
}

/// 保存命令白名单（空 = 不限制），立即生效。
#[tauri::command]
#[specta::specta]
pub async fn remote_whitelist_set(
    runtime: BackendState<'_>,
    manager: ManagerState<'_>,
    whitelist: Vec<String>,
) -> AppResult<()> {
    manager.save_whitelist(runtime.inner(), whitelist).await
}

/// 读取最近的远程审计记录（尾部 `limit` 条）。
#[tauri::command]
#[specta::specta]
pub async fn remote_audit_list(
    runtime: BackendState<'_>,
    limit: u32,
) -> AppResult<Vec<AuditRecord>> {
    let path = runtime.workspaces.data_dir().join(AUDIT_FILE);
    let entries = read_audit_tail(&path, limit.max(1) as usize)
        .await
        .map_err(|err| AppError::new("REMOTE_AUDIT_IO", err.to_string()))?;
    Ok(entries.into_iter().map(AuditRecord::from).collect())
}

#[cfg(test)]
mod remote_audit_tests {
    use super::*;

    fn audit_dir(tag: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("remote-audit-{tag}-{}", std::process::id()))
    }

    fn entry(time: u64, name: &str) -> AuditEntry {
        AuditEntry {
            time,
            kind: AuditKind::Cmd,
            name: Some(name.into()),
            ok: Some(true),
            code: None,
            detail: String::new(),
        }
    }

    #[tokio::test]
    async fn audit_appends_and_reads_tail() {
        let dir = audit_dir("append");
        tokio::fs::create_dir_all(&dir).await.unwrap();
        let path = dir.join(AUDIT_FILE);
        append_audit(&path, &entry(1, "a")).await.unwrap();
        append_audit(&path, &entry(2, "b")).await.unwrap();
        append_audit(&path, &entry(3, "c")).await.unwrap();
        let tail = read_audit_tail(&path, 2).await.unwrap();
        assert_eq!(tail.len(), 2);
        assert_eq!(tail[0].name.as_deref(), Some("b"));
        assert_eq!(tail[1].name.as_deref(), Some("c"));
        let all = read_audit_tail(&path, 10).await.unwrap();
        assert_eq!(all.len(), 3);
        tokio::fs::remove_dir_all(&dir).await.unwrap();
    }

    #[tokio::test]
    async fn missing_audit_file_reads_empty() {
        let dir = audit_dir("missing");
        let path = dir.join(AUDIT_FILE);
        assert_eq!(read_audit_tail(&path, 5).await.unwrap().len(), 0);
    }

    #[tokio::test]
    async fn corrupt_lines_are_skipped() {
        let dir = audit_dir("corrupt");
        tokio::fs::create_dir_all(&dir).await.unwrap();
        let path = dir.join(AUDIT_FILE);
        let mut text = serde_json::to_string(&entry(1, "a")).unwrap();
        text.push_str("\nnot-json\n\n");
        tokio::fs::write(&path, text).await.unwrap();
        let tail = read_audit_tail(&path, 10).await.unwrap();
        assert_eq!(tail.len(), 1);
        assert_eq!(tail[0].name.as_deref(), Some("a"));
        tokio::fs::remove_dir_all(&dir).await.unwrap();
    }

    #[tokio::test]
    async fn audit_record_maps_kind_labels() {
        let record = AuditRecord::from(AuditEntry {
            time: 1,
            kind: AuditKind::PhoneOnline,
            name: None,
            ok: None,
            code: None,
            detail: String::new(),
        });
        assert_eq!(record.kind, "phone-online");
    }

    #[test]
    fn audit_record_maps_dist_push_kind() {
        let record = AuditRecord::from(AuditEntry {
            time: 1,
            kind: AuditKind::DistPush,
            name: None,
            ok: Some(false),
            code: Some("DIST_PUSH".into()),
            detail: "归档解包失败".into(),
        });
        assert_eq!(record.kind, "dist-push");
        assert_eq!(record.code.as_deref(), Some("DIST_PUSH"));
    }

    // 构建期归档：跑过 npm run build 的环境下应产出有效 gzip，且解包含 index.html。
    #[test]
    fn embedded_dist_bundle_is_valid_gzip_archive() {
        let Some(bundle) = embedded_dist_bundle() else {
            // 纯 cargo 构建未跑前端构建：空归档返回 None 属合法状态。
            return;
        };
        assert_eq!(&bundle.bytes[..2], &[0x1f, 0x8b], "归档应为 gzip 格式");
        let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(&bundle.bytes[..]));
        let names: Vec<String> = archive
            .entries()
            .expect("read archive")
            .map(|entry| {
                entry
                    .expect("archive entry")
                    .path()
                    .expect("entry path")
                    .to_string_lossy()
                    .replace('\\', "/")
            })
            .collect();
        assert!(
            names.iter().any(|name| name == "index.html"),
            "归档应包含 index.html：{names:?}"
        );
    }

    #[test]
    fn pair_link_joins_server_and_token() {
        assert_eq!(
            pair_link("http://60.205.247.227:8787/", "abc123"),
            "http://60.205.247.227:8787/connect/abc123"
        );
        assert_eq!(
            pair_link(" http://s.example.com ", "t1"),
            "http://s.example.com/connect/t1"
        );
    }

    #[test]
    fn pair_link_empty_without_token_or_server() {
        assert_eq!(pair_link("http://s:1", ""), "");
        assert_eq!(pair_link("", "tok"), "");
        assert_eq!(pair_link("   ", "tok"), "");
    }
}
