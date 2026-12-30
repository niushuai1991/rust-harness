use harness_runtime::Runtime;
use serde_json::json;

/// settings 客户端免 host.lock：宿主持锁期间仍可读写配置 KV。
#[tokio::test]
async fn settings_client_opens_while_host_lock_is_held() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("host");
    let runtime = Runtime::open(dir.clone()).await.unwrap();
    // 带锁宿主入口仍互斥。
    let error = match Runtime::open(dir.clone()).await {
        Err(error) => error,
        Ok(_) => panic!("宿主持锁期间重复打开应报 HOST_RUNNING"),
    };
    assert_eq!(error.code, "HOST_RUNNING");
    // 免锁客户端可读写 KV，持锁宿主随后读到同一份数据。
    let client = Runtime::open_without_host_lock(dir).await.unwrap();
    client.set_tool_timeout_secs(300).await.unwrap();
    assert_eq!(client.tool_timeout_secs().await.unwrap(), 300);
    assert_eq!(runtime.tool_timeout_secs().await.unwrap(), 300);
}

/// 免锁客户端跳过 recover：不把宿主运行中的回合误标为中断；
/// 带锁宿主打开时才执行恢复结算。
#[tokio::test]
async fn settings_client_does_not_recover_unsettled_turns() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("host");
    let runtime = Runtime::open(dir.clone()).await.unwrap();
    let session = runtime.store.create_session("w", "running").await.unwrap();
    runtime
        .store
        .append(&session.id, "turn.start", json!({"runId":"r"}))
        .await
        .unwrap();
    drop(runtime);
    // 免锁打开不结算运行中的回合。
    let client = Runtime::open_without_host_lock(dir.clone()).await.unwrap();
    let events = client.store.events(&session.id, 0).await.unwrap();
    assert!(
        !events.iter().any(|e| e.kind == "turn.end"),
        "免锁客户端不得结算运行中回合"
    );
    drop(client);
    // 带锁打开执行恢复：中断回合被结算。host.lock 释放存在窗口，须重试。
    let mut host = None;
    for _ in 0..100 {
        match Runtime::open(dir.clone()).await {
            Ok(value) => {
                host = Some(value);
                break;
            }
            Err(e) if e.code == "HOST_RUNNING" => {
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
            Err(e) => panic!("{e}"),
        }
    }
    let host = host.expect("带锁打开应成功");
    let events = host.store.events(&session.id, 0).await.unwrap();
    assert!(
        events
            .iter()
            .any(|e| e.kind == "turn.end" && e.data["status"] == "interrupted"),
        "带锁宿主打开时应结算中断回合"
    );
}
