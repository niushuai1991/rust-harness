//! `/ws` 全链路集成测试：真实 TCP 上的配对、透传、重连与回收。
use std::sync::Arc;
use std::time::Duration;

use futures::{SinkExt, StreamExt};
use harness_relay::hub::{Hub, HubConfig};
use harness_relay::{AppState, router};
use harness_remote_protocol::{ErrorCode, Frame, Role, parse_frame, write_frame};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

async fn spawn_server() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let state = AppState {
        hub: Arc::new(Hub::new(HubConfig::default())),
        web_root: Some(std::env::temp_dir()),
    };
    tokio::spawn(async move {
        if let Err(err) = axum::serve(listener, router(state)).await {
            eprintln!("test server exited: {err}");
        }
    });
    port
}

type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;

async fn connect(port: u16) -> Ws {
    let (ws, _) = tokio_tungstenite::connect_async(format!("ws://127.0.0.1:{port}/ws"))
        .await
        .expect("ws connect");
    ws
}

async fn send(ws: &mut Ws, frame: &Frame) {
    ws.send(Message::Text(write_frame(frame).unwrap().into()))
        .await
        .expect("ws send");
}

/// 收下一帧；`want` 过滤 PeerState/Pong 等噪声帧。
async fn recv(ws: &mut Ws, want: impl Fn(&Frame) -> bool) -> Frame {
    let deadline = Duration::from_secs(5);
    loop {
        let message = timeout(deadline, ws.next())
            .await
            .expect("ws recv timeout")
            .expect("ws closed")
            .expect("ws error");
        let frame = match message {
            tokio_tungstenite::tungstenite::Message::Text(text) => {
                parse_frame(&text).expect("valid frame")
            }
            _ => continue,
        };
        if want(&frame) {
            return frame;
        }
    }
}

fn hello(role: Role, token: Option<String>, pair: Option<String>) -> Frame {
    Frame::Hello {
        role,
        name: "tester".into(),
        token,
        pair,
        version: "test".into(),
    }
}

#[tokio::test]
async fn pair_and_passthrough() {
    let port = spawn_server().await;
    let mut device = connect(port).await;
    send(&mut device, &hello(Role::Device, None, None)).await;
    let ok = recv(&mut device, |f| matches!(f, Frame::HelloOk { .. })).await;
    let Frame::HelloOk {
        paired, pair_code, ..
    } = ok
    else {
        panic!("expected hello-ok");
    };
    assert!(!paired);
    let pair_code = pair_code.expect("pair code present");

    let mut phone = connect(port).await;
    send(&mut phone, &hello(Role::Phone, None, Some(pair_code))).await;
    let Frame::HelloOk { paired, token, .. } =
        recv(&mut phone, |f| matches!(f, Frame::HelloOk { .. })).await
    else {
        panic!("expected phone hello-ok");
    };
    assert!(paired);
    assert!(!token.is_empty());
    // 桌面收到手机上线信号
    let Frame::PeerState { peer, online } =
        recv(&mut device, |f| matches!(f, Frame::PeerState { .. })).await
    else {
        panic!("expected peer state");
    };
    assert_eq!(peer, Role::Phone);
    assert!(online);

    // 手机 → 桌面透传
    let payload = harness_remote_protocol::Payload::Cmd {
        id: 1,
        name: "session_list".into(),
        params: serde_json::json!({}),
    };
    send(
        &mut phone,
        &harness_remote_protocol::data_frame(&payload).unwrap(),
    )
    .await;
    let received = recv(&mut device, |f| matches!(f, Frame::Data { .. })).await;
    let Frame::Data { payload: got } = received else {
        panic!("expected data");
    };
    assert_eq!(got, serde_json::to_value(&payload).unwrap());

    // 桌面 → 手机回程
    let reply = harness_remote_protocol::Payload::CmdRes {
        id: 1,
        ok: true,
        result: Some(serde_json::json!([])),
        error: None,
    };
    send(
        &mut device,
        &harness_remote_protocol::data_frame(&reply).unwrap(),
    )
    .await;
    let Frame::Data { payload: back } = recv(&mut phone, |f| matches!(f, Frame::Data { .. })).await
    else {
        panic!("expected data");
    };
    assert_eq!(back, serde_json::to_value(&reply).unwrap());
}

