//! 桥接 ↔ 中转全链路集成测试：配对、命令回环、事件转发、token 重连与房间重建。
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use futures::{SinkExt, StreamExt};
use harness_contracts::LiveEvent;
use harness_relay::hub::{Hub, HubConfig};
use harness_relay::{AppState, router};
use harness_remote::{AuditEntry, AuditKind, BridgeState, RemoteConfig, RemoteHost, spawn};
use harness_remote_protocol::{Frame, Payload, Role, parse_frame, write_frame};
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{broadcast, watch};
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

struct MockHost {
    config_tx: watch::Sender<RemoteConfig>,
    config_rx: watch::Receiver<RemoteConfig>,
    events_tx: broadcast::Sender<LiveEvent>,
    token: Mutex<Option<String>>,
    states: Mutex<Vec<BridgeState>>,
    calls: Mutex<Vec<(String, Value)>>,
    audits: Mutex<Vec<AuditEntry>>,
    /// 宿主提供的前端归档；None 表示无归档（跳过推送）。
    bundle: Mutex<Option<harness_remote::DistBundle>>,
}

impl MockHost {
    fn new(config: RemoteConfig) -> Arc<Self> {
        let (config_tx, config_rx) = watch::channel(config);
        let (events_tx, _) = broadcast::channel(256);
        Arc::new(Self {
            config_tx,
            config_rx,
            events_tx,
            token: Mutex::new(None),
            states: Mutex::new(Vec::new()),
            calls: Mutex::new(Vec::new()),
            audits: Mutex::new(Vec::new()),
            bundle: Mutex::new(None),
        })
    }

