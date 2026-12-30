use harness_storage::Store;
use serde_json::json;

#[tokio::test]
async fn unset_deletes_row_and_missing_key_is_idempotent() {
    let dir = tempfile::tempdir().unwrap();
    let db = Store::open(&dir.path().join("kv.db")).await.unwrap();
    db.set("app.tool_timeout_secs", &json!(300)).await.unwrap();
    assert_eq!(
        db.get("app.tool_timeout_secs").await.unwrap(),
        Some(json!(300))
    );
    db.unset("app.tool_timeout_secs").await.unwrap();
    assert_eq!(db.get("app.tool_timeout_secs").await.unwrap(), None);
    // 重复删除幂等。
    db.unset("app.tool_timeout_secs").await.unwrap();
    assert_eq!(db.get("app.tool_timeout_secs").await.unwrap(), None);
}
