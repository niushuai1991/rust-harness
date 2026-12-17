use async_trait::async_trait;
use harness_contracts::*;
use harness_runtime::{
    Runtime,
    model::{DeltaSink, ModelAnswer, ModelMessage, ModelProvider},
};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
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
/// agent_spawn 需要审批；测试内自动批准，避免等待审批超时。
/// 持 Weak 引用，不阻止 Runtime 释放 host.lock。
fn auto_approve(runtime: &Arc<Runtime>) {
    let runtime = Arc::downgrade(runtime);
    tokio::spawn(async move {
        loop {
            let Some(runtime) = runtime.upgrade() else {
                return;
            };
            if let Some(request) = runtime.approvals.list().first() {
                runtime.approvals.resolve(&request.id, true).unwrap();
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    });
}

struct SharedBudgetProvider {
    parent_calls: AtomicUsize,
    child_calls: AtomicUsize,
}

#[async_trait]
impl ModelProvider for SharedBudgetProvider {
    async fn complete(
        &self,
        messages: Vec<ModelMessage>,
        _: Vec<ToolDefinition>,
        cancel: CancellationToken,
        _: DeltaSink,
    ) -> AppResult<ModelAnswer> {
        let child = messages
            .iter()
            .any(|message| message.content == "预算子任务");
        if child {
            self.child_calls.fetch_add(1, Ordering::SeqCst);
            return Ok(ModelAnswer {
                content: "子任务完成".into(),
                usage: json!({"prompt_tokens":0,"completion_tokens":3}),
                ..Default::default()
            });
        }
        if self.parent_calls.fetch_add(1, Ordering::SeqCst) == 0 {
            return Ok(ModelAnswer {
                calls: vec![ToolCall {
                    id: "spawn-budget-child".into(),
                    name: "agent_spawn".into(),
                    arguments: json!({"task":"预算子任务"}),
                    unparsed_arguments: None,
                }],
                usage: json!({"prompt_tokens":2,"completion_tokens":0}),
                ..Default::default()
            });
        }
        tokio::select! {
            _ = cancel.cancelled() => Err(AppError::new("CANCELLED", "shared budget cancelled parent")),
            _ = tokio::time::sleep(std::time::Duration::from_secs(5)) => Ok(ModelAnswer {
                content: "unexpected additional parent response".into(),
                usage: json!({"prompt_tokens":0,"completion_tokens":0}),
                ..Default::default()
            }),
        }
    }
}

#[tokio::test]
async fn child_usage_consumes_the_parent_turn_budget() {
    let (_temp, runtime, session) = setup("shared budget").await;
    runtime.set_token_budget_limit(5).await.unwrap();
    let provider = Arc::new(SharedBudgetProvider {
        parent_calls: AtomicUsize::new(0),
        child_calls: AtomicUsize::new(0),
    });
    auto_approve(&runtime);

    let error = runtime
        .clone()
        .run_session(session.clone(), "parent".into(), provider.clone())
        .await
        .unwrap_err();

    assert_eq!(error.code, "TOKEN_BUDGET_EXCEEDED");
    assert_eq!(provider.child_calls.load(Ordering::SeqCst), 1);
    assert!(provider.parent_calls.load(Ordering::SeqCst) <= 2);
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            let parent_events = runtime.store.events(&session, 0).await.unwrap();
            if parent_events.iter().any(|event| {
                event.kind == "token.budget"
                    && event.data["usedTokens"] == 5
                    && event.data["status"] == "exhausted"
            }) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let child = runtime.children_of(&session).pop().unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            if runtime
                .store
                .events(&child, 0)
                .await
                .unwrap()
                .iter()
                .any(|event| event.kind == "turn.end")
            {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
}

struct ChildWithoutUsageProvider {
    runtime: std::sync::Weak<Runtime>,
    parent: String,
    parent_calls: AtomicUsize,
}

#[async_trait]
impl ModelProvider for ChildWithoutUsageProvider {
    async fn complete(
        &self,
        messages: Vec<ModelMessage>,
        _: Vec<ToolDefinition>,
        _: CancellationToken,
        _: DeltaSink,
    ) -> AppResult<ModelAnswer> {
        if messages
            .iter()
            .any(|message| message.content == "无用量子任务")
        {
            return Err(AppError::new("NETWORK", "子任务请求中断"));
        }
        if self.parent_calls.fetch_add(1, Ordering::SeqCst) == 0 {
            return Ok(ModelAnswer {
                calls: vec![ToolCall {
                    id: "spawn-unknown".into(),
                    name: "agent_spawn".into(),
                    arguments: json!({"task":"无用量子任务"}),
                    unparsed_arguments: None,
                }],
                usage: json!({"prompt_tokens":2,"completion_tokens":0}),
                ..Default::default()
            });
        }
        let runtime = self.runtime.upgrade().unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                if let Some(child) = runtime.children_of(&self.parent).first()
                    && runtime
                        .store
                        .events(child, 0)
                        .await
                        .unwrap()
                        .iter()
                        .any(|event| event.kind == "turn.end")
                {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        Ok(ModelAnswer {
            content: "父任务完成".into(),
            usage: json!({"prompt_tokens":1,"completion_tokens":0}),
            ..Default::default()
        })
    }
}

#[tokio::test]
async fn child_missing_usage_marks_shared_parent_budget_incomplete() {
    let (_temp, runtime, session) = setup("child usage missing").await;
    auto_approve(&runtime);
    let provider = Arc::new(ChildWithoutUsageProvider {
        runtime: Arc::downgrade(&runtime),
        parent: session.clone(),
        parent_calls: AtomicUsize::new(0),
    });
    runtime
        .clone()
        .run_session(session.clone(), "parent".into(), provider)
        .await
        .unwrap();
    let events = runtime.store.events(&session, 0).await.unwrap();
    let budget = events
        .iter()
        .rev()
        .find(|event| event.kind == "token.budget")
        .unwrap();
    assert_eq!(budget.data["usedTokens"], 3);
    assert_eq!(budget.data["usageIncomplete"], true);
}

#[tokio::test]
async fn agent_spawn_with_unknown_model_is_rejected_without_creating_child() {
    let (_temp, runtime, session) = setup("spawn-invalid").await;
    let workspace_id = runtime.store.session(&session).await.unwrap().workspace_id;
    let model = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call(
                "c1",
                "agent_spawn",
                json!({"task":"子任务","modelId":"missing"}),
            ),
            ModelAnswer::default(),
        ])),
    });
    auto_approve(&runtime);
    runtime
        .clone()
        .run_session(session.clone(), "parent".into(), model)
        .await
        .unwrap();
    let events = runtime.store.events(&session, 0).await.unwrap();
    let result = events
        .iter()
        .find(|e| e.kind == "tool.result" && e.data["callId"] == "c1")
        .unwrap();
    assert_eq!(result.data["isError"], true);
    assert!(
        result.data["content"]
            .as_str()
            .unwrap()
            .contains("MODEL_NOT_FOUND")
    );
    let sessions = runtime.store.sessions(Some(&workspace_id)).await.unwrap();
    assert_eq!(sessions.len(), 1, "无效 modelId 不得创建子会话");
    assert!(runtime.children_of(&session).is_empty());
}

