//! 桌面桥接：出站 WebSocket 连接中转服务，管理配对状态机、命令回环与事件转发。
//!
//! 宿主（桌面壳）通过 [`RemoteHost`] 注入 KV、事件源、命令执行器与状态上报，
//! 本 crate 不依赖 GUI 框架，可独立测试。
pub mod audit;

use std::sync::Arc;
use std::time::Duration;

use futures::{SinkExt, StreamExt};
use harness_contracts::LiveEvent;
use harness_remote_protocol::{
    CmdError, ErrorCode, Frame, Payload, Role, data_frame, parse_frame, write_frame,
};
use serde::{Deserialize, Serialize};
use tokio::sync::{broadcast, mpsc, watch};
use tokio_tungstenite::tungstenite::Message;

/// 桥接配置（桌面端持久化于 KV，经 watch 下发变更）。
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RemoteConfig {
    /// 中转服务地址：`https://host`（自动映射 wss）或 `ws(s)://host[:port]`。
    pub server_url: String,
    pub enabled: bool,
    /// 命令白名单：空 = 允许全部（默认，与历史行为一致）；非空 = 仅允许列表内命令。
    #[serde(default)]
    pub cmd_whitelist: Vec<String>,
}

/// 桌面前端产物归档：宿主提供字节与版本，桥接负责哈希与编码推送中转缓存。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DistBundle {
    /// 桌面端版本号（构建期注入）。
    pub version: String,
    /// 前端产物 tar.gz 归档字节。
    pub bytes: Vec<u8>,
}

/// 远程审计条目：桥接产生的可追溯事件，由宿主决定落盘方式。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditEntry {
    /// Unix 毫秒时间戳（桥接生成时填充）。
    pub time: u64,
    pub kind: AuditKind,
    /// 命令类条目的命令名。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// 命令类条目的执行结果。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ok: Option<bool>,
    /// 命令类条目的错误码（成功时缺省）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    /// 人类可读补充说明。
    #[serde(default)]
    pub detail: String,
}

/// 审计条目类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AuditKind {
    /// 手机发起的命令（含白名单拒绝）。
    Cmd,
    /// 配对绑定成功（含重连）。
    Pair,
    /// 手机上线。
    PhoneOnline,
    /// 手机下线。
    PhoneOffline,
    /// 中转侧房间拒绝（协议兜底；设备 token 重连已由房间按需重建覆盖）。
    RoomGone,
    /// 前端产物归档推送失败（成功为常态不记，避免断线重连噪声刷屏）。
    DistPush,
}

/// 桥接状态（设置页徽标与配对二维码消费）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(
    tag = "state",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum BridgeState {
    Disabled,
    Connecting {
        server: String,
    },
    /// 等待扫码；`pair_code` 由宿主拼出二维码内容 `<origin>/pair/<code>`。
    WaitingPair {
        server: String,
        pair_code: String,
    },
    /// 已配对（房间令牌有效）；`phone_online` 表示当前是否有手机连接。
    Paired {
        server: String,
        phone_online: bool,
    },
    Reconnecting {
        server: String,
        attempt: u32,
    },
    /// 失败提示（网络不可达、地址不合法等）；仍会继续重试。
    Error {
        server: String,
        message: String,
    },
}

