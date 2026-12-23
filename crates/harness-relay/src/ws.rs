//! `/ws` 连接泵：握手绑定房间，之后双向透传并维护应用层心跳。
use std::time::{Duration, Instant};

use axum::extract::State;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::response::Response;
use futures::{SinkExt, StreamExt};
use harness_remote_protocol::{ErrorCode, Frame, Role, parse_frame, write_frame};
use tokio::sync::mpsc;

use crate::AppState;
use crate::hub::{BindError, BindOutcome, Peer};

/// 握手超时：连接后必须及时发出 hello。
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
/// 应用层心跳间隔。
const PING_INTERVAL: Duration = Duration::from_secs(25);
/// 无入站帧判定断线（手机锁屏、网络切换）。
const IDLE_TIMEOUT: Duration = Duration::from_secs(90);

pub async fn ws_route(state: State<AppState>, upgrade: WebSocketUpgrade) -> Response {
    upgrade.on_upgrade(move |socket| connection(state.0, socket))
}

async fn connection(state: AppState, socket: WebSocket) {
    let (mut sink, mut stream) = socket.split();
    // 1) 握手：读 hello（Ping 在握手期也顺带回应，兼容异常时序）。
    let hello =
        match tokio::time::timeout(HANDSHAKE_TIMEOUT, read_hello(&mut sink, &mut stream)).await {
            Ok(Some(hello)) => hello,
            Ok(None) => return,
            Err(_) => return,
        };
    let (role, token, pair, dist_hash) = hello;
    // 2) 绑定房间：手机优先用 token 重连，其次扫码配对。
    let (tx, mut rx) = mpsc::channel::<String>(256);
    let bind = match role {
        Role::Device => state.hub.bind_device(Peer::new(tx.clone()), token),
        Role::Phone if token.is_some() => state
            .hub
            .bind_phone_token(Peer::new(tx.clone()), token.as_deref().unwrap_or("")),
        Role::Phone => state
            .hub
            .bind_phone(Peer::new(tx.clone()), pair.as_deref().unwrap_or("")),
    };
    let (room_token, is_device) = match bind {
        Ok(BindOutcome::DeviceWaitingPair { pair_code, token }) => {
            let ok = Frame::HelloOk {
                token: token.clone(),
                paired: false,
                pair_code: Some(pair_code),
                dist_needed: dist_needed_for(&state.hub, &token, &dist_hash),
            };
            if sink
                .send(Message::Text(write_frame(&ok).unwrap_or_default().into()))
                .await
                .is_err()
            {
                return;
            }
            (token, true)
        }
        Ok(BindOutcome::DeviceBound { paired, token }) => {
            let ok = Frame::HelloOk {
                token: token.clone(),
                paired,
                pair_code: None,
                dist_needed: dist_needed_for(&state.hub, &token, &dist_hash),
            };
            if sink
                .send(Message::Text(write_frame(&ok).unwrap_or_default().into()))
                .await
                .is_err()
            {
                return;
            }
            state.hub.send_frame_to(
                &token,
                false,
                &Frame::PeerState {
                    peer: Role::Device,
                    online: true,
                },
            );
            (token, true)
        }
        Ok(BindOutcome::PhoneBound { token }) => {
            let ok = Frame::HelloOk {
                token: token.clone(),
                paired: true,
                pair_code: None,
                dist_needed: None,
            };
            if sink
                .send(Message::Text(write_frame(&ok).unwrap_or_default().into()))
                .await
                .is_err()
            {
                return;
            }
            state.hub.send_frame_to(
                &token,
                true,
                &Frame::PeerState {
                    peer: Role::Phone,
                    online: true,
                },
            );
            (token, false)
        }
        Err(err) => {
            let _ = sink
                .send(Message::Text(
                    write_frame(&Frame::Error {
                        code: relay_error_code(err),
                        message: err.message().to_string(),
                    })
                    .unwrap_or_default()
                    .into(),
                ))
                .await;
            let _ = sink.send(Message::Close(None)).await;
            return;
        }
    };
    // 3) 透传泵。
    let mut last_inbound = Instant::now();
    let mut ping_tick = tokio::time::interval(PING_INTERVAL);
    ping_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            inbound = stream.next() => match inbound {
                Some(Ok(Message::Text(text))) => {
                    last_inbound = Instant::now();
                    if !handle_inbound(&state, &room_token, is_device, &text).await {
                        return;
                    }
                }
                Some(Ok(Message::Ping(payload))) => {
                    if sink.send(Message::Pong(payload)).await.is_err() {
                        return;
                    }
                }
                Some(Ok(Message::Close(_))) | None => break,
                Some(Ok(_)) => {}
                Some(Err(_)) => break,
            },
            outbound = rx.recv() => match outbound {
                Some(text) => {
                    if sink.send(Message::Text(text.into())).await.is_err() {
                        break;
                    }
                }
                None => break,
            },
            _ = ping_tick.tick() => {
                if last_inbound.elapsed() > IDLE_TIMEOUT {
                    break;
                }
                let ping = write_frame(&Frame::Ping).unwrap_or_default();
                if sink.send(Message::Text(ping.into())).await.is_err() {
                    break;
                }
            }
        }
    }
    state.hub.detach(&room_token, is_device);
    state.hub.send_frame_to(
        &room_token,
        !is_device,
        &Frame::PeerState {
            peer: if is_device { Role::Device } else { Role::Phone },
            online: false,
        },
    );
}

