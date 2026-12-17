//! 会话级审批策略（权限模式）：auto/edit/guarded/never 的裁决、事件流完整性与子代理继承。
use async_trait::async_trait;
use harness_contracts::*;
use harness_runtime::{
    Runtime,
    model::{DeltaSink, ModelAnswer, ModelMessage, ModelProvider},
};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};
use tokio_util::sync::CancellationToken;

struct Recorded {
    answers: Mutex<VecDeque<ModelAnswer>>,
}
#[async_trait]
impl ModelProvider for Recorded {
    async fn complete(
        &self,
        _: Vec<ModelMessage>,
        _: Vec<ToolDefinition>,
        _: CancellationToken,
        _: DeltaSink,
    ) -> AppResult<ModelAnswer> {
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
async fn setup(name: &str) -> (tempfile::TempDir, Arc<Runtime>, String) {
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
        .create_session(&workspace.id, name)
        .await
        .unwrap();
    (temp, runtime, session.id)
}
/// 等待首个 pending 审批出现并以 `false` 结算（策略未自动裁决的情形）。
async fn deny_first_pending(runtime: &Arc<Runtime>) -> ApprovalRequest {
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            if let Some(request) = runtime.approvals.list().first() {
                let request = request.clone();
                runtime.approvals.resolve(&request.id, false).unwrap();
                return request;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn auto_policy_resolves_approval_without_pending_wait() {
    let (_temp, runtime, session) = setup("auto").await;
    runtime.set_approval_policy(&session, Some(ApprovalPolicy::Auto));
    let model = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call("c1", "write", json!({"path":"a.txt","content":"new"})),
            ModelAnswer::default(),
        ])),
    });
    tokio::time::timeout(
        std::time::Duration::from_secs(10),
        runtime
            .clone()
            .run_session(session.clone(), "写".into(), model),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(
        runtime.approvals.list().is_empty(),
        "auto 档不经 pending 等待"
    );
    let events = runtime.store.events(&session, 0).await.unwrap();
    assert!(events.iter().any(|e| e.kind == "approval.request"));
    assert!(
        events
            .iter()
            .any(|e| e.kind == "approval.resolved" && e.data["allow"] == true)
    );
}

#[tokio::test]
async fn never_policy_denies_approval_without_pending_wait() {
    let (_temp, runtime, session) = setup("never").await;
    runtime.set_approval_policy(&session, Some(ApprovalPolicy::Never));
    let model = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call("c1", "write", json!({"path":"a.txt","content":"new"})),
            ModelAnswer::default(),
        ])),
    });
    tokio::time::timeout(
        std::time::Duration::from_secs(10),
        runtime
            .clone()
            .run_session(session.clone(), "写".into(), model),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(runtime.approvals.list().is_empty());
    let events = runtime.store.events(&session, 0).await.unwrap();
    assert!(events.iter().any(|e| {
        e.kind == "tool.result"
            && e.data["isError"] == true
            && e.data["content"]
                .as_str()
                .unwrap()
                .contains("APPROVAL_DENIED")
    }));
    assert!(
        events
            .iter()
            .any(|e| e.kind == "approval.resolved" && e.data["allow"] == false)
    );
}

// 沙箱 shell 执行仅在 Windows 实现（harness-platform::shell 非 Windows 返回
// UNSUPPORTED）；Linux 沙箱落地前本测试无法在非 Windows 平台成立。
#[cfg(windows)]
#[tokio::test]
async fn never_policy_allows_readonly_shell_without_pending() {
    // 只读模式按只读 shell 白名单放行（含 `Get-Content`）；写命令仍由该档拒绝。
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    std::fs::write(source.join("note.txt"), "keep").unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let workspace = runtime
        .workspaces
        .create(&source, None, ExecutionMode::Replica)
        .unwrap();
    let session = runtime
        .store
        .create_session(&workspace.id, "never-shell")
        .await
        .unwrap();
    runtime.set_approval_policy(&session.id, Some(ApprovalPolicy::Never));
    let read = if cfg!(windows) {
        "Get-Content note.txt"
    } else {
        "cat note.txt"
    };
    let write = if cfg!(windows) {
        "Set-Content note.txt changed"
    } else {
        "rm note.txt"
    };
    let model = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            ModelAnswer {
                calls: vec![
                    ToolCall {
                        id: "read".into(),
                        name: "shell".into(),
                        arguments: json!({"command": read}),
                        unparsed_arguments: None,
                    },
                    ToolCall {
                        id: "write".into(),
                        name: "shell".into(),
                        arguments: json!({"command": write}),
                        unparsed_arguments: None,
                    },
                ],
                ..Default::default()
            },
            ModelAnswer::default(),
        ])),
    });
    tokio::time::timeout(
        std::time::Duration::from_secs(10),
        runtime
            .clone()
            .run_session(session.id.clone(), "读".into(), model),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(
        runtime.approvals.list().is_empty(),
        "只读白名单命令不经 pending 等待"
    );
    let events = runtime.store.events(&session.id, 0).await.unwrap();
    let read_result = events
        .iter()
        .find(|e| e.kind == "tool.result" && e.data["callId"] == "read");
    assert!(
        read_result.is_some_and(|e| e.data["isError"] == false),
        "只读白名单命令应执行成功: {:?}",
        read_result.map(|e| &e.data)
    );
    assert!(
        events.iter().any(|e| e.kind == "tool.result"
            && e.data["callId"] == "write"
            && e.data["isError"] == true
            && e.data["content"]
                .as_str()
                .unwrap_or_default()
                .contains("APPROVAL_DENIED")),
        "写命令仍被只读模式拒绝"
    );
    assert!(
        events
            .iter()
            .any(|e| e.kind == "approval.resolved" && e.data["allow"] == true),
        "只读白名单命令应留下允许裁决"
    );
    assert!(
        events
            .iter()
            .any(|e| e.kind == "approval.resolved" && e.data["allow"] == false),
        "写命令应留下拒绝裁决"
    );
}

