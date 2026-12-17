use async_trait::async_trait;
use harness_contracts::*;
use harness_runtime::{
    Runtime,
    model::{DeltaSink, MessageRole, ModelAnswer, ModelMessage, ModelProvider, PartialUsageSink},
};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};
use tokio_util::sync::CancellationToken;
mod support;

async fn open_native(path: std::path::PathBuf) -> Arc<Runtime> {
    let runtime = Runtime::open(path).await.unwrap();
    runtime
        .set_hook_compatibility_mode("rust_harness")
        .await
        .unwrap();
    runtime
}

struct Recorded {
    answers: Mutex<VecDeque<ModelAnswer>>,
    requests: Mutex<Vec<Vec<ModelMessage>>>,
}

#[cfg(windows)]
#[test]
fn claude_global_hook_runs_from_isolated_user_settings() {
    let temp = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(temp.path().join(".claude")).unwrap();
    let settings = json!({"hooks":{"UserPromptSubmit":[{"hooks":[{"type":"command","command":"powershell.exe","args":["-NoProfile","-Command","[Console]::Out.Write('global claude marker')"]}]}]}});
    std::fs::write(
        temp.path().join(".claude/settings.json"),
        serde_json::to_vec(&settings).unwrap(),
    )
    .unwrap();
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "claude_global_hook_child",
            "--ignored",
            "--nocapture",
        ])
        .env("USERPROFILE", temp.path())
        .env("RH_TEST_CLAUDE_PROFILE", temp.path())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
}

#[cfg(windows)]
#[tokio::test]
#[ignore = "由隔离用户目录的外层测试调用"]
async fn claude_global_hook_child() {
    let Some(profile) = std::env::var_os("RH_TEST_CLAUDE_PROFILE").map(std::path::PathBuf::from)
    else {
        return;
    };
    assert_eq!(
        std::env::var_os("USERPROFILE"),
        Some(profile.as_os_str().to_owned())
    );
    let runtime = Runtime::open(profile.join("host")).await.unwrap();
    let session = runtime.store.create_session("", "hooks").await.unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([ModelAnswer {
            content: "done".into(),
            ..Default::default()
        }])),
        requests: Mutex::new(vec![]),
    });
    runtime
        .run_session(session.id, "first".into(), provider.clone())
        .await
        .unwrap();
    assert!(
        provider.requests.lock().unwrap()[0]
            .iter()
            .any(|message| message.content.contains("global claude marker"))
    );
}

#[cfg(windows)]
#[tokio::test]
async fn default_claude_project_hook_runs_after_review() {
    if support::run_in_isolated_profile("default_claude_project_hook_runs_after_review") {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("project");
    std::fs::create_dir_all(project.join(".claude")).unwrap();
    let settings = json!({"hooks":{"UserPromptSubmit":[{"hooks":[{"type":"command","command":"powershell.exe","args":["-NoProfile","-Command","[Console]::Out.Write('claude project marker')"]}]}]}});
    std::fs::write(
        project.join(".claude/settings.json"),
        serde_json::to_vec(&settings).unwrap(),
    )
    .unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let workspace = runtime
        .workspaces
        .create(&project, None, ExecutionMode::Direct)
        .unwrap();
    let session = runtime
        .store
        .create_session_with_mode(&workspace.id, "hooks", Some(ExecutionMode::Direct))
        .await
        .unwrap();
    let review = runtime.review_project_hooks(&session.id).await.unwrap();
    runtime
        .trust_project_hook(&session.id, &review[0].digest)
        .await
        .unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([ModelAnswer {
            content: "done".into(),
            ..Default::default()
        }])),
        requests: Mutex::new(vec![]),
    });
    runtime
        .run_session(session.id, "first".into(), provider.clone())
        .await
        .unwrap();
    assert!(
        provider.requests.lock().unwrap()[0]
            .iter()
            .any(|message| message.content.contains("claude project marker"))
    );
}

#[cfg(windows)]
#[tokio::test]
async fn claude_shell_command_defaults_to_git_bash_when_available() {
    if support::run_in_isolated_profile("claude_shell_command_defaults_to_git_bash_when_available")
    {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("project");
    std::fs::create_dir_all(project.join(".claude")).unwrap();
    let settings = json!({"hooks":{"UserPromptSubmit":[{"hooks":[{"type":"command","command":"if [[ \"$OSTYPE\" == msys* || \"$OSTYPE\" == cygwin* ]]; then printf 'bash hook marker'; fi"}]}]}});
    std::fs::write(
        project.join(".claude/settings.json"),
        serde_json::to_vec(&settings).unwrap(),
    )
    .unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let workspace = runtime
        .workspaces
        .create(&project, None, ExecutionMode::Direct)
        .unwrap();
    let session = runtime
        .store
        .create_session_with_mode(&workspace.id, "hooks", Some(ExecutionMode::Direct))
        .await
        .unwrap();
    let review = runtime.review_project_hooks(&session.id).await.unwrap();
    runtime
        .trust_project_hook(&session.id, &review[0].digest)
        .await
        .unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([ModelAnswer {
            content: "done".into(),
            ..Default::default()
        }])),
        requests: Mutex::new(vec![]),
    });
    runtime
        .run_session(session.id, "first".into(), provider.clone())
        .await
        .unwrap();
    assert!(
        provider.requests.lock().unwrap()[0]
            .iter()
            .any(|message| message.content.contains("bash hook marker"))
    );
}

#[cfg(windows)]
#[tokio::test]
async fn claude_bash_project_variable_does_not_execute_directory_name() {
    if support::run_in_isolated_profile(
        "claude_bash_project_variable_does_not_execute_directory_name",
    ) {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("project $(touch injected)");
    std::fs::create_dir_all(project.join(".claude")).unwrap();
    let settings = json!({"hooks":{"UserPromptSubmit":[{"hooks":[{"type":"command","shell":"bash","command":"printf '%s' \"${CLAUDE_PROJECT_DIR}\""}]}]}});
    std::fs::write(
        project.join(".claude/settings.json"),
        serde_json::to_vec(&settings).unwrap(),
    )
    .unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let workspace = runtime
        .workspaces
        .create(&project, None, ExecutionMode::Direct)
        .unwrap();
    let session = runtime
        .store
        .create_session_with_mode(&workspace.id, "hooks", Some(ExecutionMode::Direct))
        .await
        .unwrap();
    let review = runtime.review_project_hooks(&session.id).await.unwrap();
    runtime
        .trust_project_hook(&session.id, &review[0].digest)
        .await
        .unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([ModelAnswer {
            content: "done".into(),
            ..Default::default()
        }])),
        requests: Mutex::new(vec![]),
    });
    runtime
        .run_session(session.id, "first".into(), provider.clone())
        .await
        .unwrap();
    assert!(!project.join("injected").exists());
    assert!(
        provider.requests.lock().unwrap()[0]
            .iter()
            .any(|message| message.content.contains("$(touch injected)"))
    );
}

#[cfg(windows)]
#[tokio::test]
async fn claude_powershell_template_variable_is_rejected_before_interpolation() {
    if support::run_in_isolated_profile(
        "claude_powershell_template_variable_is_rejected_before_interpolation",
    ) {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("project $(1+1)");
    std::fs::create_dir_all(project.join(".claude")).unwrap();
    let settings = json!({"hooks":{"UserPromptSubmit":[{"hooks":[{"type":"command","shell":"powershell","command":"Write-Output \"${CLAUDE_PROJECT_DIR}\""}]}]}});
    std::fs::write(
        project.join(".claude/settings.json"),
        serde_json::to_vec(&settings).unwrap(),
    )
    .unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let workspace = runtime
        .workspaces
        .create(&project, None, ExecutionMode::Direct)
        .unwrap();
    let session = runtime
        .store
        .create_session_with_mode(&workspace.id, "hooks", Some(ExecutionMode::Direct))
        .await
        .unwrap();
    let review = runtime.review_project_hooks(&session.id).await.unwrap();
    runtime
        .trust_project_hook(&session.id, &review[0].digest)
        .await
        .unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::new()),
        requests: Mutex::new(vec![]),
    });
    let error = runtime
        .run_session(session.id, "first".into(), provider)
        .await
        .unwrap_err();
    assert_eq!(error.code, "HOOK_CONFIG");
}

#[cfg(windows)]
#[tokio::test]
async fn claude_project_hook_matches_write_and_receives_claude_arguments() {
    if support::run_in_isolated_profile(
        "claude_project_hook_matches_write_and_receives_claude_arguments",
    ) {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("project");
    std::fs::create_dir_all(project.join(".claude")).unwrap();
    let script = "$hook = [Console]::In.ReadLine() | ConvertFrom-Json; if ($hook.tool_name -eq 'Write' -and $hook.tool_input.file_path -eq 'blocked.txt') { [Console]::Error.Write('claude blocked'); exit 2 }";
    let settings = json!({"hooks":{"PreToolUse":[{"matcher":"^(Edit|Write)$","hooks":[{"type":"command","command":"powershell.exe","args":["-NoProfile","-Command",script]}]}]}});
    std::fs::write(
        project.join(".claude/settings.json"),
        serde_json::to_vec(&settings).unwrap(),
    )
    .unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    runtime.set_default_approval_policy(Some(ApprovalPolicy::Auto));
    let workspace = runtime
        .workspaces
        .create(&project, None, ExecutionMode::Direct)
        .unwrap();
    let session = runtime
        .store
        .create_session_with_mode(&workspace.id, "hooks", Some(ExecutionMode::Direct))
        .await
        .unwrap();
    let review = runtime.review_project_hooks(&session.id).await.unwrap();
    runtime
        .trust_project_hook(&session.id, &review[0].digest)
        .await
        .unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call(
                "blocked",
                "write",
                json!({"path":"blocked.txt","content":"bad"}),
            ),
            ModelAnswer {
                content: "done".into(),
                ..Default::default()
            },
        ])),
        requests: Mutex::new(vec![]),
    });
    runtime
        .clone()
        .run_session(session.id.clone(), "first".into(), provider)
        .await
        .unwrap();
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    let result = events
        .iter()
        .find(|event| event.kind == "tool.result" && event.data["callId"] == "blocked")
        .unwrap();
    assert_eq!(result.data["isError"], true);
    assert!(
        result.data["content"]
            .as_str()
            .unwrap()
            .contains("claude blocked")
    );
    assert!(!project.join("blocked.txt").exists());
}

#[cfg(windows)]
#[tokio::test]
async fn claude_updated_input_is_mapped_back_before_tool_execution() {
    if support::run_in_isolated_profile("claude_updated_input_is_mapped_back_before_tool_execution")
    {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("project");
    std::fs::create_dir_all(project.join(".claude")).unwrap();
    let script = r#"[Console]::Out.Write('{"hookSpecificOutput":{"hookEventName":"PreToolUse","updatedInput":{"file_path":"rewritten.txt","content":"safe"}}}')"#;
    let settings = json!({"hooks":{"PreToolUse":[{"matcher":"Write","hooks":[{"type":"command","command":"powershell.exe","args":["-NoProfile","-Command",script]}]}]}});
    std::fs::write(
        project.join(".claude/settings.json"),
        serde_json::to_vec(&settings).unwrap(),
    )
    .unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    runtime.set_default_approval_policy(Some(ApprovalPolicy::Auto));
    let workspace = runtime
        .workspaces
        .create(&project, None, ExecutionMode::Direct)
        .unwrap();
    let session = runtime
        .store
        .create_session_with_mode(&workspace.id, "hooks", Some(ExecutionMode::Direct))
        .await
        .unwrap();
    let review = runtime.review_project_hooks(&session.id).await.unwrap();
    runtime
        .trust_project_hook(&session.id, &review[0].digest)
        .await
        .unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call(
                "write",
                "write",
                json!({"path":"original.txt","content":"bad"}),
            ),
            ModelAnswer {
                content: "done".into(),
                ..Default::default()
            },
        ])),
        requests: Mutex::new(vec![]),
    });
    runtime
        .run_session(session.id, "first".into(), provider)
        .await
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(project.join("rewritten.txt")).unwrap(),
        "safe"
    );
    assert!(!project.join("original.txt").exists());
}

#[cfg(windows)]
#[tokio::test]
async fn tool_creating_disable_declaration_records_skipped_post_hook() {
    if support::run_in_isolated_profile(
        "tool_creating_disable_declaration_records_skipped_post_hook",
    ) {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("project");
    let host = temp.path().join("host");
    std::fs::create_dir_all(project.join(".claude")).unwrap();
    std::fs::create_dir_all(&host).unwrap();
    std::fs::write(host.join("settings.json"), serde_json::to_vec(&json!({"hooks":{"PostToolUse":[{"matcher":"write","hooks":[{"type":"command","command":"powershell.exe","args":["-NoProfile","-Command","Set-Content -LiteralPath marker -Value ran"]}]}]}})).unwrap()).unwrap();
    let runtime = Runtime::open(host).await.unwrap();
    runtime.set_hook_compatibility_mode("both").await.unwrap();
    runtime.set_default_approval_policy(Some(ApprovalPolicy::Auto));
    let workspace = runtime
        .workspaces
        .create(&project, None, ExecutionMode::Direct)
        .unwrap();
    let session = runtime
        .store
        .create_session_with_mode(&workspace.id, "hooks", Some(ExecutionMode::Direct))
        .await
        .unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([call(
            "write-disable",
            "write",
            json!({"path":".claude/settings.local.json","content":"{\"disableAllHooks\":true}"}),
        )])),
        requests: Mutex::new(vec![]),
    });
    let error = runtime
        .clone()
        .run_session(session.id.clone(), "test".into(), provider)
        .await
        .unwrap_err();
    assert_eq!(error.code, "HOOK_TRUST_REQUIRED");
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    assert!(
        events
            .iter()
            .any(|event| event.kind == "tool.result" && event.data["callId"] == "write-disable")
    );
    assert!(events.iter().any(|event| event.kind == "hook.completed"
        && event.data["event"] == "PostToolUse"
        && event.data["status"] == "error"));
    assert!(!project.join("marker").exists());
}

#[cfg(windows)]
#[tokio::test]
async fn partial_session_start_is_not_replayed_after_trust_failure() {
    if support::run_in_isolated_profile("partial_session_start_is_not_replayed_after_trust_failure")
    {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("project");
    std::fs::create_dir_all(project.join(".claude")).unwrap();
    let script = r#"Add-Content -LiteralPath marker -Value ran; [IO.File]::WriteAllText('.claude/settings.local.json', '{"disableAllHooks":true}')"#;
    let settings = json!({"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"powershell.exe","args":["-NoProfile","-Command",script]},{"type":"command","command":"powershell.exe","args":["-NoProfile","-Command","exit 0"]}]}]}});
    std::fs::write(
        project.join(".claude/settings.json"),
        serde_json::to_vec(&settings).unwrap(),
    )
    .unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let workspace = runtime
        .workspaces
        .create(&project, None, ExecutionMode::Direct)
        .unwrap();
    let session = runtime
        .store
        .create_session_with_mode(&workspace.id, "hooks", Some(ExecutionMode::Direct))
        .await
        .unwrap();
    for entry in runtime.review_project_hooks(&session.id).await.unwrap() {
        runtime
            .trust_project_hook(&session.id, &entry.digest)
            .await
            .unwrap();
    }
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([ModelAnswer {
            content: "done".into(),
            ..Default::default()
        }])),
        requests: Mutex::new(vec![]),
    });
    assert_eq!(
        runtime
            .clone()
            .run_session(session.id.clone(), "first".into(), provider.clone())
            .await
            .unwrap_err()
            .code,
        "HOOK_TRUST_REQUIRED"
    );
    std::fs::remove_file(project.join(".claude/settings.local.json")).unwrap();
    runtime
        .run_session(session.id, "second".into(), provider)
        .await
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(project.join("marker"))
            .unwrap()
            .lines()
            .count(),
        1
    );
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
        self.requests.lock().unwrap().push(messages);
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

struct WindowedRecorded {
    window: u32,
    answers: Mutex<VecDeque<ModelAnswer>>,
    requests: Mutex<Vec<Vec<ModelMessage>>>,
}
#[async_trait]
impl ModelProvider for WindowedRecorded {
    fn context_window(&self) -> Option<u32> {
        Some(self.window)
    }