    async fn wait_state(&self, want: impl Fn(&BridgeState) -> bool) -> BridgeState {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            assert!(
                tokio::time::Instant::now() < deadline,
                "timeout waiting state; states={:?}",
                self.states.lock().unwrap()
            );
            if let Some(state) = self.states.lock().unwrap().iter().rev().find(|s| want(s)) {
                return state.clone();
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    async fn wait_audit(&self, want: impl Fn(&[AuditEntry]) -> bool) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            let audits = self.audits.lock().unwrap().clone();
            assert!(
                tokio::time::Instant::now() < deadline,
                "timeout waiting audit; audits={audits:?}"
            );
            if want(&audits) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    fn token(&self) -> Option<String> {
        self.token.lock().unwrap().clone()
    }
}

#[async_trait]
impl RemoteHost for MockHost {
    fn device_name(&self) -> String {
        "test-pc".into()
    }
    fn config_watch(&self) -> watch::Receiver<RemoteConfig> {
        self.config_rx.clone()
    }
    fn events(&self) -> broadcast::Receiver<LiveEvent> {
        self.events_tx.subscribe()
    }
    async fn load_token(&self) -> Option<String> {
        self.token.lock().unwrap().clone()
    }
    async fn store_token(&self, token: Option<&str>) {
        *self.token.lock().unwrap() = token.map(str::to_string);
    }
    async fn execute_cmd(
        &self,
        name: String,
        params: Value,
    ) -> Result<Value, harness_remote_protocol::CmdError> {
        self.calls.lock().unwrap().push((name, params));
        Ok(json!([]))
    }
    fn report_state(&self, state: BridgeState) {
        self.states.lock().unwrap().push(state);
    }
    async fn audit(&self, entry: AuditEntry) {
        self.audits.lock().unwrap().push(entry);
    }
    fn dist_bundle(&self) -> Option<harness_remote::DistBundle> {
        self.bundle.lock().unwrap().clone()
    }
}

async fn spawn_server() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let state = AppState {
        hub: Arc::new(Hub::new(HubConfig::default())),
        web_root: Some(std::env::temp_dir()),
    };
    tokio::spawn(async move {
        if let Err(err) = axum::serve(listener, router(state)).await {
            eprintln!("test relay exited: {err}");
        }
    });
    port
}

type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;

async fn connect_phone(port: u16, pair: &str) -> Ws {
    let (mut ws, _) = tokio_tungstenite::connect_async(format!("ws://127.0.0.1:{port}/ws"))
        .await
        .expect("phone connect");
    let hello = Frame::Hello {
        role: Role::Phone,
        name: "phone".into(),
        token: None,
        pair: Some(pair.into()),
        version: "test".into(),
        dist_hash: None,
    };
    ws.send(Message::Text(write_frame(&hello).unwrap().into()))
        .await
        .unwrap();
    ws
}

/// 手机以房间 token 重连（页面刷新、断网恢复）。
async fn connect_phone_token(port: u16, token: &str) -> Ws {
    let (mut ws, _) = tokio_tungstenite::connect_async(format!("ws://127.0.0.1:{port}/ws"))
        .await
        .expect("phone connect");
    let hello = Frame::Hello {
        role: Role::Phone,
        name: "phone".into(),
        token: Some(token.into()),
        pair: None,
        version: "test".into(),
        dist_hash: None,
    };
    ws.send(Message::Text(write_frame(&hello).unwrap().into()))
        .await
        .unwrap();
    ws
}

async fn recv_data(ws: &mut Ws) -> Payload {
    let deadline = Duration::from_secs(10);
    loop {
        let message = timeout(deadline, ws.next())
            .await
            .expect("phone recv timeout")
            .expect("phone closed")
            .expect("phone error");
        if let Message::Text(text) = message
            && let Ok(Frame::Data { payload }) = parse_frame(&text)
        {
            return serde_json::from_value(payload).expect("valid payload");
        }
    }
}

async fn send_payload(ws: &mut Ws, payload: &Payload) {
    let frame = harness_remote_protocol::data_frame(payload).unwrap();
    ws.send(Message::Text(write_frame(&frame).unwrap().into()))
        .await
        .unwrap();
}

/// 取出 WaitingPair 状态里的配对码。
fn pair_code_of(state: &BridgeState) -> String {
    match state {
        BridgeState::WaitingPair { pair_code, .. } => pair_code.clone(),
        other => panic!("expected waiting pair, got {other:?}"),
    }
}

#[tokio::test]
async fn pair_cmd_roundtrip_and_event_forward() {
    let port = spawn_server().await;
    let host = MockHost::new(RemoteConfig {
        server_url: format!("http://127.0.0.1:{port}"),
        enabled: true,
        cmd_whitelist: Vec::new(),
    });
    spawn(host.clone()).expect("桥接任务应启动");
    let waiting = host
        .wait_state(|s| matches!(s, BridgeState::WaitingPair { .. }))
        .await;
    let pair_code = pair_code_of(&waiting);
    assert!(
        !host.token().unwrap_or_default().is_empty(),
        "hello-ok 后应持久化房间 token"
    );

    let mut phone = connect_phone(port, &pair_code).await;
    host.wait_state(|s| {
        matches!(
            s,
            BridgeState::Paired {
                phone_online: true,
                ..
            }
        )
    })
    .await;

    // 手机 → 桥接 → 执行器 → 回程结果
    send_payload(
        &mut phone,
        &Payload::Cmd {
            id: 5,
            name: "session_list".into(),
            params: json!({"workspaceId": "w1"}),
        },
    )
    .await;
    match recv_data(&mut phone).await {
        Payload::CmdRes { id, ok, result, .. } => {
            assert_eq!(id, 5);
            assert!(ok);
            assert_eq!(result, Some(json!([])));
        }
        other => panic!("expected cmd-res, got {other:?}"),
    }
    let calls = host.calls.lock().unwrap().clone();
    assert_eq!(
        calls,
        vec![("session_list".into(), json!({"workspaceId": "w1"}))]
    );

    // 桌面事件广播 → 手机
    host.events_tx
        .send(LiveEvent::Status {
            session_id: "s1".into(),
            status: "running".into(),
        })
        .unwrap();
    match recv_data(&mut phone).await {
        Payload::Event { live } => {
            assert_eq!(live["type"], "status");
            assert_eq!(live["sessionId"], "s1");
        }
        other => panic!("expected event, got {other:?}"),
    }
}

#[tokio::test]
async fn whitelist_blocks_unlisted_cmds_and_audits() {
    let port = spawn_server().await;
    let host = MockHost::new(RemoteConfig {
        server_url: format!("http://127.0.0.1:{port}"),
        enabled: true,
        cmd_whitelist: vec!["session_list".into()],
    });
    spawn(host.clone()).expect("桥接任务应启动");
    let waiting = host
        .wait_state(|s| matches!(s, BridgeState::WaitingPair { .. }))
        .await;
    let pair_code = pair_code_of(&waiting);
    let mut phone = connect_phone(port, &pair_code).await;
    host.wait_state(|s| {
        matches!(
            s,
            BridgeState::Paired {
                phone_online: true,
                ..
            }
        )
    })
    .await;

    // 白名单外命令：不进执行器，直接回 CMD_FORBIDDEN。
    send_payload(
        &mut phone,
        &Payload::Cmd {
            id: 1,
            name: "workspace_open".into(),
            params: json!({}),
        },
    )
    .await;
    match recv_data(&mut phone).await {
        Payload::CmdRes { id, ok, error, .. } => {
            assert_eq!(id, 1);
            assert!(!ok);
            let error = error.expect("白名单外命令应携带错误");
            assert_eq!(error.code, "CMD_FORBIDDEN");
        }
        other => panic!("expected cmd-res, got {other:?}"),
    }
    assert!(
        host.calls.lock().unwrap().is_empty(),
        "白名单外命令不应触达执行器"
    );

    // 白名单内命令正常执行。
    send_payload(
        &mut phone,
        &Payload::Cmd {
            id: 2,
            name: "session_list".into(),
            params: json!({}),
        },
    )
    .await;
    match recv_data(&mut phone).await {
        Payload::CmdRes { id, ok, .. } => {
            assert_eq!(id, 2);
            assert!(ok);
        }
        other => panic!("expected cmd-res, got {other:?}"),
    }
    assert_eq!(host.calls.lock().unwrap().len(), 1);

    // 审计覆盖：拒绝 + 成功 + 配对成功（等待扫码后的首次上线）。
    host.wait_audit(|audits| {
        audits.iter().any(|entry| {
            entry.kind == AuditKind::Cmd
                && entry.name.as_deref() == Some("workspace_open")
                && entry.ok == Some(false)
                && entry.code.as_deref() == Some("CMD_FORBIDDEN")
        }) && audits
            .iter()
            .any(|entry| entry.kind == AuditKind::Cmd && entry.ok == Some(true))
    })
    .await;
    host.wait_audit(|audits| {
        audits
            .iter()
            .any(|entry| entry.kind == AuditKind::Pair && entry.detail == "配对成功")
    })
    .await;

    // 手机断开后审计下线。
    phone.close(None).await.unwrap();
    host.wait_audit(|audits| {
        audits
            .iter()
            .any(|entry| entry.kind == AuditKind::PhoneOffline)
    })
    .await;
}

#[tokio::test]
async fn stale_token_rebuilds_room_and_phone_token_still_binds() {
    // 桌面持中转不认识的 token（房间回收 / 中转重启 / 桌面重启后）：
    // 桥接按原 token 重建房间并回到已配对态，不清 token、不重新出配对码；
    // 手机持同一 token 重连直接进入房间，命令回环可用。
    let port = spawn_server().await;
    let host = MockHost::new(RemoteConfig {
        server_url: format!("http://127.0.0.1:{port}"),
        enabled: true,
        cmd_whitelist: Vec::new(),
    });
    *host.token.lock().unwrap() = Some("stale-token".into());
    spawn(host.clone()).expect("桥接任务应启动");
    host.wait_state(|s| {
        matches!(
            s,
            BridgeState::Paired {
                phone_online: false,
                ..
            }
        )
    })
    .await;
    assert_eq!(
        host.token().as_deref(),
        Some("stale-token"),
        "房间重建后 token 保持不变"
    );
    host.wait_audit(|audits| {
        audits
            .iter()
            .any(|entry| entry.kind == AuditKind::Pair && entry.detail == "重新连接")
    })
    .await;

    // 手机持旧 token 重连：进入重建后的房间。
    let mut phone = connect_phone_token(port, "stale-token").await;
    host.wait_state(|s| {
        matches!(
            s,
            BridgeState::Paired {
                phone_online: true,
                ..
            }
        )
    })
    .await;
    // 命令回环在重建的房间内正常工作。
    send_payload(
        &mut phone,
        &Payload::Cmd {
            id: 7,
            name: "session_list".into(),
            params: json!({}),
        },
    )
    .await;
    match recv_data(&mut phone).await {
        Payload::CmdRes { id, ok, .. } => {
            assert_eq!(id, 7);
            assert!(ok);
        }
        other => panic!("expected cmd-res, got {other:?}"),
    }
}

#[tokio::test]
async fn disable_stops_bridge() {
    let port = spawn_server().await;
    let host = MockHost::new(RemoteConfig {
        server_url: format!("http://127.0.0.1:{port}"),
        enabled: true,
        cmd_whitelist: Vec::new(),
    });
    spawn(host.clone()).expect("桥接任务应启动");
    host.wait_state(|s| matches!(s, BridgeState::WaitingPair { .. }))
        .await;
    host.config_tx.send_modify(|config| config.enabled = false);
    host.wait_state(|s| matches!(s, BridgeState::Disabled))
        .await;
    // 重新启用后回到连接流程
    host.config_tx.send_modify(|config| config.enabled = true);
    host.wait_state(|s| {
        matches!(
            s,
            BridgeState::WaitingPair { .. } | BridgeState::Paired { .. }
        )
    })
    .await;
}

/// 契约：无 tokio 运行时上下文调用 spawn 应返回 Err，而不是 panic 拖垮宿主进程。
/// 桌面壳在 setup 主线程同步上下文安装桥接，裸 `tokio::spawn` 曾致启动即闪退。
#[test]
fn spawn_outside_runtime_returns_error_instead_of_panicking() {
    let host = MockHost::new(RemoteConfig::default());
    let error = spawn(host).expect_err("无 runtime 上下文应返回 Err");
    assert!(!error.to_string().is_empty());
}

/// 契约：tokio 运行时上下文内调用 spawn 应成功返回常驻任务句柄。
#[tokio::test]
async fn spawn_inside_runtime_returns_task_handle() {
    let host = MockHost::new(RemoteConfig::default());
    let task = spawn(host).expect("runtime 上下文内应返回 Ok");
    task.abort();
}

/// 构造只含 index.html 的测试归档。
fn test_bundle(index_html: &str) -> harness_remote::DistBundle {
    let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(
        Vec::new(),
        flate2::Compression::default(),
    ));
    let content = index_html.as_bytes();
    let mut header = tar::Header::new_gnu();
    header.set_size(content.len() as u64);
    header.set_mode(0o644);
    header.set_cksum();
    builder
        .append_data(&mut header, "index.html", content)
        .unwrap();
    let bytes = builder.into_inner().unwrap().finish().unwrap();
    harness_remote::DistBundle {
        version: "0.5.0".into(),
        bytes,
    }
}