// 带 modelId 的 spawn 经 build_model 读取凭据，非 Windows 平台凭据存储
// 返回 UNSUPPORTED，子会话登记无法成立；待凭据存储落地后放开。
#[cfg(windows)]
#[tokio::test]
async fn agent_spawn_with_model_configures_child_provider_and_records_link() {
    let (_temp, runtime, session) = setup("spawn-model").await;
    let mut supplier = runtime.models.copy_provider("deepseek").await.unwrap();
    supplier.endpoints = vec![ProtocolEndpoint {
        api_mode: ApiMode::ChatCompletions,
        base_url: "http://127.0.0.1:1".into(),
    }];
    let supplier = runtime.models.save_provider(supplier, None).await.unwrap();
    let model = runtime
        .models
        .save_model(
            ModelConfig {
                compatibility: ProviderCompatibility::Standard,
                id: String::new(),
                name: "child".into(),
                provider_id: supplier.id,
                api_mode: ApiMode::ChatCompletions,
                max_output_tokens: None,
                base_url: String::new(),
                model: "m".into(),
                credential_ref: String::new(),
                ..ModelConfig::default()
            },
            None,
        )
        .await
        .unwrap();
    let parent = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call(
                "c1",
                "agent_spawn",
                json!({"task":"子任务","modelId":model.id}),
            ),
            ModelAnswer::default(),
        ])),
    });
    auto_approve(&runtime);
    runtime
        .clone()
        .run_session(session.clone(), "parent".into(), parent)
        .await
        .unwrap();
    let child = runtime.children_of(&session).pop().expect("子会话应已登记");
    let events = runtime.store.events(&session, 0).await.unwrap();
    let created = events
        .iter()
        .find(|e| e.kind == "subagent.created")
        .unwrap();
    assert_eq!(created.data["sessionId"], child.as_str());
    assert_eq!(created.data["modelId"], model.id.as_str());
    let result = events
        .iter()
        .find(|e| e.kind == "tool.result" && e.data["callId"] == "c1")
        .unwrap();
    assert_eq!(result.data["isError"], false);
}

