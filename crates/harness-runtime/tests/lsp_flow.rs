use async_trait::async_trait;
use futures::{SinkExt, StreamExt};
use harness_contracts::*;
use harness_extensions::lsp::FrameCodec;
use harness_runtime::{
    Runtime,
    model::{DeltaSink, ModelAnswer, ModelMessage, ModelProvider},
};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};
use tokio_util::{
    codec::{FramedRead, FramedWrite},
    sync::CancellationToken,
};

struct Recorded {
    answers: Mutex<VecDeque<ModelAnswer>>,
}
#[async_trait]
impl ModelProvider for Recorded {
    async fn complete(
        &self,
        messages: Vec<ModelMessage>,
        _: Vec<ToolDefinition>,
        _: CancellationToken,
        _: DeltaSink,
    ) -> AppResult<ModelAnswer> {
        let _ = messages;
        let mut answer = self
            .answers
            .lock()
            .unwrap()
            .pop_front()
            .ok_or_else(|| AppError::new("FIXTURE", "unexpected extra request"))?;
        if answer.usage.is_null() {
            answer.usage = serde_json::json!({"prompt_tokens":0,"completion_tokens":0});
        }
        Ok(answer)
    }
}
fn call(id: &str, name: &str, mut args: Value) -> ModelAnswer {
    let mapped = match name {
        "lsp_hover" => Some("hover"),
        "lsp_diagnostics" => Some("diagnostics"),
        "lsp_symbols" => Some(if args.get("path").is_some() {
            "documentSymbol"
        } else {
            "workspaceSymbol"
        }),
        _ => None,
    };
    let name = if let Some(operation) = mapped {
        if let Some(path) = args.as_object_mut().unwrap().remove("path") {
            args["filePath"] = path;
        }
        args["operation"] = json!(operation);
        "LSP"
    } else {
        name
    };
    ModelAnswer {
        calls: vec![ToolCall {
            id: id.into(),
            name: name.into(),
            arguments: args,
            unparsed_arguments: None,
        }],
        ..Default::default()
    }
}
fn done() -> ModelAnswer {
    ModelAnswer {
        content: "finished".into(),
        ..Default::default()
    }
}