#[tokio::test]
async fn edit_policy_auto_allows_write_but_interactively_asks_shell() {
    let (_temp, runtime, session) = setup("edit").await;
    runtime.set_approval_policy(&session, Some(ApprovalPolicy::Edit));
    let model = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call("c1", "write", json!({"path":"a.txt","content":"new"})),
            call("c2", "shell", json!({"command":"echo ok"})),
            ModelAnswer::default(),
        ])),
    });
    let task = tokio::spawn(
        runtime
            .clone()
            .run_session(session.clone(), "写并执行".into(), model),
    );
    let pending = deny_first_pending(&runtime).await;
    assert_eq!(pending.tool, "shell", "edit 档下 shell 仍交交互裁决");
    task.await.unwrap().unwrap();
    assert!(runtime.approvals.list().is_empty());
    let events = runtime.store.events(&session, 0).await.unwrap();
    assert!(
        events
            .iter()
            .any(|e| e.kind == "approval.resolved" && e.data["allow"] == true)
    );
}

#[tokio::test]
async fn guarded_policy_asks_once_on_dangerous_shell() {
    let (_temp, runtime, session) = setup("guarded").await;
    runtime.set_approval_policy(&session, Some(ApprovalPolicy::Guarded));
    let model = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call("c1", "shell", json!({"command":"cargo test"})),
            call("c2", "shell", json!({"command":"rm -rf build dist"})),
            ModelAnswer::default(),
        ])),
    });
    let task = tokio::spawn(
        runtime
            .clone()
            .run_session(session.clone(), "跑".into(), model),
    );
    let pending = deny_first_pending(&runtime).await;
    assert_eq!(pending.tool, "shell", "危险命令交交互裁决");
    assert_eq!(
        pending.reason,
        "自主模式检测到危险命令（remove-critical-path），需要确认本次执行。"
    );
    task.await.unwrap().unwrap();
    let events = runtime.store.events(&session, 0).await.unwrap();
    assert!(
        events
            .iter()
            .any(|e| e.kind == "approval.resolved" && e.data["allow"] == true)
    );
}

/// 审批探针：仅承载审批层行为，与实际工具实现无关（背景任务工具由 orchestration 安装）。
struct ApprovalProbe;
#[async_trait]
impl harness_runtime::ExternalTool for ApprovalProbe {
    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: "background_run".into(),
            description: "审批探针".into(),
            parameters: json!({"type":"object","properties":{"command":{"type":"string"}},"required":["command"],"additionalProperties":false}),
        }
    }
    async fn execute(
        &self,
        _: harness_runtime::ToolContext,
        _: Value,
        _: CancellationToken,
    ) -> AppResult<ToolResult> {
        Ok(ToolResult {
            structured_content: None,
            content: "ok".into(),
            is_error: false,
            diff: None,
            escalated: false,
            images: Vec::new(),
        })
    }
}