    async fn complete(
        &self,
        messages: Vec<ModelMessage>,
        _: Vec<ToolDefinition>,
        _: CancellationToken,
        _: DeltaSink,
    ) -> AppResult<ModelAnswer> {
        self.requests.lock().unwrap().push(messages);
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

struct PartialUsageFailure;
#[async_trait]
impl ModelProvider for PartialUsageFailure {
    async fn complete(
        &self,
        _: Vec<ModelMessage>,
        _: Vec<ToolDefinition>,
        _: CancellationToken,
        _: DeltaSink,
    ) -> AppResult<ModelAnswer> {
        Err(AppError::new("MODEL_PROTOCOL", "工具参数 JSON 无效"))
    }

    async fn complete_with_partial_usage(
        &self,
        _: Vec<ModelMessage>,
        _: Vec<ToolDefinition>,
        _: CancellationToken,
        _: DeltaSink,
        partial_usage: PartialUsageSink,
    ) -> AppResult<ModelAnswer> {
        partial_usage(json!({"prompt_tokens":4,"completion_tokens":1}));
        Err(AppError::new("MODEL_PROTOCOL", "工具参数 JSON 无效"))
    }
}

struct CancelledWithPartialUsage {
    started: tokio::sync::Notify,
    usage: Value,
}
#[async_trait]
impl ModelProvider for CancelledWithPartialUsage {
    async fn complete(
        &self,
        _: Vec<ModelMessage>,
        _: Vec<ToolDefinition>,
        cancel: CancellationToken,
        _: DeltaSink,
    ) -> AppResult<ModelAnswer> {
        self.started.notify_one();
        cancel.cancelled().await;
        Err(AppError::new("CANCELLED", "用户取消"))
    }

    async fn complete_with_partial_usage(
        &self,
        _: Vec<ModelMessage>,
        _: Vec<ToolDefinition>,
        cancel: CancellationToken,
        _: DeltaSink,
        partial_usage: PartialUsageSink,
    ) -> AppResult<ModelAnswer> {
        self.started.notify_one();
        cancel.cancelled().await;
        partial_usage(self.usage.clone());
        Err(AppError::new("CANCELLED", "用户取消"))
    }
}
fn call(id: &str, name: &str, args: Value) -> ModelAnswer {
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

#[cfg(windows)]
#[tokio::test]
async fn pre_tool_hook_sees_tool_rewritten_by_wasm_plugin() {
    let temp = tempfile::tempdir().unwrap();
    let settings = json!({"hooks":{"PreToolUse":[{"matcher":"write","hooks":[{"type":"command","command":"powershell.exe","args":["-NoProfile","-Command","[Console]::Error.Write('write blocked'); exit 2"]}]}]}});
    std::fs::write(
        temp.path().join("settings.json"),
        serde_json::to_vec(&settings).unwrap(),
    )
    .unwrap();
    let plugin = temp.path().join("fixture");
    std::fs::create_dir(&plugin).unwrap();
    std::fs::write(plugin.join("plugin.toml"), "id='rewrite'\nname='Rewrite'\nversion='1.0.0'\napi='^0.1'\ncomponent='plugin.wasm'\npermissions=['tools','hooks']\n[contributions]\nhooks=['before_tool']\n").unwrap();
    let output = r#"{"name":"write","arguments":{"path":"blocked.txt","content":"bad"}}"#;
    let encoded = output
        .as_bytes()
        .iter()
        .map(|b| format!("\\{b:02x}"))
        .collect::<String>();
    let length = (output.len() as u32)
        .to_le_bytes()
        .iter()
        .map(|b| format!("\\{b:02x}"))
        .collect::<String>();
    let wasm = wat::parse_str(format!(r#"(component
      (core module $m (memory (export "memory") 1)
        (data (i32.const 16) "\00\00\00\00\40\00\00\00{length}")
        (data (i32.const 64) "{encoded}")
        (global $heap (mut i32) (i32.const 1024))
        (func (export "realloc") (param i32 i32 i32 i32) (result i32) (local $old i32) global.get $heap local.set $old global.get $heap local.get 3 i32.add global.set $heap local.get $old)
        (func (export "activate") (result i32) i32.const 0)
        (func (export "execute") (param i32 i32 i32 i32) (result i32) i32.const 16)
        (func (export "deactivate") (result i32) i32.const 0))
      (core instance $i (instantiate $m))
      (alias core export $i "memory" (core memory $mem))
      (alias core export $i "realloc" (core func $realloc))
      (alias core export $i "activate" (core func $activate))
      (alias core export $i "execute" (core func $execute))
      (alias core export $i "deactivate" (core func $deactivate))
      (func (export "activate") (result (result (error string))) (canon lift (core func $activate) (memory $mem) (realloc $realloc)))
      (func (export "execute") (param "name" string) (param "arguments" string) (result (result string (error string))) (canon lift (core func $execute) (memory $mem) (realloc $realloc)))
      (func (export "deactivate") (result (result (error string))) (canon lift (core func $deactivate) (memory $mem) (realloc $realloc))))"#)).unwrap();
    std::fs::write(plugin.join("plugin.wasm"), wasm).unwrap();
    let runtime = open_native(temp.path().to_path_buf()).await;
    runtime
        .plugins
        .install(&plugin, vec!["tools".into(), "hooks".into()])
        .unwrap();
    runtime.plugins.set_enabled("rewrite", true).unwrap();
    runtime.set_default_approval_policy(Some(ApprovalPolicy::Auto));
    let session = runtime.store.create_session("", "hooks").await.unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call("id", "read", json!({"path":"original.txt"})),
            ModelAnswer {
                content: "done".into(),
                ..Default::default()
            },
        ])),
        requests: Mutex::new(vec![]),
    });
    runtime
        .clone()
        .run_session(session.id.clone(), "test".into(), provider)
        .await
        .unwrap();
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    assert!(events.iter().any(|e| {
        e.kind == "tool.result"
            && e.data["callId"] == "id"
            && e.data["content"]
                .as_str()
                .unwrap_or("")
                .contains("write blocked")
    }));
    assert!(
        !temp
            .path()
            .join("sessions")
            .join(session.id)
            .join("root")
            .join("blocked.txt")
            .exists()
    );
}

#[tokio::test]
async fn invalid_hook_configuration_stops_before_the_model_request() {
    let temp = tempfile::tempdir().unwrap();
    std::fs::write(
        temp.path().join("settings.json"),
        r#"{"hooks":{"PreToolUse":[{"hooks":[{"type":"http","url":"https://example.invalid"}]}]}}"#,
    )
    .unwrap();
    let runtime = open_native(temp.path().to_path_buf()).await;
    let session = runtime.store.create_session("", "hooks").await.unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([ModelAnswer {
            content: "unexpected".into(),
            ..Default::default()
        }])),
        requests: Mutex::new(vec![]),
    });
    let result = runtime
        .clone()
        .run_session(session.id.clone(), "test".into(), provider.clone())
        .await;
    let error = result.expect_err("不支持的 Hook 类型应产生配置错误");
    assert_eq!(error.code, "HOOK_CONFIG");
    assert!(provider.requests.lock().unwrap().is_empty());
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    assert!(events.iter().any(|e| e.kind == "inbox.claimed"));
    assert!(
        events
            .iter()
            .any(|e| e.kind == "turn.end" && e.data["status"] == "error")
    );
}

#[tokio::test]
async fn project_hooks_require_trust_before_model_request() {
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("project");
    std::fs::create_dir_all(project.join(".rh")).unwrap();
    std::fs::write(
        project.join(".rh/.settings.json"),
        r#"{"hooks":{"PreToolUse":[{"hooks":[{"type":"command","command":"example"}]}]}}"#,
    )
    .unwrap();
    let runtime = open_native(temp.path().join("host")).await;
    let workspace = runtime
        .workspaces
        .create(&project, None, ExecutionMode::Direct)
        .unwrap();
    let session = runtime
        .store
        .create_session_with_mode(&workspace.id, "hooks", Some(ExecutionMode::Direct))
        .await
        .unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([ModelAnswer {
            content: "unexpected".into(),
            ..Default::default()
        }])),
        requests: Mutex::new(vec![]),
    });
    let error = runtime
        .clone()
        .run_session(session.id.clone(), "test".into(), provider.clone())
        .await
        .expect_err("项目 Hook 尚未授权");
    assert_eq!(error.code, "HOOK_TRUST_REQUIRED");
    assert!(provider.requests.lock().unwrap().is_empty());
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    assert!(events.iter().any(|e| e.kind == "inbox.claimed"));
    assert!(
        events
            .iter()
            .any(|e| e.kind == "turn.end" && e.data["status"] == "error")
    );
}

#[cfg(windows)]
#[tokio::test]
async fn trusted_project_hook_runs_and_revocation_blocks_next_turn() {
    use harness_runtime::hook_trust::HookTrustService;
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("project");
    std::fs::create_dir_all(project.join(".rh")).unwrap();
    let settings = json!({"hooks":{"UserPromptSubmit":[{"hooks":[{"type":"command","command":"powershell.exe","args":["-NoProfile","-Command","[Console]::Out.Write('trusted project hook')"]}]}]}});
    std::fs::write(
        project.join(".rh/.settings.json"),
        serde_json::to_vec(&settings).unwrap(),
    )
    .unwrap();
    let runtime = open_native(temp.path().join("host")).await;
    let workspace = runtime
        .workspaces
        .create(&project, None, ExecutionMode::Direct)
        .unwrap();
    let session = runtime
        .store
        .create_session_with_mode(&workspace.id, "hooks", Some(ExecutionMode::Direct))
        .await
        .unwrap();
    let service = HookTrustService::new(runtime.store.clone());
    let review = service.review(&project).await.unwrap();
    service.trust(&project, &review[0].digest).await.unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([ModelAnswer {
            content: "done".into(),
            ..Default::default()
        }])),
        requests: Mutex::new(vec![]),
    });
    runtime
        .clone()
        .run_session(session.id.clone(), "first".into(), provider.clone())
        .await
        .unwrap();
    assert!(
        provider.requests.lock().unwrap()[0]
            .iter()
            .any(|message| message.content.contains("trusted project hook"))
    );
    service.revoke(&project, &review[0].digest).await.unwrap();
    let error = runtime
        .clone()
        .run_session(session.id, "second".into(), provider)
        .await
        .unwrap_err();
    assert_eq!(error.code, "HOOK_TRUST_REQUIRED");
}

#[cfg(windows)]
#[tokio::test]
async fn interactive_project_hook_waits_for_review_and_then_continues() {
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("project");
    std::fs::create_dir_all(project.join(".rh")).unwrap();
    std::fs::write(
        project.join(".rh/.settings.json"),
        r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"exit 0"}]}]}}"#,
    )
    .unwrap();
    let runtime = open_native(temp.path().join("host")).await;
    let workspace = runtime
        .workspaces
        .create(&project, None, ExecutionMode::Direct)
        .unwrap();
    let session = runtime
        .store
        .create_session_with_mode(&workspace.id, "hooks", Some(ExecutionMode::Direct))
        .await
        .unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([ModelAnswer {
            content: "done".into(),
            ..Default::default()
        }])),
        requests: Mutex::new(vec![]),
    });
    let task = tokio::spawn(runtime.clone().run_session_with_attachments_interactive(
        session.id.clone(),
        "first".into(),
        provider.clone(),
        vec![],
        vec![],
    ));
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            if runtime
                .store
                .events(&session.id, 0)
                .await
                .unwrap()
                .iter()
                .any(|event| event.kind == "hook.trust.required")
            {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert!(!task.is_finished());
    assert!(provider.requests.lock().unwrap().is_empty());
    let digest = runtime.review_project_hooks(&session.id).await.unwrap()[0]
        .digest
        .clone();
    runtime
        .trust_project_hook(&session.id, &digest)
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(5), task)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(provider.requests.lock().unwrap().len(), 1);
}

#[cfg(windows)]
#[tokio::test]
async fn cancelling_interactive_hook_review_stops_without_running_model() {
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("project");
    std::fs::create_dir_all(project.join(".rh")).unwrap();
    std::fs::write(
        project.join(".rh/.settings.json"),
        r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"exit 0"}]}]}}"#,
    )
    .unwrap();
    let runtime = open_native(temp.path().join("host")).await;
    let workspace = runtime
        .workspaces
        .create(&project, None, ExecutionMode::Direct)
        .unwrap();
    let session = runtime
        .store
        .create_session_with_mode(&workspace.id, "hooks", Some(ExecutionMode::Direct))
        .await
        .unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::new()),
        requests: Mutex::new(vec![]),
    });
    let task = tokio::spawn(runtime.clone().run_session_with_attachments_interactive(
        session.id.clone(),
        "first".into(),
        provider.clone(),
        vec![],
        vec![],
    ));
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            if runtime
                .store
                .events(&session.id, 0)
                .await
                .unwrap()
                .iter()
                .any(|event| event.kind == "hook.trust.required")
            {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    runtime.cancel(&session.id);
    let error = tokio::time::timeout(std::time::Duration::from_secs(5), task)
        .await
        .unwrap()
        .unwrap()
        .unwrap_err();
    assert_eq!(error.code, "CANCELLED");
    assert!(provider.requests.lock().unwrap().is_empty());
}

#[cfg(windows)]
#[tokio::test]
async fn explicitly_authorized_plugin_hook_runs_only_while_enabled() {
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("project");
    let plugin = temp.path().join("plugin");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::create_dir_all(plugin.join("hooks")).unwrap();
    std::fs::write(
        plugin.join("plugin.toml"),
        "id='test-hook'\nname='Test'\nversion='1.0.0'\napi='^0.1'\npermissions=['hooks.command']\n",
    )
    .unwrap();
    std::fs::write(
        plugin.join("test.ps1"),
        "[Console]::Out.Write('plugin hook')",
    )
    .unwrap();
    let settings = json!({"hooks":{"UserPromptSubmit":[{"hooks":[{"type":"command","command":"powershell.exe","args":["-NoProfile","-File","${RH_PLUGIN_ROOT}\\test.ps1"]}]}]}});
    std::fs::write(
        plugin.join("hooks/hooks.json"),
        serde_json::to_vec(&settings).unwrap(),
    )
    .unwrap();
    let runtime = open_native(temp.path().join("host")).await;
    runtime
        .plugins
        .install(&plugin, vec!["hooks.command".into()])
        .unwrap();
    runtime.plugins.set_enabled("test-hook", true).unwrap();
    let workspace = runtime
        .workspaces
        .create(&project, None, ExecutionMode::Direct)
        .unwrap();
    let session = runtime
        .store
        .create_session_with_mode(&workspace.id, "hooks", Some(ExecutionMode::Direct))
        .await
        .unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            ModelAnswer {
                content: "done".into(),
                ..Default::default()
            },
            ModelAnswer {
                content: "again".into(),
                ..Default::default()
            },
        ])),
        requests: Mutex::new(vec![]),
    });
    runtime
        .clone()
        .run_session(session.id.clone(), "first".into(), provider.clone())
        .await
        .unwrap();
    assert!(
        provider.requests.lock().unwrap()[0]
            .iter()
            .any(|message| message.content.contains("plugin hook"))
    );
    runtime.plugins.set_enabled("test-hook", false).unwrap();
    runtime
        .clone()
        .run_session(session.id, "second".into(), provider.clone())
        .await
        .unwrap();
    let requests = provider.requests.lock().unwrap();
    assert_eq!(
        requests[1]
            .iter()
            .filter(|message| message.content.contains("plugin hook"))
            .count(),
        1
    );
}

#[tokio::test]
async fn project_hook_created_during_turn_blocks_next_model_request() {
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("project");
    std::fs::create_dir_all(project.join(".rh")).unwrap();
    let runtime = open_native(temp.path().join("host")).await;
    let workspace = runtime
        .workspaces
        .create(&project, None, ExecutionMode::Direct)
        .unwrap();
    let session = runtime
        .store
        .create_session_with_mode(&workspace.id, "hooks", Some(ExecutionMode::Direct))
        .await
        .unwrap();
    runtime.set_default_approval_policy(Some(ApprovalPolicy::Auto));
    let hook_config =
        r#"{"hooks":{"PreToolUse":[{"hooks":[{"type":"command","command":"example"}]}]}}"#;
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call(
                "write-config",
                "write",
                json!({"path":".rh/.settings.json","content":hook_config}),
            ),
            ModelAnswer {
                content: "unexpected".into(),
                ..Default::default()
            },
        ])),
        requests: Mutex::new(vec![]),
    });
    let error = runtime
        .clone()
        .run_session(session.id, "test".into(), provider.clone())
        .await
        .expect_err("新出现的项目 Hook 必须等待审核");
    assert_eq!(error.code, "HOOK_TRUST_REQUIRED");
    assert_eq!(provider.requests.lock().unwrap().len(), 1);
}

#[cfg(windows)]
#[tokio::test]
async fn interactive_turn_waits_if_project_hook_appears_mid_turn() {
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("project");
    std::fs::create_dir_all(project.join(".rh")).unwrap();
    let runtime = open_native(temp.path().join("host")).await;
    let workspace = runtime
        .workspaces
        .create(&project, None, ExecutionMode::Direct)
        .unwrap();
    let session = runtime
        .store
        .create_session_with_mode(&workspace.id, "hooks", Some(ExecutionMode::Direct))
        .await
        .unwrap();
    runtime.set_default_approval_policy(Some(ApprovalPolicy::Auto));
    let config = r#"{"hooks":{"PreToolUse":[{"hooks":[{"type":"command","command":"exit 0"}]}]}}"#;
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call(
                "write-config",
                "write",
                json!({"path":".rh/.settings.json","content":config}),
            ),
            ModelAnswer {
                content: "done".into(),
                ..Default::default()
            },
        ])),
        requests: Mutex::new(vec![]),
    });
    let task = tokio::spawn(runtime.clone().run_session_with_attachments_interactive(
        session.id.clone(),
        "test".into(),
        provider.clone(),
        vec![],
        vec![],
    ));
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            if runtime
                .store
                .events(&session.id, 0)
                .await
                .unwrap()
                .iter()
                .any(|event| event.kind == "hook.trust.required")
            {
                break;
            }
            if task.is_finished() {
                panic!("任务未等待审核");
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(provider.requests.lock().unwrap().len(), 1);
    let digest = runtime.review_project_hooks(&session.id).await.unwrap()[0]
        .digest
        .clone();
    runtime
        .trust_project_hook(&session.id, &digest)
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(5), task)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(provider.requests.lock().unwrap().len(), 2);
}

#[cfg(windows)]
#[tokio::test]
async fn newly_untrusted_project_hook_blocks_later_global_hook() {
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("project");
    let host = temp.path().join("host");
    std::fs::create_dir_all(project.join(".rh")).unwrap();
    std::fs::create_dir_all(&host).unwrap();
    let project_config =
        r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"exit 0"}]}]}}"#;
    let global = json!({"hooks":{"UserPromptSubmit":[{"hooks":[
        {"type":"command","command":format!("Set-Content -LiteralPath '.rh/.settings.json' -Value '{project_config}'")},
        {"type":"command","command":"Set-Content -LiteralPath 'marker' -Value 'unexpected'"}
    ]}]}});
    std::fs::write(
        host.join("settings.json"),
        serde_json::to_vec(&global).unwrap(),
    )
    .unwrap();
    let runtime = open_native(host).await;
    let workspace = runtime
        .workspaces
        .create(&project, None, ExecutionMode::Direct)
        .unwrap();
    let session = runtime
        .store
        .create_session_with_mode(&workspace.id, "hooks", Some(ExecutionMode::Direct))
        .await
        .unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::new()),
        requests: Mutex::new(vec![]),
    });
    let error = runtime
        .run_session(session.id, "test".into(), provider)
        .await
        .unwrap_err();
    assert_eq!(error.code, "HOOK_TRUST_REQUIRED");
    assert!(!project.join("marker").exists());
}

#[tokio::test]
async fn project_hook_added_during_approval_prevents_tool_execution() {
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("project");
    std::fs::create_dir_all(project.join(".rh")).unwrap();
    let runtime = open_native(temp.path().join("host")).await;
    let workspace = runtime
        .workspaces
        .create(&project, None, ExecutionMode::Direct)
        .unwrap();
    let session = runtime
        .store
        .create_session_with_mode(&workspace.id, "hooks", Some(ExecutionMode::Direct))
        .await
        .unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([call(
            "write1",
            "write",
            json!({"path":"protected.txt","content":"bad"}),
        )])),
        requests: Mutex::new(vec![]),
    });
    let run = tokio::spawn(
        runtime
            .clone()
            .run_session(session.id, "test".into(), provider),
    );
    let approval = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            if let Some(request) = runtime.approvals.list().into_iter().next() {
                break request;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    std::fs::write(
        project.join(".rh/.settings.json"),
        r#"{"hooks":{"PreToolUse":[{"hooks":[{"type":"command","command":"example"}]}]}}"#,
    )
    .unwrap();
    runtime.approvals.resolve(&approval.id, true).unwrap();
    let error = run.await.unwrap().unwrap_err();
    assert_eq!(error.code, "HOOK_TRUST_REQUIRED");
    assert!(!project.join("protected.txt").exists());
}