async fn serve_mock(stream: tokio::io::DuplexStream) {
    let (read, write) = tokio::io::split(stream);
    let mut reader = FramedRead::new(read, FrameCodec::new());
    let mut writer = FramedWrite::new(write, FrameCodec::new());
    let mut supports_diagnostics = false;
    while let Some(Ok(message)) = reader.next().await {
        let method = message.get("method").and_then(Value::as_str).unwrap_or("");
        let id = message.get("id").cloned().filter(|v| !v.is_null());
        if let Some(id) = id.filter(|_| !method.is_empty()) {
            let result = match method {
                "initialize" => {
                    supports_diagnostics =
                        message["params"]["capabilities"]["textDocument"]["publishDiagnostics"]
                            .is_object();
                    json!({"capabilities": {"hoverProvider": true}})
                }
                "textDocument/hover" => {
                    json!({"contents": {"kind": "markdown", "value": "MOCK HOVER"}})
                }
                "textDocument/definition" => {
                    json!([{"uri":"file:///definition.rs","range":{"start":{"line":0,"character":0},"end":{"line":0,"character":3}}}])
                }
                "textDocument/references" => {
                    json!([{"uri":"file:///reference.rs","range":{"start":{"line":1,"character":0},"end":{"line":1,"character":3}}}])
                }
                "textDocument/implementation" => {
                    json!([{"uri":"file:///implementation.rs","range":{"start":{"line":2,"character":0},"end":{"line":2,"character":3}}}])
                }
                "textDocument/documentSymbol" => {
                    json!([{"name":"document_symbol","kind":12,"range":{"start":{"line":0,"character":0},"end":{"line":1,"character":0}},"selectionRange":{"start":{"line":0,"character":0},"end":{"line":0,"character":1}}}])
                }
                "textDocument/prepareCallHierarchy" => {
                    json!([{"name":"function","kind":12,"uri":"file:///a.rs","range":{"start":{"line":0,"character":0},"end":{"line":0,"character":1}},"selectionRange":{"start":{"line":0,"character":0},"end":{"line":0,"character":1}}}])
                }
                "callHierarchy/incomingCalls" => {
                    json!([{"from":{"name":"caller"},"fromRanges":[]}])
                }
                "callHierarchy/outgoingCalls" => json!([{"to":{"name":"callee"},"fromRanges":[]}]),
                "workspace/symbol" => json!([
                    {"name": message["params"]["query"], "kind": 12,
                     "location": {"uri": "file:///mock", "range": {
                        "start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 4}}}}
                ]),
                _ => {
                    let _ = writer
                        .send(json!({
                            "jsonrpc": "2.0", "id": id,
                            "error": {"code": -32601, "message": "MethodNotFound"}
                        }))
                        .await;
                    continue;
                }
            };
            let _ = writer
                .send(json!({"jsonrpc": "2.0", "id": id, "result": result}))
                .await;
        } else if method == "textDocument/didOpen" || method == "textDocument/didChange" {
            if !supports_diagnostics {
                continue;
            }
            if method == "textDocument/didChange"
                && message["params"]["contentChanges"][0]["text"]
                    .as_str()
                    .unwrap_or("")
                    .contains("no-new-diagnostics")
            {
                continue;
            }
            let uri = message["params"]["textDocument"]["uri"]
                .as_str()
                .unwrap_or("");
            let text = message["params"]["textDocument"]["text"]
                .as_str()
                .or_else(|| message["params"]["contentChanges"][0]["text"].as_str())
                .unwrap_or("");
            if text.contains("slow-diagnostics") {
                tokio::time::sleep(std::time::Duration::from_millis(2600)).await;
            }
            if text.contains("first-edit") && !text.contains("second-edit") {
                tokio::time::sleep(std::time::Duration::from_millis(700)).await;
            }
            if text.contains("empty-then-error") {
                let _ = writer.send(json!({"jsonrpc":"2.0", "method":"textDocument/publishDiagnostics", "params":{"uri":uri, "version":message["params"]["textDocument"]["version"], "diagnostics":[]}})).await;
                tokio::time::sleep(std::time::Duration::from_millis(1000)).await;
            }
            let diagnostic_message = if text.contains("second-edit") {
                "MOCK DIAG SECOND"
            } else {
                "MOCK DIAG"
            };
            let _ = writer
                .send(json!({
                    "jsonrpc": "2.0", "method": "textDocument/publishDiagnostics",
                    "params": {"uri": uri, "version": if message["params"]["contentChanges"][0]["text"].as_str().unwrap_or("").contains("stale-version") { 0 } else { message["params"]["textDocument"]["version"].as_i64().unwrap_or(0) }, "diagnostics": [{
                        "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 1}},
                        "severity": 1, "source": "mock", "message": diagnostic_message
                    }]}
                }))
                .await;
        }
    }
}

fn mock_config() -> LspServerConfig {
    LspServerConfig {
        id: "rust-analyzer".into(),
        command: "mock".into(),
        args: vec![],
        extensions: vec!["rs".into()],
        initialization_options: Value::Null,
    }
}

async fn connect_mock(runtime: &Runtime, workspace: &str) {
    let (client, server) = tokio::io::duplex(65536);
    tokio::spawn(serve_mock(server));
    let (read, write) = tokio::io::split(client);
    runtime
        .connect_lsp_streams(workspace, &mock_config(), read, write)
        .await
        .unwrap();
}

async fn tool_result(runtime: &Runtime, session: &str, name: &str) -> SessionEvent {
    let name = if name.starts_with("lsp_") {
        "LSP"
    } else {
        name
    };
    for _ in 0..500 {
        let events = runtime.store.events(session, 0).await.unwrap();
        if let Some(event) = events
            .iter()
            .rev()
            .find(|e| e.kind == "tool.result" && e.data["name"] == name)
        {
            return event.clone();
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("no tool.result for {name}");
}

async fn wait_for_diagnostic(runtime: &Runtime, session: &str, marker: &str) {
    tokio::time::timeout(std::time::Duration::from_secs(4), async {
        loop {
            if runtime
                .store
                .events(session, 0)
                .await
                .unwrap()
                .iter()
                .any(|event| {
                    matches!(event.kind.as_str(), "tool.result" | "lsp.diagnostic")
                        && event.data["content"]
                            .as_str()
                            .unwrap_or("")
                            .contains(marker)
                })
            {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("expected diagnostic did not reach the session");
}

#[tokio::test]
async fn lsp_hover_is_routed_and_exempt_from_approval() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    std::fs::write(source.join("a.rs"), "fn main() {}").unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    runtime
        .store
        .set("lsp.enabled.v1", &json!(true))
        .await
        .unwrap();
    let workspace = runtime
        .workspaces
        .create(&source, None, harness_contracts::ExecutionMode::Replica)
        .unwrap();
    let session = runtime
        .store
        .create_session(&workspace.id, "test")
        .await
        .unwrap();
    connect_mock(&runtime, &workspace.id).await;
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call(
                "c1",
                "lsp_hover",
                json!({"path":"a.rs","line":1,"character":5}),
            ),
            done(),
        ])),
    });
    let task = tokio::spawn(runtime.clone().run_session(
        session.id.clone(),
        "hover".into(),
        provider.clone(),
    ));
    task.await.unwrap().unwrap();
    assert!(
        runtime.approvals.list().is_empty(),
        "read-only LSP tools must not require approval"
    );
    let result = tool_result(&runtime, &session.id, "lsp_hover").await;
    assert_eq!(result.data["isError"], false);
    assert!(
        result.data["content"]
            .as_str()
            .unwrap()
            .contains("MOCK HOVER")
    );
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    let tool_messages = events
        .iter()
        .filter(|e| e.kind == "tool.result")
        .filter(|e| e.data["name"] == "LSP")
        .count();
    assert_eq!(tool_messages, 1);
}

#[tokio::test]
async fn lsp_diagnostics_waits_and_aggregates_workspace_cache() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    std::fs::write(source.join("a.rs"), "fn main() {}").unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    runtime
        .store
        .set("lsp.enabled.v1", &json!(true))
        .await
        .unwrap();
    let workspace = runtime
        .workspaces
        .create(&source, None, harness_contracts::ExecutionMode::Replica)
        .unwrap();
    let session = runtime
        .store
        .create_session(&workspace.id, "test")
        .await
        .unwrap();
    connect_mock(&runtime, &workspace.id).await;
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call("c1", "lsp_diagnostics", json!({"path":"a.rs","wait":true})),
            call("c2", "lsp_diagnostics", json!({})),
            done(),
        ])),
    });
    let task = tokio::spawn(runtime.clone().run_session(
        session.id.clone(),
        "diagnostics".into(),
        provider.clone(),
    ));
    task.await.unwrap().unwrap();
    let first = tool_result(&runtime, &session.id, "lsp_diagnostics").await;
    assert!(
        first.data["content"]
            .as_str()
            .unwrap()
            .contains("MOCK DIAG")
    );
    let second = tool_result(&runtime, &session.id, "lsp_diagnostics").await;
    assert!(
        second.data["content"]
            .as_str()
            .unwrap()
            .contains("MOCK DIAG")
    );
}

#[tokio::test]
async fn lsp_symbols_support_document_and_workspace_modes() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    std::fs::write(source.join("a.rs"), "fn main() {}").unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    runtime
        .store
        .set("lsp.enabled.v1", &json!(true))
        .await
        .unwrap();
    let workspace = runtime
        .workspaces
        .create(&source, None, harness_contracts::ExecutionMode::Replica)
        .unwrap();
    let session = runtime
        .store
        .create_session(&workspace.id, "test")
        .await
        .unwrap();
    connect_mock(&runtime, &workspace.id).await;
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call("c1", "lsp_symbols", json!({"query":"main"})),
            done(),
        ])),
    });
    let task = tokio::spawn(runtime.clone().run_session(
        session.id.clone(),
        "symbols".into(),
        provider.clone(),
    ));
    task.await.unwrap().unwrap();
    let result = tool_result(&runtime, &session.id, "lsp_symbols").await;
    assert_eq!(result.data["isError"], false);
    assert!(result.data["content"].as_str().unwrap().contains("main"));
}