#[tokio::test]
async fn guarded_policy_gates_background_run_like_shell() {
    let (_temp, runtime, session) = setup("guarded-bg").await;
    runtime.set_approval_policy(&session, Some(ApprovalPolicy::Guarded));
    let _probe = runtime.register_tool(Arc::new(ApprovalProbe)).unwrap();
    let model = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call(
                "c1",
                "background_run",
                json!({"command":"git push --force origin main"}),
            ),
            ModelAnswer::default(),
        ])),
    });
    let task = tokio::spawn(
        runtime
            .clone()
            .run_session(session.clone(), "后台".into(), model),
    );
    let pending = deny_first_pending(&runtime).await;
    assert_eq!(pending.tool, "background_run", "危险后台命令交交互裁决");
    assert_eq!(
        pending.reason, "自主模式检测到危险命令（git-push-force），需要确认本次执行。",
        "Guarded 档下后台命令的审批理由应与 shell 同样点名规则"
    );
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn approval_reason_reflects_direct_execution() {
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
        .create_session(&workspace.id, "direct-reason")
        .await
        .unwrap();
    // ask 档：一切需审批工具都交交互裁决，用于检查 reason 文案。
    runtime.set_approval_policy(&session.id, Some(ApprovalPolicy::Ask));
    let model = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call("c1", "write", json!({"path":"a.txt","content":"new"})),
            ModelAnswer::default(),
        ])),
    });
    let task = tokio::spawn(
        runtime
            .clone()
            .run_session(session.id.clone(), "写".into(), model),
    );
    let pending = deny_first_pending(&runtime).await;
    assert_eq!(
        pending.reason, "允许此工具在源项目目录中直接执行？改动立即生效，无隔离副本。",
        "直接模式的审批理由不应再声称隔离工作副本"
    );
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn agent_spawn_inherits_parent_policy() {
    let (_temp, runtime, session) = setup("inherit").await;
    runtime.set_approval_policy(&session, Some(ApprovalPolicy::Auto));
    let model = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call("c1", "agent_spawn", json!({"task":"子任务"})),
            ModelAnswer::default(),
            // 不传 modelId 时子代理复用父 provider：父会话第 2 轮与子代理第 1 轮
            // 共产生 3 次 complete，两者竞争最后一个应答，CI 慢机时序下父会话
            // 可能从空队列 pop 而报 FIXTURE 错。
            ModelAnswer::default(),
        ])),
    });
    tokio::time::timeout(
        std::time::Duration::from_secs(10),
        runtime
            .clone()
            .run_session(session.clone(), "派生".into(), model),
    )
    .await
    .unwrap()
    .unwrap();
    let child = runtime.children_of(&session).pop().expect("子会话应已登记");
    assert_eq!(runtime.approval_policy(&child), Some(ApprovalPolicy::Auto));
}

#[tokio::test]
async fn default_policy_applies_when_session_has_no_override() {
    let (_temp, runtime, session) = setup("default").await;
    runtime.set_default_approval_policy(Some(ApprovalPolicy::Auto));
    assert_eq!(
        runtime.approval_policy(&session),
        Some(ApprovalPolicy::Auto)
    );
    // 会话显式设置优先于运行时默认。
    runtime.set_approval_policy(&session, Some(ApprovalPolicy::Never));
    assert_eq!(
        runtime.approval_policy(&session),
        Some(ApprovalPolicy::Never)
    );
    runtime.set_approval_policy(&session, None);
    assert_eq!(
        runtime.approval_policy(&session),
        Some(ApprovalPolicy::Auto)
    );
    let model = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call("c1", "write", json!({"path":"a.txt","content":"new"})),
            ModelAnswer::default(),
        ])),
    });
    tokio::time::timeout(
        std::time::Duration::from_secs(10),
        runtime
            .clone()
            .run_session(session.clone(), "写".into(), model),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(
        runtime.approvals.list().is_empty(),
        "默认档同样免 pending 等待"
    );
}

/// 可命名审批探针：`needs_approval` 可覆写（模拟 orchestration 的工具声明）。
struct NamedProbe {
    name: &'static str,
    needs: bool,
}
#[async_trait]
impl harness_runtime::ExternalTool for NamedProbe {
    fn definition(&self) -> ToolDefinition {
        // schema 与调用参数同形：带参调用要先过 schema 校验才能到达审批层。
        let parameters = match self.name {
            "terminal_write" => {
                json!({"type":"object","properties":{"id":{"type":"string"},"input":{"type":"string"}},"required":["id","input"],"additionalProperties":false})
            }
            _ => json!({"type":"object","properties":{},"additionalProperties":false}),
        };
        ToolDefinition {
            name: self.name.into(),
            description: "审批探针".into(),
            parameters,
        }
    }
    fn requires_approval(&self) -> bool {
        self.needs
    }
    async fn execute(
        &self,
        _: harness_runtime::ToolContext,
        _: Value,
        _: CancellationToken,
    ) -> AppResult<ToolResult> {
        Ok(ToolResult {
            structured_content: None,
            content: "ok".into(),
            is_error: false,
            diff: None,
            escalated: false,
            images: Vec::new(),
        })
    }
}
/// 直接模式夹具：执行根=源项目目录（无沙箱授权）。
async fn direct_setup(name: &str) -> (tempfile::TempDir, Arc<Runtime>, String) {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    let workspace = runtime
        .workspaces
        .create(&source, None, harness_contracts::ExecutionMode::Direct)
        .unwrap();
    let session = runtime
        .store
        .create_session(&workspace.id, name)
        .await
        .unwrap();
    (temp, runtime, session.id)
}

