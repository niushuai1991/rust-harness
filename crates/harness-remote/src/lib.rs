//! 桌面桥接：出站 WebSocket 连接中转服务，管理配对状态机、命令回环与事件转发。
//!
//! 宿主（桌面壳）通过 [`RemoteHost`] 注入 KV、事件源、命令执行器与状态上报，
//! 本 crate 不依赖 GUI 框架，可独立测试。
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
    /// 状态上报。
    fn report_state(&self, state: BridgeState);
}

/// 启动桥接任务；随进程常驻，配置由 watch 通道驱动。
pub fn spawn(host: Arc<dyn RemoteHost>) {
    tokio::spawn(async move {
        run(host).await;
    });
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
    let hello = Frame::Hello {
        role: Role::Device,
        name: host.device_name(),
        token,
        pair: None,
        version: env!("CARGO_PKG_VERSION").into(),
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
    let room_token = match handshake {
        Ok(Handshake::Bound {
            token,
            paired,
            pair_code,
        }) => {
            if token.is_empty() {
                host.store_token(None).await;
            } else {
                host.store_token(Some(&token)).await;
            }
            if paired {
                host.report_state(BridgeState::Paired {
                    server: server.to_string(),
                    phone_online: false,
                });
            } else if let Some(pair_code) = pair_code {
                host.report_state(BridgeState::WaitingPair {
                    server: server.to_string(),
                    pair_code,
                });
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
    let mut last_inbound = tokio::time::Instant::now();
    let mut ping_tick = tokio::time::interval(PING_INTERVAL);
    ping_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let exit = loop {
        tokio::select! {
            inbound = stream.next() => match inbound {
                Some(Ok(Message::Text(text))) => {
                    last_inbound = tokio::time::Instant::now();
                    if !handle_frame(host, server, &tx, &text).await {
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
            }) => {
                return Handshake::Bound {
                    token,
                    paired,
                    pair_code,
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
    text: &str,
) -> bool {
    let frame = match parse_frame(text) {
        Ok(frame) => frame,
        Err(_) => return false,
    };
    match frame {
        Frame::Data { payload } => match serde_json::from_value::<Payload>(payload) {
            Ok(Payload::Cmd { id, name, params }) => {
                let host = host.clone();
                let tx = tx.clone();
                tokio::spawn(async move {
                    let (ok, result, error) = match host.execute_cmd(name, params).await {
                        Ok(value) => (true, Some(value), None),
                        Err(err) => (false, None, Some(err)),
                    };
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
        }
        Frame::Ping => {
            let pong = write_frame(&Frame::Pong).unwrap_or_default();
            if tx.send(pong).await.is_err() {
                return false;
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
}