#[tokio::test]
async fn device_token_rejoin_notifies_phone() {
    let port = spawn_server().await;
    let mut device = connect(port).await;
    send(&mut device, &hello(Role::Device, None, None)).await;
    let Frame::HelloOk { pair_code, .. } =
        recv(&mut device, |f| matches!(f, Frame::HelloOk { .. })).await
    else {
        panic!("expected hello-ok");
    };
    let token = {
        let mut phone = connect(port).await;
        send(&mut phone, &hello(Role::Phone, None, pair_code)).await;
        match recv(&mut phone, |f| matches!(f, Frame::HelloOk { .. })).await {
            Frame::HelloOk { token, .. } => token,
            other => panic!("unexpected {other:?}"),
        }
    }; // phone 掉线，房间保留
    // 桌面以 token 重连
    let mut device2 = connect(port).await;
    send(
        &mut device2,
        &hello(Role::Device, Some(token.clone()), None),
    )
    .await;
    let Frame::HelloOk { paired, .. } =
        recv(&mut device2, |f| matches!(f, Frame::HelloOk { .. })).await
    else {
        panic!("expected hello-ok");
    };
    assert!(!paired, "手机已离线");
}

#[tokio::test]
async fn unknown_phone_token_and_pair_are_rejected() {
    let port = spawn_server().await;
    // 手机侧未知 token 仍拒绝（房间只能由设备侧按 token 重建，防止占位劫持）。
    let mut ws = connect(port).await;
    send(&mut ws, &hello(Role::Phone, Some("stale".into()), None)).await;
    let err = recv(&mut ws, |f| matches!(f, Frame::Error { .. })).await;
    let Frame::Error { code, .. } = err else {
        panic!("expected error");
    };
    assert_eq!(code, ErrorCode::RoomGone);

    let mut ws2 = connect(port).await;
    send(&mut ws2, &hello(Role::Phone, None, Some("00000000".into()))).await;
    let err = recv(&mut ws2, |f| matches!(f, Frame::Error { .. })).await;
    let Frame::Error { code, .. } = err else {
        panic!("expected error");
    };
    assert_eq!(code, ErrorCode::PairInvalid);
}

#[tokio::test]
async fn stale_device_token_rebuilds_room_and_phone_token_binds() {
    // 桌面持中转不认识的 token（回收 / 中转重启后）：按原 token 重建房间，
    // 手机持同一 token 重连直接回到房间并收到桌面流量。
    let port = spawn_server().await;
    let mut device = connect(port).await;
    send(
        &mut device,
        &hello(Role::Device, Some("stale".into()), None),
    )
    .await;
    let Frame::HelloOk { paired, token, .. } =
        recv(&mut device, |f| matches!(f, Frame::HelloOk { .. })).await
    else {
        panic!("expected hello-ok");
    };
    assert!(!paired, "重建房间时尚无手机在线");
    assert_eq!(token, "stale");

    let mut phone = connect(port).await;
    send(&mut phone, &hello(Role::Phone, Some("stale".into()), None)).await;
    let Frame::HelloOk { paired, .. } =
        recv(&mut phone, |f| matches!(f, Frame::HelloOk { .. })).await
    else {
        panic!("expected phone hello-ok");
    };
    assert!(paired);
    // 桌面流量经重建的房间送达手机。
    let event = harness_remote_protocol::Payload::Event {
        live: serde_json::json!({"type": "status", "sessionId": "s1", "status": "running"}),
    };
    send(
        &mut device,
        &harness_remote_protocol::data_frame(&event).unwrap(),
    )
    .await;
    let Frame::Data { payload } = recv(&mut phone, |f| matches!(f, Frame::Data { .. })).await
    else {
        panic!("expected data");
    };
    assert_eq!(payload["live"]["sessionId"], "s1");
}

#[tokio::test]
async fn phone_token_rejoin_receives_device_traffic() {
    let port = spawn_server().await;
    let mut device = connect(port).await;
    send(&mut device, &hello(Role::Device, None, None)).await;
    let Frame::HelloOk { pair_code, .. } =
        recv(&mut device, |f| matches!(f, Frame::HelloOk { .. })).await
    else {
        panic!("expected hello-ok");
    };
    let token = {
        let mut phone = connect(port).await;
        send(&mut phone, &hello(Role::Phone, None, pair_code)).await;
        match recv(&mut phone, |f| matches!(f, Frame::HelloOk { .. })).await {
            Frame::HelloOk { token, .. } => token,
            other => panic!("unexpected {other:?}"),
        }
    }; // 手机掉线
    // 手机以 token 重连
    let mut phone = connect(port).await;
    send(&mut phone, &hello(Role::Phone, Some(token), None)).await;
    let Frame::HelloOk { paired, .. } =
        recv(&mut phone, |f| matches!(f, Frame::HelloOk { .. })).await
    else {
        panic!("expected hello-ok");
    };
    assert!(paired);
    // 桌面流量继续送达
    let reply = harness_remote_protocol::Payload::Event {
        live: serde_json::json!({"type": "status", "sessionId": "s1", "status": "running"}),
    };
    send(
        &mut device,
        &harness_remote_protocol::data_frame(&reply).unwrap(),
    )
    .await;
    let Frame::Data { payload } = recv(&mut phone, |f| matches!(f, Frame::Data { .. })).await
    else {
        panic!("expected data");
    };
    assert_eq!(payload["live"]["sessionId"], "s1");
}