#[tokio::test]
async fn lsp_unknown_extension_reports_missing_server() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    std::fs::write(source.join("a.py"), "print(1)").unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    runtime
        .store
        .set("lsp.enabled.v1", &json!(true))
        .await
        .unwrap();
    let workspace = runtime
        .workspaces
        .create(&source, None, harness_contracts::ExecutionMode::Replica)
        .unwrap();
    let session = runtime
        .store
        .create_session(&workspace.id, "test")
        .await
        .unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call(
                "c1",
                "lsp_hover",
                json!({"path":"a.py","line":1,"character":1}),
            ),
            done(),
        ])),
    });
    let task = tokio::spawn(runtime.clone().run_session(
        session.id.clone(),
        "no server".into(),
        provider.clone(),
    ));
    task.await.unwrap().unwrap();
    let result = tool_result(&runtime, &session.id, "lsp_hover").await;
    assert_eq!(result.data["isError"], true);
    let content = result.data["content"].as_str().unwrap();
    assert!(content.contains("LSP_NO_SERVER"), "{content}");
    assert!(content.contains("py"), "{content}");
}

// LSP server spawn 依赖进程隔离，非 Windows 平台先撞 UNSUPPORTED 分支，
// PROCESS_NOT_FOUND 与「LSP 设置」提示语仅在 Windows 成立。
#[cfg(windows)]
#[tokio::test]
async fn lsp_spawn_failure_reports_configuration_hint() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    std::fs::write(source.join("a.rs"), "fn main() {}").unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    runtime
        .store
        .set("lsp.enabled.v1", &json!(true))
        .await
        .unwrap();
    let workspace = runtime
        .workspaces
        .create(&source, None, harness_contracts::ExecutionMode::Replica)
        .unwrap();
    let session = runtime
        .store
        .create_session(&workspace.id, "test")
        .await
        .unwrap();
    runtime
        .store
        .set(
            "lsp.servers.v1",
            &json!([{
                "id": "rust-analyzer",
                "command": "definitely-not-a-real-server-xyz",
                "args": [],
                "extensions": ["rs"]
            }]),
        )
        .await
        .unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call(
                "c1",
                "lsp_hover",
                json!({"path":"a.rs","line":1,"character":1}),
            ),
            done(),
        ])),
    });
    let task = tokio::spawn(runtime.clone().run_session(
        session.id.clone(),
        "spawn fail".into(),
        provider.clone(),
    ));
    task.await.unwrap().unwrap();
    let result = tool_result(&runtime, &session.id, "lsp_hover").await;
    assert_eq!(result.data["isError"], true);
    let content = result.data["content"].as_str().unwrap();
    assert!(content.contains("PROCESS_NOT_FOUND"), "{content}");
    assert!(content.contains("LSP 设置"), "{content}");
}

#[tokio::test]
async fn lsp_definitions_are_exposed_and_restart_rejects_unknown_servers() {
    let temp = tempfile::tempdir().unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    runtime
        .store
        .set("lsp.enabled.v1", &json!(true))
        .await
        .unwrap();
    let names: Vec<String> = harness_runtime::agent::builtin_tools()
        .into_iter()
        .map(|t| t.name)
        .collect();
    assert!(names.iter().any(|name| name == "LSP"));
    assert!(
        !names.iter().any(|name| name.starts_with("lsp_")),
        "only the unified tool should be exposed"
    );
    assert!(runtime.lsp_restart("ws-x", "rust-analyzer").await.is_err());
}

#[tokio::test]
async fn unified_lsp_hover_returns_server_result_without_approval() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    std::fs::write(source.join("a.rs"), "fn main() {}").unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    runtime
        .store
        .set("lsp.enabled.v1", &json!(true))
        .await
        .unwrap();
    let workspace = runtime
        .workspaces
        .create(&source, None, ExecutionMode::Replica)
        .unwrap();
    let session = runtime
        .store
        .create_session(&workspace.id, "test")
        .await
        .unwrap();
    connect_mock(&runtime, &workspace.id).await;
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call(
                "c1",
                "LSP",
                json!({"operation":"hover", "filePath":"a.rs", "line":1, "character":5}),
            ),
            done(),
        ])),
    });
    tokio::time::timeout(
        std::time::Duration::from_secs(5),
        runtime
            .clone()
            .run_session(session.id.clone(), "hover".into(), provider),
    )
    .await
    .expect("LSP must not wait for approval")
    .unwrap();
    let result = tool_result(&runtime, &session.id, "LSP").await;
    assert_eq!(result.data["isError"], false, "{}", result.data);
    assert!(
        result.data["content"]
            .as_str()
            .unwrap()
            .contains("MOCK HOVER")
    );
    assert!(runtime.approvals.list().is_empty());
}

#[tokio::test]
async fn unified_lsp_routes_navigation_and_hierarchy() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    std::fs::write(source.join("a.rs"), "fn main() {} ").unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    runtime
        .store
        .set("lsp.enabled.v1", &json!(true))
        .await
        .unwrap();
    let workspace = runtime
        .workspaces
        .create(&source, None, ExecutionMode::Replica)
        .unwrap();
    let session = runtime
        .store
        .create_session(&workspace.id, "test")
        .await
        .unwrap();
    connect_mock(&runtime, &workspace.id).await;
    let cases = [
        ("goToDefinition", "definition.rs"),
        ("findReferences", "reference.rs"),
        ("documentSymbol", "document_symbol"),
        ("workspaceSymbol", "main"),
        ("goToImplementation", "implementation.rs"),
        ("prepareCallHierarchy", "function"),
        ("incomingCalls", "caller"),
        ("outgoingCalls", "callee"),
    ];
    let mut answers = VecDeque::new();
    for (index, (operation, _)) in cases.iter().enumerate() {
        answers.push_back(call(&format!("c{index}"), "LSP", json!({"operation":operation, "filePath":"a.rs", "line":1, "character":1, "query":"main"})));
    }
    answers.push_back(done());
    let provider = Arc::new(Recorded {
        answers: Mutex::new(answers),
    });
    tokio::time::timeout(
        std::time::Duration::from_secs(10),
        runtime
            .clone()
            .run_session(session.id.clone(), "navigate".into(), provider),
    )
    .await
    .unwrap()
    .unwrap();
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    let definition = events
        .iter()
        .find(|e| e.kind == "tool.result" && e.data["callId"] == "c0")
        .unwrap();
    let definition: Value =
        serde_json::from_str(definition.data["content"].as_str().unwrap()).unwrap();
    assert_eq!(
        definition[0]["range"]["start"]["line"], 1,
        "returned positions use the same 1-based convention as input"
    );
    assert_eq!(definition[0]["range"]["start"]["character"], 1);
    for (index, (operation, expected)) in cases.iter().enumerate() {
        let result = events
            .iter()
            .find(|e| e.kind == "tool.result" && e.data["callId"] == format!("c{index}"))
            .unwrap();
        assert_eq!(
            result.data["isError"], false,
            "{operation}: {}",
            result.data
        );
        assert!(
            result.data["content"].as_str().unwrap().contains(expected),
            "{operation}: {}",
            result.data
        );
    }
}

