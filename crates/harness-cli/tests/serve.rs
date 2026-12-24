//! `harness serve` 集成测试：手机命令适配器与中转配置解析的行为契约。
use std::sync::Arc;

use harness_cli::remote_exec::{RemoteExecContext, remote_exec};
use harness_cli::serve::{ServeArgs, resolve_relay_config};
use harness_orchestration::install;
use harness_runtime::Runtime;
use serde_json::{Value, json};

/// 构建测试依赖：临时数据目录 runtime + orchestration。
/// `Installed` 不可克隆且 `RemoteExecContext` 借用它，由测试函数自己组装上下文。
async fn fixture() -> (
    tempfile::TempDir,
    Arc<Runtime>,
    harness_orchestration::Installed,
) {
    let temp = tempfile::tempdir().unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let orch = install(runtime.clone()).unwrap();
    (temp, runtime, orch)
}

fn context<'a>(
    runtime: &'a Arc<Runtime>,
    orch: &'a harness_orchestration::Installed,
) -> RemoteExecContext<'a> {
    RemoteExecContext {
        runtime: runtime.clone(),
        orch,
        mentions: Arc::new(harness_platform::MentionFileIndex::new()),
    }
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

/// 配置 mock 模型（与 `harness call provider.save/model.save` 同参数结构）。
async fn configure_model(runtime: &Runtime, base: &str) {
    let provider = json!({
        "id": "fixture", "name": "fixture", "builtin": false,
        "credentialRef": "test/none", "defaultModel": "mock",
        "endpoints": [{"apiMode": "chatCompletions", "baseUrl": base}],
    });
    runtime
        .models
        .save_provider(serde_json::from_value(provider).unwrap(), None)
        .await
        .unwrap();
    let model = json!({
        "id": "mock", "name": "mock", "providerId": "fixture",
        "apiMode": "chatCompletions", "model": "model",
        "credentialRef": "test/none", "baseUrl": base, "maxOutputTokens": 1024,
    });
    runtime
        .models
        .save_model(serde_json::from_value(model).unwrap(), None)
        .await
        .unwrap();
}

#[tokio::test]
async fn unsupported_command_reports_clear_error() {
    let (_temp, runtime, orch) = fixture().await;
    let ctx = context(&runtime, &orch);
    let error = remote_exec(&ctx, "chatgpt_login_start", json!({}))
        .await
        .unwrap_err();
    assert_eq!(error.code, "UNSUPPORTED");
    assert!(error.message.contains("chatgpt_login_start"));
}

#[tokio::test]
async fn workspace_and_session_management_flow() {
    let (temp, runtime, orch) = fixture().await;
    let ctx = context(&runtime, &orch);
    let source = temp.path().join("source");
    std::fs::create_dir_all(&source).unwrap();
    std::fs::write(source.join("a.txt"), "old").unwrap();

    let workspace = remote_exec(
        &ctx,
        "workspace_open",
        json!({"path": source.to_str().unwrap()}),
    )
    .await
    .unwrap();
    let workspace_id = workspace["id"].as_str().unwrap().to_string();

    let list = remote_exec(&ctx, "workspace_list", json!({}))
        .await
        .unwrap();
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(list[0]["id"], workspace["id"]);
    // 列表项带置顶/隐藏字段（workspace_list 语义与桌面命令一致）。
    assert!(list[0]["pinned"].is_boolean());
    assert!(list[0]["hidden"].is_boolean());

    let session = remote_exec(
        &ctx,
        "session_create",
        json!({"workspaceId": workspace_id, "title": "远程测试"}),
    )
    .await
    .unwrap();
    let session_id = session["id"].as_str().unwrap().to_string();
    assert_eq!(session["title"], "远程测试");

    let got = remote_exec(&ctx, "session_get", json!({"sessionId": session_id}))
        .await
        .unwrap();
    assert!(got["parentId"].is_null(), "主会话无父级：{got}");

    let renamed = remote_exec(
        &ctx,
        "session_rename",
        json!({"sessionId": session_id, "title": "改名"}),
    )
    .await
    .unwrap();
    assert_eq!(renamed["title"], "改名");

    let timeline = remote_exec(&ctx, "session_timeline", json!({"sessionId": session_id}))
        .await
        .unwrap();
    assert!(timeline.is_object());

    let active = remote_exec(&ctx, "session_active_list", json!({}))
        .await
        .unwrap();
    assert_eq!(active.as_array().unwrap().len(), 0);

    let archived = remote_exec(&ctx, "session_archive", json!({"sessionId": session_id}))
        .await
        .unwrap();
    assert!(archived.is_object());
    let restored = remote_exec(&ctx, "session_restore", json!({"sessionId": session_id}))
        .await
        .unwrap();
    assert!(restored.is_object());
    let deleted = remote_exec(&ctx, "session_delete", json!({"sessionId": session_id}))
        .await
        .unwrap();
    assert!(deleted.is_array());
    let list = remote_exec(&ctx, "session_list", json!({"workspaceId": workspace_id}))
        .await
        .unwrap();
    assert_eq!(list.as_array().unwrap().len(), 0, "删除后会话应从列表消失");
}