#[tokio::test]
async fn direct_mode_gates_terminal_write_per_input() {
    let (_temp, runtime, session) = direct_setup("direct-write").await;
    runtime.set_approval_policy(&session, Some(ApprovalPolicy::Ask));
    // 探针复刻 orchestration 声明：terminal_write 免审批；直接模式由运行时特例覆盖。
    let _probe = runtime
        .register_tool(Arc::new(NamedProbe {
            name: "terminal_write",
            needs: false,
        }))
        .unwrap();
    let model = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call("c1", "terminal_write", json!({"id":"t1","input":"echo"})),
            ModelAnswer::default(),
        ])),
    });
    let task = tokio::spawn(
        runtime
            .clone()
            .run_session(session.clone(), "输入".into(), model),
    );
    let pending = deny_first_pending(&runtime).await;
    assert_eq!(
        pending.tool, "terminal_write",
        "无沙箱终端的每条输入应交交互裁决"
    );
    assert_eq!(
        pending.reason, "允许向交互终端写入输入？本模式无沙箱，终端内命令将以你的权限直接执行。",
        "审批理由应点名「写入终端输入」，让用户能区分终端写入与普通工具"
    );
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn replica_mode_keeps_terminal_write_approval_free() {
    let (_temp, runtime, session) = setup("replica-write").await;
    runtime.set_approval_policy(&session, Some(ApprovalPolicy::Ask));
    let _probe = runtime
        .register_tool(Arc::new(NamedProbe {
            name: "terminal_write",
            needs: false,
        }))
        .unwrap();
    let model = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call("c1", "terminal_write", json!({"id":"t1","input":"echo"})),
            ModelAnswer::default(),
        ])),
    });
    tokio::time::timeout(
        std::time::Duration::from_secs(10),
        runtime
            .clone()
            .run_session(session.clone(), "输入".into(), model),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(
        runtime.approvals.list().is_empty(),
        "沙箱内终端维持打开时一次审批，输入不再询问"
    );
}

#[tokio::test]
async fn terminal_open_direct_reason_warns_unsandboxed() {
    let (_temp, runtime, session) = direct_setup("direct-open").await;
    runtime.set_approval_policy(&session, Some(ApprovalPolicy::Ask));
    let _probe = runtime
        .register_tool(Arc::new(NamedProbe {
            name: "terminal_open",
            needs: true,
        }))
        .unwrap();
    let model = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call("c1", "terminal_open", json!({})),
            ModelAnswer::default(),
        ])),
    });
    let task = tokio::spawn(
        runtime
            .clone()
            .run_session(session.clone(), "开终端".into(), model),
    );
    let pending = deny_first_pending(&runtime).await;
    assert_eq!(
        pending.reason, "允许打开无沙箱交互终端？本模式无沙箱，批准后每条输入将逐条审批。",
        "直接模式的终端审批理由应明确警示无沙箱与逐条审批"
    );
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn plan_mode_rejects_terminal_open() {
    let (_temp, runtime, session) = setup("plan-terminal").await;
    runtime.session_plan_set(&session, true).await.unwrap();
    let _probe = runtime
        .register_tool(Arc::new(NamedProbe {
            name: "terminal_open",
            needs: true,
        }))
        .unwrap();
    let model = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call("c1", "terminal_open", json!({})),
            ModelAnswer::default(),
        ])),
    });
    runtime
        .clone()
        .run_session(session.clone(), "开终端".into(), model)
        .await
        .unwrap();
    let events = runtime.store.events(&session, 0).await.unwrap();
    let result = events
        .iter()
        .find(|e| e.kind == "tool.result" && e.data["callId"] == "c1")
        .expect("terminal_open 调用应有结果");
    // 计划模式只加载受信只读编排工具（含 agent_wait），terminal_open 不进工具面，
    // 模型调用（如幻觉）会得到工具不可用——拒绝语义由此锚定。
    assert_eq!(
        result.data["content"].as_str().unwrap(),
        "TOOL_UNAVAILABLE: terminal_open",
        "计划模式应拒绝打开终端"
    );
}
