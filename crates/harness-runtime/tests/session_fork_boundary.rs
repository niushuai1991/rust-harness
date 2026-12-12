//! 会话分叉的回合边界：带边界分叉只复制截至边界序号的事件，无边界保持全量复制。

use harness_contracts::*;
use harness_runtime::Runtime;
use serde_json::json;

async fn setup() -> (tempfile::TempDir, std::sync::Arc<Runtime>, String, String) {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let workspace = runtime
        .workspaces
        .create(&source, None, ExecutionMode::Direct)
        .unwrap();
    let session = runtime
        .store
        .create_session(&workspace.id, "源会话")
        .await
        .unwrap();
    (temp, runtime, workspace.id, session.id)
}

#[tokio::test]
async fn fork_with_boundary_copies_only_events_up_to_boundary() {
    let (_temp, runtime, _workspace_id, session_id) = setup().await;
    // 两轮完整回合：第一轮事件占 seq 1-4，第二轮占 seq 5-8。
    for (kind, data) in [
        ("turn.start", json!({"messageId": "m1"})),
        ("user.message", json!({"content": "第一问"})),
        ("assistant.message", json!({"content": "第一答"})),
        ("turn.end", json!({"status": "completed"})),
        ("turn.start", json!({"messageId": "m2"})),
        ("user.message", json!({"content": "第二问"})),
        ("assistant.message", json!({"content": "第二答"})),
        ("turn.end", json!({"status": "completed"})),
    ] {
        runtime.append(&session_id, kind, data).await.unwrap();
    }

    // 截至 seq 4（第一轮 turn.end）分叉：副本只含第一轮。
    let fork = runtime.fork(&session_id, Some("4")).await.unwrap();
    assert_eq!(fork.title, "源会话 · 副本");
    let events = runtime.store.events(&fork.id, 0).await.unwrap();
    let kinds: Vec<&str> = events.iter().map(|e| e.kind.as_str()).collect();
    assert_eq!(
        kinds,
        vec![
            "turn.start",
            "user.message",
            "assistant.message",
            "turn.end"
        ]
    );
    let contents: Vec<&str> = events
        .iter()
        .filter(|e| e.kind == "user.message")
        .map(|e| e.data["content"].as_str().unwrap())
        .collect();
    assert_eq!(contents, vec!["第一问"]);
}

#[tokio::test]
async fn fork_without_boundary_copies_all_events() {
    let (_temp, runtime, _workspace_id, session_id) = setup().await;
    for (kind, data) in [
        ("user.message", json!({"content": "一"})),
        ("assistant.message", json!({"content": "答"})),
        ("turn.end", json!({"status": "completed"})),
    ] {
        runtime.append(&session_id, kind, data).await.unwrap();
    }

    let fork = runtime.fork(&session_id, None).await.unwrap();
    let events = runtime.store.events(&fork.id, 0).await.unwrap();
    assert_eq!(events.len(), 3);
}

#[tokio::test]
async fn fork_rejects_non_numeric_boundary() {
    let (_temp, runtime, _workspace_id, session_id) = setup().await;
    runtime
        .append(&session_id, "user.message", json!({"content": "一"}))
        .await
        .unwrap();

    let error = runtime.fork(&session_id, Some("abc")).await.unwrap_err();
    assert_eq!(error.code, "INVALID_ARGUMENT");
}
