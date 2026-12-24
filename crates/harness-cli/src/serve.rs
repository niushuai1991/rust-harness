//! `harness serve`：CLI 服务模式——进程在终端常驻，复用 harness-remote 桥接
//! 经中转服务接入手机远程控制；手机命令在 CLI 侧由 `remote_exec` 直接执行
//! （不依赖桌面 WebView），前端与中转零改动。
//!
//! 配置（中转地址、房间 token、命令白名单）与桌面端共用同一数据目录的 KV：
//! 桌面端配置过手机连接后，`harness serve` 直接沿用已设置的地址，桌面与
//! 服务切换时手机凭同一房间 token 自动重连，无需重新配对。同一数据目录的
//! 宿主互斥由既有的 host.lock 保证。
use std::path::PathBuf;
use std::sync::Arc;

use harness_contracts::{AppError, AppResult};
use harness_orchestration::Installed;
use harness_remote::audit::append_audit;
use harness_remote::{BridgeState, RemoteConfig, RemoteHost};
use harness_remote_protocol::CmdError;
use harness_runtime::Runtime;
use serde_json::json;
use tokio::sync::watch;

/// 与桌面端一致的 KV 键（同一数据目录下共享）。
const KV_SERVER_URL: &str = "remote.server_url";
const KV_TOKEN: &str = "remote.room_token";
const KV_WHITELIST: &str = "remote.cmd_whitelist";
/// 远程审计日志（JSONL，追加写），与桌面端同名同格式。
const AUDIT_FILE: &str = "remote-audit.jsonl";

/// serve 子命令参数。
#[derive(clap::Args, Debug, Default)]
pub struct ServeArgs {
    /// 中转服务地址（覆盖已保存配置并写回；缺省读已设置的 remote.server_url）
    #[arg(long, value_name = "URL")]
    pub relay: Option<String>,
    /// 设备显示名（缺省用主机名 + CLI 标记）
    #[arg(long, value_name = "NAME")]
    pub name: Option<String>,
    /// 手机命令白名单（逗号分隔命令名；缺省沿用已保存配置，未配置时不限制）
    #[arg(long, value_name = "CMD,CMD")]
    pub whitelist: Option<String>,
}

/// 解析中转配置：`--relay` 覆盖并写回 KV；缺省读已设置的 remote.server_url。
pub async fn resolve_relay_config(runtime: &Runtime, args: &ServeArgs) -> AppResult<RemoteConfig> {
    let stored: Option<String> = runtime
        .store
        .get(KV_SERVER_URL)
        .await
        .ok()
        .flatten()
        .and_then(|value| value.as_str().map(str::to_owned));
    let server_url = match args.relay.clone().filter(|url| !url.trim().is_empty()) {
        Some(url) => {
            runtime.store.set(KV_SERVER_URL, &json!(url)).await?;
            url
        }
        None => stored.filter(|url| !url.trim().is_empty()).ok_or_else(|| {
            AppError::new(
                "REMOTE_UNCONFIGURED",
                "未配置中转地址：先在桌面端「手机连接」设置服务器，或用 harness serve --relay <URL> 指定",
            )
        })?,
    };
    let cmd_whitelist = match &args.whitelist {
        Some(list) => parse_whitelist(list),
        None => load_whitelist(runtime).await,
    };
    Ok(RemoteConfig {
        server_url,
        enabled: true,
        cmd_whitelist,
    })
}

/// 逗号分隔白名单解析（与设置页逐条匹配语义一致：空清单 = 不限制）。
fn parse_whitelist(list: &str) -> Vec<String> {
    list.split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .collect()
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

/// 构建期打包的 dist 归档（`build.rs` 把仓库根 `dist/` 写入 OUT_DIR）。
///
/// 空归档表示构建时未跑 `npm run build`（纯 cargo 构建），返回 None 跳过
/// 推送；中转按磁盘目录/内嵌产物兜底托管手机页面。
fn embedded_dist_bundle() -> Option<harness_remote::DistBundle> {
    const EMPTY: &[u8] = b"";
    let bytes: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/dist-bundle.tar.gz"));
    (bytes.len() > EMPTY.len()).then(|| harness_remote::DistBundle {
        version: env!("CARGO_PKG_VERSION").into(),
        bytes: bytes.to_vec(),
    })
}

fn default_device_name() -> String {
    let host = std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "unknown".into());
    format!("{host} · CLI 服务")
}

