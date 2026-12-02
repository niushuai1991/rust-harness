use harness_cli::dispatch;
use harness_runtime::Runtime;
use serde_json::json;

#[tokio::test]
async fn lsp_settings_can_be_changed_over_rpc() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = Runtime::open(dir.path().join("host")).await.unwrap();
    let initial = dispatch(runtime.clone(), "lsp.settings.get", json!({}))
        .await
        .unwrap();
    assert_eq!(initial["enabled"], false);
    dispatch(
        runtime.clone(),
        "lsp.settings.set",
        json!({"enabled":true,"servers":[]}),
    )
    .await
    .unwrap();
    let saved = dispatch(runtime, "lsp.settings.get", json!({}))
        .await
        .unwrap();
    assert_eq!(saved["enabled"], true);
    assert_eq!(saved["servers"], json!([]));
}