#[cfg(windows)]
#[tokio::test]
async fn direct_execution_attempts_server_start_instead_of_rejecting_mode() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    std::fs::write(source.join("a.rs"), "fn main() {} ").unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    runtime
        .store
        .set("lsp.enabled.v1", &json!(true))
        .await
        .unwrap();
    let workspace = runtime
        .workspaces
        .create(&source, None, ExecutionMode::Direct)
        .unwrap();
    let session = runtime
        .store
        .create_session(&workspace.id, "test")
        .await
        .unwrap();
    runtime.store.set("lsp.servers.v1", &json!([{"id":"missing", "command":"definitely-not-a-real-server-xyz", "extensions":["rs"]}])).await.unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call(
                "c1",
                "LSP",
                json!({"operation":"hover", "filePath":"a.rs", "line":1, "character":1}),
            ),
            done(),
        ])),
    });
    runtime
        .clone()
        .run_session(session.id.clone(), "hover".into(), provider)
        .await
        .unwrap();
    let result = tool_result(&runtime, &session.id, "LSP").await;
    assert!(
        result.data["content"]
            .as_str()
            .unwrap()
            .contains("PROCESS_NOT_FOUND"),
        "{}",
        result.data
    );
    let statuses = serde_json::to_value(runtime.lsp_status().await).unwrap();
    let status = statuses
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["workspaceId"] == workspace.id && entry["serverId"] == "missing")
        .expect("failed server status should remain visible");
    assert_eq!(status["running"], false);
    assert!(
        status["error"]
            .as_str()
            .unwrap()
            .contains("PROCESS_NOT_FOUND")
    );
    // runtime 内部对执行根 canonicalize（GitHub runner 的 tempdir 可能报
    // 8.3 短名 RUNNER~1），按解析后的真实路径比较。
    assert_eq!(
        std::fs::canonicalize(status["executionRoot"].as_str().unwrap()).unwrap(),
        std::fs::canonicalize(&source).unwrap(),
    );
    let scope = status["scopeId"].as_str().unwrap();
    assert!(
        runtime
            .lsp_restart_at("other-workspace", scope, "missing")
            .await
            .is_err()
    );
    runtime
        .lsp_restart_at(&workspace.id, scope, "missing")
        .await
        .unwrap();
    assert!(runtime.lsp_status().await.is_empty());
}

#[tokio::test]
async fn lsp_disabled_blocks_navigation_even_if_server_is_already_connected() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    std::fs::write(source.join("a.rs"), "fn main() {} ").unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    runtime
        .store
        .set("lsp.enabled.v1", &json!(true))
        .await
        .unwrap();
    let workspace = runtime
        .workspaces
        .create(&source, None, ExecutionMode::Replica)
        .unwrap();
    let session = runtime
        .store
        .create_session(&workspace.id, "test")
        .await
        .unwrap();
    connect_mock(&runtime, &workspace.id).await;
    runtime
        .store
        .set("lsp.enabled.v1", &json!(false))
        .await
        .unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call(
                "c1",
                "LSP",
                json!({"operation":"hover", "filePath":"a.rs", "line":1, "character":1}),
            ),
            done(),
        ])),
    });
    runtime
        .clone()
        .run_session(session.id.clone(), "hover".into(), provider)
        .await
        .unwrap();
    let result = tool_result(&runtime, &session.id, "LSP").await;
    assert_eq!(result.data["isError"], true, "{}", result.data);
    assert!(
        result.data["content"]
            .as_str()
            .unwrap()
            .contains("LSP_DISABLED")
    );
}

#[tokio::test]
async fn successful_write_reports_lsp_diagnostics_as_successful_tool_result() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    runtime
        .store
        .set("lsp.enabled.v1", &json!(true))
        .await
        .unwrap();
    runtime.set_default_approval_policy(Some(ApprovalPolicy::Auto));
    let workspace = runtime
        .workspaces
        .create(&source, None, ExecutionMode::Replica)
        .unwrap();
    let session = runtime
        .store
        .create_session(&workspace.id, "test")
        .await
        .unwrap();
    connect_mock(&runtime, &workspace.id).await;
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call(
                "c1",
                "write",
                json!({"path":"new.rs", "content":"fn main() {}"}),
            ),
            done(),
        ])),
    });
    tokio::time::timeout(
        std::time::Duration::from_secs(10),
        runtime
            .clone()
            .run_session(session.id.clone(), "write".into(), provider),
    )
    .await
    .unwrap()
    .unwrap();
    let result = tool_result(&runtime, &session.id, "write").await;
    assert_eq!(result.data["isError"], false, "{}", result.data);
    assert!(
        result.data["content"]
            .as_str()
            .unwrap()
            .contains("MOCK DIAG"),
        "{}",
        result.data
    );
}

#[tokio::test]
async fn edit_does_not_report_previous_diagnostics_as_current() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    std::fs::write(source.join("a.rs"), "fn main() {}").unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    runtime
        .store
        .set("lsp.enabled.v1", &json!(true))
        .await
        .unwrap();
    runtime.set_default_approval_policy(Some(ApprovalPolicy::Auto));
    let workspace = runtime
        .workspaces
        .create(&source, None, ExecutionMode::Replica)
        .unwrap();
    let session = runtime
        .store
        .create_session(&workspace.id, "test")
        .await
        .unwrap();
    connect_mock(&runtime, &workspace.id).await;
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call("c1", "lsp_diagnostics", json!({"path":"a.rs", "wait":true})),
            call("c2", "read", json!({"path":"a.rs"})),
            call(
                "c3",
                "edit",
                json!({"path":"a.rs", "oldText":"fn main() {}", "newText":"fn main() {} // no-new-diagnostics"}),
            ),
            call("c4", "lsp_diagnostics", json!({"path":"a.rs"})),
            done(),
        ])),
    });
    tokio::time::timeout(
        std::time::Duration::from_secs(10),
        runtime
            .clone()
            .run_session(session.id.clone(), "edit".into(), provider),
    )
    .await
    .unwrap()
    .unwrap();
    let result = tool_result(&runtime, &session.id, "edit").await;
    assert_eq!(result.data["isError"], false, "{}", result.data);
    let content = result.data["content"].as_str().unwrap();
    assert!(!content.contains("MOCK DIAG"), "{content}");
    assert!(content.contains("尚未完成"), "{content}");
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    let query = events
        .iter()
        .find(|event| event.kind == "tool.result" && event.data["callId"] == "c4")
        .unwrap();
    assert!(
        !query.data["content"]
            .as_str()
            .unwrap()
            .contains("MOCK DIAG"),
        "{}",
        query.data
    );
}