/// 父消息按队列应答；子消息（task 前缀开头）回纯文本立即结束，
/// 避免子代理回合与父回合竞争同一应答队列。
struct ChildAwareSpawner {
    answers: Mutex<VecDeque<ModelAnswer>>,
}
#[async_trait]
impl ModelProvider for ChildAwareSpawner {
    async fn complete(
        &self,
        messages: Vec<ModelMessage>,
        _: Vec<ToolDefinition>,
        _: CancellationToken,
        _: DeltaSink,
    ) -> AppResult<ModelAnswer> {
        if messages
            .iter()
            .any(|message| message.content.starts_with("批量任务"))
        {
            return Ok(ModelAnswer {
                content: "子任务完成".into(),
                usage: json!({"prompt_tokens":0,"completion_tokens":0}),
                ..Default::default()
            });
        }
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

#[tokio::test]
async fn agent_spawn_limit_only_counts_running_children() {
    let (_temp, runtime, session) = setup("spawn-limit").await;
    auto_approve(&runtime);
    // 连续 9 个回合各 spawn 一个子代理，且每个子代理回合结束后才发起下一回合：
    // 第 9 次 spawn 时前 8 个均已结束，不得计入上限。
    for turn in 0..9 {
        let model = Arc::new(ChildAwareSpawner {
            answers: Mutex::new(VecDeque::from([
                call(
                    &format!("c{turn}"),
                    "agent_spawn",
                    json!({"task": format!("批量任务{turn}")}),
                ),
                ModelAnswer::default(),
            ])),
        });
        runtime
            .clone()
            .run_session(session.clone(), "parent".into(), model)
            .await
            .unwrap();
        let child = runtime.children_of(&session).pop().expect("子会话应已登记");
        tokio::time::timeout(std::time::Duration::from_secs(3), async {
            loop {
                if runtime
                    .store
                    .events(&child, 0)
                    .await
                    .unwrap()
                    .iter()
                    .any(|event| event.kind == "turn.end")
                {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
    }
    let events = runtime.store.events(&session, 0).await.unwrap();
    let limited = events
        .iter()
        .filter(|e| e.kind == "tool.result" && e.data["isError"] == true)
        .any(|e| {
            e.data["content"]
                .as_str()
                .is_some_and(|content| content.contains("AGENT_LIMIT"))
        });
    assert!(!limited, "已结束的子代理不得计入上限");
    assert_eq!(
        runtime.children_of(&session).len(),
        9,
        "9 个子代理均应登记成功"
    );
}

#[tokio::test]
async fn parent_link_survives_restart_and_decorates_session_list() {
    let (temp, runtime, session) = setup("restart").await;
    let parent = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            call("c1", "agent_spawn", json!({"task":"子任务"})),
            ModelAnswer::default(),
            // 不传 modelId 时子代理复用父 provider：父会话第 2 轮与子代理第 1 轮
            // 共产生 3 次 complete，若队列只有 2 个回答，两者会竞争最后一个，
            // CI 慢机时序下父会话可能从空队列 pop 而报 FIXTURE 错。
            ModelAnswer::default(),
        ])),
    });
    auto_approve(&runtime);
    runtime
        .clone()
        .run_session(session.clone(), "parent".into(), parent)
        .await
        .unwrap();
    let child = runtime.children_of(&session).pop().expect("子会话应已登记");
    assert_eq!(runtime.parent_of(&child).as_deref(), Some(session.as_str()));
    drop(runtime);
    // 子代理后台任务短暂持有 Arc<Runtime>，host.lock 释放存在窗口，须重试。
    let mut reopened = None;
    for _ in 0..100 {
        match Runtime::open(temp.path().join("host")).await {
            Ok(value) => {
                reopened = Some(value);
                break;
            }
            Err(e) if e.code == "HOST_RUNNING" => {
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
            Err(e) => panic!("{e}"),
        }
    }
    let reopened = reopened.expect("重启后应能重新打开数据目录");
    assert_eq!(
        reopened.parent_of(&child).as_deref(),
        Some(session.as_str()),
        "重启后父子关系应从事件重建"
    );
    assert!(reopened.children_of(&session).contains(&child));
    let listed = reopened.list_sessions(None, None).await.unwrap();
    let child_row = listed.iter().find(|s| s.id == child).unwrap();
    assert_eq!(child_row.parent_id.as_deref(), Some(session.as_str()));
    let parent_row = listed.iter().find(|s| s.id == session).unwrap();
    assert!(parent_row.parent_id.is_none());
}