/// CLI 侧桥接宿主：KV 注入（与桌面同键）、终端状态上报、审计落盘与
/// 命令执行（`remote_exec`，无 WebView 依赖）。
struct CliHost {
    runtime: Arc<Runtime>,
    orch: Installed,
    mentions: Arc<harness_platform::MentionFileIndex>,
    device: String,
    /// watch Sender 必须随宿主保活（不读不写）：drop 会让桥接的 `changed()`
    /// 立即返回 Err，被当作配置变更进入无退避重连快循环（桌面端存于
    /// RemoteManager 同理）。
    #[allow(dead_code)]
    config_tx: watch::Sender<RemoteConfig>,
    config_rx: watch::Receiver<RemoteConfig>,
    audit_path: PathBuf,
    has_dist: bool,
}

impl CliHost {
    fn new(runtime: Arc<Runtime>, orch: Installed, config: RemoteConfig, args: &ServeArgs) -> Self {
        let (config_tx, config_rx) = watch::channel(config);
        let audit_path = runtime.workspaces.data_dir().join(AUDIT_FILE);
        Self {
            runtime,
            orch,
            mentions: Arc::new(harness_platform::MentionFileIndex::new()),
            device: args
                .name
                .clone()
                .filter(|name| !name.trim().is_empty())
                .unwrap_or_else(default_device_name),
            config_tx,
            config_rx,
            audit_path,
            has_dist: embedded_dist_bundle().is_some(),
        }
    }
}

#[async_trait::async_trait]
impl RemoteHost for CliHost {
    fn device_name(&self) -> String {
        self.device.clone()
    }

    fn config_watch(&self) -> watch::Receiver<RemoteConfig> {
        self.config_rx.clone()
    }

    fn events(&self) -> tokio::sync::broadcast::Receiver<harness_contracts::LiveEvent> {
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
        let value = token
            .map(|token| json!(token))
            .unwrap_or(serde_json::Value::Null);
        let _ = self.runtime.store.set(KV_TOKEN, &value).await;
    }

    async fn execute_cmd(
        &self,
        name: String,
        params: serde_json::Value,
    ) -> Result<serde_json::Value, CmdError> {
        let ctx = super::remote_exec::RemoteExecContext {
            runtime: self.runtime.clone(),
            orch: &self.orch,
            mentions: self.mentions.clone(),
        };
        super::remote_exec::remote_exec(&ctx, &name, params)
            .await
            .map_err(|error| CmdError::new(error.code.clone(), error.message.clone()))
    }

    fn report_state(&self, state: BridgeState) {
        match &state {
            BridgeState::Disabled => println!("手机连接：未启用"),
            BridgeState::Connecting { server } => println!("手机连接：正在连接 {server} …"),
            BridgeState::WaitingPair { server, pair_code } => println!(
                "手机连接：等待配对——手机浏览器打开 {}/pair/{pair_code}（或桌面端生成连接地址）",
                server.trim_end_matches('/')
            ),
            BridgeState::Paired {
                server: _,
                phone_online,
            } => println!(
                "手机连接：已配对（{}）",
                if *phone_online {
                    "手机在线"
                } else {
                    "手机未连接"
                }
            ),
            BridgeState::Reconnecting { server, attempt } => {
                println!("手机连接：{server} 重连中（第 {} 次重试）", attempt + 1)
            }
            BridgeState::Error { server, message } => {
                println!("手机连接：{server} 连接异常——{message}")
            }
        }
    }

    async fn audit(&self, entry: harness_remote::AuditEntry) {
        if let Err(error) = append_audit(&self.audit_path, &entry).await {
            tracing::warn!("远程审计写入失败：{error}");
        }
    }

    fn dist_bundle(&self) -> Option<harness_remote::DistBundle> {
        if self.has_dist {
            embedded_dist_bundle()
        } else {
            None
        }
    }
}