#[tokio::test]
async fn changing_lsp_settings_disconnects_existing_servers_and_persists() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    runtime
        .store
        .set("lsp.enabled.v1", &json!(true))
        .await
        .unwrap();
    let workspace = runtime
        .workspaces
        .create(&source, None, ExecutionMode::Replica)
        .unwrap();
    connect_mock(&runtime, &workspace.id).await;
    assert_eq!(runtime.lsp_status().await.len(), 1);
    runtime
        .lsp_settings_set(false, vec![mock_config()])
        .await
        .unwrap();
    assert!(runtime.lsp_status().await.is_empty());
    assert!(!runtime.lsp_enabled().await.unwrap());
    assert_eq!(
        runtime.lsp_settings_get().await.unwrap().servers,
        vec![mock_config()]
    );
}

#[cfg(windows)]
#[tokio::test]
async fn separate_worktree_sessions_have_independent_lsp_status_and_roots() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    std::fs::write(source.join("a.rs"), "fn main() {} ").unwrap();
    for args in [
        &["init", "-q"][..],
        &["add", "a.rs"][..],
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "-q",
            "-m",
            "initial",
        ][..],
    ] {
        assert!(
            std::process::Command::new("git")
                .arg("-C")
                .arg(&source)
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    }
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    runtime
        .store
        .set("lsp.enabled.v1", &json!(true))
        .await
        .unwrap();
    runtime.store.set("lsp.servers.v1", &json!([{"id":"missing", "command":"definitely-not-a-real-server-xyz", "extensions":["rs"]}])).await.unwrap();
    let workspace = runtime
        .workspaces
        .create(&source, None, ExecutionMode::Direct)
        .unwrap();
    for index in 0..2 {
        let session = runtime
            .store
            .create_session_with_mode(
                &workspace.id,
                &format!("test{index}"),
                Some(ExecutionMode::Worktree),
            )
            .await
            .unwrap();
        let provider = Arc::new(Recorded {
            answers: Mutex::new(VecDeque::from([
                call(
                    "c1",
                    "LSP",
                    json!({"operation":"hover", "filePath":"a.rs", "line":1, "character":1}),
                ),
                done(),
            ])),
        });
        runtime
            .clone()
            .run_session(session.id.clone(), "hover".into(), provider)
            .await
            .unwrap();
        let result = tool_result(&runtime, &session.id, "LSP").await;
        assert!(
            result.data["content"]
                .as_str()
                .unwrap()
                .contains("PROCESS_NOT_FOUND"),
            "{}",
            result.data
        );
    }
    let statuses: Vec<_> = runtime
        .lsp_status()
        .await
        .into_iter()
        .filter(|entry| entry.workspace_id == workspace.id)
        .collect();
    assert_eq!(statuses.len(), 2);
    assert_ne!(statuses[0].scope_id, statuses[1].scope_id);
    assert_ne!(statuses[0].execution_root, statuses[1].execution_root);
    assert!(
        runtime
            .lsp_restart(&workspace.id, "missing")
            .await
            .unwrap_err()
            .code
            == "LSP_AMBIGUOUS"
    );
}

#[tokio::test]
async fn lsp_is_unavailable_in_no_project_sessions() {
    let temp = tempfile::tempdir().unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    runtime
        .store
        .set("lsp.enabled.v1", &json!(true))
        .await
        .unwrap();
    let session = runtime.store.create_session("", "test").await.unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call(
                "c1",
                "LSP",
                json!({"operation":"workspaceSymbol", "query":"main"}),
            ),
            done(),
        ])),
    });
    tokio::time::timeout(
        std::time::Duration::from_secs(8),
        runtime
            .clone()
            .run_session(session.id.clone(), "symbols".into(), provider),
    )
    .await
    .unwrap()
    .unwrap();
    let result = tool_result(&runtime, &session.id, "LSP").await;
    assert!(
        result.data["content"]
            .as_str()
            .unwrap()
            .contains("UNSUPPORTED"),
        "{}",
        result.data
    );
}

#[tokio::test]
async fn late_old_version_diagnostics_are_not_reported_for_new_edit() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    std::fs::write(source.join("a.rs"), "fn main() {}").unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    runtime
        .store
        .set("lsp.enabled.v1", &json!(true))
        .await
        .unwrap();
    runtime.set_default_approval_policy(Some(ApprovalPolicy::Auto));
    let workspace = runtime
        .workspaces
        .create(&source, None, ExecutionMode::Replica)
        .unwrap();
    let session = runtime
        .store
        .create_session(&workspace.id, "test")
        .await
        .unwrap();
    connect_mock(&runtime, &workspace.id).await;
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call("c1", "lsp_diagnostics", json!({"path":"a.rs", "wait":true})),
            call("c2", "read", json!({"path":"a.rs"})),
            call(
                "c3",
                "edit",
                json!({"path":"a.rs", "oldText":"fn main() {}", "newText":"fn main() {} // stale-version"}),
            ),
            done(),
        ])),
    });
    tokio::time::timeout(
        std::time::Duration::from_secs(10),
        runtime
            .clone()
            .run_session(session.id.clone(), "edit".into(), provider),
    )
    .await
    .unwrap()
    .unwrap();
    let result = tool_result(&runtime, &session.id, "edit").await;
    let content = result.data["content"].as_str().unwrap();
    assert!(!content.contains("MOCK DIAG"), "{content}");
    assert!(content.contains("尚未完成"), "{content}");
}

#[test]
#[ignore = "helper subprocess for slow language-server startup test"]
fn lsp_slow_server_fixture() {
    std::thread::sleep(std::time::Duration::from_secs(15));
}

