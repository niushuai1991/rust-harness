use harness_storage::Store;
use serde_json::json;

#[tokio::test]
async fn delete_removes_session_events_and_search_without_touching_other_sessions() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("harness.db");
    let db = Store::open(&path).await.unwrap();
    let deleted = db.create_session("ws", "删除").await.unwrap();
    let kept = db.create_session("ws", "保留").await.unwrap();
    db.append(&deleted.id, "user.message", json!({"content":"needleword"}))
        .await
        .unwrap();
    db.append(&kept.id, "user.message", json!({"content":"needleword"}))
        .await
        .unwrap();
    db.delete_session(&deleted.id).await.unwrap();
    assert_eq!(db.session(&deleted.id).await.unwrap_err().code, "NOT_FOUND");
    assert!(db.events(&deleted.id, 0).await.unwrap().is_empty());
    assert_eq!(db.search("needleword").await.unwrap()[0].id, kept.id);
    assert_eq!(
        db.delete_session(&deleted.id).await.unwrap_err().code,
        "NOT_FOUND"
    );
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .connect_with(sqlx::sqlite::SqliteConnectOptions::new().filename(&path))
        .await
        .unwrap();
    let remaining: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM message_search WHERE session_id=?")
            .bind(&deleted.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(remaining, 0);
}

#[tokio::test]
async fn delete_group_is_atomic_when_any_session_is_missing() {
    let dir = tempfile::tempdir().unwrap();
    let db = Store::open(&dir.path().join("harness.db")).await.unwrap();
    let session = db.create_session("ws", "保留").await.unwrap();
    assert_eq!(
        db.delete_sessions(&[session.id.clone(), "missing".into()])
            .await
            .unwrap_err()
            .code,
        "NOT_FOUND"
    );
    assert!(db.session(&session.id).await.is_ok());
}

#[tokio::test]
async fn delete_removes_events_in_migrated_database_without_foreign_key() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("legacy.db");
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .connect_with(
            sqlx::sqlite::SqliteConnectOptions::new()
                .filename(&path)
                .create_if_missing(true),
        )
        .await
        .unwrap();
    sqlx::query("CREATE TABLE sessions(id TEXT PRIMARY KEY,workspace_id TEXT NOT NULL,title TEXT NOT NULL,created_at TEXT NOT NULL,updated_at TEXT NOT NULL)").execute(&pool).await.unwrap();
    sqlx::query("CREATE TABLE events(session_id TEXT NOT NULL,seq INTEGER NOT NULL,id TEXT NOT NULL,kind TEXT NOT NULL,data TEXT NOT NULL,created_at TEXT NOT NULL,PRIMARY KEY(session_id,seq))").execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO sessions VALUES('old','ws','旧会话','created','updated')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO events VALUES('old',1,'event','user.message','{}','created')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("PRAGMA user_version=2")
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;
    let db = Store::open(&path).await.unwrap();
    db.delete_session("old").await.unwrap();
    assert!(db.events("old", 0).await.unwrap().is_empty());
    assert!(
        db.append("old", "user.message", json!({"content":"迟到消息"}))
            .await
            .is_err()
    );
    assert!(db.events("old", 0).await.unwrap().is_empty());
}
