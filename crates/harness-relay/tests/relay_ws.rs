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
        dist_hash: None,
    }
}

fn hello_with_dist(role: Role, token: Option<String>, dist_hash: Option<String>) -> Frame {
    Frame::Hello {
        role,
        name: "tester".into(),
        token,
        pair: None,
        version: "test".into(),
        dist_hash,
    }
}

/// 构造测试归档推送帧。
fn dist_push(hash: &str) -> Frame {
    Frame::DistPush {
        version: "0.5.0".into(),
        hash: hash.into(),
        data: archive(&[
            ("index.html", "<html>page</html>".as_bytes()),
            ("assets/app.js", b"console.log(1)"),
        ]),
    }
}

/// 打包 base64(tar.gz) 测试归档。
fn archive(entries: &[(&str, &[u8])]) -> String {
    use base64::Engine as _;
    let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(
        Vec::new(),
        flate2::Compression::default(),
    ));
    for (name, content) in entries {
        let mut header = tar::Header::new_gnu();
        header.set_size(content.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        builder.append_data(&mut header, name, *content).unwrap();
    }
    let gzip = builder.into_inner().unwrap().finish().unwrap();
    base64::engine::general_purpose::STANDARD.encode(gzip)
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
async fn device_pushes_dist_once_per_version() {
    let port = spawn_server().await;
    // 首次连接：缓存空，中转要求推送
    let mut device = connect(port).await;
    send(
        &mut device,
        &hello_with_dist(Role::Device, None, Some("h1".into())),
    )
    .await;
    let Frame::HelloOk {
        token,
        dist_needed: Some(needs),
        ..
    } = recv(&mut device, |f| matches!(f, Frame::HelloOk { .. })).await
    else {
        panic!("expected hello-ok with dist_needed");
    };
    assert!(needs, "缓存为空时应要求推送");
    send(&mut device, &dist_push("h1")).await;
    let ack = recv(&mut device, |f| matches!(f, Frame::DistAck { .. })).await;
    let Frame::DistAck { ok, message } = ack else {
        panic!("expected dist ack");
    };
    assert!(ok, "推送应成功：{message}");

    // 相同哈希重连：不再要求推送
    let mut device2 = connect(port).await;
    send(
        &mut device2,
        &hello_with_dist(Role::Device, Some(token.clone()), Some("h1".into())),
    )
    .await;
    let Frame::HelloOk {
        dist_needed: Some(needs),
        ..
    } = recv(&mut device2, |f| matches!(f, Frame::HelloOk { .. })).await
    else {
        panic!("expected hello-ok with dist_needed");
    };
    assert!(!needs, "哈希一致时不应要求推送");

    // 新版本重连：重新要求推送并覆盖缓存
    send(
        &mut device2,
        &Frame::DistPush {
            version: "0.6.0".into(),
            hash: "h2".into(),
            data: archive(&[("index.html", "<html>new</html>".as_bytes())]),
        },
    )
    .await;
    let Frame::DistAck { ok, message } =
        recv(&mut device2, |f| matches!(f, Frame::DistAck { .. })).await
    else {
        panic!("expected dist ack");
    };
    assert!(ok, "新版本推送应成功：{message}");
}

#[tokio::test]
async fn phone_dist_push_is_ignored() {
    let port = spawn_server().await;
    let mut device = connect(port).await;
    send(
        &mut device,
        &hello_with_dist(Role::Device, None, Some("h1".into())),
    )
    .await;
    let Frame::HelloOk { pair_code, .. } =
        recv(&mut device, |f| matches!(f, Frame::HelloOk { .. })).await
    else {
        panic!("expected hello-ok");
    };
    let mut phone = connect(port).await;
    send(&mut phone, &hello(Role::Phone, None, pair_code)).await;
    let Frame::HelloOk { token, .. } =
        recv(&mut phone, |f| matches!(f, Frame::HelloOk { .. })).await
    else {
        panic!("expected phone hello-ok");
    };
    // 手机推送应被忽略：观察窗口内不出现 DistAck
    send(&mut phone, &dist_push("h-phone")).await;
    let deadline = tokio::time::Instant::now() + Duration::from_millis(800);
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            break;
        }
        match timeout(remaining, phone.next()).await {
            Ok(Some(Ok(tokio_tungstenite::tungstenite::Message::Text(text)))) => {
                assert!(
                    !matches!(parse_frame(&text), Ok(Frame::DistAck { .. })),
                    "手机不应收到 DistAck：{text}"
                );
            }
            Ok(Some(_)) => continue,
            _ => break,
        }
    }
    // 桌面连接仍正常（房间未受手机推送影响）
    send(&mut device, &dist_push("h1")).await;
    let Frame::DistAck { ok, message } =
        recv(&mut device, |f| matches!(f, Frame::DistAck { .. })).await
    else {
        panic!("expected dist ack");
    };
    assert!(ok, "桌面推送应正常受理：{message}");
    let _ = token;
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