/// serve 主循环：解析配置 → 启动桥接 → 常驻至 Ctrl+C。
pub async fn execute(runtime: Arc<Runtime>, orch: Installed, args: ServeArgs) -> AppResult<()> {
    let config = resolve_relay_config(&runtime, &args).await?;
    let host = Arc::new(CliHost::new(runtime.clone(), orch, config.clone(), &args));
    println!("Rust Harness CLI 服务模式");
    println!("  设备名称：{}", host.device_name());
    println!("  中转服务器：{}", config.server_url);
    println!(
        "  手机页面：{}",
        if host.has_dist {
            "随构建内嵌（连接后自动推送）"
        } else {
            "未打包（由中转端磁盘目录或内嵌产物兜底）"
        }
    );
    println!("  数据目录：{}", runtime.workspaces.data_dir().display());
    println!("退出方式：Ctrl+C（运行中的会话任务将被停止）");
    // 已在 tokio 运行时上下文内（#[tokio::main]），桥接任务直接 spawn。
    harness_remote::spawn(host.clone()).map_err(|error| AppError::new("CLI", error.to_string()))?;
    tokio::signal::ctrl_c()
        .await
        .map_err(|error| AppError::new("CLI", format!("退出信号监听失败：{error}")))?;
    println!("收到退出信号，正在停止运行中的会话任务…");
    runtime.cancel_all();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whitelist_splits_and_trims() {
        assert_eq!(parse_whitelist(" a,b ,c\n"), vec!["a", "b", "c"]);
        assert!(parse_whitelist(" , ,").is_empty());
        assert!(parse_whitelist("").is_empty());
    }

    #[test]
    fn embedded_dist_bundle_is_valid_or_empty() {
        match embedded_dist_bundle() {
            Some(bundle) => {
                assert_eq!(&bundle.bytes[..2], &[0x1f, 0x8b], "归档应为 gzip 格式");
                assert!(!bundle.version.is_empty());
            }
            None => {
                // 纯 cargo 构建未跑前端构建：空归档返回 None 属合法状态。
            }
        }
    }
}

/// 端到端冒烟：CliHost 真连本地 relay——配对绑定、手机命令回环、UNSUPPORTED
/// 错误回传与审计落盘（协议层细节由 harness-remote 与 relay 测试覆盖）。
#[cfg(test)]
mod end_to_end {
    use super::*;
    use futures::{SinkExt, StreamExt};
    use harness_relay::hub::{Hub, HubConfig};
    use harness_relay::{AppState, router};
    use harness_remote_protocol::{Frame, Payload, Role, data_frame, parse_frame, write_frame};
    use tokio::net::TcpListener;
    use tokio_tungstenite::tungstenite::Message;
    use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

