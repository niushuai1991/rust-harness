use harness_storage::Store;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};

#[tokio::test]
async fn session_last_model_round_trips_and_defaults_to_none() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("harness.db")).await.unwrap();
    let created = store.create_session("ws", "会话").await.unwrap();
    // 新会话尚未执行：没有“最后执行模型”。
    let fresh = store.session(&created.id).await.unwrap();
    assert_eq!(fresh.model_id, None);
    assert_eq!(fresh.model_effort, None);

    store
        .set_session_model(&created.id, "builtin:bigmodel:glm-5.3", Some("high"))
        .await
        .unwrap();
    let loaded = store.session(&created.id).await.unwrap();
    assert_eq!(loaded.model_id.as_deref(), Some("builtin:bigmodel:glm-5.3"));
    assert_eq!(loaded.model_effort.as_deref(), Some("high"));
    // 列表与搜索同一读取口径，字段随会话返回。
    let listed = store.sessions_filtered(None, None).await.unwrap();
    let row = listed.iter().find(|s| s.id == created.id).unwrap();
    assert_eq!(row.model_id.as_deref(), Some("builtin:bigmodel:glm-5.3"));
    assert_eq!(row.model_effort.as_deref(), Some("high"));

    // 再执行一次换模型且无档位：覆盖旧值与旧档位。
    store
        .set_session_model(&created.id, "custom:glm", None)
        .await
        .unwrap();
    let updated = store.session(&created.id).await.unwrap();
    assert_eq!(updated.model_id.as_deref(), Some("custom:glm"));
    assert_eq!(updated.model_effort, None);

    // 记录不改变会话更新时间（排序口径仍是消息时间）。
    assert_eq!(updated.updated_at, fresh.updated_at);
}

#[tokio::test]
async fn records_model_only_for_existing_session() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("harness.db")).await.unwrap();
    // 会话不存在时静默跳过：记录只是副作用，不应让消息发送失败。
    store.set_session_model("missing", "m", None).await.unwrap();
}

#[tokio::test]
async fn migrates_v5_sessions_with_null_model_columns() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v5.db");
    let pool = SqlitePoolOptions::new()
        .connect_with(
            SqliteConnectOptions::new()
                .filename(&path)
                .create_if_missing(true)
                .journal_mode(sqlx::sqlite::SqliteJournalMode::Wal),
        )
        .await
        .unwrap();
    for sql in [
        "CREATE TABLE sessions(id TEXT PRIMARY KEY,workspace_id TEXT NOT NULL,title TEXT NOT NULL,created_at TEXT NOT NULL,updated_at TEXT NOT NULL)",
        "CREATE TABLE events(session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,seq INTEGER NOT NULL,id TEXT NOT NULL UNIQUE,kind TEXT NOT NULL,data TEXT NOT NULL,created_at TEXT NOT NULL,PRIMARY KEY(session_id,seq))",
        "CREATE TABLE settings(key TEXT PRIMARY KEY,value TEXT NOT NULL)",
        "CREATE VIRTUAL TABLE message_search USING fts5(session_id UNINDEXED,content,tokenize='unicode61')",
        "ALTER TABLE sessions ADD COLUMN title_state TEXT NOT NULL DEFAULT 'manual'",
        "ALTER TABLE sessions ADD COLUMN archived INTEGER NOT NULL DEFAULT 0",
        "ALTER TABLE sessions ADD COLUMN archived_at TEXT",
        "ALTER TABLE sessions ADD COLUMN execution_mode TEXT",
        "INSERT INTO sessions(id,workspace_id,title,created_at,updated_at,title_state,archived,archived_at,execution_mode) VALUES('legacy','ws','旧会话','2026-01-01','2026-01-01','manual',0,NULL,'direct')",
        "PRAGMA user_version = 5",
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }
    pool.close().await;

    let store = Store::open(&path).await.unwrap();
    let session = store.session("legacy").await.unwrap();
    assert_eq!(session.model_id, None);
    assert_eq!(session.model_effort, None);
    // 迁移后新列可正常写入。
    store
        .set_session_model("legacy", "builtin:bigmodel:glm-5.3", Some("low"))
        .await
        .unwrap();
    assert_eq!(
        store.session("legacy").await.unwrap().model_id.as_deref(),
        Some("builtin:bigmodel:glm-5.3")
    );
}
