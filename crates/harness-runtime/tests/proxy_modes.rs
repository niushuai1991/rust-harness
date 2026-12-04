//! 代理三模式端到端行为：custom 流量必须经过代理、direct 忽略环境变量与系统
//! 代理强制直连、system 保持 reqwest 默认探测且可连通。环境变量是进程级资源：
//! 只允许一个测试触碰它，其余测试保持环境无关，避免同文件并行互扰。

use harness_contracts::*;
use harness_runtime::model::{HttpModel, ModelAnswer, ModelMessage, ModelProvider};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_util::sync::CancellationToken;

/// 返回固定 chatCompletions SSE 响应的本地服务器；`content` 即 marker。
async fn spawn_sse_server(marker: &'static str) -> std::net::SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let mut buf = [0u8; 8192];
                let _ = stream.read(&mut buf).await;
                let body = format!(
                    "data: {{\"choices\":[{{\"index\":0,\"delta\":{{\"content\":\"{marker}\"}}}}]}}\n\ndata: [DONE]\n\n"
                );
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(response.as_bytes()).await;
            });
        }
    });
    addr
}

fn model(base_url: String, proxy: ProxySettings) -> HttpModel {
    HttpModel {
        config: ModelConfig {
            id: "proxy-mode".into(),
            name: "proxy-mode".into(),
            base_url,
            model: "fixture".into(),
            api_mode: ApiMode::ChatCompletions,
            ..Default::default()
        },
        secret: "k".into(),
        extra_headers: Vec::new(),
        stream_idle_timeout: Duration::from_secs(5),
        connection_reuse: false,
        proxy,
    }
}

async fn complete(model: &HttpModel) -> AppResult<ModelAnswer> {
    model
        .complete(
            vec![ModelMessage::user("hi")],
            vec![],
            CancellationToken::new(),
            Arc::new(|_| {}),
        )
        .await
}

/// custom 模式：base_url 指向不可路由地址，请求成功只能来自代理。
#[tokio::test]
async fn custom_mode_routes_traffic_through_proxy() {
    let proxy_addr = spawn_sse_server("PROXY").await;
    let model = model(
        "http://203.0.113.1:9".into(),
        ProxySettings::custom(format!("http://{proxy_addr}")),
    );
    let answer = complete(&model).await.unwrap();
    assert_eq!(answer.content, "PROXY");
}

/// direct 在环境变量代理（及可能开启的系统代理）同时存在时仍强制直连；
/// system 保持 reqwest 默认探测（环境变量 + 操作系统代理设置），转发路径取决于
/// 本机环境，只断言可连通到上游且未挂测试代理。
#[tokio::test]
async fn direct_and_system_modes_react_to_environment_proxy() {
    let upstream = spawn_sse_server("DIRECT").await;
    let dead = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dead_addr = dead.local_addr().unwrap();
    drop(dead);
    // SAFETY(2024)：本进程唯一的测试在写该环境变量，先清除再设置避免继承干扰。
    unsafe { std::env::remove_var("HTTP_PROXY") };
    unsafe { std::env::set_var("HTTP_PROXY", format!("http://{dead_addr}")) };

    // direct：no_proxy 生效，忽略环境变量与系统代理设置，直连上游成功。
    let direct = model(format!("http://{upstream}"), ProxySettings::direct());
    let answer = complete(&direct).await.unwrap();
    assert_eq!(answer.content, "DIRECT");

    unsafe { std::env::remove_var("HTTP_PROXY") };

    // system：默认探测不携带任何测试代理，必须能连通上游。
    let system = model(format!("http://{upstream}"), ProxySettings::system());
    let answer = complete(&system).await.unwrap();
    assert_eq!(answer.content, "DIRECT");
}
