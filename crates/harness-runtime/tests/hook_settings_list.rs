use harness_contracts::ExecutionMode;
use harness_runtime::Runtime;
use serde_json::json;
mod support;

#[tokio::test]
async fn workspace_hooks_use_source_root_without_a_session_and_keep_trust_separate() {
    if support::run_in_isolated_profile(
        "workspace_hooks_use_source_root_without_a_session_and_keep_trust_separate",
    ) {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let first = temp.path().join("first");
    let second = temp.path().join("second");
    for (root, cmd) in [(&first, "first-command"), (&second, "second-command")] {
        std::fs::create_dir_all(root.join(".rh")).unwrap();
        std::fs::write(
            root.join(".rh/.settings.json"),
            json!({"hooks":{"Stop":[{"hooks":[{"type":"command","command":cmd}]}]}}).to_string(),
        )
        .unwrap();
    }
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    runtime
        .set_hook_compatibility_mode("rust_harness")
        .await
        .unwrap();
    let a = runtime
        .workspaces
        .create(&first, None, ExecutionMode::Direct)
        .unwrap();
    let b = runtime
        .workspaces
        .create(&second, None, ExecutionMode::Direct)
        .unwrap();
    let a_hooks = runtime.list_workspace_hooks(&a.id).await.unwrap();
    let b_hooks = runtime.list_workspace_hooks(&b.id).await.unwrap();
    assert_eq!(a_hooks[0].command, "first-command");
    assert_eq!(b_hooks[0].command, "second-command");
    assert!(
        runtime
            .trust_workspace_hook(&b.id, &a_hooks[0].digest)
            .await
            .is_err()
    );
    runtime
        .trust_workspace_hook(&a.id, &a_hooks[0].digest)
        .await
        .unwrap();
    assert!(runtime.list_workspace_hooks(&a.id).await.unwrap()[0].trusted);
    assert!(!runtime.list_workspace_hooks(&b.id).await.unwrap()[0].trusted);
    runtime
        .revoke_workspace_hook(&a.id, &a_hooks[0].digest)
        .await
        .unwrap();
    assert!(!runtime.list_workspace_hooks(&a.id).await.unwrap()[0].trusted);
    runtime
        .add_workspace_hook(
            &b.id,
            json!({"event":"Stop", "command":"new-second", "expectedMode":"rust_harness"}),
        )
        .await
        .unwrap();
    assert_eq!(runtime.list_workspace_hooks(&a.id).await.unwrap().len(), 1);
    let b_hooks = runtime.list_workspace_hooks(&b.id).await.unwrap();
    assert_eq!(b_hooks.len(), 2);
    assert!(
        b_hooks
            .iter()
            .any(|hook| hook.command == "new-second" && !hook.trusted)
    );
}

#[tokio::test]
async fn source_trust_does_not_authorize_replica_and_missing_source_is_not_recreated() {
    if support::run_in_isolated_profile(
        "source_trust_does_not_authorize_replica_and_missing_source_is_not_recreated",
    ) {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir_all(source.join(".rh")).unwrap();
    let config = json!({"hooks":{"Stop":[{"hooks":[{"type":"command","command":"echo check"}]}]}})
        .to_string();
    std::fs::write(source.join(".rh/.settings.json"), &config).unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    runtime
        .set_hook_compatibility_mode("rust_harness")
        .await
        .unwrap();
    let workspace = runtime
        .workspaces
        .create(&source, None, ExecutionMode::Replica)
        .unwrap();
    let replica = std::path::Path::new(&workspace.replica_path);
    std::fs::create_dir_all(replica.join(".rh")).unwrap();
    std::fs::write(replica.join(".rh/.settings.json"), &config).unwrap();
    let source_entry = runtime
        .list_workspace_hooks(&workspace.id)
        .await
        .unwrap()
        .remove(0);
    runtime
        .trust_workspace_hook(&workspace.id, &source_entry.digest)
        .await
        .unwrap();
    let session = runtime
        .store
        .create_session_with_mode(&workspace.id, "replica", Some(ExecutionMode::Replica))
        .await
        .unwrap();
    let replica_entry = runtime
        .review_project_hooks(&session.id)
        .await
        .unwrap()
        .remove(0);
    assert!(!replica_entry.trusted);
    assert_ne!(replica_entry.digest, source_entry.digest);
    std::fs::remove_dir_all(&source).unwrap();
    let request = json!({"event":"Stop", "command":"echo new", "expectedMode":"rust_harness"});
    assert!(
        runtime
            .add_workspace_hook(&workspace.id, request)
            .await
            .is_err()
    );
    assert!(!source.exists());
}

#[tokio::test]
async fn user_hooks_follow_mode_and_keep_disabled_declarations_visible() {
    if support::run_in_isolated_profile(
        "user_hooks_follow_mode_and_keep_disabled_declarations_visible",
    ) {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("host");
    std::fs::create_dir_all(&data).unwrap();
    let home = harness_platform::home_dir().unwrap();
    let claude = home.join(".claude");
    std::fs::create_dir_all(&claude).unwrap();
    std::fs::write(
        data.join("settings.json"),
        json!({"hooks":{"Stop":[{"hooks":[{"type":"command","command":"native"}]}]}}).to_string(),
    )
    .unwrap();
    std::fs::write(claude.join("settings.json"), json!({"disableAllHooks":true,"hooks":{"Stop":[{"matcher":"x","hooks":[{"type":"command","command":"claude"}]}]}}).to_string()).unwrap();
    let runtime = Runtime::open(data).await.unwrap();
    runtime.set_hook_compatibility_mode("both").await.unwrap();
    let entries = runtime.list_user_hooks().await.unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0]["command"], "native");
    assert_eq!(entries[0]["sourceKind"], "rust_harness");
    assert_eq!(entries[0]["disabled"], false);
    assert_eq!(entries[1]["command"], "claude");
    assert_eq!(entries[1]["sourceKind"], "claude_code");
    assert_eq!(entries[1]["matcher"], "x");
    assert_eq!(entries[1]["disabled"], true);
    runtime
        .set_hook_compatibility_mode("rust_harness")
        .await
        .unwrap();
    let entries = runtime.list_user_hooks().await.unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["command"], "native");
}