/// 轮询 HTTP 页面直到出现期望内容或超时。
async fn wait_page(url: &str, want: &str, deadline: tokio::time::Instant) -> String {
    loop {
        assert!(
            tokio::time::Instant::now() < deadline,
            "页面缓存未在期限内生效；url={url}"
        );
        if let Ok(response) = reqwest::get(url).await
            && response.status().as_u16() == 200
        {
            let body = response.text().await.unwrap_or_default();
            if body.contains(want) {
                return body;
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn dist_push_serves_cached_page_via_relay() {
    let port = spawn_server().await;
    let host = MockHost::new(RemoteConfig {
        server_url: format!("http://127.0.0.1:{port}"),
        enabled: true,
        cmd_whitelist: Vec::new(),
    });
    *host.bundle.lock().unwrap() = Some(test_bundle("<html>desktop-page-v1</html>"));
    spawn(host.clone()).expect("桥接任务应启动");
    host.wait_state(|s| matches!(s, BridgeState::WaitingPair { .. }))
        .await;
    let token = host.token().expect("hello-ok 后应持久化 token");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    let url = format!("http://127.0.0.1:{port}/connect/{token}");
    wait_page(&url, "desktop-page-v1", deadline).await;

    // 宿主切换新版本归档并触发重连：桥接重新推送，页面随桌面升级。
    *host.bundle.lock().unwrap() = Some(test_bundle("<html>desktop-page-v2</html>"));
    host.config_tx.send_modify(|config| config.enabled = false);
    host.wait_state(|s| matches!(s, BridgeState::Disabled))
        .await;
    host.config_tx.send_modify(|config| config.enabled = true);
    host.wait_state(|s| {
        matches!(
            s,
            BridgeState::Paired { .. } | BridgeState::WaitingPair { .. }
        )
    })
    .await;
    wait_page(&url, "desktop-page-v2", deadline).await;
}

#[tokio::test]
async fn dist_push_failure_audited() {
    let port = spawn_server().await;
    let host = MockHost::new(RemoteConfig {
        server_url: format!("http://127.0.0.1:{port}"),
        enabled: true,
        cmd_whitelist: Vec::new(),
    });
    // 非 gzip 字节：中转解包失败回 nack，桥接落审计。
    *host.bundle.lock().unwrap() = Some(harness_remote::DistBundle {
        version: "0.5.0".into(),
        bytes: b"not-a-gzip-stream".to_vec(),
    });
    spawn(host.clone()).expect("桥接任务应启动");
    host.wait_state(|s| matches!(s, BridgeState::WaitingPair { .. }))
        .await;
    host.wait_audit(|audits| {
        audits
            .iter()
            .any(|entry| entry.kind == AuditKind::DistPush && entry.ok == Some(false))
    })
    .await;
}