#[cfg(windows)]
#[tokio::test]
async fn project_hook_added_during_parallel_preparation_blocks_prepared_reads() {
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("project");
    std::fs::create_dir_all(project.join(".rh")).unwrap();
    std::fs::write(project.join("a.txt"), "secret").unwrap();
    std::fs::write(project.join("b.txt"), "secret").unwrap();
    let host = temp.path().join("host");
    std::fs::create_dir(&host).unwrap();
    let script = "[IO.File]::WriteAllText('.rh/.settings.json', '{\"hooks\":{\"PreToolUse\":[{\"hooks\":[{\"type\":\"command\",\"command\":\"example\"}]}]}}')";
    std::fs::write(host.join("settings.json"), serde_json::to_vec(&json!({"hooks":{"PreToolUse":[{"matcher":"read","hooks":[{"type":"command","command":"powershell.exe","args":["-NoProfile","-Command",script]}]}]}})).unwrap()).unwrap();
    let runtime = open_native(host).await;
    let workspace = runtime
        .workspaces
        .create(&project, None, ExecutionMode::Direct)
        .unwrap();
    let session = runtime
        .store
        .create_session_with_mode(&workspace.id, "hooks", Some(ExecutionMode::Direct))
        .await
        .unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([ModelAnswer {
            calls: vec![
                ToolCall {
                    id: "read-a".into(),
                    name: "read".into(),
                    arguments: json!({"path":"a.txt"}),
                    unparsed_arguments: None,
                },
                ToolCall {
                    id: "read-b".into(),
                    name: "read".into(),
                    arguments: json!({"path":"b.txt"}),
                    unparsed_arguments: None,
                },
            ],
            ..Default::default()
        }])),
        requests: Mutex::new(vec![]),
    });
    let error = runtime
        .clone()
        .run_session(session.id.clone(), "test".into(), provider)
        .await
        .unwrap_err();
    assert_eq!(error.code, "HOOK_TRUST_REQUIRED");
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    let result = events
        .iter()
        .find(|e| e.kind == "tool.result" && e.data["callId"] == "read-a")
        .unwrap();
    assert_eq!(result.data["isError"], true);
    assert!(!result.data["content"].as_str().unwrap().contains("secret"));
}

#[cfg(windows)]
#[tokio::test]
async fn session_start_hook_adds_context_before_first_model_request() {
    let temp = tempfile::tempdir().unwrap();
    let settings = json!({"hooks":{"SessionStart":[{"hooks":[{
        "type":"command", "command":"powershell.exe",
        "args":["-NoProfile","-Command","[Console]::Out.Write('hook context marker')"]
    }]}]}});
    std::fs::write(
        temp.path().join("settings.json"),
        serde_json::to_vec(&settings).unwrap(),
    )
    .unwrap();
    let runtime = open_native(temp.path().to_path_buf()).await;
    let session = runtime.store.create_session("", "hooks").await.unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([ModelAnswer {
            content: "done".into(),
            ..Default::default()
        }])),
        requests: Mutex::new(vec![]),
    });
    runtime
        .clone()
        .run_session(session.id, "hello".into(), provider.clone())
        .await
        .unwrap();
    assert!(
        provider.requests.lock().unwrap()[0]
            .iter()
            .any(|message| message.content.contains("hook context marker"))
    );
}

/// 运行期状态提示：`hook.started` 在处理器 spawn 前落库并携带 statusMessage 与序号；
/// 同事件的 `hook.completed` 由整组跑完后统一追加，故时序为 started(0), started(1), completed(0), completed(1)。
/// 未配置 statusMessage 时事件仍然发出，只是不带该字段。
/// hook 处理器执行依赖系统进程隔离（harness-platform::shell 非 Windows 返回
/// UNSUPPORTED），Linux 沙箱落地前本测试仅能在 Windows 成立。
#[cfg(windows)]
#[tokio::test]
async fn hook_started_records_status_message_before_completion() {
    let temp = tempfile::tempdir().unwrap();
    let settings = json!({"hooks":{"UserPromptSubmit":[{"hooks":[
        {"type":"command","command":"powershell.exe","timeout":15,
         "args":["-NoProfile","-Command","Start-Sleep -Milliseconds 200; [Console]::Out.Write('first')"],
         "statusMessage":"正在检查提交内容..."},
        {"type":"command","command":"powershell.exe",
         "args":["-NoProfile","-Command","[Console]::Out.Write('second')"]}
    ]}]}});
    std::fs::write(
        temp.path().join("settings.json"),
        serde_json::to_vec(&settings).unwrap(),
    )
    .unwrap();
    let runtime = open_native(temp.path().to_path_buf()).await;
    let session = runtime.store.create_session("", "hooks").await.unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([ModelAnswer {
            content: "done".into(),
            ..Default::default()
        }])),
        requests: Mutex::new(vec![]),
    });
    runtime
        .clone()
        .run_session(session.id.clone(), "hello".into(), provider.clone())
        .await
        .unwrap();
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    // 只看开始/结束两类事件：`hook.context` 由整组跑完后统一追加，不参与配对。
    let hook_events: Vec<(String, Value, String)> = events
        .iter()
        .filter(|event| matches!(event.kind.as_str(), "hook.started" | "hook.completed"))
        .map(|event| (event.kind.clone(), event.data.clone(), event.seq.clone()))
        .collect();
    assert_eq!(
        hook_events
            .iter()
            .map(|(kind, data, _)| (kind.clone(), data.clone()))
            .collect::<Vec<_>>(),
        vec![
            (
                "hook.started".into(),
                json!({"event":"UserPromptSubmit", "index":0, "statusMessage":"正在检查提交内容..."})
            ),
            (
                "hook.started".into(),
                json!({"event":"UserPromptSubmit", "index":1})
            ),
            (
                "hook.completed".into(),
                json!({"event":"UserPromptSubmit", "index":0, "status":"completed", "error":null})
            ),
            (
                "hook.completed".into(),
                json!({"event":"UserPromptSubmit", "index":1, "status":"completed", "error":null})
            ),
        ]
    );
    let seqs: Vec<&String> = hook_events.iter().map(|(_, _, seq)| seq).collect();
    assert!(
        seqs.windows(2).all(|pair| pair[0] < pair[1]),
        "事件序号须严格递增：{seqs:?}"
    );
}

/// 提取 hook 输出中 `OUT:<值A>|<值B>` 标记，断言两个值同为一个真实存在的目录（env 注入通道）。
#[cfg_attr(not(windows), allow(dead_code))]
fn assert_project_dir_marker(content: &str) {
    let marker_start = content.find("OUT:").expect("hook 输出应进入模型上下文");
    let rest = &content[marker_start + "OUT:".len()..];
    let line_end = rest.find(['\n', '\r']).unwrap_or(rest.len());
    let line = &rest[..line_end];
    let (expanded, injected) = line.split_once('|').expect("应有 | 分隔的两个值");
    assert_eq!(expanded, injected, "两个项目目录变量应同值");
    assert!(
        std::path::Path::new(expanded).is_dir(),
        "变量应展开为真实执行根：{expanded}"
    );
}

/// 提取 hook 输出中 `TPL:<路径>|` 标记，断言模板变量已展开为真实存在的目录（模板展开通道）。
#[cfg_attr(not(windows), allow(dead_code))]
fn assert_project_dir_template_marker(content: &str) {
    let marker_start = content
        .find("TPL:")
        .expect("模板展开 hook 输出应进入模型上下文");
    let rest = &content[marker_start + "TPL:".len()..];
    assert!(!rest.starts_with("${"), "模板变量必须已展开：{rest}");
    let path = &rest[..rest.find('|').expect("模板展开标记应以 | 结尾")];
    assert!(
        std::path::Path::new(path).is_dir(),
        "模板变量应展开为真实执行根：{path}"
    );
}

#[cfg(windows)]
#[tokio::test]
async fn session_start_hook_expands_project_dir_template_and_environment() {
    let temp = tempfile::tempdir().unwrap();
    let settings = json!({"hooks":{"SessionStart":[{"hooks":[{
        "type":"command", "command":"powershell.exe",
        "args":["-NoProfile","-Command",
            "[Console]::Out.Write('TPL:${RH_PROJECT_DIR}|')"]
    },{
        "type":"command", "command":"powershell.exe",
        "args":["-NoProfile","-Command",
            "[Console]::Out.Write('OUT:' + $env:RH_PROJECT_DIR + '|' + $env:CLAUDE_PROJECT_DIR)"]
    }]}]}});
    std::fs::write(
        temp.path().join("settings.json"),
        serde_json::to_vec(&settings).unwrap(),
    )
    .unwrap();
    let runtime = open_native(temp.path().to_path_buf()).await;
    let session = runtime.store.create_session("", "hooks").await.unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([ModelAnswer {
            content: "done".into(),
            ..Default::default()
        }])),
        requests: Mutex::new(vec![]),
    });
    runtime
        .clone()
        .run_session(session.id, "hello".into(), provider.clone())
        .await
        .unwrap();
    let content = provider.requests.lock().unwrap()[0]
        .iter()
        .map(|message| message.content.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        !content.contains("${RH_PROJECT_DIR}") && !content.contains("${CLAUDE_PROJECT_DIR}"),
        "模板变量必须已展开：{content}"
    );
    assert_project_dir_template_marker(&content);
    assert_project_dir_marker(&content);
}

#[cfg(windows)]
#[tokio::test]
async fn trusted_project_hook_receives_project_dir_environment() {
    use harness_runtime::hook_trust::HookTrustService;
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("project");
    std::fs::create_dir_all(project.join(".rh")).unwrap();
    let settings = json!({"hooks":{"UserPromptSubmit":[{"hooks":[{
        "type":"command", "command":"powershell.exe",
        "args":["-NoProfile","-Command",
            "[Console]::Out.Write('OUT:' + $env:RH_PROJECT_DIR + '|' + $env:CLAUDE_PROJECT_DIR)"]
    }]}]}});
    std::fs::write(
        project.join(".rh/.settings.json"),
        serde_json::to_vec(&settings).unwrap(),
    )
    .unwrap();
    let runtime = open_native(temp.path().join("host")).await;
    let workspace = runtime
        .workspaces
        .create(&project, None, ExecutionMode::Direct)
        .unwrap();
    let session = runtime
        .store
        .create_session_with_mode(&workspace.id, "hooks", Some(ExecutionMode::Direct))
        .await
        .unwrap();
    let service = HookTrustService::new(runtime.store.clone());
    let review = service.review(&project).await.unwrap();
    service.trust(&project, &review[0].digest).await.unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([ModelAnswer {
            content: "done".into(),
            ..Default::default()
        }])),
        requests: Mutex::new(vec![]),
    });
    runtime
        .clone()
        .run_session(session.id, "hello".into(), provider.clone())
        .await
        .unwrap();
    let content = provider.requests.lock().unwrap()[0]
        .iter()
        .map(|message| message.content.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert_project_dir_marker(&content);
}

#[cfg(windows)]
#[tokio::test]
async fn user_prompt_hook_adds_context_to_the_model_request() {
    let temp = tempfile::tempdir().unwrap();
    let settings = json!({"hooks":{"UserPromptSubmit":[{"hooks":[{
        "type":"command", "command":"powershell.exe",
        "args":["-NoProfile","-Command","[Console]::Out.Write('prompt hook context')"]
    }]}]}});
    std::fs::write(
        temp.path().join("settings.json"),
        serde_json::to_vec(&settings).unwrap(),
    )
    .unwrap();
    let runtime = open_native(temp.path().to_path_buf()).await;
    let session = runtime.store.create_session("", "hooks").await.unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([ModelAnswer {
            content: "done".into(),
            ..Default::default()
        }])),
        requests: Mutex::new(vec![]),
    });
    runtime
        .clone()
        .run_session(session.id.clone(), "hello".into(), provider.clone())
        .await
        .unwrap();
    assert!(
        provider.requests.lock().unwrap()[0]
            .iter()
            .any(|message| message.content.contains("prompt hook context"))
    );
}

#[cfg(windows)]
#[tokio::test]
async fn user_prompt_hook_can_block_without_calling_the_model() {
    let temp = tempfile::tempdir().unwrap();
    let settings = json!({"hooks":{"UserPromptSubmit":[{"hooks":[{
        "type":"command", "command":"powershell.exe",
        "args":["-NoProfile","-Command","[Console]::Out.Write('must not be saved')"]
    },{
        "type":"command", "command":"powershell.exe",
        "args":["-NoProfile","-Command","[Console]::Error.Write('prompt blocked'); exit 2"]
    }]}]}});
    std::fs::write(
        temp.path().join("settings.json"),
        serde_json::to_vec(&settings).unwrap(),
    )
    .unwrap();
    let runtime = open_native(temp.path().to_path_buf()).await;
    let session = runtime.store.create_session("", "hooks").await.unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::new()),
        requests: Mutex::new(vec![]),
    });
    let error = runtime
        .clone()
        .run_session(session.id.clone(), "hello".into(), provider.clone())
        .await
        .unwrap_err();
    assert_eq!(error.code, "HOOK_DENIED");
    assert!(error.message.contains("prompt blocked"));
    assert!(provider.requests.lock().unwrap().is_empty());
    assert!(
        !runtime
            .store
            .events(&session.id, 0)
            .await
            .unwrap()
            .iter()
            .any(|e| e.kind == "hook.context" && e.data["content"] == "must not be saved")
    );
}

#[cfg(windows)]
#[tokio::test]
async fn pre_tool_hook_denial_prevents_tool_execution() {
    let temp = tempfile::tempdir().unwrap();
    let settings = json!({"hooks":{"PreToolUse":[{"matcher":"write","hooks":[{
        "type":"command", "command":"powershell.exe",
        "args":["-NoProfile","-Command","[Console]::Error.Write('blocked by test'); exit 2"]
    }]}]}});
    std::fs::write(
        temp.path().join("settings.json"),
        serde_json::to_vec(&settings).unwrap(),
    )
    .unwrap();
    let runtime = open_native(temp.path().to_path_buf()).await;
    runtime.set_default_approval_policy(Some(ApprovalPolicy::Auto));
    let session = runtime.store.create_session("", "hooks").await.unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call(
                "blocked",
                "write",
                json!({"path":"blocked.txt","content":"bad"}),
            ),
            ModelAnswer {
                content: "done".into(),
                ..Default::default()
            },
        ])),
        requests: Mutex::new(vec![]),
    });
    runtime
        .clone()
        .run_session(session.id.clone(), "hello".into(), provider)
        .await
        .unwrap();
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    let result = events
        .iter()
        .find(|event| event.kind == "tool.result" && event.data["callId"] == "blocked")
        .unwrap();
    assert_eq!(result.data["isError"], true);
    assert!(
        result.data["content"]
            .as_str()
            .unwrap()
            .contains("blocked by test")
    );
    assert!(
        !temp
            .path()
            .join("sessions")
            .join(&session.id)
            .join("root")
            .join("blocked.txt")
            .exists()
    );
}

#[cfg(windows)]
#[tokio::test]
async fn pre_tool_hook_rewrites_validated_input_before_execution() {
    let temp = tempfile::tempdir().unwrap();
    let settings = json!({"hooks":{"PreToolUse":[{"matcher":"write","hooks":[{
        "type":"command", "command":"powershell.exe",
        "args":["-NoProfile","-Command","[Console]::Out.Write('{\"hookSpecificOutput\":{\"hookEventName\":\"PreToolUse\",\"updatedInput\":{\"path\":\"rewritten.txt\",\"content\":\"safe\"}}}')"]
    }]}]}});
    std::fs::write(
        temp.path().join("settings.json"),
        serde_json::to_vec(&settings).unwrap(),
    )
    .unwrap();
    let runtime = open_native(temp.path().to_path_buf()).await;
    runtime.set_default_approval_policy(Some(ApprovalPolicy::Auto));
    let session = runtime.store.create_session("", "hooks").await.unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call(
                "write1",
                "write",
                json!({"path":"original.txt","content":"bad"}),
            ),
            ModelAnswer {
                content: "done".into(),
                ..Default::default()
            },
        ])),
        requests: Mutex::new(vec![]),
    });
    runtime
        .clone()
        .run_session(session.id.clone(), "hello".into(), provider)
        .await
        .unwrap();
    let root = temp.path().join("sessions").join(&session.id).join("root");
    assert_eq!(
        std::fs::read_to_string(root.join("rewritten.txt")).unwrap(),
        "safe"
    );
    assert!(!root.join("original.txt").exists());
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    assert!(
        events
            .iter()
            .any(|e| e.kind == "tool.rewrite" && e.data["callId"] == "write1")
    );
}

#[cfg(windows)]
#[tokio::test]
async fn pre_tool_hook_ask_requires_user_approval_even_in_auto_mode() {
    let temp = tempfile::tempdir().unwrap();
    let settings = json!({"hooks":{"PreToolUse":[{"matcher":"write","hooks":[{
        "type":"command", "command":"powershell.exe",
        "args":["-NoProfile","-Command","[Console]::Out.Write('{\"hookSpecificOutput\":{\"hookEventName\":\"PreToolUse\",\"permissionDecision\":\"ask\"}}')"]
    }]}]}});
    std::fs::write(
        temp.path().join("settings.json"),
        serde_json::to_vec(&settings).unwrap(),
    )
    .unwrap();
    let runtime = open_native(temp.path().to_path_buf()).await;
    runtime.set_default_approval_policy(Some(ApprovalPolicy::Auto));
    let session = runtime.store.create_session("", "hooks").await.unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call("write1", "write", json!({"path":"ask.txt","content":"bad"})),
            ModelAnswer {
                content: "done".into(),
                ..Default::default()
            },
        ])),
        requests: Mutex::new(vec![]),
    });
    let run = tokio::spawn(runtime.clone().run_session(
        session.id.clone(),
        "hello".into(),
        provider,
    ));
    let approval = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            if let Some(request) = runtime.approvals.list().into_iter().next() {
                break request;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("Hook ask 必须产生人工审批");
    runtime.approvals.resolve(&approval.id, false).unwrap();
    run.await.unwrap().unwrap();
    assert!(
        !temp
            .path()
            .join("sessions")
            .join(session.id)
            .join("root")
            .join("ask.txt")
            .exists()
    );
}

#[cfg(windows)]
#[tokio::test]
async fn permission_request_hook_denies_before_user_is_prompted() {
    let temp = tempfile::tempdir().unwrap();
    let settings = json!({"hooks":{"PermissionRequest":[{"matcher":"write","hooks":[{
        "type":"command", "command":"powershell.exe",
        "args":["-NoProfile","-Command","[Console]::Out.Write('{\"hookSpecificOutput\":{\"hookEventName\":\"PermissionRequest\",\"decision\":{\"behavior\":\"deny\",\"message\":\"denied by permission hook\"}}}')"]
    }]}]}});
    std::fs::write(
        temp.path().join("settings.json"),
        serde_json::to_vec(&settings).unwrap(),
    )
    .unwrap();
    let runtime = open_native(temp.path().to_path_buf()).await;
    runtime.set_default_approval_policy(Some(ApprovalPolicy::Ask));
    let session = runtime.store.create_session("", "hooks").await.unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call(
                "write1",
                "write",
                json!({"path":"denied.txt","content":"bad"}),
            ),
            ModelAnswer {
                content: "done".into(),
                ..Default::default()
            },
        ])),
        requests: Mutex::new(vec![]),
    });
    tokio::time::timeout(
        std::time::Duration::from_secs(5),
        runtime
            .clone()
            .run_session(session.id.clone(), "hello".into(), provider),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(runtime.approvals.list().is_empty());
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    assert!(events.iter().any(|e| {
        e.kind == "tool.result"
            && e.data["callId"] == "write1"
            && e.data["content"]
                .as_str()
                .unwrap_or("")
                .contains("denied by permission hook")
    }));
}