#[tokio::test]
async fn question_list_and_plan_overview_are_empty_by_default() {
    let (_temp, runtime, orch) = fixture().await;
    let ctx = context(&runtime, &orch);
    let questions = remote_exec(&ctx, "question_list", json!({})).await.unwrap();
    assert_eq!(questions.as_array().unwrap().len(), 0);
    let overview = remote_exec(&ctx, "plan_overview", json!({})).await.unwrap();
    assert_eq!(overview.as_array().unwrap().len(), 0);
    let approvals = remote_exec(&ctx, "approval_list", json!({})).await.unwrap();
    assert_eq!(approvals.as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn approval_mode_and_default_selection_roundtrip() {
    let (_temp, runtime, orch) = fixture().await;
    let ctx = context(&runtime, &orch);
    let mode = remote_exec(&ctx, "approval_mode_get", json!({}))
        .await
        .unwrap();
    assert_eq!(mode, json!("ask"), "缺省权限模式为 ask");
    remote_exec(
        &ctx,
        "default_selection_save",
        json!({"selection": {"modelId": "mock", "effort": null, "workspaceId": ""}}),
    )
    .await
    .unwrap();
    let selection = remote_exec(&ctx, "default_selection_get", json!({}))
        .await
        .unwrap();
    assert_eq!(selection["modelId"], "mock");
}

#[tokio::test]
async fn session_send_completes_and_generates_title() {
    let base = mock_finished().await;
    let (temp, runtime, orch) = fixture().await;
    let ctx = context(&runtime, &orch);
    configure_model(&ctx.runtime, &base).await;
    let source = temp.path().join("source");
    std::fs::create_dir_all(&source).unwrap();

    let workspace = remote_exec(
        &ctx,
        "workspace_open",
        json!({"path": source.to_str().unwrap()}),
    )
    .await
    .unwrap();
    let session = remote_exec(
        &ctx,
        "session_create",
        json!({"workspaceId": workspace["id"], "title": "新会话"}),
    )
    .await
    .unwrap();
    let session_id = session["id"].as_str().unwrap().to_string();

    // interactive 路径：发送阻塞到回合结束（手机端事件流由桥接 event 帧承担）。
    let result = remote_exec(
        &ctx,
        "session_send",
        json!({"sessionId": session_id, "text": "总结项目", "modelId": "mock"}),
    )
    .await
    .unwrap();
    assert_eq!(result, Value::Null);

    let timeline = remote_exec(&ctx, "session_timeline", json!({"sessionId": session_id}))
        .await
        .unwrap();
    let turns = timeline["turns"].as_array().unwrap();
    assert_eq!(turns.len(), 1, "应有且有一个回合：{timeline}");
    assert_eq!(turns[0]["status"], "completed");

    // 标题生成：mock 模型回复 "finished" → 标题取该文本。
    let titled = remote_exec(
        &ctx,
        "session_title_generate",
        json!({"sessionId": session_id, "text": "总结项目", "modelId": "mock"}),
    )
    .await
    .unwrap();
    assert_eq!(titled["title"], "finished", "标题应取模型首行：{titled}");
}

#[tokio::test]
async fn relay_config_prefers_kv_then_arg_overrides_and_persists() {
    let temp = tempfile::tempdir().unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();

    let error = resolve_relay_config(&runtime, &ServeArgs::default())
        .await
        .unwrap_err();
    assert_eq!(error.code, "REMOTE_UNCONFIGURED");

    // 模拟桌面端已配置的 relay 地址（同一数据目录 KV）。
    runtime
        .store
        .set("remote.server_url", &json!("https://relay.example.com"))
        .await
        .unwrap();
    let config = resolve_relay_config(&runtime, &ServeArgs::default())
        .await
        .unwrap();
    assert_eq!(config.server_url, "https://relay.example.com");
    assert!(config.enabled);
    assert!(config.cmd_whitelist.is_empty(), "未配置白名单时不限制");

    // --relay 覆盖并写回 KV（下次 serve 沿用）。
    let config = resolve_relay_config(
        &runtime,
        &ServeArgs {
            relay: Some("http://10.0.0.5:8787".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(config.server_url, "http://10.0.0.5:8787");
    let stored = runtime
        .store
        .get("remote.server_url")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.as_str(), Some("http://10.0.0.5:8787"));

    // 白名单参数解析（逗号分隔，空白过滤）。
    let config = resolve_relay_config(
        &runtime,
        &ServeArgs {
            whitelist: Some("session_list, session_send".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(config.cmd_whitelist, vec!["session_list", "session_send"]);
}