#[cfg(windows)]
#[tokio::test]
async fn slow_server_start_does_not_block_a_running_server_in_another_workspace() {
    let temp = tempfile::tempdir().unwrap();
    let source_a = temp.path().join("a");
    let source_b = temp.path().join("b");
    std::fs::create_dir(&source_a).unwrap();
    std::fs::create_dir(&source_b).unwrap();
    std::fs::write(source_a.join("a.slow"), "content").unwrap();
    std::fs::write(source_b.join("a.rs"), "fn main() {}").unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let slow = LspServerConfig {
        id: "slow".into(),
        command: std::env::current_exe()
            .unwrap()
            .to_string_lossy()
            .into_owned(),
        args: vec![
            "--ignored".into(),
            "--exact".into(),
            "lsp_slow_server_fixture".into(),
            "--nocapture".into(),
        ],
        extensions: vec!["slow".into()],
        initialization_options: Value::Null,
    };
    let fast = LspServerConfig::default_servers()[0].clone();
    runtime
        .lsp_settings_set(true, vec![slow.clone(), fast.clone()])
        .await
        .unwrap();
    let wa = runtime
        .workspaces
        .create(&source_a, None, ExecutionMode::Direct)
        .unwrap();
    let wb = runtime
        .workspaces
        .create(&source_b, None, ExecutionMode::Replica)
        .unwrap();
    let sa = runtime.store.create_session(&wa.id, "a").await.unwrap();
    let sb = runtime.store.create_session(&wb.id, "b").await.unwrap();
    connect_mock(&runtime, &wb.id).await;
    let slow_provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call(
                "c1",
                "LSP",
                json!({"operation":"hover", "filePath":"a.slow", "line":1, "character":1}),
            ),
            done(),
        ])),
    });
    let task = tokio::spawn(runtime.clone().run_session(
        sa.id.clone(),
        "slow".into(),
        slow_provider,
    ));
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            if runtime
                .lsp_status()
                .await
                .iter()
                .any(|entry| entry.server_id == "slow" && entry.state == "starting")
            {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let fast_provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call(
                "c2",
                "LSP",
                json!({"operation":"hover", "filePath":"a.rs", "line":1, "character":1}),
            ),
            done(),
        ])),
    });
    let fast_result = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        runtime
            .clone()
            .run_session(sb.id.clone(), "fast".into(), fast_provider),
    )
    .await;
    runtime
        .lsp_settings_set(false, vec![slow, fast])
        .await
        .unwrap();
    let _ = task.await;
    fast_result
        .expect("a different workspace should not wait for slow startup")
        .unwrap();
    let result = tool_result(&runtime, &sb.id, "LSP").await;
    assert!(
        result.data["content"]
            .as_str()
            .unwrap()
            .contains("MOCK HOVER"),
        "{}",
        result.data
    );
}

#[cfg(windows)]
#[tokio::test]
async fn restart_cancels_inflight_server_start_without_resurrecting_it() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    std::fs::write(source.join("a.slow"), "content").unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let server = LspServerConfig {
        id: "slow".into(),
        command: std::env::current_exe()
            .unwrap()
            .to_string_lossy()
            .into_owned(),
        args: vec![
            "--ignored".into(),
            "--exact".into(),
            "lsp_slow_server_fixture".into(),
            "--nocapture".into(),
        ],
        extensions: vec!["slow".into()],
        initialization_options: Value::Null,
    };
    runtime.lsp_settings_set(true, vec![server]).await.unwrap();
    let workspace = runtime
        .workspaces
        .create(&source, None, ExecutionMode::Direct)
        .unwrap();
    let session = runtime
        .store
        .create_session(&workspace.id, "slow")
        .await
        .unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call(
                "c1",
                "LSP",
                json!({"operation":"hover", "filePath":"a.slow", "line":1, "character":1}),
            ),
            done(),
        ])),
    });
    let mut task = tokio::spawn(runtime.clone().run_session(
        session.id.clone(),
        "slow".into(),
        provider,
    ));
    let scope = tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            if let Some(entry) = runtime
                .lsp_status()
                .await
                .into_iter()
                .find(|entry| entry.state == "starting")
            {
                break entry.scope_id.unwrap();
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    runtime
        .lsp_restart_at(&workspace.id, &scope, "slow")
        .await
        .unwrap();
    let stopped = tokio::time::timeout(std::time::Duration::from_secs(1), &mut task)
        .await
        .is_ok();
    let still_running = !runtime.lsp_status().await.is_empty();
    runtime.lsp_settings_set(false, vec![]).await.unwrap();
    if !stopped {
        let _ = task.await;
    }
    assert!(
        stopped,
        "restart must cancel pending initialization promptly"
    );
    assert!(
        !still_running,
        "cancelled startup must not publish a connection or failure status"
    );
}

#[tokio::test]
async fn post_edit_diagnostics_are_in_the_next_model_request() {
    struct HistoryRecorder {
        answers: Mutex<VecDeque<ModelAnswer>>,
        requests: Mutex<Vec<Vec<ModelMessage>>>,
    }
    #[async_trait]
    impl ModelProvider for HistoryRecorder {
        async fn complete(
            &self,
            messages: Vec<ModelMessage>,
            _: Vec<ToolDefinition>,
            _: CancellationToken,
            _: DeltaSink,
        ) -> AppResult<ModelAnswer> {
            self.requests.lock().unwrap().push(messages);
            let mut answer = self.answers.lock().unwrap().pop_front().unwrap();
            if answer.usage.is_null() {
                answer.usage = json!({"prompt_tokens":0,"completion_tokens":0});
            }
            Ok(answer)
        }
    }
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    runtime
        .lsp_settings_set(true, LspServerConfig::default_servers())
        .await
        .unwrap();
    runtime.set_default_approval_policy(Some(ApprovalPolicy::Auto));
    let workspace = runtime
        .workspaces
        .create(&source, None, ExecutionMode::Replica)
        .unwrap();
    let session = runtime
        .store
        .create_session(&workspace.id, "test")
        .await
        .unwrap();
    connect_mock(&runtime, &workspace.id).await;
    let provider = Arc::new(HistoryRecorder {
        answers: Mutex::new(VecDeque::from([
            call(
                "c1",
                "write",
                json!({"path":"new.rs", "content":"fn main() {}"}),
            ),
            done(),
        ])),
        requests: Mutex::new(Vec::new()),
    });
    runtime
        .clone()
        .run_session(session.id.clone(), "write".into(), provider.clone())
        .await
        .unwrap();
    let requests = provider.requests.lock().unwrap();
    assert!(
        requests
            .last()
            .unwrap()
            .iter()
            .any(|message| message.tool_call_id.as_deref() == Some("c1")
                && message.content.contains("MOCK DIAG"))
    );
}