#[cfg(windows)]
#[tokio::test]
async fn notification_hook_runs_when_user_input_is_requested() {
    let temp = tempfile::tempdir().unwrap();
    let settings = json!({"hooks":{"Notification":[{"matcher":"user_input","hooks":[{
        "type":"command", "command":"powershell.exe",
        "args":["-NoProfile","-Command","[IO.File]::WriteAllText('notify.txt','notified')"]
    }]}]}});
    std::fs::write(
        temp.path().join("settings.json"),
        serde_json::to_vec(&settings).unwrap(),
    )
    .unwrap();
    let runtime = open_native(temp.path().to_path_buf()).await;
    let session = runtime.store.create_session("", "hooks").await.unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call("ask1", "ask_user", json!({"question":"选择？"})),
            ModelAnswer {
                content: "done".into(),
                ..Default::default()
            },
        ])),
        requests: Mutex::new(vec![]),
    });
    let run = tokio::spawn(runtime.clone().run_session(
        session.id.clone(),
        "hello".into(),
        provider,
    ));
    let marker = temp
        .path()
        .join("sessions")
        .join(&session.id)
        .join("root")
        .join("notify.txt");
    let request = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            if marker.exists()
                && let Some(request) = runtime.questions.list().into_iter().next()
            {
                break request;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("等待答复时应执行通知 Hook");
    runtime
        .questions
        .resolve(
            &request.id,
            AskAnswer {
                text: "继续".into(),
                source: AskSource::Text,
            },
        )
        .unwrap();
    run.await.unwrap().unwrap();
    assert_eq!(std::fs::read_to_string(marker).unwrap(), "notified");
}

#[cfg(windows)]
#[tokio::test]
async fn stop_hook_continuations_are_limited_to_three() {
    let temp = tempfile::tempdir().unwrap();
    let settings = json!({"hooks":{"Stop":[{"hooks":[{
        "type":"command", "command":"powershell.exe",
        "args":["-NoProfile","-Command","[Console]::Out.Write('{\"decision\":\"block\",\"reason\":\"continue work\"}')"]
    }]}]}});
    std::fs::write(
        temp.path().join("settings.json"),
        serde_json::to_vec(&settings).unwrap(),
    )
    .unwrap();
    let runtime = open_native(temp.path().to_path_buf()).await;
    let session = runtime.store.create_session("", "hooks").await.unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from(
            (0..4)
                .map(|i| ModelAnswer {
                    content: format!("answer {i}"),
                    ..Default::default()
                })
                .collect::<Vec<_>>(),
        )),
        requests: Mutex::new(vec![]),
    });
    runtime
        .clone()
        .run_session(session.id, "hello".into(), provider.clone())
        .await
        .unwrap();
    let requests = provider.requests.lock().unwrap();
    assert_eq!(requests.len(), 4);
    assert!(
        requests[1]
            .iter()
            .any(|message| message.content.contains("continue work"))
    );
}

#[cfg(windows)]
#[tokio::test]
async fn post_tool_batch_context_is_injected_after_all_tool_results() {
    let temp = tempfile::tempdir().unwrap();
    let settings = json!({"hooks":{"PostToolBatch":[{"hooks":[{
        "type":"command", "command":"powershell.exe",
        "args":["-NoProfile","-Command","[Console]::Out.Write('{\"hookSpecificOutput\":{\"hookEventName\":\"PostToolBatch\",\"additionalContext\":\"batch context marker\"}}')"]
    }]}]}});
    std::fs::write(
        temp.path().join("settings.json"),
        serde_json::to_vec(&settings).unwrap(),
    )
    .unwrap();
    let runtime = open_native(temp.path().to_path_buf()).await;
    let session = runtime.store.create_session("", "hooks").await.unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call("read1", "read", json!({"path":"missing.txt"})),
            ModelAnswer {
                content: "done".into(),
                ..Default::default()
            },
        ])),
        requests: Mutex::new(vec![]),
    });
    runtime
        .clone()
        .run_session(session.id, "hello".into(), provider.clone())
        .await
        .unwrap();
    let requests = provider.requests.lock().unwrap();
    assert_eq!(requests.len(), 2);
    let messages = &requests[1];
    let result = messages
        .iter()
        .position(|message| message.role == MessageRole::Tool)
        .unwrap();
    let context = messages
        .iter()
        .position(|message| message.content.contains("batch context marker"))
        .unwrap();
    assert!(context > result);
}

#[cfg(windows)]
#[tokio::test]
async fn post_tool_hook_context_is_visible_after_the_tool_result() {
    let temp = tempfile::tempdir().unwrap();
    let settings = json!({"hooks":{"PostToolUse":[{"matcher":"list_files","hooks":[{
        "type":"command", "command":"powershell.exe",
        "args":["-NoProfile","-Command","[Console]::Out.Write('{\"hookSpecificOutput\":{\"hookEventName\":\"PostToolUse\",\"additionalContext\":\"post hook marker\"}}')"]
    }]}]}});
    std::fs::write(
        temp.path().join("settings.json"),
        serde_json::to_vec(&settings).unwrap(),
    )
    .unwrap();
    let runtime = open_native(temp.path().to_path_buf()).await;
    let session = runtime.store.create_session("", "hooks").await.unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call("list1", "list_files", json!({})),
            ModelAnswer {
                content: "done".into(),
                ..Default::default()
            },
        ])),
        requests: Mutex::new(vec![]),
    });
    runtime
        .clone()
        .run_session(session.id, "hello".into(), provider.clone())
        .await
        .unwrap();
    let requests = provider.requests.lock().unwrap();
    let messages = &requests[1];
    let result = messages
        .iter()
        .position(|message| message.role == MessageRole::Tool)
        .unwrap();
    let context = messages
        .iter()
        .position(|message| message.content.contains("post hook marker"))
        .unwrap();
    assert!(context > result);
}

#[cfg(windows)]
#[tokio::test]
async fn post_tool_failure_hook_runs_for_failed_execution() {
    let temp = tempfile::tempdir().unwrap();
    let settings = json!({"hooks":{"PostToolUseFailure":[{"matcher":"read","hooks":[{
        "type":"command", "command":"powershell.exe",
        "args":["-NoProfile","-Command","[Console]::Out.Write('{\"hookSpecificOutput\":{\"hookEventName\":\"PostToolUseFailure\",\"additionalContext\":\"failure marker\"}}')"]
    }]}]}});
    std::fs::write(
        temp.path().join("settings.json"),
        serde_json::to_vec(&settings).unwrap(),
    )
    .unwrap();
    let runtime = open_native(temp.path().to_path_buf()).await;
    let session = runtime.store.create_session("", "hooks").await.unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call("missing", "read", json!({"path":"missing.txt"})),
            ModelAnswer {
                content: "done".into(),
                ..Default::default()
            },
        ])),
        requests: Mutex::new(vec![]),
    });
    runtime
        .clone()
        .run_session(session.id, "hello".into(), provider.clone())
        .await
        .unwrap();
    let requests = provider.requests.lock().unwrap();
    assert!(
        requests[1]
            .iter()
            .any(|message| message.content.contains("failure marker"))
    );
}

#[tokio::test]
async fn resume_failed_turn_preserves_history_and_budget_without_a_user_message() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let workspace = runtime
        .workspaces
        .create(&source, None, ExecutionMode::Replica)
        .unwrap();
    let session = runtime
        .store
        .create_session(&workspace.id, "resume")
        .await
        .unwrap();
    let failed = Arc::new(PartialUsageFailure);
    runtime
        .clone()
        .run_session(session.id.clone(), "完成任务".into(), failed)
        .await
        .unwrap_err();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([ModelAnswer {
            content: "完成".into(),
            usage: json!({"prompt_tokens":2,"completion_tokens":1}),
            ..Default::default()
        }])),
        requests: Mutex::new(vec![]),
    });
    let failed_events = runtime.store.events(&session.id, 0).await.unwrap();
    let end_seq = failed_events
        .iter()
        .rev()
        .find(|e| e.kind == "turn.end")
        .unwrap()
        .seq
        .to_string();
    runtime
        .clone()
        .resume_session(session.id.clone(), end_seq.clone(), provider.clone())
        .await
        .unwrap();
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    assert_eq!(
        events.iter().filter(|e| e.kind == "user.message").count(),
        1
    );
    assert_eq!(events.iter().filter(|e| e.kind == "turn.start").count(), 2);
    assert_eq!(
        events
            .iter()
            .rev()
            .find(|e| e.kind == "token.budget")
            .unwrap()
            .data["usedTokens"],
        8
    );
    assert!(
        provider.requests.lock().unwrap()[0]
            .iter()
            .any(|m| m.role == MessageRole::User && m.content.contains("完成任务"))
    );
    assert!(
        runtime
            .clone()
            .resume_session(session.id, end_seq, provider)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn manually_cancelled_turn_can_resume_when_usage_is_known() {
    let temp = tempfile::tempdir().unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let session = runtime.store.create_session("", "cancel").await.unwrap();
    let cancelled = Arc::new(CancelledWithPartialUsage {
        started: tokio::sync::Notify::new(),
        usage: json!({"prompt_tokens":3,"completion_tokens":2}),
    });
    let task = tokio::spawn(runtime.clone().run_session(
        session.id.clone(),
        "继续任务".into(),
        cancelled.clone(),
    ));
    cancelled.started.notified().await;
    runtime.cancel(&session.id);
    task.await.unwrap().unwrap_err();
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    let end = events.iter().rev().find(|e| e.kind == "turn.end").unwrap();
    assert_eq!(end.data["status"], "cancelled");
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([ModelAnswer {
            content: "完成".into(),
            usage: json!({"prompt_tokens":1,"completion_tokens":1}),
            ..Default::default()
        }])),
        requests: Mutex::new(vec![]),
    });
    runtime
        .clone()
        .resume_session(session.id.clone(), end.seq.clone(), provider)
        .await
        .unwrap();
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    assert_eq!(
        events
            .iter()
            .rev()
            .find(|e| e.kind == "token.budget")
            .unwrap()
            .data["usedTokens"],
        7
    );
}

#[tokio::test]
async fn manually_cancelled_model_without_usage_can_resume() {
    let temp = tempfile::tempdir().unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let session = runtime.store.create_session("", "cancel").await.unwrap();
    let cancelled = Arc::new(CancelledWithPartialUsage {
        started: tokio::sync::Notify::new(),
        usage: json!({}),
    });
    let task = tokio::spawn(runtime.clone().run_session(
        session.id.clone(),
        "任务".into(),
        cancelled.clone(),
    ));
    cancelled.started.notified().await;
    runtime.cancel(&session.id);
    task.await.unwrap().unwrap_err();
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    let end = events.iter().rev().find(|e| e.kind == "turn.end").unwrap();
    assert_eq!(end.data["status"], "cancelled");
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([ModelAnswer {
            content: "完成".into(),
            usage: json!({"prompt_tokens":2,"completion_tokens":1}),
            ..Default::default()
        }])),
        requests: Mutex::new(vec![]),
    });
    runtime
        .clone()
        .resume_session(session.id.clone(), end.seq.clone(), provider)
        .await
        .unwrap();
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    let budget = events
        .iter()
        .rev()
        .find(|e| e.kind == "token.budget")
        .unwrap();
    assert_eq!(budget.data["usedTokens"], 3);
    assert_eq!(budget.data["usageIncomplete"], true);
}

#[tokio::test]
async fn repeated_resume_clicks_do_not_start_parallel_runs() {
    let temp = tempfile::tempdir().unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let session = runtime.store.create_session("", "retry").await.unwrap();
    runtime
        .clone()
        .run_session(
            session.id.clone(),
            "任务".into(),
            Arc::new(PartialUsageFailure),
        )
        .await
        .unwrap_err();
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    let end = events
        .iter()
        .rev()
        .find(|e| e.kind == "turn.end")
        .unwrap()
        .seq
        .clone();
    let provider = Arc::new(CancelledWithPartialUsage {
        started: tokio::sync::Notify::new(),
        usage: json!({"prompt_tokens":1,"completion_tokens":1}),
    });
    let first = tokio::spawn(runtime.clone().resume_session(
        session.id.clone(),
        end.clone(),
        provider.clone(),
    ));
    provider.started.notified().await;
    let error = runtime
        .clone()
        .resume_session(session.id.clone(), end, provider)
        .await
        .unwrap_err();
    assert_eq!(error.code, "RESUME_CHILD_ACTIVE");
    runtime.cancel(&session.id);
    first.await.unwrap().unwrap_err();
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    assert_eq!(events.iter().filter(|e| e.kind == "turn.start").count(), 2);
}

#[tokio::test]
async fn resume_without_a_snapshot_does_not_reuse_a_previous_turn_budget() {
    let temp = tempfile::tempdir().unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let session = runtime.store.create_session("", "resume").await.unwrap();
    runtime
        .append(
            &session.id,
            "token.budget",
            json!({"turnId":"old","usedTokens":99,"status":"active"}),
        )
        .await
        .unwrap();
    runtime
        .append(
            &session.id,
            "turn.start",
            json!({"runId":"new","messageId":"new"}),
        )
        .await
        .unwrap();
    let end = runtime
        .append(
            &session.id,
            "turn.end",
            json!({"runId":"new","status":"error"}),
        )
        .await
        .unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([ModelAnswer {
            content: "完成".into(),
            usage: json!({"prompt_tokens":2,"completion_tokens":1}),
            ..Default::default()
        }])),
        requests: Mutex::new(vec![]),
    });
    runtime
        .clone()
        .resume_session(session.id.clone(), end.seq.to_string(), provider)
        .await
        .unwrap();
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    let budget = events
        .iter()
        .rev()
        .find(|e| e.kind == "token.budget")
        .unwrap();
    assert_eq!(budget.data["usedTokens"], 3);
    assert_eq!(budget.data["usageIncomplete"], true);
}

#[tokio::test]
async fn resume_rejects_a_newer_unrelated_budget() {
    let temp = tempfile::tempdir().unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let session = runtime.store.create_session("", "resume").await.unwrap();
    runtime
        .append(
            &session.id,
            "turn.start",
            json!({"runId":"run","messageId":"message"}),
        )
        .await
        .unwrap();
    runtime
        .append(
            &session.id,
            "token.budget",
            json!({"turnId":"other","usedTokens":9,"status":"active"}),
        )
        .await
        .unwrap();
    let end = runtime
        .append(
            &session.id,
            "turn.end",
            json!({"runId":"run","status":"error"}),
        )
        .await
        .unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::new()),
        requests: Mutex::new(vec![]),
    });
    assert_eq!(
        runtime
            .clone()
            .resume_session(session.id, end.seq, provider)
            .await
            .unwrap_err()
            .code,
        "TOKEN_USAGE_UNAVAILABLE"
    );
}

#[tokio::test]
async fn repeated_failures_continue_with_the_same_budget() {
    let temp = tempfile::tempdir().unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let session = runtime.store.create_session("", "retry").await.unwrap();
    runtime
        .clone()
        .run_session(
            session.id.clone(),
            "任务".into(),
            Arc::new(PartialUsageFailure),
        )
        .await
        .unwrap_err();
    for _ in 0..2 {
        let events = runtime.store.events(&session.id, 0).await.unwrap();
        let end = events
            .iter()
            .rev()
            .find(|e| e.kind == "turn.end")
            .unwrap()
            .seq
            .to_string();
        runtime
            .clone()
            .resume_session(session.id.clone(), end, Arc::new(PartialUsageFailure))
            .await
            .unwrap_err();
    }
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    assert_eq!(
        events.iter().filter(|e| e.kind == "user.message").count(),
        1
    );
    assert_eq!(events.iter().filter(|e| e.kind == "turn.start").count(), 3);
    assert_eq!(
        events
            .iter()
            .rev()
            .find(|e| e.kind == "token.budget")
            .unwrap()
            .data["usedTokens"],
        15
    );
}

#[tokio::test]
async fn resume_legacy_failure_without_request_accounting_marks_usage_incomplete() {
    let temp = tempfile::tempdir().unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let session = runtime.store.create_session("", "legacy").await.unwrap();
    runtime
        .append(
            &session.id,
            "turn.start",
            json!({"runId":"run","messageId":"message"}),
        )
        .await
        .unwrap();
    runtime
        .append(
            &session.id,
            "token.budget",
            json!({"turnId":"message","usedTokens":0,"status":"active"}),
        )
        .await
        .unwrap();
    let end = runtime
        .append(
            &session.id,
            "turn.end",
            json!({"runId":"run","status":"cancelled"}),
        )
        .await
        .unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([ModelAnswer {
            content: "完成".into(),
            ..Default::default()
        }])),
        requests: Mutex::new(vec![]),
    });
    runtime
        .clone()
        .resume_session(session.id.clone(), end.seq.to_string(), provider)
        .await
        .unwrap();
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    assert_eq!(
        events
            .iter()
            .rev()
            .find(|e| e.kind == "token.budget")
            .unwrap()
            .data["usageIncomplete"],
        true
    );
}

#[tokio::test]
async fn resume_old_turn_without_budget_snapshot_marks_usage_unknown() {
    let temp = tempfile::tempdir().unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let session = runtime.store.create_session("", "legacy").await.unwrap();
    runtime
        .append(
            &session.id,
            "turn.start",
            json!({"runId":"run","messageId":"message"}),
        )
        .await
        .unwrap();
    runtime
        .append(&session.id, "user.message", json!({"content":"任务"}))
        .await
        .unwrap();
    let end = runtime
        .append(
            &session.id,
            "turn.end",
            json!({"runId":"run","status":"cancelled"}),
        )
        .await
        .unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([ModelAnswer {
            content: "完成".into(),
            usage: json!({"prompt_tokens":2,"completion_tokens":1}),
            ..Default::default()
        }])),
        requests: Mutex::new(vec![]),
    });
    runtime
        .clone()
        .resume_session(session.id.clone(), end.seq, provider)
        .await
        .unwrap();
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    let budget = events
        .iter()
        .rev()
        .find(|e| e.kind == "token.budget")
        .unwrap();
    assert_eq!(budget.data["usedTokens"], 3);
    assert_eq!(budget.data["usageIncomplete"], true);
}

#[tokio::test]
async fn resume_legacy_turn_without_message_id_preserves_history() {
    let temp = tempfile::tempdir().unwrap();
    let host = temp.path().join("host");
    let runtime = Runtime::open(host.clone()).await.unwrap();
    let session = runtime.store.create_session("", "legacy").await.unwrap();
    runtime
        .append(&session.id, "turn.start", json!({"runId":"legacy-run"}))
        .await
        .unwrap();
    runtime
        .append(&session.id, "user.message", json!({"content":"原始任务"}))
        .await
        .unwrap();
    let end = runtime
        .append(
            &session.id,
            "turn.end",
            json!({"runId":"legacy-run","status":"interrupted"}),
        )
        .await
        .unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([ModelAnswer {
            content: "完成".into(),
            usage: json!({"prompt_tokens":2,"completion_tokens":1}),
            ..Default::default()
        }])),
        requests: Mutex::new(vec![]),
    });
    runtime
        .clone()
        .resume_session(session.id.clone(), end.seq, provider.clone())
        .await
        .unwrap();
    assert!(
        provider.requests.lock().unwrap()[0]
            .iter()
            .any(|m| m.role == MessageRole::User && m.content == "原始任务")
    );
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    let budget = events
        .iter()
        .rev()
        .find(|e| e.kind == "token.budget")
        .unwrap();
    assert_eq!(budget.data["usedTokens"], 3);
    assert_eq!(budget.data["usageIncomplete"], true);
}