/// 桥接对宿主的依赖注入。
#[async_trait::async_trait]
pub trait RemoteHost: Send + Sync + 'static {
    /// 设备显示名（hello 上报）。
    fn device_name(&self) -> String;
    /// 配置变更流；首值即当前配置。
    fn config_watch(&self) -> watch::Receiver<RemoteConfig>;
    /// 运行时事件源；桥接自持订阅，随生命周期常驻。
    fn events(&self) -> broadcast::Receiver<LiveEvent>;
    /// 读取持久化的房间 token（重连凭据）。
    async fn load_token(&self) -> Option<String>;
    /// 持久化房间 token；None 表示清除（ROOM_GONE 后重新配对）。
    async fn store_token(&self, token: Option<&str>);
    /// 命令回环执行器（桌面端转发到前端执行真实命令）。
    async fn execute_cmd(
        &self,
        name: String,
        params: serde_json::Value,
    ) -> Result<serde_json::Value, CmdError>;
    /// 审计上报（宿主落盘或转发）；桥接不消费结果。
    async fn audit(&self, entry: AuditEntry);
    /// 状态上报。
    fn report_state(&self, state: BridgeState);
    /// 桌面前端产物归档（握手后推送中转缓存供手机页面托管）；
    /// None 表示本端无归档（旧版宿主或未打包 dist），桥接跳过推送。
    fn dist_bundle(&self) -> Option<DistBundle> {
        None
    }
}