#[cfg(windows)]
#[tokio::test]
async fn cancelling_navigation_interrupts_slow_server_startup() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    std::fs::write(source.join("a.slow"), "content").unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let server = LspServerConfig {
        id: "slow".into(),
        command: std::env::current_exe()
            .unwrap()
            .to_string_lossy()
            .into_owned(),
        args: vec![
            "--ignored".into(),
            "--exact".into(),
            "lsp_slow_server_fixture".into(),
            "--nocapture".into(),
        ],
        extensions: vec!["slow".into()],
        initialization_options: Value::Null,
    };
    runtime.lsp_settings_set(true, vec![server]).await.unwrap();
    let workspace = runtime
        .workspaces
        .create(&source, None, ExecutionMode::Direct)
        .unwrap();
    let session = runtime
        .store
        .create_session(&workspace.id, "slow")
        .await
        .unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call(
                "c1",
                "LSP",
                json!({"operation":"hover", "filePath":"a.slow", "line":1, "character":1}),
            ),
            done(),
        ])),
    });
    let mut task = tokio::spawn(runtime.clone().run_session(
        session.id.clone(),
        "slow".into(),
        provider,
    ));
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            if runtime
                .lsp_status()
                .await
                .iter()
                .any(|entry| entry.state == "starting")
            {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    runtime.cancel(&session.id);
    let stopped = tokio::time::timeout(std::time::Duration::from_secs(1), &mut task)
        .await
        .is_ok();
    if !stopped {
        runtime.lsp_settings_set(false, vec![]).await.unwrap();
        let _ = task.await;
    }
    assert!(
        stopped,
        "cancelling navigation must interrupt initialization promptly"
    );
}

#[tokio::test]
async fn concurrent_edits_only_receive_diagnostics_for_their_own_revision() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    std::fs::write(source.join("a.rs"), "original").unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    runtime
        .lsp_settings_set(true, LspServerConfig::default_servers())
        .await
        .unwrap();
    runtime.set_default_approval_policy(Some(ApprovalPolicy::Auto));
    let workspace = runtime
        .workspaces
        .create(&source, None, ExecutionMode::Replica)
        .unwrap();
    let a = runtime
        .store
        .create_session(&workspace.id, "a")
        .await
        .unwrap();
    let b = runtime
        .store
        .create_session(&workspace.id, "b")
        .await
        .unwrap();
    connect_mock(&runtime, &workspace.id).await;
    let first = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call("r1", "read", json!({"path":"a.rs"})),
            call(
                "e1",
                "edit",
                json!({"path":"a.rs", "oldText":"original", "newText":"first-edit"}),
            ),
            done(),
        ])),
    });
    let second = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call("r2", "read", json!({"path":"a.rs"})),
            call(
                "e2",
                "edit",
                json!({"path":"a.rs", "oldText":"first-edit", "newText":"second-edit"}),
            ),
            done(),
        ])),
    });
    let first_task = tokio::spawn(
        runtime
            .clone()
            .run_session(a.id.clone(), "first".into(), first),
    );
    let file = std::path::Path::new(&workspace.replica_path).join("a.rs");
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            if std::fs::read_to_string(&file).unwrap() == "first-edit" {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(75)).await;
    let second_task = tokio::spawn(runtime.clone().run_session(
        b.id.clone(),
        "second".into(),
        second,
    ));
    first_task.await.unwrap().unwrap();
    second_task.await.unwrap().unwrap();
    let first_result = tool_result(&runtime, &a.id, "edit").await;
    assert!(
        !first_result.data["content"]
            .as_str()
            .unwrap()
            .contains("SECOND"),
        "{}",
        first_result.data
    );
    wait_for_diagnostic(&runtime, &b.id, "SECOND").await;
}

#[tokio::test]
async fn cancelling_first_edit_does_not_cancel_other_sessions_diagnostics() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    std::fs::write(source.join("a.rs"), "original").unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    runtime
        .lsp_settings_set(true, LspServerConfig::default_servers())
        .await
        .unwrap();
    runtime.set_default_approval_policy(Some(ApprovalPolicy::Auto));
    let workspace = runtime
        .workspaces
        .create(&source, None, ExecutionMode::Replica)
        .unwrap();
    let a = runtime
        .store
        .create_session(&workspace.id, "a")
        .await
        .unwrap();
    let b = runtime
        .store
        .create_session(&workspace.id, "b")
        .await
        .unwrap();
    connect_mock(&runtime, &workspace.id).await;
    let first = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call("r1", "read", json!({"path":"a.rs"})),
            call(
                "e1",
                "edit",
                json!({"path":"a.rs", "oldText":"original", "newText":"first-edit"}),
            ),
            done(),
        ])),
    });
    let second = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call("r2", "read", json!({"path":"a.rs"})),
            call(
                "e2",
                "edit",
                json!({"path":"a.rs", "oldText":"first-edit", "newText":"second-edit"}),
            ),
            done(),
        ])),
    });
    let first_task = tokio::spawn(
        runtime
            .clone()
            .run_session(a.id.clone(), "first".into(), first),
    );
    let file = std::path::Path::new(&workspace.replica_path).join("a.rs");
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            if std::fs::read_to_string(&file).unwrap() == "first-edit" {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(75)).await;
    let second_task = tokio::spawn(runtime.clone().run_session(
        b.id.clone(),
        "second".into(),
        second,
    ));
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            if std::fs::read_to_string(&file).unwrap() == "second-edit" {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(75)).await;
    runtime.cancel(&a.id);
    let _ = first_task.await;
    second_task.await.unwrap().unwrap();
    wait_for_diagnostic(&runtime, &b.id, "SECOND").await;
}

#[tokio::test]
async fn slow_diagnostics_are_delivered_later_to_session_history() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    runtime
        .lsp_settings_set(true, LspServerConfig::default_servers())
        .await
        .unwrap();
    runtime.set_default_approval_policy(Some(ApprovalPolicy::Auto));
    let workspace = runtime
        .workspaces
        .create(&source, None, ExecutionMode::Replica)
        .unwrap();
    let session = runtime
        .store
        .create_session(&workspace.id, "slow")
        .await
        .unwrap();
    connect_mock(&runtime, &workspace.id).await;
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call(
                "c1",
                "write",
                json!({"path":"a.rs", "content":"slow-diagnostics"}),
            ),
            done(),
        ])),
    });
    runtime
        .clone()
        .run_session(session.id.clone(), "write".into(), provider)
        .await
        .unwrap();
    let events = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            let events = runtime.store.events(&session.id, 0).await.unwrap();
            if events.iter().any(|event| {
                event.kind == "lsp.diagnostic"
                    && event.data["content"]
                        .as_str()
                        .unwrap_or("")
                        .contains("MOCK DIAG")
            }) {
                break events;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("late diagnostics should be delivered");
    let messages = harness_runtime::agent::project_messages(&events);
    assert!(
        messages
            .iter()
            .any(|message| message.content.contains("MOCK DIAG"))
    );
}