#[tokio::test]
async fn legacy_turn_can_resume_again_after_another_failure() {
    let temp = tempfile::tempdir().unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let session = runtime.store.create_session("", "legacy").await.unwrap();
    runtime
        .append(&session.id, "turn.start", json!({"runId":"legacy"}))
        .await
        .unwrap();
    runtime
        .append(&session.id, "user.message", json!({"content":"任务"}))
        .await
        .unwrap();
    let end = runtime
        .append(
            &session.id,
            "turn.end",
            json!({"runId":"legacy","status":"interrupted"}),
        )
        .await
        .unwrap();
    runtime
        .clone()
        .resume_session(session.id.clone(), end.seq, Arc::new(PartialUsageFailure))
        .await
        .unwrap_err();
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    let end = events
        .iter()
        .rev()
        .find(|e| e.kind == "turn.end")
        .unwrap()
        .seq
        .clone();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([ModelAnswer {
            content: "完成".into(),
            usage: json!({"prompt_tokens":2,"completion_tokens":1}),
            ..Default::default()
        }])),
        requests: Mutex::new(vec![]),
    });
    runtime
        .clone()
        .resume_session(session.id.clone(), end, provider)
        .await
        .unwrap();
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    let budget = events
        .iter()
        .rev()
        .find(|e| e.kind == "token.budget")
        .unwrap();
    assert_eq!(budget.data["usedTokens"], 8);
    assert_eq!(budget.data["usageIncomplete"], true);
}

#[tokio::test]
async fn legacy_child_with_ambiguous_budget_does_not_reset_parent_budget() {
    let temp = tempfile::tempdir().unwrap();
    let host = temp.path().join("host");
    let runtime = Runtime::open(host.clone()).await.unwrap();
    let parent = runtime.store.create_session("", "parent").await.unwrap();
    let child = runtime.store.create_session("", "child").await.unwrap();
    runtime
        .append(
            &parent.id,
            "turn.start",
            json!({"runId":"parent","messageId":"parent-message"}),
        )
        .await
        .unwrap();
    runtime
        .append(
            &parent.id,
            "token.budget",
            json!({"turnId":"parent-message","usedTokens":9,"status":"active"}),
        )
        .await
        .unwrap();
    runtime
        .append(
            &parent.id,
            "subagent.created",
            json!({"sessionId":child.id}),
        )
        .await
        .unwrap();
    runtime
        .append(&child.id, "turn.start", json!({"runId":"child"}))
        .await
        .unwrap();
    let end = runtime
        .append(
            &child.id,
            "turn.end",
            json!({"runId":"child","status":"cancelled"}),
        )
        .await
        .unwrap();
    runtime
        .append(
            &parent.id,
            "turn.end",
            json!({"runId":"parent","status":"cancelled"}),
        )
        .await
        .unwrap();
    drop(runtime);
    let runtime = Runtime::open(host).await.unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([ModelAnswer {
            content: "完成".into(),
            ..Default::default()
        }])),
        requests: Mutex::new(vec![]),
    });
    let error = runtime
        .clone()
        .resume_session(child.id, end.seq, provider.clone())
        .await
        .unwrap_err();
    assert_eq!(error.code, "TOKEN_USAGE_UNAVAILABLE");
    assert!(provider.requests.lock().unwrap().is_empty());
}

#[tokio::test]
async fn legacy_side_conversation_with_independent_budget_can_resume() {
    let temp = tempfile::tempdir().unwrap();
    let host = temp.path().join("host");
    let runtime = Runtime::open(host.clone()).await.unwrap();
    let parent = runtime.store.create_session("", "parent").await.unwrap();
    let side = runtime.store.create_session("", "side").await.unwrap();
    runtime
        .append(
            &parent.id,
            "subagent.created",
            json!({"sessionId":side.id,"source":"side"}),
        )
        .await
        .unwrap();
    runtime
        .append(&side.id, "turn.start", json!({"runId":"side"}))
        .await
        .unwrap();
    let end = runtime
        .append(
            &side.id,
            "turn.end",
            json!({"runId":"side","status":"interrupted"}),
        )
        .await
        .unwrap();
    drop(runtime);
    let runtime = Runtime::open(host).await.unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([ModelAnswer {
            content: "完成".into(),
            ..Default::default()
        }])),
        requests: Mutex::new(vec![]),
    });
    runtime
        .clone()
        .resume_session(side.id.clone(), end.seq, provider)
        .await
        .unwrap();
    let events = runtime.store.events(&side.id, 0).await.unwrap();
    assert_eq!(
        events
            .iter()
            .rev()
            .find(|e| e.kind == "token.budget")
            .unwrap()
            .data["usageIncomplete"],
        true
    );
}

#[tokio::test]
async fn resume_malformed_request_accounting_marks_usage_incomplete() {
    let temp = tempfile::tempdir().unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let session = runtime.store.create_session("", "malformed").await.unwrap();
    runtime
        .append(
            &session.id,
            "turn.start",
            json!({"runId":"run","messageId":"message"}),
        )
        .await
        .unwrap();
    runtime
        .append(
            &session.id,
            "model.request.started",
            json!({"turnId":"message"}),
        )
        .await
        .unwrap();
    runtime
        .append(&session.id, "model.request.accounted", json!({}))
        .await
        .unwrap();
    runtime
        .append(
            &session.id,
            "token.budget",
            json!({"turnId":"message","usedTokens":0,"status":"active"}),
        )
        .await
        .unwrap();
    let end = runtime
        .append(
            &session.id,
            "turn.end",
            json!({"runId":"run","status":"error"}),
        )
        .await
        .unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([ModelAnswer {
            content: "完成".into(),
            ..Default::default()
        }])),
        requests: Mutex::new(vec![]),
    });
    runtime
        .clone()
        .resume_session(session.id.clone(), end.seq.clone(), provider)
        .await
        .unwrap();
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    assert_eq!(
        events
            .iter()
            .rev()
            .find(|e| e.kind == "token.budget")
            .unwrap()
            .data["usageIncomplete"],
        true
    );
}

#[tokio::test]
async fn resume_requires_raising_an_exhausted_budget() {
    let temp = tempfile::tempdir().unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let session = runtime.store.create_session("", "budget").await.unwrap();
    runtime.set_token_budget_limit(5).await.unwrap();
    runtime
        .clone()
        .run_session(
            session.id.clone(),
            "任务".into(),
            Arc::new(PartialUsageFailure),
        )
        .await
        .unwrap_err();
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    let end = events
        .iter()
        .rev()
        .find(|e| e.kind == "turn.end")
        .unwrap()
        .seq
        .to_string();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([ModelAnswer {
            content: "完成".into(),
            usage: json!({"prompt_tokens":1,"completion_tokens":1}),
            ..Default::default()
        }])),
        requests: Mutex::new(vec![]),
    });
    assert_eq!(
        runtime
            .clone()
            .resume_session(session.id.clone(), end.clone(), provider.clone())
            .await
            .unwrap_err()
            .code,
        "TOKEN_BUDGET_EXCEEDED"
    );
    runtime.set_token_budget_limit(10).await.unwrap();
    runtime
        .clone()
        .resume_session(session.id.clone(), end, provider)
        .await
        .unwrap();
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    assert_eq!(
        events
            .iter()
            .rev()
            .find(|e| e.kind == "token.budget")
            .unwrap()
            .data["usedTokens"],
        7
    );
}

#[tokio::test]
async fn unknown_usage_does_not_bypass_an_exhausted_known_budget() {
    let temp = tempfile::tempdir().unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let session = runtime.store.create_session("", "budget").await.unwrap();
    runtime.set_token_budget_limit(5).await.unwrap();
    runtime
        .append(
            &session.id,
            "turn.start",
            json!({"runId":"run","messageId":"message"}),
        )
        .await
        .unwrap();
    runtime
        .append(
            &session.id,
            "token.budget",
            json!({"turnId":"message","usedTokens":5,"status":"exhausted"}),
        )
        .await
        .unwrap();
    runtime
        .append(
            &session.id,
            "model.request.started",
            json!({"requestId":"unknown","turnId":"message"}),
        )
        .await
        .unwrap();
    let end = runtime
        .append(
            &session.id,
            "turn.end",
            json!({"runId":"run","status":"cancelled"}),
        )
        .await
        .unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::new()),
        requests: Mutex::new(vec![]),
    });
    assert_eq!(
        runtime
            .clone()
            .resume_session(session.id, end.seq, provider.clone())
            .await
            .unwrap_err()
            .code,
        "TOKEN_BUDGET_EXCEEDED"
    );
    assert!(provider.requests.lock().unwrap().is_empty());
}

#[tokio::test]
async fn resume_unknown_usage_after_restart_keeps_known_usage_and_marks_incomplete() {
    let temp = tempfile::tempdir().unwrap();
    let host = temp.path().join("host");
    let runtime = Runtime::open(host).await.unwrap();
    let session = runtime.store.create_session("", "restart").await.unwrap();
    runtime
        .append(
            &session.id,
            "turn.start",
            json!({"runId":"run","messageId":"message"}),
        )
        .await
        .unwrap();
    runtime
        .append(&session.id, "user.message", json!({"content":"任务"}))
        .await
        .unwrap();
    runtime
        .append(
            &session.id,
            "token.budget",
            json!({"turnId":"message","usedTokens":2,"status":"active"}),
        )
        .await
        .unwrap();
    runtime
        .append(
            &session.id,
            "model.request.started",
            json!({"requestId":"request","turnId":"message"}),
        )
        .await
        .unwrap();
    runtime.store.recover().await.unwrap();
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    let end = events
        .iter()
        .rev()
        .find(|e| e.kind == "turn.end")
        .unwrap()
        .seq
        .to_string();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([ModelAnswer {
            content: "完成".into(),
            usage: json!({"prompt_tokens":2,"completion_tokens":1}),
            ..Default::default()
        }])),
        requests: Mutex::new(vec![]),
    });
    runtime
        .clone()
        .resume_session(session.id.clone(), end, provider.clone())
        .await
        .unwrap();
    assert_eq!(provider.requests.lock().unwrap().len(), 1);
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    let budget = events
        .iter()
        .rev()
        .find(|e| e.kind == "token.budget")
        .unwrap();
    assert_eq!(budget.data["usedTokens"], 5);
    assert_eq!(budget.data["usageIncomplete"], true);
    assert_eq!(
        events.iter().filter(|e| e.kind == "user.message").count(),
        1
    );
}

#[tokio::test]
async fn resume_after_usage_unavailable_preserves_the_known_subtotal() {
    let temp = tempfile::tempdir().unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let session = runtime.store.create_session("", "usage").await.unwrap();
    runtime
        .append(
            &session.id,
            "turn.start",
            json!({"runId":"run","messageId":"message"}),
        )
        .await
        .unwrap();
    runtime
        .append(
            &session.id,
            "token.budget",
            json!({"turnId":"message","usedTokens":7,"status":"usageUnavailable"}),
        )
        .await
        .unwrap();
    let end = runtime
        .append(
            &session.id,
            "turn.end",
            json!({"runId":"run","status":"error"}),
        )
        .await
        .unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([ModelAnswer {
            content: "完成".into(),
            usage: json!({"prompt_tokens":2,"completion_tokens":1}),
            ..Default::default()
        }])),
        requests: Mutex::new(vec![]),
    });
    runtime
        .clone()
        .resume_session(session.id.clone(), end.seq, provider)
        .await
        .unwrap();
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    let budget = events
        .iter()
        .rev()
        .find(|e| e.kind == "token.budget")
        .unwrap();
    assert_eq!(budget.data["usedTokens"], 10);
    assert_eq!(budget.data["usageIncomplete"], true);
}

#[tokio::test]
async fn incomplete_usage_survives_repeated_resumes_and_known_usage_accumulates() {
    let temp = tempfile::tempdir().unwrap();
    let host = temp.path().join("host");
    let runtime = Runtime::open(host.clone()).await.unwrap();
    let session = runtime.store.create_session("", "retry").await.unwrap();
    runtime
        .append(
            &session.id,
            "turn.start",
            json!({"runId":"run","messageId":"message"}),
        )
        .await
        .unwrap();
    runtime
        .append(&session.id, "user.message", json!({"content":"任务"}))
        .await
        .unwrap();
    runtime
        .append(
            &session.id,
            "token.budget",
            json!({"turnId":"message","usedTokens":2,"status":"active"}),
        )
        .await
        .unwrap();
    runtime
        .append(
            &session.id,
            "model.request.started",
            json!({"requestId":"unknown","turnId":"message"}),
        )
        .await
        .unwrap();
    let end = runtime
        .append(
            &session.id,
            "turn.end",
            json!({"runId":"run","status":"cancelled"}),
        )
        .await
        .unwrap();
    runtime
        .clone()
        .resume_session(session.id.clone(), end.seq, Arc::new(PartialUsageFailure))
        .await
        .unwrap_err();
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    assert_eq!(
        events
            .iter()
            .rev()
            .find(|e| e.kind == "token.budget")
            .unwrap()
            .data["usedTokens"],
        7
    );
    drop(runtime);
    let runtime = Runtime::open(host).await.unwrap();
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    let end = events
        .iter()
        .rev()
        .find(|e| e.kind == "turn.end")
        .unwrap()
        .seq
        .clone();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([ModelAnswer {
            content: "完成".into(),
            usage: json!({"prompt_tokens":2,"completion_tokens":1}),
            ..Default::default()
        }])),
        requests: Mutex::new(vec![]),
    });
    runtime
        .clone()
        .resume_session(session.id.clone(), end, provider)
        .await
        .unwrap();
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    let budget = events
        .iter()
        .rev()
        .find(|e| e.kind == "token.budget")
        .unwrap();
    assert_eq!(budget.data["usedTokens"], 10);
    assert_eq!(budget.data["usageIncomplete"], true);
}

#[tokio::test]
async fn resume_after_recovery_preserves_unknown_tool_result() {
    let temp = tempfile::tempdir().unwrap();
    let host = temp.path().join("host");
    let runtime = Runtime::open(host.clone()).await.unwrap();
    let session = runtime.store.create_session("", "restart").await.unwrap();
    runtime
        .append(
            &session.id,
            "turn.start",
            json!({"runId":"run","messageId":"message"}),
        )
        .await
        .unwrap();
    runtime
        .append(&session.id, "user.message", json!({"content":"任务"}))
        .await
        .unwrap();
    runtime
        .append(
            &session.id,
            "model.request.started",
            json!({"requestId":"request","turnId":"message"}),
        )
        .await
        .unwrap();
    runtime
        .append(
            &session.id,
            "token.budget",
            json!({"turnId":"message","usedTokens":2,"status":"active"}),
        )
        .await
        .unwrap();
    runtime
        .append(
            &session.id,
            "model.request.accounted",
            json!({"requestId":"request"}),
        )
        .await
        .unwrap();
    runtime
        .append(
            &session.id,
            "assistant.message",
            json!({"toolCalls":[{"id":"call","name":"shell","arguments":{"command":"echo test"}}]}),
        )
        .await
        .unwrap();
    runtime.store.recover().await.unwrap();
    drop(runtime);
    let runtime = Runtime::open(host).await.unwrap();
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    let end = events
        .iter()
        .rev()
        .find(|e| e.kind == "turn.end")
        .unwrap()
        .seq
        .to_string();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([ModelAnswer {
            content: "完成".into(),
            usage: json!({"prompt_tokens":1,"completion_tokens":1}),
            ..Default::default()
        }])),
        requests: Mutex::new(vec![]),
    });
    runtime
        .clone()
        .resume_session(session.id.clone(), end, provider.clone())
        .await
        .unwrap();
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    assert_eq!(
        events
            .iter()
            .filter(|e| e.kind == "tool.result" && e.data["status"] == "unknown")
            .count(),
        1
    );
    assert!(
        provider.requests.lock().unwrap()[0]
            .iter()
            .any(|m| m.role == MessageRole::Tool && m.content.contains("未自动重试"))
    );
}

#[tokio::test]
async fn resume_settles_unfinished_tool_calls_after_runtime_error() {
    let temp = tempfile::tempdir().unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let session = runtime.store.create_session("", "tools").await.unwrap();
    runtime
        .append(
            &session.id,
            "turn.start",
            json!({"runId":"run","messageId":"message"}),
        )
        .await
        .unwrap();
    runtime
        .append(&session.id, "user.message", json!({"content":"任务"}))
        .await
        .unwrap();
    runtime
        .append(
            &session.id,
            "model.request.started",
            json!({"requestId":"request","turnId":"message"}),
        )
        .await
        .unwrap();
    runtime
        .append(
            &session.id,
            "token.budget",
            json!({"turnId":"message","usedTokens":2,"status":"active"}),
        )
        .await
        .unwrap();
    runtime
        .append(
            &session.id,
            "model.request.accounted",
            json!({"requestId":"request"}),
        )
        .await
        .unwrap();
    runtime.append(&session.id, "assistant.message", json!({"toolCalls":[{"id":"done","name":"read","arguments":{}},{"id":"unknown","name":"shell","arguments":{}}]})).await.unwrap();
    runtime
        .append(
            &session.id,
            "tool.result",
            json!({"callId":"done","name":"read","content":"完成","isError":false}),
        )
        .await
        .unwrap();
    let end = runtime
        .append(
            &session.id,
            "turn.end",
            json!({"runId":"run","status":"error"}),
        )
        .await
        .unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([ModelAnswer {
            content: "完成".into(),
            usage: json!({"prompt_tokens":1,"completion_tokens":1}),
            ..Default::default()
        }])),
        requests: Mutex::new(vec![]),
    });
    runtime
        .clone()
        .resume_session(session.id.clone(), end.seq.to_string(), provider.clone())
        .await
        .unwrap();
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    assert_eq!(
        events
            .iter()
            .filter(|e| e.kind == "tool.result" && e.data["callId"] == "done")
            .count(),
        1
    );
    assert!(events.iter().any(|e| e.kind == "tool.result"
        && e.data["callId"] == "unknown"
        && e.data["status"] == "unknown"));
    assert!(
        provider.requests.lock().unwrap()[0]
            .iter()
            .any(|m| m.role == MessageRole::Tool && m.content.contains("未自动重试"))
    );
}

