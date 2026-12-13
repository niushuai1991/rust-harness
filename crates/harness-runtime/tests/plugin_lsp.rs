//! 插件 LSP 服务器一致性校验回归：`ensure_running` 的配置校验必须使用与服务器
//! 解析相同的合并列表。插件服务器不在用户原始配置里，按用户配置校验会误报
//! 「配置已更改」，导致插件 LSP 服务器永远无法启动。
use async_trait::async_trait;
use harness_contracts::*;
use harness_runtime::{
    Runtime, file_plugins,
    model::{DeltaSink, ModelAnswer, ModelMessage, ModelProvider},
};
use serde_json::json;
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
            answer.usage = json!({"prompt_tokens":0,"completion_tokens":0});
        }
        Ok(answer)
    }
}

#[tokio::test]
async fn plugin_lsp_server_passes_config_consistency_check() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    std::fs::create_dir(&source).unwrap();
    std::fs::write(source.join("test.foo"), "hello\n").unwrap();
    let runtime = Runtime::open(temp.path().join("host")).await.unwrap();
    runtime
        .store
        .set("lsp.enabled.v1", &json!(true))
        .await
        .unwrap();

    // 本地市场 + 插件（lspServers 命令指向不存在的 exe）→ 安装并启用。
    let data_dir = runtime.workspaces.data_dir().to_path_buf();
    let market = temp.path().join("market");
    std::fs::create_dir_all(market.join(".plugin")).unwrap();
    std::fs::create_dir_all(market.join("plugins/demo-lsp-bin/.plugin")).unwrap();
    std::fs::write(
        market.join(".plugin/marketplace.json"),
        r#"{"name":"local-test","plugins":[{"name":"demo-lsp-bin","source":"./plugins/demo-lsp-bin"}]}"#,
    )
    .unwrap();
    std::fs::write(
        market.join("plugins/demo-lsp-bin/.plugin/plugin.json"),
        r#"{"name":"demo-lsp-bin","version":"0.1.0","lspServers":[{"command":"${RH_PLUGIN_ROOT}/bin/missing-server.exe","extensions":["foo"]}]}"#,
    )
    .unwrap();
    file_plugins::marketplace::add_marketplace(
        &data_dir.join("plugins"),
        file_plugins::registry::MarketplaceSource::Local { path: market },
    )
    .unwrap();
    file_plugins::install::install_plugin(&data_dir.join("plugins"), "demo-lsp-bin@local-test")
        .unwrap();
    file_plugins::enabled::set_user_enabled_flag(&data_dir, "demo-lsp-bin@local-test", true)
        .unwrap();

    let workspace = runtime
        .workspaces
        .create(&source, None, ExecutionMode::Direct)
        .unwrap();
    let session = runtime
        .store
        .create_session_with_mode(&workspace.id, "plugin-lsp", Some(ExecutionMode::Direct))
        .await
        .unwrap();
    let provider = Arc::new(Recorded {
        answers: Mutex::new(VecDeque::from([
            ModelAnswer {
                calls: vec![ToolCall {
                    id: "c1".into(),
                    name: "LSP".into(),
                    arguments: json!({"operation":"diagnostics","filePath":"test.foo","wait":true}),
                    unparsed_arguments: None,
                }],
                ..Default::default()
            },
            ModelAnswer {
                content: "finished".into(),
                ..Default::default()
            },
        ])),
    });
    let task = tokio::spawn(runtime.clone().run_session(
        session.id.clone(),
        "plugin-lsp".into(),
        provider.clone(),
    ));
    task.await.unwrap().unwrap();

    let mut content = String::new();
    for _ in 0..1500 {
        let events = runtime.store.events(&session.id, 0).await.unwrap();
        if let Some(event) = events
            .iter()
            .rev()
            .find(|e| e.kind == "tool.result" && e.data["callId"] == "c1")
        {
            content = event.data["content"].as_str().unwrap_or("").to_owned();
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(!content.is_empty(), "no tool.result for c1");
    assert!(
        content.contains("请检查 LSP 设置"),
        "插件服务器应通过一致性校验并进入启动阶段（命令不存在报 IO 类错误）: {content}"
    );
    assert!(
        !content.contains("语言服务器配置已更改"),
        "按用户原始配置校验会误报配置更改: {content}"
    );
}