#[tokio::test]
async fn project_settings_list_includes_disabled_claude_hooks_without_trusting_them() {
    if support::run_in_isolated_profile(
        "project_settings_list_includes_disabled_claude_hooks_without_trusting_them",
    ) {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("project");
    std::fs::create_dir_all(root.join(".claude")).unwrap();
    std::fs::write(root.join(".claude/settings.json"), json!({"disableAllHooks":true,"hooks":{"Stop":[{"hooks":[{"type":"command","command":"echo disabled"}]}]}}).to_string()).unwrap();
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
    let review = runtime.review_project_hooks(&session.id).await.unwrap();
    assert_eq!(review.len(), 1);
    assert_eq!(review[0].event, "DisableClaudeHooks");
    let entries = runtime.list_project_hooks(&session.id).await.unwrap();
    let hook = entries.iter().find(|entry| entry.event == "Stop").unwrap();
    assert!(hook.disabled);
    assert_eq!(hook.source_kind, "claude_code");
    assert!(!hook.trusted);
    assert!(
        runtime
            .trust_project_hook(&session.id, &hook.digest)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn invalid_disabled_claude_source_does_not_hide_native_hooks_or_the_disable_declaration() {
    if support::run_in_isolated_profile(
        "invalid_disabled_claude_source_does_not_hide_native_hooks_or_the_disable_declaration",
    ) {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("project");
    std::fs::create_dir_all(root.join(".claude")).unwrap();
    std::fs::create_dir_all(root.join(".rh")).unwrap();
    std::fs::write(root.join(".claude/settings.json"), json!({"disableAllHooks":true,"hooks":{"SessionEnd":[{"hooks":[{"type":"command","command":"echo ignored"}]}]}}).to_string()).unwrap();
    std::fs::write(
        root.join(".rh/.settings.json"),
        json!({"hooks":{"Stop":[{"hooks":[{"type":"command","command":"echo native"}]}]}})
            .to_string(),
    )
    .unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    runtime.set_hook_compatibility_mode("both").await.unwrap();
    let workspace = runtime
        .workspaces
        .create(&root, None, ExecutionMode::Direct)
        .unwrap();
    let session = runtime
        .store
        .create_session_with_mode(&workspace.id, "hooks", Some(ExecutionMode::Direct))
        .await
        .unwrap();
    let entries = runtime.list_project_hooks(&session.id).await.unwrap();
    assert!(entries.iter().any(|e| e.command == "echo native"));
    assert!(entries.iter().any(|e| e.event == "DisableClaudeHooks"));
    assert!(
        entries
            .iter()
            .any(|e| e.diagnostic && e.command.contains("SessionEnd"))
    );
    assert!(entries.iter().any(|e| e.event == "SessionEnd"
        && e.command == "echo ignored"
        && e.disabled
        && !e.diagnostic));
    let review = runtime.review_project_hooks(&session.id).await.unwrap();
    assert_eq!(review.len(), 2);
}

#[tokio::test]
async fn invalid_user_source_reports_diagnostic_without_hiding_other_sources() {
    if support::run_in_isolated_profile(
        "invalid_user_source_reports_diagnostic_without_hiding_other_sources",
    ) {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("host");
    std::fs::create_dir_all(&data).unwrap();
    let claude = harness_platform::home_dir().unwrap().join(".claude");
    std::fs::create_dir_all(&claude).unwrap();
    std::fs::write(
        data.join("settings.json"),
        json!({"hooks":{"Stop":[{"hooks":[{"type":"command","command":"native"}]}]}}).to_string(),
    )
    .unwrap();
    std::fs::write(claude.join("settings.json"), json!({"disableAllHooks":true,"hooks":{"SessionEnd":[{"hooks":[{"type":"command","command":"ignored"}]}]}}).to_string()).unwrap();
    let runtime = Runtime::open(data).await.unwrap();
    runtime.set_hook_compatibility_mode("both").await.unwrap();
    let entries = runtime.list_user_hooks().await.unwrap();
    assert!(entries.iter().any(|e| e["command"] == "native"));
    assert!(
        entries
            .iter()
            .any(|e| e["diagnostic"] == true
                && e["command"].as_str().unwrap().contains("SessionEnd"))
    );
    assert!(
        entries.iter().any(|e| e["event"] == "SessionEnd"
            && e["command"] == "ignored"
            && e["disabled"] == true)
    );
}