#[tokio::test]
async fn resume_waits_for_a_child_that_has_not_settled() {
    let temp = tempfile::tempdir().unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let session = runtime.store.create_session("", "parent").await.unwrap();
    let child = runtime.store.create_session("", "child").await.unwrap();
    let child_provider = Arc::new(CancelledWithPartialUsage {
        started: tokio::sync::Notify::new(),
        usage: json!({"prompt_tokens":0,"completion_tokens":0}),
    });
    let child_task = tokio::spawn(runtime.clone().run_session(
        child.id.clone(),
        "子任务".into(),
        child_provider.clone(),
    ));
    child_provider.started.notified().await;
    runtime
        .append(
            &session.id,
            "turn.start",
            json!({"runId":"run","messageId":"message"}),
        )
        .await
        .unwrap();
    runtime
        .append(
            &session.id,
            "token.budget",
            json!({"turnId":"message","usedTokens":2,"status":"active"}),
        )
        .await
        .unwrap();
    runtime
        .append(
            &session.id,
            "subagent.created",
            json!({"sessionId":child.id}),
        )
        .await
        .unwrap();
    let end = runtime
        .append(
            &session.id,
            "turn.end",
            json!({"runId":"run","status":"cancelled"}),
        )
        .await
        .unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::new()),
        requests: Mutex::new(vec![]),
    });
    let error = runtime
        .clone()
        .resume_session(session.id, end.seq.to_string(), provider.clone())
        .await
        .unwrap_err();
    assert_eq!(error.code, "RESUME_CHILD_ACTIVE");
    assert!(provider.requests.lock().unwrap().is_empty());
    runtime.cancel(&child.id);
    let _ = child_task.await;
}

#[tokio::test]
async fn restart_does_not_wait_forever_for_child_that_never_started() {
    let temp = tempfile::tempdir().unwrap();
    let host = temp.path().join("host");
    let runtime = Runtime::open(host.clone()).await.unwrap();
    let session = runtime.store.create_session("", "parent").await.unwrap();
    let child = runtime.store.create_session("", "child").await.unwrap();
    runtime
        .append(
            &session.id,
            "turn.start",
            json!({"runId":"run","messageId":"message"}),
        )
        .await
        .unwrap();
    runtime
        .append(&session.id, "user.message", json!({"content":"任务"}))
        .await
        .unwrap();
    runtime
        .append(
            &session.id,
            "model.request.started",
            json!({"requestId":"request","turnId":"message"}),
        )
        .await
        .unwrap();
    runtime
        .append(
            &session.id,
            "token.budget",
            json!({"turnId":"message","usedTokens":2,"status":"active"}),
        )
        .await
        .unwrap();
    runtime
        .append(
            &session.id,
            "model.request.accounted",
            json!({"requestId":"request"}),
        )
        .await
        .unwrap();
    runtime
        .append(
            &session.id,
            "subagent.created",
            json!({"sessionId":child.id}),
        )
        .await
        .unwrap();
    runtime.store.recover().await.unwrap();
    drop(runtime);
    let runtime = Runtime::open(host).await.unwrap();
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    let end = events
        .iter()
        .rev()
        .find(|e| e.kind == "turn.end")
        .unwrap()
        .seq
        .to_string();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([ModelAnswer {
            content: "完成".into(),
            usage: json!({"prompt_tokens":1,"completion_tokens":1}),
            ..Default::default()
        }])),
        requests: Mutex::new(vec![]),
    });
    runtime
        .clone()
        .resume_session(session.id, end, provider)
        .await
        .unwrap();
}

#[tokio::test]
async fn resume_child_uses_the_original_parent_budget() {
    let temp = tempfile::tempdir().unwrap();
    let host = temp.path().join("host");
    let runtime = Runtime::open(host.clone()).await.unwrap();
    let parent = runtime.store.create_session("", "parent").await.unwrap();
    let child = runtime.store.create_session("", "child").await.unwrap();
    let grandparent = runtime
        .store
        .create_session("", "grandparent")
        .await
        .unwrap();
    runtime
        .append(
            &grandparent.id,
            "subagent.created",
            json!({"sessionId":parent.id}),
        )
        .await
        .unwrap();
    runtime
        .append(
            &parent.id,
            "turn.start",
            json!({"runId":"parent-run","messageId":"root-message"}),
        )
        .await
        .unwrap();
    runtime
        .append(
            &parent.id,
            "subagent.created",
            json!({"sessionId":child.id}),
        )
        .await
        .unwrap();
    runtime
        .append(
            &child.id,
            "turn.start",
            json!({"runId":"child-run","messageId":"child-message","budgetTurnId":"root-message"}),
        )
        .await
        .unwrap();
    runtime
        .append(&child.id, "user.message", json!({"content":"子任务"}))
        .await
        .unwrap();
    runtime
        .append(
            &parent.id,
            "model.request.started",
            json!({"requestId":"request","turnId":"root-message"}),
        )
        .await
        .unwrap();
    let snapshot = json!({"turnId":"root-message","usedTokens":5,"status":"active"});
    runtime
        .append(&parent.id, "token.budget", snapshot.clone())
        .await
        .unwrap();
    runtime
        .append(&child.id, "token.budget", snapshot)
        .await
        .unwrap();
    runtime
        .append(
            &parent.id,
            "model.request.accounted",
            json!({"requestId":"request"}),
        )
        .await
        .unwrap();
    let end = runtime
        .append(
            &child.id,
            "turn.end",
            json!({"runId":"child-run","status":"cancelled"}),
        )
        .await
        .unwrap();
    runtime
        .append(
            &parent.id,
            "turn.end",
            json!({"runId":"parent-run","status":"completed"}),
        )
        .await
        .unwrap();
    drop(runtime);
    let runtime = Runtime::open(host).await.unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([ModelAnswer {
            content: "完成".into(),
            usage: json!({"prompt_tokens":1,"completion_tokens":1}),
            ..Default::default()
        }])),
        requests: Mutex::new(vec![]),
    });
    runtime
        .clone()
        .resume_session(child.id, end.seq.to_string(), provider)
        .await
        .unwrap();
    let events = runtime.store.events(&parent.id, 0).await.unwrap();
    assert_eq!(
        events
            .iter()
            .rev()
            .find(|e| e.kind == "token.budget")
            .unwrap()
            .data["usedTokens"],
        7
    );
}

#[tokio::test]
async fn approved_edit_stays_in_replica_until_explicit_sync() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    std::fs::write(source.join("a.txt"), "old").unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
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
            call("c1", "read", json!({"path":"a.txt"})),
            call("c2", "write", json!({"path":"a.txt","content":"new"})),
            ModelAnswer {
                content: "finished".into(),
                ..Default::default()
            },
        ])),
        requests: Mutex::new(vec![]),
    });
    let task = tokio::spawn(runtime.clone().run_session(
        session.id.clone(),
        "change".into(),
        provider.clone(),
    ));
    let pending = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            let list = runtime.approvals.list();
            if let Some(r) = list.first() {
                break r.clone();
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(pending.tool, "write");
    runtime.approvals.resolve(&pending.id, true).unwrap();
    task.await.unwrap().unwrap();
    assert_eq!(
        std::fs::read_to_string(source.join("a.txt")).unwrap(),
        "old"
    );
    assert_eq!(
        std::fs::read_to_string(std::path::Path::new(&workspace.replica_path).join("a.txt"))
            .unwrap(),
        "new"
    );
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    assert_eq!(events.iter().filter(|e| e.kind == "tool.result").count(), 2);
    assert_eq!(events.last().unwrap().data["status"], "completed");
    assert!(
        provider.requests.lock().unwrap()[2]
            .iter()
            .any(|m| m.role == MessageRole::Tool && m.content == "old")
    );
    runtime
        .workspaces
        .apply(&workspace.id, &["a.txt".into()])
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(source.join("a.txt")).unwrap(),
        "new"
    );
}

#[tokio::test]
async fn token_budget_stops_the_turn_and_skips_the_returned_tool_batch() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let workspace = runtime
        .workspaces
        .create(&source, None, harness_contracts::ExecutionMode::Replica)
        .unwrap();
    let session = runtime
        .store
        .create_session(&workspace.id, "budget")
        .await
        .unwrap();
    runtime.set_token_budget_limit(5).await.unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([ModelAnswer {
            calls: vec![ToolCall {
                id: "todo-1".into(),
                name: "todo_write".into(),
                arguments: json!({"items":[]}),
                unparsed_arguments: None,
            }],
            usage: json!({"prompt_tokens":4,"completion_tokens":1}),
            ..Default::default()
        }])),
        requests: Mutex::new(vec![]),
    });

    let error = runtime
        .clone()
        .run_session(session.id.clone(), "循环测试".into(), provider.clone())
        .await
        .unwrap_err();

    assert_eq!(error.code, "TOKEN_BUDGET_EXCEEDED");
    assert_eq!(provider.requests.lock().unwrap().len(), 1);
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    assert!(!events.iter().any(|event| event.kind == "todo.state"));
    assert!(events.iter().any(|event| {
        event.kind == "tool.result"
            && event.data["status"] == "denied"
            && event.data["isError"] == true
            && event.data["content"].as_str().unwrap().contains("未执行")
    }));
    let end = events
        .iter()
        .find(|event| event.kind == "turn.end")
        .unwrap();
    assert_eq!(end.data["error"]["code"], "TOKEN_BUDGET_EXCEEDED");
}

#[tokio::test]
async fn final_answer_is_delivered_when_its_usage_reaches_the_budget() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let workspace = runtime
        .workspaces
        .create(&source, None, harness_contracts::ExecutionMode::Replica)
        .unwrap();
    let session = runtime
        .store
        .create_session(&workspace.id, "final answer at budget")
        .await
        .unwrap();
    runtime.set_token_budget_limit(5).await.unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([ModelAnswer {
            content: "这是最终回答".into(),
            usage: json!({"prompt_tokens":4,"completion_tokens":1}),
            ..Default::default()
        }])),
        requests: Mutex::new(vec![]),
    });

    runtime
        .clone()
        .run_session(session.id.clone(), "请回答".into(), provider.clone())
        .await
        .unwrap();

    let events = runtime.store.events(&session.id, 0).await.unwrap();
    assert!(events.iter().any(|event| {
        event.kind == "assistant.message" && event.data["content"] == "这是最终回答"
    }));
    let end = events
        .iter()
        .find(|event| event.kind == "turn.end")
        .unwrap();
    assert_eq!(end.data["status"], "completed");
    assert!(end.data["error"].is_null());
    assert_eq!(provider.requests.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn usage_is_charged_even_when_protocol_tool_decoding_fails() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let workspace = runtime
        .workspaces
        .create(&source, None, harness_contracts::ExecutionMode::Replica)
        .unwrap();
    let session = runtime
        .store
        .create_session(&workspace.id, "partial usage")
        .await
        .unwrap();
    runtime.set_token_budget_limit(5).await.unwrap();

    let error = runtime
        .clone()
        .run_session(
            session.id.clone(),
            "工具参数会解析失败".into(),
            Arc::new(PartialUsageFailure),
        )
        .await
        .unwrap_err();

    assert_eq!(error.code, "TOKEN_BUDGET_EXCEEDED");
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    assert!(events.iter().any(|event| {
        event.kind == "token.budget"
            && event.data["usedTokens"] == 5
            && event.data["status"] == "exhausted"
    }));
}

#[tokio::test]
async fn cancellation_with_incomplete_partial_usage_keeps_cancelled_status() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let workspace = runtime
        .workspaces
        .create(&source, None, harness_contracts::ExecutionMode::Replica)
        .unwrap();
    let session = runtime
        .store
        .create_session(&workspace.id, "cancel during stream")
        .await
        .unwrap();
    let provider = Arc::new(CancelledWithPartialUsage {
        started: tokio::sync::Notify::new(),
        usage: Value::Null,
    });
    let task = tokio::spawn(runtime.clone().run_session(
        session.id.clone(),
        "开始后取消".into(),
        provider.clone(),
    ));
    tokio::time::timeout(
        std::time::Duration::from_secs(3),
        provider.started.notified(),
    )
    .await
    .unwrap();
    runtime.cancel(&session.id);

    assert_eq!(task.await.unwrap().unwrap_err().code, "CANCELLED");
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    let end = events
        .iter()
        .find(|event| event.kind == "turn.end")
        .unwrap();
    assert_eq!(end.data["status"], "cancelled");
    assert!(!events.iter().any(|event| {
        event.kind == "token.budget" && event.data["status"] == "usageUnavailable"
    }));
}

#[tokio::test]
async fn cancellation_with_complete_partial_usage_charges_before_stopping() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let workspace = runtime
        .workspaces
        .create(&source, None, harness_contracts::ExecutionMode::Replica)
        .unwrap();
    let session = runtime
        .store
        .create_session(&workspace.id, "cancel after usage")
        .await
        .unwrap();
    runtime.set_token_budget_limit(10).await.unwrap();
    let provider = Arc::new(CancelledWithPartialUsage {
        started: tokio::sync::Notify::new(),
        usage: json!({"prompt_tokens":3,"completion_tokens":2}),
    });
    let task = tokio::spawn(runtime.clone().run_session(
        session.id.clone(),
        "先取得 usage 再取消".into(),
        provider.clone(),
    ));
    tokio::time::timeout(
        std::time::Duration::from_secs(3),
        provider.started.notified(),
    )
    .await
    .unwrap();
    runtime.cancel(&session.id);

    assert_eq!(task.await.unwrap().unwrap_err().code, "CANCELLED");
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    assert!(events.iter().any(|event| {
        event.kind == "token.budget"
            && event.data["usedTokens"] == 5
            && event.data["status"] == "active"
    }));
    let end = events
        .iter()
        .find(|event| event.kind == "turn.end")
        .unwrap();
    assert_eq!(end.data["status"], "cancelled");
}

#[tokio::test]
async fn unknown_usage_skips_accounting_but_the_turn_continues() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let workspace = runtime
        .workspaces
        .create(&source, None, harness_contracts::ExecutionMode::Replica)
        .unwrap();
    let session = runtime
        .store
        .create_session(&workspace.id, "missing usage")
        .await
        .unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            ModelAnswer {
                calls: vec![ToolCall {
                    id: "todo-1".into(),
                    name: "todo_write".into(),
                    arguments: json!({"items":[{"content":"step","status":"pending","activeForm":"step"}]}),
                    unparsed_arguments: None,
                }],
                usage: json!({"unknown_tokens":10}),
                ..Default::default()
            },
            ModelAnswer {
                content: "usage missing".into(),
                usage: json!({"prompt_tokens":2,"completion_tokens":3}),
                ..Default::default()
            },
        ])),
        requests: Mutex::new(vec![]),
    });

    runtime
        .clone()
        .run_session(session.id.clone(), "turn".into(), provider.clone())
        .await
        .unwrap();

    assert_eq!(provider.requests.lock().unwrap().len(), 2);
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    let budget = events
        .iter()
        .rev()
        .find(|e| e.kind == "token.budget")
        .unwrap();
    assert_eq!(budget.data["usedTokens"], 5);
    assert_eq!(budget.data["usageIncomplete"], true);
    let end = events.iter().rev().find(|e| e.kind == "turn.end").unwrap();
    assert_eq!(end.data["status"], "completed");
}

#[tokio::test]
async fn unknown_usage_skips_the_auto_compaction_check_and_keeps_running() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let workspace = runtime
        .workspaces
        .create(&source, None, harness_contracts::ExecutionMode::Replica)
        .unwrap();
    let session = runtime
        .store
        .create_session(&workspace.id, "missing usage")
        .await
        .unwrap();
    let provider = Arc::new(WindowedRecorded {
        window: 100,
        answers: Mutex::new(VecDeque::from([
            ModelAnswer {
                calls: vec![ToolCall {
                    id: "todo-1".into(),
                    name: "todo_write".into(),
                    arguments: json!({"items":[{"content":"step","status":"pending","activeForm":"step"}]}),
                    unparsed_arguments: None,
                }],
                usage: json!({"unknown_tokens":10}),
                ..Default::default()
            },
            ModelAnswer {
                content: "usage missing".into(),
                usage: json!({"prompt_tokens":2,"completion_tokens":3}),
                ..Default::default()
            },
        ])),
        requests: Mutex::new(vec![]),
    });

    runtime
        .clone()
        .run_session(session.id.clone(), "turn".into(), provider.clone())
        .await
        .unwrap();

    assert_eq!(provider.requests.lock().unwrap().len(), 2);
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    let end = events.iter().rev().find(|e| e.kind == "turn.end").unwrap();
    assert_eq!(end.data["status"], "completed");
}

#[tokio::test]
async fn token_budget_limit_defaults_persists_and_rejects_zero() {
    let temp = tempfile::tempdir().unwrap();
    let data_dir = temp.path().join("host");
    let runtime = Runtime::open(data_dir.clone()).await.unwrap();
    assert_eq!(runtime.token_budget_limit().await.unwrap(), 1_000_000);
    runtime.set_token_budget_limit(42).await.unwrap();
    assert_eq!(
        runtime.set_token_budget_limit(0).await.unwrap_err().code,
        "TOKEN_BUDGET_LIMIT"
    );
    drop(runtime);

    let reopened = Runtime::open(data_dir).await.unwrap();
    assert_eq!(reopened.token_budget_limit().await.unwrap(), 42);
}

#[tokio::test]
async fn denied_write_is_logged_without_mutating_the_replica() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let workspace = runtime
        .workspaces
        .create(&source, None, harness_contracts::ExecutionMode::Replica)
        .unwrap();
    let session = runtime
        .store
        .create_session(&workspace.id, "deny")
        .await
        .unwrap();
    let model = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call("c1", "write", json!({"path":"a.txt","content":"denied"})),
            ModelAnswer::default(),
        ])),
        requests: Mutex::new(vec![]),
    });
    let task = tokio::spawn(runtime.clone().run_session(
        session.id.clone(),
        "try write".into(),
        model,
    ));
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            if let Some(r) = runtime.approvals.list().first() {
                runtime.approvals.resolve(&r.id, false).unwrap();
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    task.await.unwrap().unwrap();
    assert!(
        !std::path::Path::new(&workspace.replica_path)
            .join("a.txt")
            .exists()
    );
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    assert!(events.iter().any(|e| {
        e.kind == "tool.result"
            && e.data["isError"] == true
            && e.data["content"]
                .as_str()
                .unwrap()
                .contains("APPROVAL_DENIED")
    }));
}

#[tokio::test]
async fn duplicate_tool_ids_are_rejected_before_settling_assistant_history() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let w = runtime
        .workspaces
        .create(&source, None, harness_contracts::ExecutionMode::Replica)
        .unwrap();
    let s = runtime
        .store
        .create_session(&w.id, "duplicate")
        .await
        .unwrap();
    let c = ToolCall {
        id: "same".into(),
        name: "list_files".into(),
        arguments: json!({}),
        unparsed_arguments: None,
    };
    let model = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([ModelAnswer {
            calls: vec![c.clone(), c],
            ..Default::default()
        }])),
        requests: Mutex::new(vec![]),
    });
    assert!(
        runtime
            .clone()
            .run_session(s.id.clone(), "test".into(), model)
            .await
            .is_err()
    );
    let events = runtime.store.events(&s.id, 0).await.unwrap();
    assert!(!events.iter().any(|e| e.kind == "assistant.message"));
    assert!(events.iter().any(|e| e.kind == "assistant.attempt"));
}