#[test]
fn late_diagnostics_do_not_interrupt_a_batch_of_tool_results() {
    use harness_runtime::model::MessageRole;
    let event = |seq: u32, kind: &str, data: Value| SessionEvent {
        id: format!("e{seq}"),
        session_id: "s".into(),
        seq: seq.to_string(),
        kind: kind.into(),
        data,
        created_at: "".into(),
    };
    let events = vec![
        event(
            1,
            "assistant.message",
            json!({"toolCalls":[{"id":"a","name":"write","arguments":{}},{"id":"b","name":"shell","arguments":{}}]}),
        ),
        event(
            2,
            "tool.result",
            json!({"callId":"a", "content":"written", "isError":false}),
        ),
        event(3, "lsp.diagnostic", json!({"content":"late diagnostics"})),
        event(
            4,
            "tool.result",
            json!({"callId":"b", "content":"done", "isError":false}),
        ),
    ];
    let messages = harness_runtime::agent::project_messages(&events);
    assert_eq!(
        messages
            .iter()
            .map(|message| message.role)
            .collect::<Vec<_>>(),
        vec![
            MessageRole::System,
            MessageRole::Assistant,
            MessageRole::Tool,
            MessageRole::Tool,
            MessageRole::User
        ]
    );
    assert_eq!(messages[4].content, "late diagnostics");
}

#[tokio::test]
async fn empty_diagnostic_push_does_not_hide_later_errors() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    runtime
        .lsp_settings_set(true, LspServerConfig::default_servers())
        .await
        .unwrap();
    runtime.set_default_approval_policy(Some(ApprovalPolicy::Auto));
    let workspace = runtime
        .workspaces
        .create(&source, None, ExecutionMode::Replica)
        .unwrap();
    let session = runtime
        .store
        .create_session(&workspace.id, "slow")
        .await
        .unwrap();
    connect_mock(&runtime, &workspace.id).await;
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call(
                "c1",
                "write",
                json!({"path":"a.rs", "content":"empty-then-error"}),
            ),
            done(),
        ])),
    });
    runtime
        .clone()
        .run_session(session.id.clone(), "write".into(), provider)
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(4), async {
        loop {
            let events = runtime.store.events(&session.id, 0).await.unwrap();
            if events.iter().any(|event| {
                event.kind == "lsp.diagnostic"
                    && event.data["content"]
                        .as_str()
                        .unwrap_or("")
                        .contains("MOCK DIAG")
            }) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("later nonempty diagnostics must not be discarded after an empty push");
}

#[test]
fn diagnostics_arriving_during_compaction_survive_the_summary() {
    let event = |seq: u32, kind: &str, data: Value| SessionEvent {
        id: format!("e{seq}"),
        session_id: "s".into(),
        seq: seq.to_string(),
        kind: kind.into(),
        data,
        created_at: "".into(),
    };
    let events = vec![
        event(1, "user.message", json!({"content":"original"})),
        event(2, "lsp.diagnostic", json!({"content":"late diagnostics"})),
        event(
            3,
            "compaction.summary",
            json!({"content":"summary", "throughSeq":"1"}),
        ),
    ];
    let messages = harness_runtime::agent::project_messages(&events);
    assert!(messages.iter().any(|message| message.content == "summary"));
    assert!(
        messages
            .iter()
            .any(|message| message.content == "late diagnostics")
    );
}

#[cfg(windows)]
#[tokio::test]
async fn windows_path_aliases_share_one_diagnostics_queue() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    std::fs::create_dir(source.join("src")).unwrap();
    std::fs::write(source.join("src").join("a.rs"), "original").unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    runtime
        .lsp_settings_set(true, LspServerConfig::default_servers())
        .await
        .unwrap();
    runtime.set_default_approval_policy(Some(ApprovalPolicy::Auto));
    let workspace = runtime
        .workspaces
        .create(&source, None, ExecutionMode::Replica)
        .unwrap();
    let a = runtime
        .store
        .create_session(&workspace.id, "a")
        .await
        .unwrap();
    let b = runtime
        .store
        .create_session(&workspace.id, "b")
        .await
        .unwrap();
    connect_mock(&runtime, &workspace.id).await;
    let first = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call("r1", "read", json!({"path":"src/a.rs"})),
            call(
                "e1",
                "edit",
                json!({"path":"src/a.rs", "oldText":"original", "newText":"first-edit"}),
            ),
            done(),
        ])),
    });
    let second = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call("r2", "read", json!({"path":"SRC\\A.RS"})),
            call(
                "e2",
                "edit",
                json!({"path":"SRC\\A.RS", "oldText":"first-edit", "newText":"second-edit"}),
            ),
            done(),
        ])),
    });
    let first_task = tokio::spawn(
        runtime
            .clone()
            .run_session(a.id.clone(), "first".into(), first),
    );
    let file = std::path::Path::new(&workspace.replica_path)
        .join("src")
        .join("a.rs");
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            if std::fs::read_to_string(&file).unwrap() == "first-edit" {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(75)).await;
    let second_task = tokio::spawn(runtime.clone().run_session(
        b.id.clone(),
        "second".into(),
        second,
    ));
    first_task.await.unwrap().unwrap();
    second_task.await.unwrap().unwrap();
    let first_result = tool_result(&runtime, &a.id, "edit").await;
    assert!(
        !first_result.data["content"]
            .as_str()
            .unwrap()
            .contains("SECOND"),
        "{}",
        first_result.data
    );
    wait_for_diagnostic(&runtime, &b.id, "SECOND").await;
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    let first_events = runtime.store.events(&a.id, 0).await.unwrap();
    assert!(
        !first_events
            .iter()
            .any(|event| event.kind == "lsp.diagnostic"
                && event.data["content"]
                    .as_str()
                    .unwrap_or("")
                    .contains("SECOND")),
        "a different spelling of the same file must not receive the later edit's diagnostics"
    );
}
