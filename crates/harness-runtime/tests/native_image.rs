//! 原生图片输入：用户附件水合与 MCP 图片结算的集成测试。
use base64::Engine;
use harness_contracts::*;
use harness_runtime::Runtime;
use harness_runtime::agent::project_turn;
use serde_json::json;
use std::sync::Arc;

async fn fixture() -> (tempfile::TempDir, Arc<Runtime>, String, String) {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source");
    std::fs::create_dir(&source).unwrap();
    let runtime = Runtime::open(dir.path().join("host")).await.unwrap();
    let workspace = runtime
        .workspaces
        .create(&source, None, harness_contracts::ExecutionMode::Replica)
        .unwrap();
    let session = runtime
        .store
        .create_session(&workspace.id, "images")
        .await
        .unwrap();
    (dir, runtime, workspace.id, session.id)
}

fn metadata(hash: String, name: &str, media_type: &str, size: usize) -> ArtifactMetadata {
    ArtifactMetadata {
        hash,
        name: name.into(),
        media_type: media_type.into(),
        size: size as u32,
    }
}

#[tokio::test]
async fn user_attachments_hydrate_as_native_images_within_budget() {
    let (_dir, runtime, _workspace, session) = fixture().await;
    let jpeg = [0xFFu8, 0xD8, 0xFF, 0xE0, 0x01, 0x02, 0x03];
    let jpeg_meta = metadata(
        runtime.store.put_blob(&jpeg).await.unwrap(),
        "photo.jpg",
        "image/jpeg",
        jpeg.len(),
    );
    let text_meta = metadata(
        runtime.store.put_blob(b"plain note").await.unwrap(),
        "note.txt",
        "text/plain; charset=utf-8",
        10,
    );
    runtime
        .store
        .append(
            &session,
            "user.message",
            json!({"content":"看图","attachments":[json!(jpeg_meta.clone()), json!(text_meta)],"quotes":[]}),
        )
        .await
        .unwrap();
    let events = runtime.store.events(&session, 0).await.unwrap();
    let (mut messages, sources) = project_turn(&events);
    // 全部附件先进入候选列表，是否为图片由字节嗅探在结算时判断。
    assert_eq!(sources.len(), 2);
    runtime
        .hydrate_images_with_budget(&session, &mut messages, &sources, 1024 * 1024)
        .await
        .unwrap();
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[1].images.len(), 1);
    assert_eq!(messages[1].images[0].media_type, "image/jpeg");
    assert_eq!(
        messages[1].images[0].data,
        base64::engine::general_purpose::STANDARD.encode(jpeg)
    );
}

#[tokio::test]
async fn old_messages_media_is_dropped_when_budget_is_short() {
    let (_dir, runtime, _workspace, session) = fixture().await;
    let first = [0xFFu8, 0xD8, 0xFF, 0xE0, 0x01, 0x01, 0x01];
    let second = [0xFFu8, 0xD8, 0xFF, 0xE0, 0x02, 0x02, 0x02];
    let old_meta = metadata(
        runtime.store.put_blob(&first).await.unwrap(),
        "old.jpg",
        "image/jpeg",
        first.len(),
    );
    let new_meta = metadata(
        runtime.store.put_blob(&second).await.unwrap(),
        "new.jpg",
        "image/jpeg",
        second.len(),
    );
    for (content, meta) in [("older", &old_meta), ("newer", &new_meta)] {
        runtime
            .store
            .append(
                &session,
                "user.message",
                json!({"content":content,"attachments":[json!(meta.clone())],"quotes":[]}),
            )
            .await
            .unwrap();
    }
    let events = runtime.store.events(&session, 0).await.unwrap();
    let (mut messages, sources) = project_turn(&events);
    // 预算只够最新一张：旧消息图片整图丢弃（不发送截断的半个图片），最新的保留。
    runtime
        .hydrate_images_with_budget(&session, &mut messages, &sources, 8)
        .await
        .unwrap();
    assert!(messages[1].images.is_empty());
    assert_eq!(messages[2].images.len(), 1);
    assert_eq!(
        messages[2].images[0].data,
        base64::engine::general_purpose::STANDARD.encode(second)
    );
}