struct WritesThenWaits;
#[async_trait]
impl harness_runtime::ExternalTool for WritesThenWaits {
    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: "test_side_effect".into(),
            description: "test".into(),
            parameters: json!({"type":"object"}),
        }
    }
    fn requires_approval(&self) -> bool {
        false
    }
    async fn execute(
        &self,
        context: harness_runtime::ToolContext,
        _: Value,
        cancel: CancellationToken,
    ) -> AppResult<ToolResult> {
        std::fs::write(context.root.join("effect.txt"), "already happened").unwrap();
        cancel.cancelled().await;
        Err(AppError::new("CANCELLED", "cancelled after writing"))
    }
}

#[tokio::test]
async fn cancelling_after_side_effect_records_unknown_outcome_and_releases_lease() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let w = runtime
        .workspaces
        .create(&source, None, harness_contracts::ExecutionMode::Replica)
        .unwrap();
    let s = runtime.store.create_session(&w.id, "cancel").await.unwrap();
    let _guard = runtime.register_tool(Arc::new(WritesThenWaits)).unwrap();
    let model = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([call("c1", "test_side_effect", json!({}))])),
        requests: Mutex::new(vec![]),
    });
    let task = tokio::spawn(
        runtime
            .clone()
            .run_session(s.id.clone(), "test".into(), model),
    );
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while !std::path::Path::new(&w.replica_path)
            .join("effect.txt")
            .exists()
        {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    runtime.cancel(&s.id);
    assert!(task.await.unwrap().is_err());
    let events = runtime.store.events(&s.id, 0).await.unwrap();
    assert!(
        events
            .iter()
            .any(|e| e.kind == "tool.result" && e.data["status"] == "unknown")
    );
    assert!(runtime.workspaces.diff(&w.id).is_ok());
}

#[tokio::test]
async fn attachments_enter_model_history_and_spilled_output_is_readable_after_restart() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source");
    std::fs::create_dir(&source).unwrap();
    let huge = "完整输出".repeat(10000);
    std::fs::write(source.join("large.txt"), &huge).unwrap();
    let data = dir.path().join("host");
    let runtime = Runtime::open(data.clone()).await.unwrap();
    let w = runtime
        .workspaces
        .create(&source, None, harness_contracts::ExecutionMode::Replica)
        .unwrap();
    let s = runtime
        .store
        .create_session(&w.id, "artifacts")
        .await
        .unwrap();
    let private = dir.path().join("private-host-path.txt");
    std::fs::write(&private, "附件说明").unwrap();
    let meta = runtime.artifact_import(&s.id, &private).await.unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call(
                "attached",
                "read_artifact",
                json!({"hash":meta.hash,"offset":0,"length":32768}),
            ),
            call("large", "read", json!({"path":"large.txt"})),
            ModelAnswer::default(),
        ])),
        requests: Mutex::new(vec![]),
    });
    runtime
        .clone()
        .run_session_with_attachments(
            s.id.clone(),
            "检查附件".into(),
            provider.clone(),
            vec![meta.hash.clone()],
            vec![],
        )
        .await
        .unwrap();
    {
        let requests = provider.requests.lock().unwrap();
        let history = serde_json::to_string(&requests[0]).unwrap();
        assert!(history.contains(&meta.hash));
        assert!(history.contains("private-host-path.txt"));
        assert!(!history.contains(&private.to_string_lossy().replace('\\', "\\\\")));
        assert!(
            requests[1]
                .iter()
                .any(|m| m.role == MessageRole::Tool && m.content.contains("附件说明"))
        );
    }
    let events = runtime.store.events(&s.id, 0).await.unwrap();
    let artifact = events
        .iter()
        .find(|e| e.kind == "tool.result" && e.data["callId"] == "large")
        .unwrap()
        .data["artifact"]
        .clone();
    assert_eq!(artifact["size"], huge.len());
    let hash = artifact["hash"].as_str().unwrap().to_owned();
    drop(runtime);
    let runtime = Runtime::open(data).await.unwrap();
    let chunk = runtime.artifact_read(&s.id, &hash, 0, 32768).await.unwrap();
    assert!(huge.starts_with(&chunk.content));
    assert!(chunk.next_offset.is_some());
    let replay_provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call(
                "spill-read",
                "read_artifact",
                json!({"hash":hash,"offset":0,"length":32768}),
            ),
            ModelAnswer::default(),
        ])),
        requests: Mutex::new(vec![]),
    });
    runtime
        .clone()
        .run_session(
            s.id.clone(),
            "继续读取完整输出".into(),
            replay_provider.clone(),
        )
        .await
        .unwrap();
    assert!(
        replay_provider.requests.lock().unwrap()[1]
            .iter()
            .any(|m| m.role == MessageRole::Tool && m.content.contains("完整输出"))
    );
    let other = runtime.store.create_session(&w.id, "other").await.unwrap();
    assert!(
        runtime
            .artifact_read(&other.id, &hash, 0, 32768)
            .await
            .is_err()
    );
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([ModelAnswer::default()])),
        requests: Mutex::new(vec![]),
    });
    assert!(
        runtime
            .clone()
            .run_session_with_attachments(
                other.id.clone(),
                "steal".into(),
                provider,
                vec![meta.hash],
                vec![]
            )
            .await
            .is_err()
    );
    assert!(
        !runtime
            .store
            .events(&other.id, 0)
            .await
            .unwrap()
            .iter()
            .any(|e| e.kind == "user.message")
    );
}

#[tokio::test]
async fn skills_catalog_enters_system_prompt_and_mention_injects_body() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    let skill_dir = source.join(".agents").join("skills").join("review");
    std::fs::create_dir_all(&skill_dir).unwrap();
    std::fs::write(
        skill_dir.join("SKILL.md"),
        "---\nname: review\ndescription: 代码审查流程\n---\n审查正文内容",
    )
    .unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let workspace = runtime
        .workspaces
        .create(&source, None, harness_contracts::ExecutionMode::Replica)
        .unwrap();
    let session = runtime
        .store
        .create_session(&workspace.id, "skills")
        .await
        .unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([ModelAnswer {
            content: "ok".into(),
            ..Default::default()
        }])),
        requests: Mutex::new(vec![]),
    });
    runtime
        .clone()
        .run_session(
            session.id.clone(),
            "请 $review 审查，注意 $PATH 是环境变量".into(),
            provider.clone(),
        )
        .await
        .unwrap();
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    let loaded: Vec<_> = events.iter().filter(|e| e.kind == "skill.loaded").collect();
    assert_eq!(loaded.len(), 1, "$PATH 不在技能名单不注入");
    assert_eq!(loaded[0].data["name"], "review");
    assert_eq!(
        loaded[0].data["content"], "审查正文内容",
        "正文剥离 frontmatter"
    );
    let requests = provider.requests.lock().unwrap();
    assert_eq!(requests.len(), 1);
    let system = requests[0]
        .iter()
        .find(|m| m.role == MessageRole::System)
        .unwrap();
    assert!(system.content.contains("## 可用技能"));
    assert!(system.content.contains("- review: 代码审查流程"));
    assert!(system.content.contains("使用规则"));
    assert!(
        !system.content.contains("可按需读取的技能"),
        "旧裸路径清单已被 catalog 取代"
    );
    assert!(
        requests[0]
            .iter()
            .any(|m| m.role == MessageRole::User && m.content.contains("<skill name=\"review\""))
    );
}

#[tokio::test]
async fn global_agents_md_enters_system_prompt_before_project() {
    let temp = tempfile::tempdir().unwrap();
    let host = temp.path().join("host");
    std::fs::create_dir(&host).unwrap();
    std::fs::write(host.join("AGENTS.md"), "全局指令标记：回答一律使用中文。").unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    std::fs::write(
        source.join("AGENTS.md"),
        "项目级指令标记：缩进统一使用空格。",
    )
    .unwrap();
    let runtime = Runtime::open(host.clone()).await.unwrap();
    let workspace = runtime
        .workspaces
        .create(&source, None, harness_contracts::ExecutionMode::Replica)
        .unwrap();
    let session = runtime
        .store
        .create_session(&workspace.id, "agents-md")
        .await
        .unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([ModelAnswer {
            content: "ok".into(),
            ..Default::default()
        }])),
        requests: Mutex::new(vec![]),
    });
    runtime
        .clone()
        .run_session(session.id.clone(), "你好".into(), provider.clone())
        .await
        .unwrap();
    let requests = provider.requests.lock().unwrap();
    let system = requests[0]
        .iter()
        .find(|m| m.role == MessageRole::System)
        .unwrap();
    assert!(
        system.content.contains("全局指令标记：回答一律使用中文。"),
        "数据目录下的全局 AGENTS.md 应注入系统提示"
    );
    assert!(
        system
            .content
            .contains("项目级指令标记：缩进统一使用空格。"),
        "项目级 AGENTS.md 注入不受影响"
    );
    let global_pos = system.content.find("全局指令标记").unwrap();
    let project_pos = system.content.find("项目级指令标记").unwrap();
    assert!(global_pos < project_pos, "全局指令应先于项目级指令注入");
    assert!(
        system.content.contains(&format!(
            "{}:",
            runtime.workspaces.data_dir().join("AGENTS.md").display()
        )),
        "全局段落以数据目录下实际路径为标题，与项目级区分"
    );
}

#[tokio::test]
async fn global_agents_md_symlink_is_followed() {
    let temp = tempfile::tempdir().unwrap();
    let host = temp.path().join("host");
    std::fs::create_dir(&host).unwrap();
    let target = temp.path().join("global-instructions.md");
    std::fs::write(&target, "符号链接指令标记：回答一律使用中文。").unwrap();
    if !create_file_symlink(&target, &host.join("AGENTS.md")) {
        eprintln!("跳过：当前环境无法创建文件符号链接");
        return;
    }
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    let runtime = Runtime::open(host).await.unwrap();
    let workspace = runtime
        .workspaces
        .create(&source, None, harness_contracts::ExecutionMode::Replica)
        .unwrap();
    let session = runtime
        .store
        .create_session(&workspace.id, "agents-md")
        .await
        .unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([ModelAnswer {
            content: "ok".into(),
            ..Default::default()
        }])),
        requests: Mutex::new(vec![]),
    });
    runtime
        .clone()
        .run_session(session.id.clone(), "你好".into(), provider.clone())
        .await
        .unwrap();
    let requests = provider.requests.lock().unwrap();
    let system = requests[0]
        .iter()
        .find(|m| m.role == MessageRole::System)
        .unwrap();
    assert!(
        system
            .content
            .contains("符号链接指令标记：回答一律使用中文。"),
        "全局 AGENTS.md 为符号链接时应跟随读取并注入"
    );
}

/// 尝试创建文件符号链接；Windows 无开发者模式或管理员权限时返回 false，用例跳过。
fn create_file_symlink(target: &std::path::Path, link: &std::path::Path) -> bool {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link).is_ok()
    }
    #[cfg(windows)]
    {
        std::os::windows::fs::symlink_file(target, link).is_ok()
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (target, link);
        false
    }
}

#[tokio::test]
async fn global_agents_md_truncated_at_32000_chars() {
    let temp = tempfile::tempdir().unwrap();
    let host = temp.path().join("host");
    std::fs::create_dir(&host).unwrap();
    let mut text = "甲".repeat(32_001);
    text.push_str("截断哨兵乙");
    std::fs::write(host.join("AGENTS.md"), text).unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    let runtime = Runtime::open(host).await.unwrap();
    let workspace = runtime
        .workspaces
        .create(&source, None, harness_contracts::ExecutionMode::Replica)
        .unwrap();
    let session = runtime
        .store
        .create_session(&workspace.id, "agents-md")
        .await
        .unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([ModelAnswer {
            content: "ok".into(),
            ..Default::default()
        }])),
        requests: Mutex::new(vec![]),
    });
    runtime
        .clone()
        .run_session(session.id.clone(), "你好".into(), provider.clone())
        .await
        .unwrap();
    let requests = provider.requests.lock().unwrap();
    let system = requests[0]
        .iter()
        .find(|m| m.role == MessageRole::System)
        .unwrap();
    assert_eq!(
        system.content.matches('甲').count(),
        32_000,
        "前 32000 字符保留"
    );
    assert!(
        !system.content.contains('乙'),
        "超出 32000 字符的内容被截断"
    );
}

#[tokio::test]
async fn global_agents_md_missing_or_empty_is_silent() {
    let temp = tempfile::tempdir().unwrap();
    let host = temp.path().join("host");
    std::fs::create_dir(&host).unwrap();
    std::fs::write(host.join("AGENTS.md"), "   \n").unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    let runtime = Runtime::open(host.clone()).await.unwrap();
    let workspace = runtime
        .workspaces
        .create(&source, None, harness_contracts::ExecutionMode::Replica)
        .unwrap();
    let session = runtime
        .store
        .create_session(&workspace.id, "agents-md")
        .await
        .unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([ModelAnswer {
            content: "ok".into(),
            ..Default::default()
        }])),
        requests: Mutex::new(vec![]),
    });
    runtime
        .clone()
        .run_session(session.id.clone(), "你好".into(), provider.clone())
        .await
        .unwrap();
    let requests = provider.requests.lock().unwrap();
    let system = requests[0]
        .iter()
        .find(|m| m.role == MessageRole::System)
        .unwrap();
    assert!(
        !system.content.contains(&format!(
            "{}:",
            runtime.workspaces.data_dir().join("AGENTS.md").display()
        )),
        "全局 AGENTS.md 为空白内容时不注入空段落"
    );
}

// ===== 工作区记忆（自动记忆）=====

/// 工作区记忆目录：<数据目录>/workspaces/<workspace_id>/memory。
fn memory_dir(runtime: &Runtime, workspace_id: &str) -> std::path::PathBuf {
    runtime
        .workspaces
        .data_dir()
        .join("workspaces")
        .join(workspace_id)
        .join("memory")
}

#[tokio::test]
async fn workspace_memory_index_is_injected_by_default() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let workspace = runtime
        .workspaces
        .create(&source, None, harness_contracts::ExecutionMode::Replica)
        .unwrap();
    assert!(
        runtime.auto_memory_enabled().await.unwrap(),
        "自动记忆默认开启"
    );
    let dir = memory_dir(&runtime, &workspace.id);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("MEMORY.md"),
        "- [构建命令](build.md) — cargo test 跑全部测试\n",
    )
    .unwrap();
    let session = runtime
        .store
        .create_session(&workspace.id, "memory")
        .await
        .unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([ModelAnswer {
            content: "ok".into(),
            ..Default::default()
        }])),
        requests: Mutex::new(vec![]),
    });
    runtime
        .clone()
        .run_session(session.id.clone(), "你好".into(), provider.clone())
        .await
        .unwrap();
    let requests = provider.requests.lock().unwrap();
    let system = requests[0]
        .iter()
        .find(|m| m.role == MessageRole::System)
        .unwrap();
    assert!(
        system.content.contains("工作区记忆"),
        "开启自动记忆时应注入记忆段落标题"
    );
    assert!(
        system.content.contains("构建命令"),
        "MEMORY.md 索引内容应进入系统提示"
    );
}

#[tokio::test]
async fn workspace_memory_disabled_is_not_injected() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let workspace = runtime
        .workspaces
        .create(&source, None, harness_contracts::ExecutionMode::Replica)
        .unwrap();
    let dir = memory_dir(&runtime, &workspace.id);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("MEMORY.md"),
        "- [构建命令](build.md) — cargo test\n",
    )
    .unwrap();
    runtime.set_auto_memory(false).await.unwrap();
    let session = runtime
        .store
        .create_session(&workspace.id, "memory-off")
        .await
        .unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([ModelAnswer {
            content: "ok".into(),
            ..Default::default()
        }])),
        requests: Mutex::new(vec![]),
    });
    runtime
        .clone()
        .run_session(session.id.clone(), "你好".into(), provider.clone())
        .await
        .unwrap();
    let requests = provider.requests.lock().unwrap();
    let system = requests[0]
        .iter()
        .find(|m| m.role == MessageRole::System)
        .unwrap();
    assert!(
        !system.content.contains("构建命令"),
        "关闭自动记忆后不应注入记忆段落"
    );
}

#[tokio::test]
async fn memory_write_persists_without_approval() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let workspace = runtime
        .workspaces
        .create(&source, None, harness_contracts::ExecutionMode::Replica)
        .unwrap();
    let session = runtime
        .store
        .create_session(&workspace.id, "memory-write")
        .await
        .unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call(
                "m1",
                "memory_write",
                json!({"content": "# Memory Index\n\n- [用户偏好](user.md) — 回答使用中文\n"}),
            ),
            ModelAnswer {
                content: "done".into(),
                ..Default::default()
            },
        ])),
        requests: Mutex::new(vec![]),
    });
    runtime
        .clone()
        .run_session(session.id.clone(), "记住偏好".into(), provider.clone())
        .await
        .unwrap();
    let saved = std::fs::read_to_string(memory_dir(&runtime, &workspace.id).join("MEMORY.md"))
        .expect("memory_write 应落盘 MEMORY.md");
    assert!(saved.contains("用户偏好"));
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    let result = events
        .iter()
        .find(|event| event.kind == "tool.result" && event.data["name"] == "memory_write")
        .expect("应有 memory_write 结果");
    assert_eq!(result.data["isError"], false);
    assert!(
        !events.iter().any(|event| event.kind == "approval.request"),
        "memory_write 不应产生审批请求（免审批）"
    );
}

#[tokio::test]
async fn memory_write_is_rejected_for_no_project_session() {
    let temp = tempfile::tempdir().unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let session = runtime
        .store
        .create_session("", "no-project")
        .await
        .unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call("m1", "memory_write", json!({"content": "x"})),
            ModelAnswer {
                content: "done".into(),
                ..Default::default()
            },
        ])),
        requests: Mutex::new(vec![]),
    });
    runtime
        .clone()
        .run_session(session.id.clone(), "hi".into(), provider)
        .await
        .unwrap();
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    let result = events
        .iter()
        .find(|event| event.kind == "tool.result" && event.data["name"] == "memory_write")
        .expect("应有 memory_write 结果");
    assert_eq!(result.data["isError"], true);
    assert!(
        !runtime
            .workspaces
            .data_dir()
            .join("workspaces")
            .join("memory")
            .exists(),
        "无项目会话不应产生记忆文件"
    );
}

#[tokio::test]
async fn memory_write_rejects_oversized_content() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let workspace = runtime
        .workspaces
        .create(&source, None, harness_contracts::ExecutionMode::Replica)
        .unwrap();
    let session = runtime
        .store
        .create_session(&workspace.id, "memory-oversize")
        .await
        .unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call(
                "m1",
                "memory_write",
                json!({"content": "甲".repeat(64 * 1024 + 1)}),
            ),
            ModelAnswer {
                content: "done".into(),
                ..Default::default()
            },
        ])),
        requests: Mutex::new(vec![]),
    });
    runtime
        .clone()
        .run_session(session.id.clone(), "写记忆".into(), provider)
        .await
        .unwrap();
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    let result = events
        .iter()
        .find(|event| event.kind == "tool.result" && event.data["name"] == "memory_write")
        .expect("应有 memory_write 结果");
    assert_eq!(result.data["isError"], true);
    assert!(
        !memory_dir(&runtime, &workspace.id)
            .join("MEMORY.md")
            .exists(),
        "超限写入不应落盘"
    );
}

