use harness_contracts::ExecutionMode;
use harness_runtime::{Runtime, hook_trust::HookTrustService};
use serde_json::json;
mod support;

fn put_project_hook(root: &std::path::Path, name: &str) {
    let path = root.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        path,
        serde_json::to_vec(
            &json!({"hooks":{"Stop":[{"hooks":[{"type":"command","command":"exit 0"}]}]}}),
        )
        .unwrap(),
    )
    .unwrap();
}

#[tokio::test]
async fn adding_project_hooks_uses_mode_target_and_preserves_other_settings() {
    if support::run_in_isolated_profile(
        "adding_project_hooks_uses_mode_target_and_preserves_other_settings",
    ) {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("project");
    std::fs::create_dir_all(root.join(".claude")).unwrap();
    std::fs::write(
        root.join(".claude/settings.json"),
        r#"{"permissions":{"deny":["x"]}}"#,
    )
    .unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let workspace = runtime
        .workspaces
        .create(&root, None, ExecutionMode::Direct)
        .unwrap();
    let session = runtime
        .store
        .create_session_with_mode(&workspace.id, "hooks", Some(ExecutionMode::Direct))
        .await
        .unwrap();
    let mut hook = json!({"event":"Stop","command":"echo ok","matcher":"","timeout":30,"expectedMode":"claude_code"});
    runtime
        .add_project_hook(&session.id, hook.clone())
        .await
        .unwrap();
    let settings: serde_json::Value =
        serde_json::from_slice(&std::fs::read(root.join(".claude/settings.json")).unwrap())
            .unwrap();
    assert_eq!(settings["permissions"]["deny"][0], "x");
    assert_eq!(
        settings["hooks"]["Stop"][0]["hooks"][0]["command"],
        "echo ok"
    );
    assert!(!runtime.review_project_hooks(&session.id).await.unwrap()[0].trusted);

    runtime
        .store
        .set("hooks.compatibility_mode.v1", &json!("both"))
        .await
        .unwrap();
    hook["expectedMode"] = json!("both");
    runtime.add_project_hook(&session.id, hook).await.unwrap();
    assert!(root.join(".rh/.settings.json").exists());
    assert_eq!(
        runtime
            .review_project_hooks(&session.id)
            .await
            .unwrap()
            .len(),
        2
    );
}

/// 通过设置页新增 Hook 时 `statusMessage` 随处理器一起写入，并出现在项目 Hook 列表里；
/// 非字符串的 `statusMessage` 在写文件之前被拒绝。
#[tokio::test]
async fn adding_hook_keeps_status_message_in_written_handler() {
    if support::run_in_isolated_profile("adding_hook_keeps_status_message_in_written_handler") {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("project");
    std::fs::create_dir_all(root.join(".claude")).unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let workspace = runtime
        .workspaces
        .create(&root, None, ExecutionMode::Direct)
        .unwrap();
    let session = runtime
        .store
        .create_session_with_mode(&workspace.id, "hooks", Some(ExecutionMode::Direct))
        .await
        .unwrap();
    runtime
        .add_project_hook(
            &session.id,
            json!({"event":"PreToolUse","command":"echo ok","matcher":"Edit|Write","timeout":15,"statusMessage":"检查写操作是否位于 worktree...","expectedMode":"claude_code"}),
        )
        .await
        .unwrap();
    let path = root.join(".claude/settings.json");
    let settings: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(
        settings["hooks"]["PreToolUse"][0]["hooks"][0]["statusMessage"],
        "检查写操作是否位于 worktree..."
    );
    assert_eq!(
        settings["hooks"]["PreToolUse"][0]["hooks"][0]["timeout"],
        15
    );
    // 写入后的整份设置须通过校验并出现在项目列表里，状态提示字段随条目透出。
    let listed = runtime.list_project_hooks(&session.id).await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(
        listed[0].status_message.as_deref(),
        Some("检查写操作是否位于 worktree...")
    );
    let before = std::fs::read(&path).unwrap();
    assert!(
        runtime
            .add_project_hook(
                &session.id,
                json!({"event":"Stop","command":"echo ok","statusMessage":42,"expectedMode":"claude_code"}),
            )
            .await
            .is_err()
    );
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[tokio::test]
async fn adding_hook_does_not_replace_invalid_settings() {
    if support::run_in_isolated_profile("adding_hook_does_not_replace_invalid_settings") {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("project");
    std::fs::create_dir_all(root.join(".claude")).unwrap();
    let path = root.join(".claude/settings.json");
    std::fs::write(&path, "{broken").unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let workspace = runtime
        .workspaces
        .create(&root, None, ExecutionMode::Direct)
        .unwrap();
    let session = runtime
        .store
        .create_session_with_mode(&workspace.id, "hooks", Some(ExecutionMode::Direct))
        .await
        .unwrap();
    assert!(
        runtime
            .add_project_hook(
                &session.id,
                json!({"event":"Stop", "command":"echo ok", "expectedMode":"claude_code"})
            )
            .await
            .is_err()
    );
    assert_eq!(std::fs::read_to_string(path).unwrap(), "{broken");
}

#[tokio::test]
async fn oversized_project_settings_are_rejected_before_review_and_write() {
    if support::run_in_isolated_profile(
        "oversized_project_settings_are_rejected_before_review_and_write",
    ) {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("project");
    std::fs::create_dir_all(root.join(".claude")).unwrap();
    let path = root.join(".claude/settings.json");
    std::fs::write(&path, vec![b' '; 1024 * 1024 + 1]).unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let workspace = runtime
        .workspaces
        .create(&root, None, ExecutionMode::Direct)
        .unwrap();
    let session = runtime
        .store
        .create_session_with_mode(&workspace.id, "hooks", Some(ExecutionMode::Direct))
        .await
        .unwrap();
    assert!(runtime.review_project_hooks(&session.id).await.is_err());
    assert!(
        runtime
            .add_project_hook(
                &session.id,
                json!({"event":"Stop", "command":"echo ok", "expectedMode":"claude_code"})
            )
            .await
            .is_err()
    );
    assert_eq!(std::fs::metadata(path).unwrap().len(), 1024 * 1024 + 1);
}

#[tokio::test]
async fn adding_hook_rejects_a_stale_displayed_mode() {
    if support::run_in_isolated_profile("adding_hook_rejects_a_stale_displayed_mode") {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("project");
    std::fs::create_dir_all(&root).unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let workspace = runtime
        .workspaces
        .create(&root, None, ExecutionMode::Direct)
        .unwrap();
    let session = runtime
        .store
        .create_session_with_mode(&workspace.id, "hooks", Some(ExecutionMode::Direct))
        .await
        .unwrap();
    runtime.set_hook_compatibility_mode("both").await.unwrap();
    let error = runtime
        .add_project_hook(
            &session.id,
            json!({"event":"Stop", "command":"echo ok", "expectedMode":"claude_code"}),
        )
        .await
        .unwrap_err();
    assert_eq!(error.code, "HOOK_CONFIG");
    assert!(!root.join(".rh/.settings.json").exists());
    assert!(!root.join(".claude/settings.json").exists());
}

#[tokio::test]
async fn claude_project_variable_in_script_path_is_bound_to_script_content() {
    if support::run_in_isolated_profile(
        "claude_project_variable_in_script_path_is_bound_to_script_content",
    ) {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("project");
    std::fs::create_dir_all(root.join(".claude/hooks")).unwrap();
    let script = root.join(".claude/hooks/check.ps1");
    std::fs::write(&script, "exit 0").unwrap();
    std::fs::write(root.join(".claude/settings.json"), serde_json::to_vec(&json!({"hooks":{"Stop":[{"hooks":[{"type":"command","command":"powershell.exe","args":["-File","${CLAUDE_PROJECT_DIR}/.claude/hooks/check.ps1"]}]}]}})).unwrap()).unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let service = HookTrustService::new(runtime.store.clone());
    let entry = service.review(&root).await.unwrap().pop().unwrap();
    assert!(entry.script_bound);
    service.trust(&root, &entry.digest).await.unwrap();
    std::fs::write(script, "exit 2").unwrap();
    assert!(!service.review(&root).await.unwrap()[0].trusted);
}

#[tokio::test]
async fn shell_command_with_script_arguments_remains_reviewable() {
    if support::run_in_isolated_profile("shell_command_with_script_arguments_remains_reviewable") {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("project");
    std::fs::create_dir_all(root.join(".claude")).unwrap();
    std::fs::write(root.join(".claude/settings.json"), serde_json::to_vec(&json!({"hooks":{"Stop":[{"hooks":[{"type":"command","command":"bash scripts/check.sh"}]}]}})).unwrap()).unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let entries = HookTrustService::new(runtime.store.clone())
        .review(&root)
        .await
        .unwrap();
    assert_eq!(entries.len(), 1);
    assert!(!entries[0].script_bound);
    assert!(!entries[0].trusted);
}

#[tokio::test]
async fn project_review_shows_command_execution_mode() {
    if support::run_in_isolated_profile("project_review_shows_command_execution_mode") {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("project");
    std::fs::create_dir_all(root.join(".claude")).unwrap();
    std::fs::write(root.join(".claude/settings.json"), serde_json::to_vec(&json!({"hooks":{"Stop":[{"hooks":[{"type":"command","command":"echo ok","shell":"powershell"},{"type":"command","command":"python","args":[]}]}]}})).unwrap()).unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let entries = HookTrustService::new(runtime.store.clone())
        .review(&root)
        .await
        .unwrap();
    assert_eq!(entries[0].execution_mode, "powershell");
    assert_eq!(entries[1].execution_mode, "direct");
}

#[tokio::test]
async fn project_discovery_follows_compatibility_mode_and_defaults_to_claude() {
    if support::run_in_isolated_profile(
        "project_discovery_follows_compatibility_mode_and_defaults_to_claude",
    ) {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("project");
    put_project_hook(&root, ".rh/.settings.json");
    put_project_hook(&root, ".claude/settings.json");
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let service = HookTrustService::new(runtime.store.clone());

    let default = service.review(&root).await.unwrap();
    assert_eq!(default.len(), 1);
    assert!(default[0].source.contains(".claude"));

    runtime
        .store
        .set("hooks.compatibility_mode.v1", &json!("rust_harness"))
        .await
        .unwrap();
    let native = service.review(&root).await.unwrap();
    assert_eq!(native.len(), 1);
    assert!(native[0].source.contains(".rh"));

    runtime
        .store
        .set("hooks.compatibility_mode.v1", &json!("both"))
        .await
        .unwrap();
    let both = service.review(&root).await.unwrap();
    assert_eq!(both.len(), 2);
    assert_ne!(both[0].digest, both[1].digest);
    service.trust(&root, &both[0].digest).await.unwrap();
    let reviewed = service.review(&root).await.unwrap();
    assert!(reviewed[0].trusted);
    assert!(!reviewed[1].trusted);
}

#[tokio::test]
async fn disabled_claude_hooks_do_not_require_trust_or_disable_native_hooks() {
    if support::run_in_isolated_profile(
        "disabled_claude_hooks_do_not_require_trust_or_disable_native_hooks",
    ) {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("project");
    put_project_hook(&root, ".rh/.settings.json");
    put_project_hook(&root, ".claude/settings.json");
    std::fs::write(
        root.join(".claude/settings.local.json"),
        r#"{"disableAllHooks":true}"#,
    )
    .unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let service = HookTrustService::new(runtime.store.clone());
    let review = service.review(&root).await.unwrap();
    assert_eq!(review.len(), 1);
    assert!(!review[0].trusted);
    assert_eq!(
        service.require_trust(&root).await.unwrap_err().code,
        "HOOK_TRUST_REQUIRED"
    );
    service.trust(&root, &review[0].digest).await.unwrap();
    service.require_trust(&root).await.unwrap();
    runtime.set_hook_compatibility_mode("both").await.unwrap();
    let entries = service.review(&root).await.unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(
        entries
            .iter()
            .filter(|entry| entry.source.contains(".rh"))
            .count(),
        1
    );
    assert_eq!(
        entries
            .iter()
            .filter(|entry| entry.source.contains(".claude") && entry.trusted)
            .count(),
        1
    );
    let native = entries
        .iter()
        .find(|entry| entry.source.contains(".rh"))
        .unwrap();
    service.trust(&root, &native.digest).await.unwrap();
    service.require_trust(&root).await.unwrap();
    service.revoke(&root, &review[0].digest).await.unwrap();
    assert_eq!(
        service.require_trust(&root).await.unwrap_err().code,
        "HOOK_TRUST_REQUIRED"
    );
}

#[tokio::test]
async fn malformed_disable_all_hooks_does_not_silently_allow_hooks() {
    if support::run_in_isolated_profile("malformed_disable_all_hooks_does_not_silently_allow_hooks")
    {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("project");
    std::fs::create_dir_all(root.join(".claude")).unwrap();
    std::fs::write(
        root.join(".claude/settings.json"),
        r#"{"disableAllHooks":"true"}"#,
    )
    .unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let error = HookTrustService::new(runtime.store.clone())
        .review(&root)
        .await
        .unwrap_err();
    assert_eq!(error.code, "HOOK_CONFIG");
}