#[tokio::test]
async fn latest_message_over_budget_fails_the_request_explicitly() {
    let (_dir, runtime, _workspace, session) = fixture().await;
    let fresh = [0xFFu8, 0xD8, 0xFF, 0xE0, 0x03, 0x03, 0x03];
    let meta = metadata(
        runtime.store.put_blob(&fresh).await.unwrap(),
        "刚粘贴的图.png",
        "image/png",
        fresh.len(),
    );
    runtime
        .store
        .append(
            &session,
            "user.message",
            json!({"content":"看图","attachments":[json!(meta.clone())],"quotes":[]}),
        )
        .await
        .unwrap();
    let events = runtime.store.events(&session, 0).await.unwrap();
    let (mut messages, sources) = project_turn(&events);
    // 最新消息的图片放不下预算：显式报错（不静默丢弃），让用户感知图片未送达。
    let error = runtime
        .hydrate_images_with_budget(&session, &mut messages, &sources, 5)
        .await
        .err()
        .expect("expected IMAGE_BUDGET_EXCEEDED");
    assert_eq!(error.code, "IMAGE_BUDGET_EXCEEDED");
}

#[tokio::test]
async fn ghost_blobs_are_skipped_while_valid_images_hydrate() {
    let (_dir, runtime, _workspace, session) = fixture().await;
    let jpeg = [0xFFu8, 0xD8, 0xFF, 0xE0, 0x07];
    // 未在本会话登记的 hash 被跳过，合法图片正常水合，回合不失败。
    let good = metadata(
        runtime.store.put_blob(&jpeg).await.unwrap(),
        "good.jpg",
        "image/jpeg",
        jpeg.len(),
    );
    let ghost = metadata("deadbeef".repeat(8), "ghost.jpg", "image/jpeg", 5);
    runtime
        .store
        .append(
            &session,
            "user.message",
            json!({"content":"mine","attachments":[json!(ghost), json!(good.clone())],"quotes":[]}),
        )
        .await
        .unwrap();
    let events = runtime.store.events(&session, 0).await.unwrap();
    let (mut messages, sources) = project_turn(&events);
    runtime
        .hydrate_images_with_budget(&session, &mut messages, &sources, 1024 * 1024)
        .await
        .unwrap();
    assert_eq!(messages[1].images.len(), 1);
    assert_eq!(
        messages[1].images[0].data,
        base64::engine::general_purpose::STANDARD.encode(jpeg)
    );
}
#[tokio::test]
async fn mcp_tool_image_artifacts_are_scoped_and_readable() {
    let (_dir, runtime, workspace, session) = fixture().await;
    let png = [0x89u8, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x09];
    let meta = metadata(
        runtime.store.put_blob(&png).await.unwrap(),
        "mcp-shot.png",
        "image/png",
        png.len(),
    );
    runtime
        .store
        .append(
            &session,
            "tool.result",
            json!({"callId":"c1","name":"mcp__x__shot","content":"[MCP 图片已保存为会话附件]","isError":false,"images":[json!(meta.clone())]}),
        )
        .await
        .unwrap();
    // 元数据扫描覆盖 tool.result 事件中的 images 数组，read_artifact 可取回原始字节。
    let chunk = runtime
        .artifact_read(&session, &meta.hash, 0, 16)
        .await
        .unwrap();
    assert_eq!(chunk.encoding, "base64");
    assert_eq!(chunk.total_size, png.len() as u32);
    // 其他会话不可跨会话读取。
    let other = runtime
        .store
        .create_session(&workspace, "other")
        .await
        .unwrap();
    assert!(
        runtime
            .artifact_read(&other.id, &meta.hash, 0, 16)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn mcp_tool_images_settle_into_scoped_artifacts() {
    let (_dir, runtime, _workspace, _session) = fixture().await;
    let png = [0x89u8, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x42];
    let encoded = base64::engine::general_purpose::STANDARD.encode(png);
    let (metas, note) = runtime
        .settle_tool_images(
            "mcp__x__shot",
            &[ToolImage {
                media_type: "image/png".into(),
                data: encoded.clone(),
            }],
        )
        .await
        .unwrap();
    assert_eq!(metas.len(), 1);
    assert_eq!(metas[0].media_type, "image/png");
    assert_eq!(metas[0].size, png.len() as u32);
    assert!(note.contains(&metas[0].hash));
    assert_eq!(runtime.store.blob(&metas[0].hash).await.unwrap(), png);
    // base64 损坏：不落库，返回空结果并给出说明文本。
    let (metas, note) = runtime
        .settle_tool_images(
            "mcp__x__broken",
            &[ToolImage {
                media_type: "image/png".into(),
                data: "!!!".into(),
            }],
        )
        .await
        .unwrap();
    assert!(metas.is_empty());
    assert!(note.contains("图片"));
}