/// 启动桥接任务；随进程常驻，配置由 watch 通道驱动。
///
/// 须经 tokio 运行时上下文调用（如桌面端经 `tauri::async_runtime::spawn`
/// 进入运行时后再调用）；无上下文时返回错误而不是 panic，避免拖垮宿主进程。
pub fn spawn(host: Arc<dyn RemoteHost>) -> std::io::Result<tokio::task::JoinHandle<()>> {
    let runtime = tokio::runtime::Handle::try_current()
        .map_err(|error| std::io::Error::other(error.to_string()))?;
    Ok(runtime.spawn(async move {
        run(host).await;
    }))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Exit {
    ConfigChanged,
    RoomGone,
    Disconnected,
}

enum Handshake {
    /// 绑定成功：`pair_code` 存在表示等待扫码（`paired:false`）。
    Bound {
        token: String,
        paired: bool,
        pair_code: Option<String>,
        /// 中转告知是否需要推送前端归档；缺省（旧中转）按需要兜底。
        dist_needed: Option<bool>,
    },
    /// 中转拒绝（配对失效、房间回收等）。
    Rejected {
        code: ErrorCode,
        message: String,
    },
    Closed,
}

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const PING_INTERVAL: Duration = Duration::from_secs(25);
const IDLE_TIMEOUT: Duration = Duration::from_secs(90);
const MAX_BACKOFF: Duration = Duration::from_secs(30);

/// 主循环：按配置连接、断线退避重连，直到进程退出。
async fn run(host: Arc<dyn RemoteHost>) {
    let mut config_rx = host.config_watch();
    let mut events = host.events();
    let mut attempt = 0u32;
    loop {
        let config = config_rx.borrow().clone();
        if !config.enabled || config.server_url.trim().is_empty() {
            attempt = 0;
            host.report_state(BridgeState::Disabled);
            if config_rx.changed().await.is_err() {
                return;
            }
            continue;
        }
        let server = config.server_url.trim().to_string();
        if attempt == 0 {
            host.report_state(BridgeState::Connecting {
                server: server.clone(),
            });
        } else {
            host.report_state(BridgeState::Reconnecting {
                server: server.clone(),
                attempt,
            });
        }
        let token = host.load_token().await;
        match serve_once(&host, &server, token, &mut events, &mut config_rx).await {
            Exit::ConfigChanged => {
                attempt = 0;
            }
            Exit::RoomGone => {
                host.audit(AuditEntry {
                    time: unix_ms(),
                    kind: AuditKind::RoomGone,
                    name: None,
                    ok: None,
                    code: None,
                    detail: "房间已回收，需要重新配对".into(),
                })
                .await;
                host.store_token(None).await;
                attempt = 0;
            }
            Exit::Disconnected => {
                attempt += 1;
                let backoff = Duration::from_secs(1)
                    .saturating_mul(2u32.saturating_pow(attempt.min(6) - 1))
                    .min(MAX_BACKOFF);
                tracing::info!("远程桥接断开，{backoff:?} 后重试");
                tokio::select! {
                    _ = tokio::time::sleep(backoff) => {}
                    _ = config_rx.changed() => {}
                }
            }
        }
    }
}

/// 单次连接：握手 → 配对/重连 → 透传泵，直至断开或配置变化。
async fn serve_once(
    host: &Arc<dyn RemoteHost>,
    server: &str,
    token: Option<String>,
    events: &mut broadcast::Receiver<LiveEvent>,
    config_rx: &mut watch::Receiver<RemoteConfig>,
) -> Exit {
    let url = match ws_url(server) {
        Some(url) => url,
        None => {
            host.report_state(BridgeState::Error {
                server: server.to_string(),
                message: "服务器地址不合法，应以 https:// 或 wss:// 开头".into(),
            });
            return Exit::Disconnected;
        }
    };
    let socket =
        match tokio::time::timeout(CONNECT_TIMEOUT, tokio_tungstenite::connect_async(url)).await {
            Ok(Ok((socket, _))) => socket,
            Ok(Err(e)) => {
                host.report_state(BridgeState::Error {
                    server: server.to_string(),
                    message: format!("连接失败：{e}"),
                });
                return Exit::Disconnected;
            }
            Err(_) => {
                host.report_state(BridgeState::Error {
                    server: server.to_string(),
                    message: "连接超时".into(),
                });
                return Exit::Disconnected;
            }
        };
    let (mut sink, mut stream) = socket.split();
    let (tx, mut rx) = mpsc::channel::<String>(512);
    // 下行泵：所有发往中转的帧经单一通道写出。
    let writer = tokio::spawn(async move {
        while let Some(text) = rx.recv().await {
            if sink.send(Message::Text(text.into())).await.is_err() {
                break;
            }
        }
    });
    let prior_token = token.clone();
    // hello 上报归档哈希供中转判断是否需要重推（省去断线重连的重复传输）。
    let dist_hash = host.dist_bundle().map(|bundle| dist_hash_of(&bundle.bytes));
    let hello = Frame::Hello {
        role: Role::Device,
        name: host.device_name(),
        token,
        pair: None,
        version: env!("CARGO_PKG_VERSION").into(),
        dist_hash,
    };
    if tx
        .send(write_frame(&hello).unwrap_or_default())
        .await
        .is_err()
    {
        writer.abort();
        return Exit::Disconnected;
    }
    // 握手应答：等待 hello-ok 或 error。
    let handshake = tokio::time::timeout(CONNECT_TIMEOUT, read_handshake(&mut stream)).await;
    // 握手时仍在等待扫码时，随后的首个手机上线即「配对成功」。
    let mut pair_pending = false;
    let room_token = match handshake {
        Ok(Handshake::Bound {
            token,
            paired,
            pair_code,
            dist_needed,
        }) => {
            if token.is_empty() {
                host.store_token(None).await;
            } else {
                host.store_token(Some(&token)).await;
            }
            if !paired && let Some(pair_code) = pair_code {
                pair_pending = true;
                host.report_state(BridgeState::WaitingPair {
                    server: server.to_string(),
                    pair_code,
                });
            } else {
                // 已回到房间（首次配对绑定、带 token 重连或房间按需重建成功）；
                // `paired:false` 表示手机尚未接入，不阻塞在等待配对态。
                host.report_state(BridgeState::Paired {
                    server: server.to_string(),
                    phone_online: false,
                });
                host.audit(AuditEntry {
                    time: unix_ms(),
                    kind: AuditKind::Pair,
                    name: None,
                    ok: None,
                    code: None,
                    detail: if prior_token.is_none() {
                        "首次配对".into()
                    } else {
                        "重新连接".into()
                    },
                })
                .await;
            }
            // 前端归档按需推送：仅在 hello-ok 显式告知 dist_needed:true 时推送。
            // 旧中转不认识 dist-push 帧，会当作协议错误断开连接；缺省不推可避免
            // 「推送 → 断连 → 重连 → 再推送」的死循环（新中转总会返回该字段）。
            if dist_needed.unwrap_or(false)
                && let Some(bundle) = host.dist_bundle()
            {
                let frame = dist_push_frame(&bundle);
                if let Ok(text) = write_frame(&frame)
                    && tx.send(text).await.is_err()
                {
                    writer.abort();
                    return Exit::Disconnected;
                }
            }
            token
        }
        Ok(Handshake::Rejected { code, message }) => {
            host.report_state(BridgeState::Error {
                server: server.to_string(),
                message: format!("{code}: {message}"),
            });
            if code == ErrorCode::RoomGone {
                host.store_token(None).await;
                writer.abort();
                return Exit::RoomGone;
            }
            writer.abort();
            return Exit::Disconnected;
        }
        Ok(Handshake::Closed) | Err(_) => {
            writer.abort();
            return Exit::Disconnected;
        }
    };
    // 透传泵。
    let _ = room_token;
    let whitelist = config_rx.borrow().cmd_whitelist.clone();
    let mut last_inbound = tokio::time::Instant::now();
    let mut ping_tick = tokio::time::interval(PING_INTERVAL);
    ping_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let exit = loop {
        tokio::select! {
            inbound = stream.next() => match inbound {
                Some(Ok(Message::Text(text))) => {
                    last_inbound = tokio::time::Instant::now();
                    if !handle_frame(host, server, &tx, &whitelist, &mut pair_pending, &text)
                        .await
                    {
                        break Exit::Disconnected;
                    }
                }
                Some(Ok(Message::Close(_))) | None => break Exit::Disconnected,
                Some(Ok(_)) => {}
                Some(Err(_)) => break Exit::Disconnected,
            },
            event = events.recv() => match event {
                Ok(event) => {
                    let frame = match event_frame(event) {
                        Ok(frame) => frame,
                        Err(_) => continue,
                    };
                    if tx.send(write_frame(&frame).unwrap_or_default()).await.is_err() {
                        break Exit::Disconnected;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => break Exit::Disconnected,
            },
            _ = ping_tick.tick() => {
                if last_inbound.elapsed() > IDLE_TIMEOUT {
                    break Exit::Disconnected;
                }
                if tx.send(write_frame(&Frame::Ping).unwrap_or_default()).await.is_err() {
                    break Exit::Disconnected;
                }
            }
            _ = config_rx.changed() => {
                break Exit::ConfigChanged;
            }
        }
    };
    writer.abort();
    exit
}

/// 读握手应答帧，直到 hello-ok / error / 连接关闭。
async fn read_handshake<S>(stream: &mut S) -> Handshake
where
    S: futures::Stream<Item = Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin,
{
    loop {
        let Some(message) = stream.next().await else {
            return Handshake::Closed;
        };
        let text = match message {
            Ok(Message::Text(text)) => text,
            Ok(_) => continue,
            Err(_) => return Handshake::Closed,
        };
        match parse_frame(&text) {
            Ok(Frame::HelloOk {
                token,
                paired,
                pair_code,
                dist_needed,
            }) => {
                return Handshake::Bound {
                    token,
                    paired,
                    pair_code,
                    dist_needed,
                };
            }
            Ok(Frame::Error { code, message }) => {
                return Handshake::Rejected { code, message };
            }
            Ok(_) => continue,
            Err(_) => return Handshake::Closed,
        }
    }
}

/// 处理中转下行帧；返回 false 表示应终止连接（协议错误）。
async fn handle_frame(
    host: &Arc<dyn RemoteHost>,
    server: &str,
    tx: &mpsc::Sender<String>,
    whitelist: &[String],
    pair_pending: &mut bool,
    text: &str,
) -> bool {
    let frame = match parse_frame(text) {
        Ok(frame) => frame,
        Err(_) => return false,
    };
    match frame {
        Frame::Data { payload } => match serde_json::from_value::<Payload>(payload) {
            Ok(Payload::Cmd { id, name, params }) => {
                if !cmd_allowed(&name, whitelist) {
                    let error =
                        CmdError::new("CMD_FORBIDDEN", format!("命令 {name} 不在远程命令白名单内"));
                    host.audit(AuditEntry {
                        time: unix_ms(),
                        kind: AuditKind::Cmd,
                        name: Some(name),
                        ok: Some(false),
                        code: Some(error.code.clone()),
                        detail: String::new(),
                    })
                    .await;
                    let res = Payload::CmdRes {
                        id,
                        ok: false,
                        result: None,
                        error: Some(error),
                    };
                    if let Ok(text) = data_frame(&res).and_then(|frame| write_frame(&frame)) {
                        let _ = tx.send(text).await;
                    }
                    return true;
                }
                let host = host.clone();
                let tx = tx.clone();
                let cmd_name = name.clone();
                tokio::spawn(async move {
                    let (ok, result, error) = match host.execute_cmd(name, params).await {
                        Ok(value) => (true, Some(value), None),
                        Err(err) => (false, None, Some(err)),
                    };
                    host.audit(AuditEntry {
                        time: unix_ms(),
                        kind: AuditKind::Cmd,
                        name: Some(cmd_name),
                        ok: Some(ok),
                        code: error.as_ref().map(|err| err.code.clone()),
                        detail: String::new(),
                    })
                    .await;
                    let res = Payload::CmdRes {
                        id,
                        ok,
                        result,
                        error,
                    };
                    if let Ok(text) = data_frame(&res).and_then(|frame| write_frame(&frame)) {
                        let _ = tx.send(text).await;
                    }
                });
            }
            Ok(_) => {}
            Err(_) => return false,
        },
        Frame::PeerState {
            peer: Role::Phone,
            online,
        } => {
            host.report_state(BridgeState::Paired {
                server: server.to_string(),
                phone_online: online,
            });
            // 等待扫码期间的首次上线即配对成功；之后的上线/下线记手机连接状态。
            let (kind, detail) = if online && *pair_pending {
                *pair_pending = false;
                (AuditKind::Pair, "配对成功".to_string())
            } else if online {
                (AuditKind::PhoneOnline, String::new())
            } else {
                (AuditKind::PhoneOffline, String::new())
            };
            host.audit(AuditEntry {
                time: unix_ms(),
                kind,
                name: None,
                ok: None,
                code: None,
                detail,
            })
            .await;
        }
        Frame::Ping => {
            let pong = write_frame(&Frame::Pong).unwrap_or_default();
            if tx.send(pong).await.is_err() {
                return false;
            }
        }
        Frame::DistAck { ok, message } => {
            // 推送成功是常态不记审计（断线重连会反复推送，避免噪声刷屏）；失败落审计便于排查。
            if !ok {
                host.audit(AuditEntry {
                    time: unix_ms(),
                    kind: AuditKind::DistPush,
                    name: None,
                    ok: Some(false),
                    code: Some("DIST_PUSH".into()),
                    detail: message,
                })
                .await;
            }
        }
        _ => {}
    }
    true
}

/// 运行时事件 → 透传业务帧。
fn event_frame(event: LiveEvent) -> Result<Frame, serde_json::Error> {
    data_frame(&Payload::Event {
        live: serde_json::to_value(event)?,
    })
}

/// 命令是否允许执行：白名单为空表示不限制。
fn cmd_allowed(name: &str, whitelist: &[String]) -> bool {
    whitelist.is_empty() || whitelist.iter().any(|entry| entry == name)
}

/// 归档 SHA-256（hex）；中转据此跳过重复解压。
fn dist_hash_of(bytes: &[u8]) -> String {
    use sha2::Digest as _;
    hex::encode(sha2::Sha256::digest(bytes))
}

/// 归档 → 推送帧（tar.gz 字节 base64 编码；单帧约 2-3 MB，远低于 16 MiB 上限）。
fn dist_push_frame(bundle: &DistBundle) -> Frame {
    use base64::Engine as _;
    Frame::DistPush {
        version: bundle.version.clone(),
        hash: dist_hash_of(&bundle.bytes),
        data: base64::engine::general_purpose::STANDARD.encode(&bundle.bytes),
    }
}

/// 当前 Unix 毫秒时间戳（时钟倒退时退化为 0）。
fn unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 服务器地址 → 中转 WS 端点（`/ws`）。
fn ws_url(server: &str) -> Option<String> {
    let server = server.trim().trim_end_matches('/');
    if server.is_empty() {
        return None;
    }
    let base = if let Some(rest) = server.strip_prefix("https://") {
        format!("wss://{rest}")
    } else if let Some(rest) = server.strip_prefix("http://") {
        format!("ws://{rest}")
    } else if server.starts_with("ws://") || server.starts_with("wss://") {
        server.to_string()
    } else {
        return None;
    };
    let mut endpoint = base;
    if !endpoint.ends_with("/ws") {
        endpoint.push_str("/ws");
    }
    Some(endpoint)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ws_url_maps_schemes_and_appends_endpoint() {
        assert_eq!(
            ws_url("https://relay.example.com").as_deref(),
            Some("wss://relay.example.com/ws")
        );
        assert_eq!(
            ws_url("http://192.168.1.5:8787/").as_deref(),
            Some("ws://192.168.1.5:8787/ws")
        );
        assert_eq!(
            ws_url("wss://relay.example.com/ws").as_deref(),
            Some("wss://relay.example.com/ws")
        );
        assert_eq!(ws_url("relay.example.com"), None);
        assert_eq!(ws_url(""), None);
    }

    #[test]
    fn empty_whitelist_allows_everything() {
        assert!(cmd_allowed("workspace_open", &[]));
        assert!(cmd_allowed("session_send", &[]));
    }

    #[test]
    fn non_empty_whitelist_is_exact_match() {
        let whitelist = vec!["session_list".to_string(), "session_send".to_string()];
        assert!(cmd_allowed("session_list", &whitelist));
        assert!(!cmd_allowed("session_lists", &whitelist));
        assert!(!cmd_allowed("workspace_open", &whitelist));
    }

    #[test]
    fn audit_entry_serializes_camel_case_without_nulls() {
        let entry = AuditEntry {
            time: 1_700_000_000_000,
            kind: AuditKind::Cmd,
            name: Some("session_list".into()),
            ok: Some(false),
            code: Some("CMD_FORBIDDEN".into()),
            detail: String::new(),
        };
        let text = serde_json::to_string(&entry).unwrap();
        assert!(text.contains("\"kind\":\"cmd\""));
        assert!(
            text.contains("\"time\":1700000000000"),
            "time 应保持原字段名 camelCase：{text}"
        );
        assert!(!text.contains("null"), "None 字段不应出现在线格式：{text}");
        assert!(text.contains("\"name\""));
    }

    #[test]
    fn audit_kinds_use_kebab_case() {
        assert_eq!(
            serde_json::to_value(AuditKind::PhoneOnline).unwrap(),
            serde_json::json!("phone-online")
        );
        assert_eq!(
            serde_json::to_value(AuditKind::RoomGone).unwrap(),
            serde_json::json!("room-gone")
        );
    }

    #[test]
    fn dist_push_frame_carries_hashed_and_encoded_bundle() {
        let bundle = DistBundle {
            version: "0.5.0".into(),
            bytes: b"tar-gz-bytes".to_vec(),
        };
        let frame = dist_push_frame(&bundle);
        let Frame::DistPush {
            version,
            hash,
            data,
        } = frame
        else {
            panic!("expected dist-push");
        };
        assert_eq!(version, "0.5.0");
        // 哈希与 SHA-256 一致
        use sha2::Digest as _;
        assert_eq!(hash, hex::encode(sha2::Sha256::digest(b"tar-gz-bytes")));
        // 数据是可逆的 base64
        use base64::Engine as _;
        assert_eq!(
            base64::engine::general_purpose::STANDARD
                .decode(&data)
                .unwrap(),
            b"tar-gz-bytes"
        );
    }
}