    async fn spawn_relay() -> u16 {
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

    type Ws = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

    /// 手机凭房间 token 重连（页面刷新/断网恢复；配对码路径由桥接测试覆盖）。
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

    async fn send_cmd(ws: &mut Ws, id: u64, name: &str, params: serde_json::Value) {
        let frame = data_frame(&Payload::Cmd {
            id,
            name: name.into(),
            params,
        })
        .unwrap();
        ws.send(Message::Text(write_frame(&frame).unwrap().into()))
            .await
            .unwrap();
    }

    /// ChatCompletions mock：每个请求都回复流式 "finished"（无工具调用）。
    async fn mock_finished() -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}/v1", listener.local_addr().unwrap());
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let mut bytes = Vec::new();
                let header_end = loop {
                    let mut buffer = [0u8; 4096];
                    let n = socket.read(&mut buffer).await.unwrap();
                    if n == 0 {
                        break bytes.len();
                    }
                    bytes.extend_from_slice(&buffer[..n]);
                    if let Some(pos) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
                        break pos + 4;
                    }
                };
                let headers = String::from_utf8_lossy(&bytes[..header_end]).to_lowercase();
                if let Some(length) = headers.lines().find_map(|line| {
                    let (k, v) = line.split_once(':')?;
                    k.eq_ignore_ascii_case("content-length")
                        .then(|| v.trim().parse::<usize>().ok())?
                }) {
                    while bytes.len() < header_end + length {
                        let mut buffer = [0u8; 4096];
                        let n = socket.read(&mut buffer).await.unwrap();
                        if n == 0 {
                            break;
                        }
                        bytes.extend_from_slice(&buffer[..n]);
                    }
                }
                // Token-budget enforcement requires usage on every successful model response.
                let body = "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"finished\"},\"finish_reason\":\"stop\"}]}\n\ndata: {\"choices\":[],\"usage\":{\"prompt_tokens\":1,\"completion_tokens\":1}}\n\ndata: [DONE]\n\n";
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                socket.write_all(head.as_bytes()).await.unwrap();
                socket.write_all(body.as_bytes()).await.unwrap();
                socket.flush().await.unwrap();
            }
        });
        base
    }

    async fn recv_payload(ws: &mut Ws) -> Payload {
        let deadline = std::time::Duration::from_secs(10);
        loop {
            let message = tokio::time::timeout(deadline, ws.next())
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

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn cli_host_pairs_and_executes_remote_cmds() {
        let port = spawn_relay().await;
        let temp = tempfile::tempdir().unwrap();
        let runtime = harness_runtime::Runtime::open(temp.path().join("host"))
            .await
            .unwrap();
        let orch = harness_orchestration::install(runtime.clone()).unwrap();
        runtime
            .store
            .set(KV_SERVER_URL, &json!(format!("http://127.0.0.1:{port}")))
            .await
            .unwrap();
        let args = ServeArgs::default();
        let config = resolve_relay_config(&runtime, &args).await.unwrap();
        let host = Arc::new(CliHost::new(runtime.clone(), orch, config, &args));
        harness_remote::spawn(host.clone()).unwrap();

        // hello-ok 后桥接把房间 token 写入 KV（与桌面同键）。
        let token = {
            let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
            loop {
                assert!(
                    tokio::time::Instant::now() < deadline,
                    "等待房间 token 超时"
                );
                if let Some(token) = runtime
                    .store
                    .get(KV_TOKEN)
                    .await
                    .unwrap()
                    .and_then(|value| value.as_str().map(str::to_string))
                {
                    break token;
                }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
        };
        assert!(!token.is_empty());

        // 手机凭 token 重连 → 命令回环在 CLI 适配器上执行。
        let mut phone = connect_phone_token(port, &token).await;
        send_cmd(&mut phone, 1, "session_list", json!({})).await;
        match recv_payload(&mut phone).await {
            Payload::CmdRes { id, ok, result, .. } => {
                assert_eq!(id, 1);
                assert!(ok);
                assert_eq!(result, Some(json!([])));
            }
            other => panic!("expected cmd-res, got {other:?}"),
        }

        // 未适配命令：错误码 UNSUPPORTED 原样回传手机。
        send_cmd(&mut phone, 2, "chatgpt_login_start", json!({})).await;
        match recv_payload(&mut phone).await {
            Payload::CmdRes { id, ok, error, .. } => {
                assert_eq!(id, 2);
                assert!(!ok);
                assert_eq!(error.expect("错误应携带 code").code, "UNSUPPORTED");
            }
            other => panic!("expected cmd-res, got {other:?}"),
        }

        // 审计落盘：两次命令（成功 + UNSUPPORTED 失败）记录进 JSONL。
        let audit_path = temp.path().join("host").join(AUDIT_FILE);
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            assert!(tokio::time::Instant::now() < deadline, "等待审计记录超时");
            if let Ok(text) = std::fs::read_to_string(&audit_path)
                && text.contains("\"name\":\"session_list\"")
                && text.contains("\"name\":\"chatgpt_login_start\"")
            {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    }

    /// 手机发送消息后的事件流契约：runtime 的 LiveEvent（user.message、
    /// turn.start、delta、turn.end）必须经桥接 event 帧到达手机——手机端
    /// 发送只等 10 秒受理，时间线渲染完全依赖这条流（真机缺陷排查）。
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn remote_send_streams_events_back_to_phone() {
        use harness_contracts::LiveEvent;
        let port = spawn_relay().await;
        let temp = tempfile::tempdir().unwrap();
        let runtime = harness_runtime::Runtime::open(temp.path().join("host"))
            .await
            .unwrap();
        let orch = harness_orchestration::install(runtime.clone()).unwrap();
        runtime
            .store
            .set(KV_SERVER_URL, &json!(format!("http://127.0.0.1:{port}")))
            .await
            .unwrap();
        let args = ServeArgs::default();
        let config = resolve_relay_config(&runtime, &args).await.unwrap();
        let host = Arc::new(CliHost::new(runtime.clone(), orch, config, &args));
        harness_remote::spawn(host.clone()).unwrap();
        let token = {
            let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
            loop {
                assert!(
                    tokio::time::Instant::now() < deadline,
                    "等待房间 token 超时"
                );
                if let Some(token) = runtime
                    .store
                    .get(KV_TOKEN)
                    .await
                    .unwrap()
                    .and_then(|value| value.as_str().map(str::to_string))
                {
                    break token;
                }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
        };
        let mut phone = connect_phone_token(port, &token).await;

        // mock 模型 + 工作区 + 会话，全部经手机命令回环完成。
        let base = mock_finished().await;
        let source = temp.path().join("source");
        std::fs::create_dir_all(&source).unwrap();
        runtime
            .models
            .save_provider(
                serde_json::from_value(json!({
                    "id": "fixture", "name": "fixture", "builtin": false,
                    "credentialRef": "test/none", "defaultModel": "mock",
                    "endpoints": [{"apiMode": "chatCompletions", "baseUrl": base}],
                }))
                .unwrap(),
                None,
            )
            .await
            .unwrap();
        runtime
            .models
            .save_model(
                serde_json::from_value(json!({
                    "id": "mock", "name": "mock", "providerId": "fixture",
                    "apiMode": "chatCompletions", "model": "model",
                    "credentialRef": "test/none", "baseUrl": base,
                    "maxOutputTokens": 1024,
                }))
                .unwrap(),
                None,
            )
            .await
            .unwrap();
        send_cmd(
            &mut phone,
            1,
            "workspace_open",
            json!({"path": source.to_str().unwrap()}),
        )
        .await;
        let Payload::CmdRes {
            id: 1,
            ok: true,
            result: workspace,
            ..
        } = recv_payload(&mut phone).await
        else {
            panic!("workspace_open 应成功");
        };
        let workspace_id = workspace.unwrap()["id"].as_str().unwrap().to_string();
        send_cmd(
            &mut phone,
            2,
            "session_create",
            json!({"workspaceId": workspace_id, "title": "新会话"}),
        )
        .await;
        let Payload::CmdRes {
            id: 2,
            ok: true,
            result: session,
            ..
        } = recv_payload(&mut phone).await
        else {
            panic!("session_create 应成功");
        };
        let session_id = session.unwrap()["id"].as_str().unwrap().to_string();

        // 发送消息：cmd-res 阻塞到回合结束；期间收集全部 event 帧。
        send_cmd(
            &mut phone,
            3,
            "session_send",
            json!({"sessionId": session_id, "text": "总结项目", "modelId": "mock"}),
        )
        .await;
        let mut events: Vec<LiveEvent> = Vec::new();
        let mut send_settled = false;
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(30);
        while !send_settled {
            assert!(tokio::time::Instant::now() < deadline, "等待回合完成超时");
            match recv_payload(&mut phone).await {
                Payload::Event { live } => {
                    if let Ok(event) = serde_json::from_value::<LiveEvent>(live) {
                        events.push(event);
                    }
                }
                Payload::CmdRes { id, ok, error, .. } => {
                    assert_eq!(id, 3, "unexpected cmd-res");
                    assert!(ok, "session_send 失败：{error:?}");
                    // 成功结果为 Value::Null（JSON null 反序列化后 Option 为 None）。
                    send_settled = true;
                }
                other => panic!("unexpected payload: {other:?}"),
            }
        }
        let kinds: Vec<&str> = events
            .iter()
            .filter_map(|event| match event {
                LiveEvent::Durable { event } => Some(event.kind.as_str()),
                LiveEvent::Delta { .. } => Some("delta"),
                LiveEvent::Status { .. } => Some("status"),
            })
            .collect();
        for kind in ["inbox.queued", "turn.start", "user.message", "turn.end"] {
            assert!(
                kinds.contains(&kind),
                "手机应收到 {kind} 事件帧，实际：{kinds:?}"
            );
        }
        assert!(
            events
                .iter()
                .any(|event| matches!(event, LiveEvent::Delta { .. })),
            "手机应收到流式 delta 事件"
        );
    }
}