type Hello = (Role, Option<String>, Option<String>, Option<String>);

/// 桌面端是否需要推送前端归档：缓存缺失或哈希不同；旧桌面（未带哈希）不返回该字段，
/// 由桌面按缺省策略兜底。
fn dist_needed_for(hub: &crate::hub::Hub, token: &str, reported: &Option<String>) -> Option<bool> {
    reported
        .as_ref()
        .map(|hash| hub.dist_hash(token).as_deref() != Some(hash.as_str()))
}

/// 读握手帧；返回 None 表示连接在 hello 之前关闭或帧不合法。
async fn read_hello(
    sink: &mut futures::stream::SplitSink<WebSocket, Message>,
    stream: &mut futures::stream::SplitStream<WebSocket>,
) -> Option<Hello> {
    loop {
        let message = stream.next().await?;
        match message.ok()? {
            Message::Text(text) => match parse_frame(&text) {
                Ok(Frame::Hello {
                    role,
                    token,
                    pair,
                    dist_hash,
                    ..
                }) => return Some((role, token, pair, dist_hash)),
                Ok(Frame::Ping) => {
                    sink.send(Message::Text(
                        write_frame(&Frame::Pong).unwrap_or_default().into(),
                    ))
                    .await
                    .ok()?;
                }
                _ => return None,
            },
            Message::Ping(payload) => {
                sink.send(Message::Pong(payload)).await.ok()?;
            }
            Message::Close(_) => return None,
            _ => {}
        }
    }
}

/// 处理入站业务帧；返回 false 表示应终止连接。
async fn handle_inbound(state: &AppState, room_token: &str, is_device: bool, text: &str) -> bool {
    match parse_frame(text) {
        Ok(Frame::Data { payload }) => {
            state.hub.forward(room_token, is_device, &payload);
            true
        }
        Ok(Frame::DistPush {
            version,
            hash,
            data,
        }) => {
            // 仅桌面可推送；手机侧的推送帧静默忽略。
            if is_device {
                let result = state.hub.store_dist(room_token, &version, &hash, &data);
                let ack = Frame::DistAck {
                    ok: result.is_ok(),
                    message: result.err().unwrap_or_default(),
                };
                state.hub.send_frame_to(room_token, true, &ack);
            }
            true
        }
        Ok(Frame::Ping) => true, // 心跳帧不透传；回复由心跳分支统一处理
        Ok(_) => true,
        Err(_) => false,
    }
}

fn relay_error_code(err: BindError) -> ErrorCode {
    match err {
        BindError::PairInvalid => ErrorCode::PairInvalid,
        BindError::PairExpired => ErrorCode::PairExpired,
        BindError::RoomGone => ErrorCode::RoomGone,
        BindError::PhoneBusy => ErrorCode::PhoneBusy,
    }
}