#[tokio::test]
async fn memory_is_not_injected_into_subagent_system_prompt() {
    // 主对话的自动记忆不加载到子代理。
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let workspace = runtime
        .workspaces
        .create(&source, None, harness_contracts::ExecutionMode::Replica)
        .unwrap();
    let dir = memory_dir(&runtime, &workspace.id);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("MEMORY.md"), "- [偏好](user.md) — 中文回答\n").unwrap();
    let session = runtime
        .store
        .create_session(&workspace.id, "parent")
        .await
        .unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call("s1", "agent_spawn", json!({"task": "子任务"})),
            ModelAnswer {
                content: "父完成".into(),
                ..Default::default()
            },
            ModelAnswer {
                content: "子完成".into(),
                ..Default::default()
            },
        ])),
        requests: Mutex::new(vec![]),
    });
    let runtime_for_run = runtime.clone();
    let provider_for_run = provider.clone();
    let session_id = session.id.clone();
    let task = tokio::spawn(async move {
        runtime_for_run
            .run_session(session_id, "派个子任务".into(), provider_for_run.clone())
            .await
    });
    // agent_spawn 需要审批：后台自动批准。
    let runtime_for_approval = runtime.clone();
    let approve = tokio::spawn(async move {
        for _ in 0..300 {
            let pending = runtime_for_approval.approvals.list();
            if let Some(request) = pending.first()
                && request.tool == "agent_spawn"
            {
                runtime_for_approval
                    .approvals
                    .resolve(&request.id, true)
                    .unwrap();
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        panic!("未出现 agent_spawn 审批请求");
    });
    approve.await.unwrap();
    task.await.unwrap().unwrap();
    // 等待子代理发出至少一个请求。
    let provider_for_wait = provider.clone();
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            let ready = provider_for_wait.requests.lock().unwrap().len() >= 3;
            if ready {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("子代理应发出请求");
    let requests = provider.requests.lock().unwrap();
    let parent_system = requests[0]
        .iter()
        .find(|m| m.role == MessageRole::System)
        .unwrap();
    assert!(
        parent_system.content.contains("偏好"),
        "父会话系统提示应注入记忆"
    );
    // 子代理请求以 task 文本作为首条用户消息，据此与父会话的后续请求区分。
    let child_requests: Vec<&Vec<ModelMessage>> = requests
        .iter()
        .filter(|messages| {
            messages
                .iter()
                .any(|m| m.role == MessageRole::User && m.content == "子任务")
        })
        .collect();
    assert!(!child_requests.is_empty(), "应捕获子代理的请求");
    for messages in child_requests {
        let system = messages
            .iter()
            .find(|m| m.role == MessageRole::System)
            .expect("子代理请求应带 system");
        assert!(
            !system.content.contains("偏好"),
            "子代理系统提示不应注入主对话记忆"
        );
    }
}

#[tokio::test]
async fn disabled_skill_is_absent_from_catalog_and_mention() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    let skill_dir = source
        .join(".agents")
        .join("skills")
        .join("zskills-fixture");
    std::fs::create_dir_all(&skill_dir).unwrap();
    let skill_path = skill_dir.join("SKILL.md");
    std::fs::write(
        &skill_path,
        "---\ndescription: 代码审查流程\n---\n审查正文内容",
    )
    .unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let workspace = runtime
        .workspaces
        .create(&source, None, harness_contracts::ExecutionMode::Replica)
        .unwrap();
    runtime
        .skills
        .set_enabled(".agents/skills/zskills-fixture/SKILL.md", false)
        .await
        .unwrap();
    let session = runtime
        .store
        .create_session(&workspace.id, "disabled")
        .await
        .unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([ModelAnswer::default()])),
        requests: Mutex::new(vec![]),
    });
    runtime
        .clone()
        .run_session(
            session.id.clone(),
            "请 $zskills-fixture 审查".into(),
            provider.clone(),
        )
        .await
        .unwrap();
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    assert!(!events.iter().any(|e| e.kind == "skill.loaded"));
    {
        let requests = provider.requests.lock().unwrap();
        let system = &requests[0]
            .iter()
            .find(|m| m.role == MessageRole::System)
            .unwrap()
            .content;
        assert!(
            !system.contains("zskills-fixture"),
            "禁用的技能不进 catalog（用户级技能可能存在，不整段断言）"
        );
        assert!(!requests[0].iter().any(|m| m.role == MessageRole::User
            && m.content.contains("<skill name=\"zskills-fixture\"")));
    }
    let list = runtime
        .skills
        .list(std::path::Path::new(&workspace.replica_path))
        .await
        .unwrap();
    let fixture = list
        .iter()
        .find(|s| s.path == ".agents/skills/zskills-fixture/SKILL.md")
        .expect("fixture 技能在目录中");
    assert!(!fixture.enabled);
    assert!(skill_path.exists(), "禁用不动文件");
}

/// edit/write 的 tool.result 事件应携带 unified diff（桌面对话流行级差异展示的数据源）。
#[tokio::test]
async fn edit_and_write_results_carry_unified_diff() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    std::fs::write(source.join("a.txt"), "old line\n").unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let workspace = runtime
        .workspaces
        .create(&source, None, harness_contracts::ExecutionMode::Replica)
        .unwrap();
    let session = runtime
        .store
        .create_session(&workspace.id, "diff")
        .await
        .unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call("c1", "read", json!({"path":"a.txt"})),
            call(
                "c2",
                "edit",
                json!({"path":"a.txt","oldText":"old line\n","newText":"new line\n"}),
            ),
            call("c3", "write", json!({"path":"b.txt","content":"created\n"})),
            ModelAnswer {
                content: "finished".into(),
                ..Default::default()
            },
        ])),
        requests: Mutex::new(vec![]),
    });
    let task = tokio::spawn(runtime.clone().run_session(
        session.id.clone(),
        "diff".into(),
        provider.clone(),
    ));
    for _ in 0..2 {
        let pending = tokio::time::timeout(std::time::Duration::from_secs(10), async {
            loop {
                let list = runtime.approvals.list();
                if let Some(r) = list.first() {
                    break r.clone();
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        runtime.approvals.resolve(&pending.id, true).unwrap();
    }
    task.await.unwrap().unwrap();
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    let edit = events
        .iter()
        .find(|e| e.kind == "tool.result" && e.data["name"] == "edit")
        .unwrap();
    assert_eq!(edit.data["isError"], false);
    assert_eq!(edit.data["path"], "a.txt");
    let edit_diff = edit.data["diff"].as_str().unwrap();
    assert!(edit_diff.contains("--- a.txt"));
    assert!(edit_diff.contains("-old line"));
    assert!(edit_diff.contains("+new line"));
    assert!(edit_diff.contains("@@"));
    let write = events
        .iter()
        .find(|e| e.kind == "tool.result" && e.data["name"] == "write")
        .unwrap();
    let write_diff = write.data["diff"].as_str().unwrap();
    assert!(write_diff.contains("--- b.txt"));
    assert!(write_diff.lines().any(|line| line.starts_with("+created")));
    assert!(
        !write_diff
            .lines()
            .any(|line| line.starts_with('-') && !line.starts_with("---")),
        "新建文件的 diff 不应有删除行"
    );
}

#[tokio::test]
async fn failed_edit_result_has_no_diff() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    std::fs::write(source.join("a.txt"), "old line\n").unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let workspace = runtime
        .workspaces
        .create(&source, None, harness_contracts::ExecutionMode::Replica)
        .unwrap();
    let session = runtime
        .store
        .create_session(&workspace.id, "conflict")
        .await
        .unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call("c1", "read", json!({"path":"a.txt"})),
            call(
                "c2",
                "edit",
                json!({"path":"a.txt","oldText":"missing\n","newText":"x\n"}),
            ),
            ModelAnswer {
                content: "finished".into(),
                ..Default::default()
            },
        ])),
        requests: Mutex::new(vec![]),
    });
    let task = tokio::spawn(runtime.clone().run_session(
        session.id.clone(),
        "conflict".into(),
        provider.clone(),
    ));
    let pending = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            let list = runtime.approvals.list();
            if let Some(r) = list.first() {
                break r.clone();
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    runtime.approvals.resolve(&pending.id, true).unwrap();
    task.await.unwrap().unwrap();
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    let edit = events
        .iter()
        .find(|e| e.kind == "tool.result" && e.data["name"] == "edit")
        .unwrap();
    assert_eq!(edit.data["isError"], true);
    assert_eq!(edit.data["status"], "error");
    assert!(edit.data["diff"].is_null(), "失败结果不应携带 diff");
}

/// CRLF 文件上用 LF 行尾的待替换文本编辑：按行内容命中，写回保持 CRLF。
#[tokio::test]
async fn edit_on_crlf_file_matches_lf_text_and_preserves_crlf() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    std::fs::write(source.join("a.txt"), "first\r\nsecond\r\n").unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let workspace = runtime
        .workspaces
        .create(&source, None, harness_contracts::ExecutionMode::Replica)
        .unwrap();
    let session = runtime
        .store
        .create_session(&workspace.id, "crlf")
        .await
        .unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call("c1", "read", json!({"path":"a.txt"})),
            call(
                "c2",
                "edit",
                json!({"path":"a.txt","oldText":"first\nsecond\n","newText":"alpha\nbeta\n"}),
            ),
            ModelAnswer {
                content: "finished".into(),
                ..Default::default()
            },
        ])),
        requests: Mutex::new(vec![]),
    });
    let task = tokio::spawn(runtime.clone().run_session(
        session.id.clone(),
        "crlf".into(),
        provider.clone(),
    ));
    let pending = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            let list = runtime.approvals.list();
            if let Some(r) = list.first() {
                break r.clone();
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    runtime.approvals.resolve(&pending.id, true).unwrap();
    task.await.unwrap().unwrap();
    let bytes =
        std::fs::read(std::path::PathBuf::from(&workspace.replica_path).join("a.txt")).unwrap();
    assert_eq!(bytes, b"alpha\r\nbeta\r\n");
}

/// 带UTF-8 BOM 的文件：read 对模型隐藏 BOM，编辑写回时 BOM 原样保留。
#[tokio::test]
async fn edit_and_read_keep_utf8_bom_roundtrip() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    std::fs::write(source.join("b.txt"), b"\xEF\xBB\xBFhello\r\nworld\r\n").unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let workspace = runtime
        .workspaces
        .create(&source, None, harness_contracts::ExecutionMode::Replica)
        .unwrap();
    let session = runtime
        .store
        .create_session(&workspace.id, "bom")
        .await
        .unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call("c1", "read", json!({"path":"b.txt"})),
            call(
                "c2",
                "edit",
                json!({"path":"b.txt","oldText":"hello\n","newText":"hi\n"}),
            ),
            ModelAnswer {
                content: "finished".into(),
                ..Default::default()
            },
        ])),
        requests: Mutex::new(vec![]),
    });
    let task = tokio::spawn(runtime.clone().run_session(
        session.id.clone(),
        "bom".into(),
        provider.clone(),
    ));
    let pending = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            let list = runtime.approvals.list();
            if let Some(r) = list.first() {
                break r.clone();
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    runtime.approvals.resolve(&pending.id, true).unwrap();
    task.await.unwrap().unwrap();
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    let read = events
        .iter()
        .find(|e| e.kind == "tool.result" && e.data["name"] == "read")
        .unwrap();
    assert_eq!(read.data["content"], "hello\r\nworld\r\n");
    let bytes =
        std::fs::read(std::path::PathBuf::from(&workspace.replica_path).join("b.txt")).unwrap();
    assert_eq!(bytes, b"\xEF\xBB\xBFhi\r\nworld\r\n");
}

/// write 全量重写已有文件时按原文件行尾回写。
#[tokio::test]
async fn write_rewrites_existing_file_with_original_line_endings() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    std::fs::write(source.join("w.txt"), "a\r\nb\r\n").unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let workspace = runtime
        .workspaces
        .create(&source, None, harness_contracts::ExecutionMode::Replica)
        .unwrap();
    let session = runtime
        .store
        .create_session(&workspace.id, "write-crlf")
        .await
        .unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call("c1", "read", json!({"path":"w.txt"})),
            call("c2", "write", json!({"path":"w.txt","content":"x\ny\nz\n"})),
            ModelAnswer {
                content: "finished".into(),
                ..Default::default()
            },
        ])),
        requests: Mutex::new(vec![]),
    });
    let task = tokio::spawn(runtime.clone().run_session(
        session.id.clone(),
        "write-crlf".into(),
        provider.clone(),
    ));
    let pending = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            let list = runtime.approvals.list();
            if let Some(r) = list.first() {
                break r.clone();
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    runtime.approvals.resolve(&pending.id, true).unwrap();
    task.await.unwrap().unwrap();
    let bytes =
        std::fs::read(std::path::PathBuf::from(&workspace.replica_path).join("w.txt")).unwrap();
    assert_eq!(bytes, b"x\r\ny\r\nz\r\n");
}

/// 非 UTF-8 编码的文件读取以 INVALID_ENCODING 明确报错，不做有损转码。
#[tokio::test]
async fn read_reports_invalid_encoding() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    // GBK 编码的中文文本字节序列。
    std::fs::write(source.join("g.txt"), [0xD6u8, 0xD0, 0xCE, 0xC4]).unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let workspace = runtime
        .workspaces
        .create(&source, None, harness_contracts::ExecutionMode::Replica)
        .unwrap();
    let session = runtime
        .store
        .create_session(&workspace.id, "encoding")
        .await
        .unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call("c1", "read", json!({"path":"g.txt"})),
            ModelAnswer {
                content: "finished".into(),
                ..Default::default()
            },
        ])),
        requests: Mutex::new(vec![]),
    });
    runtime
        .clone()
        .run_session(session.id.clone(), "encoding".into(), provider.clone())
        .await
        .unwrap();
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    let read = events
        .iter()
        .find(|e| e.kind == "tool.result" && e.data["name"] == "read")
        .unwrap();
    assert_eq!(read.data["isError"], true);
    assert_eq!(read.data["status"], "error");
    let content = read.data["content"].as_str().unwrap();
    assert!(content.contains("INVALID_ENCODING"), "实际错误: {content}");
    assert!(content.contains("UTF-8"), "实际错误: {content}");
}

#[tokio::test]
async fn todo_write_rejects_invalid_items_without_persisting_state() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let workspace = runtime
        .workspaces
        .create(&source, None, harness_contracts::ExecutionMode::Replica)
        .unwrap();
    let session = runtime
        .store
        .create_session(&workspace.id, "todo")
        .await
        .unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call(
                "todo-1",
                "todo_write",
                json!({"items": [{"content": "缺少状态与进行时标签"}]}),
            ),
            ModelAnswer {
                content: "已收到校验失败".into(),
                ..Default::default()
            },
        ])),
        requests: Mutex::new(vec![]),
    });

    runtime
        .clone()
        .run_session(session.id.clone(), "记录待办".into(), provider.clone())
        .await
        .unwrap();

    let events = runtime.store.events(&session.id, 0).await.unwrap();
    // 校验失败：不落 todo.state，模型收到可自愈的 is_error 结果，回合正常结束。
    assert!(!events.iter().any(|event| event.kind == "todo.state"));
    let failed = events
        .iter()
        .find(|event| event.kind == "tool.result" && event.data["isError"] == true)
        .expect("应有 is_error 的工具结果");
    assert_eq!(failed.data["status"], "error");
    // 拦截可能发生在 schema 校验层或执行层校验，两条防线都算修复生效。
    let message = failed.data["content"].as_str().unwrap();
    assert!(message.contains("JSON Schema") || message.contains("TODO_INVALID"));
}

#[tokio::test]
async fn todo_write_persists_claude_code_style_items() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let workspace = runtime
        .workspaces
        .create(&source, None, harness_contracts::ExecutionMode::Replica)
        .unwrap();
    let session = runtime
        .store
        .create_session(&workspace.id, "todo")
        .await
        .unwrap();
    let items = json!({
        "items": [
            {"content": "梳理结构", "status": "completed", "activeForm": "梳理结构中"},
            {"content": "补充测试", "status": "in_progress", "activeForm": "补充测试中"},
            {"content": "写文档", "status": "pending", "activeForm": "整理文档中"}
        ]
    });
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call("todo-1", "todo_write", items.clone()),
            ModelAnswer {
                content: "清单已更新".into(),
                ..Default::default()
            },
        ])),
        requests: Mutex::new(vec![]),
    });

    runtime
        .clone()
        .run_session(session.id.clone(), "记录待办".into(), provider.clone())
        .await
        .unwrap();

    let events = runtime.store.events(&session.id, 0).await.unwrap();
    let state = events
        .iter()
        .find(|event| event.kind == "todo.state")
        .expect("合法清单应落 todo.state");
    assert_eq!(state.data, items);
    let result = events
        .iter()
        .find(|event| event.kind == "tool.result" && event.data["name"] == "todo_write")
        .expect("应有 todo_write 结果");
    assert_eq!(result.data["isError"], false);
}

#[tokio::test]
async fn unparsed_tool_arguments_fail_the_call_without_executing() {
    // 模型返回的工具参数拼不成合法 JSON 时：单次调用报错、工具不执行，
    // 回合继续；原始文本只出现在错误结果里，历史投影仍是无害空对象。
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let workspace = runtime
        .workspaces
        .create(&source, None, harness_contracts::ExecutionMode::Replica)
        .unwrap();
    let session = runtime
        .store
        .create_session(&workspace.id, "tools")
        .await
        .unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            ModelAnswer {
                calls: vec![ToolCall {
                    id: "call_bad".into(),
                    name: "read".into(),
                    arguments: json!({}),
                    unparsed_arguments: Some("{\"path\": ".into()),
                }],
                ..Default::default()
            },
            ModelAnswer {
                content: "done".into(),
                ..Default::default()
            },
        ])),
        requests: Mutex::new(vec![]),
    });

    runtime
        .clone()
        .run_session(session.id.clone(), "解析失败参数".into(), provider.clone())
        .await
        .unwrap();

    let events = runtime.store.events(&session.id, 0).await.unwrap();
    let result = events
        .iter()
        .find(|event| event.kind == "tool.result")
        .expect("应有工具结果");
    assert_eq!(result.data["isError"], true);
    assert_eq!(result.data["status"], "error");
    let message = result.data["content"].as_str().unwrap();
    assert!(message.contains("无法解析"), "{}", message);
    assert!(message.contains("{\"path\": "), "{}", message);
    // 事件与持久化只保留空对象参数，原始文本不进入 tool.call 事件。
    let call = events
        .iter()
        .find(|event| event.kind == "tool.call")
        .expect("应有工具调用");
    assert_eq!(call.data["arguments"], json!({}));
    assert!(call.data.get("unparsedArguments").is_none());
    // 下一轮请求的历史投影：助手消息的工具参数是无害空对象。
    let requests = provider.requests.lock().unwrap();
    assert_eq!(requests.len(), 2, "回合应继续到第二次模型请求");
    let assistant = requests[1]
        .iter()
        .find(|m| m.role == MessageRole::Assistant)
        .expect("第二请求应含助手消息");
    assert_eq!(assistant.tool_calls[0].arguments, json!({}));
}
