//! Protocol-neutral model history and cancellable streaming transports.
mod encoding;
mod streaming;
use crate::request_timing::SseCapture;
use async_trait::async_trait;
pub use encoding::encode_request;
use futures::StreamExt;
use harness_contracts::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
pub(crate) use streaming::FrameFailure;
pub use streaming::SseDecoder;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Default, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum MessageRole {
    System,
    #[default]
    User,
    Assistant,
    Tool,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ModelRoute {
    pub provider_id: String,
    pub api_mode: ApiMode,
    pub model: String,
    pub base_url: String,
}
impl From<&ModelConfig> for ModelRoute {
    fn from(c: &ModelConfig) -> Self {
        Self {
            provider_id: c.provider_id.clone(),
            api_mode: c.api_mode,
            model: c.model.clone(),
            base_url: c.base_url.trim_end_matches('/').into(),
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProtocolReplay {
    pub route: ModelRoute,
    pub items: Vec<Value>,
}
/// 随消息发送的单张图片（base64，无 data: 前缀）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageImage {
    pub media_type: String,
    pub data: String,
}
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelMessage {
    pub role: MessageRole,
    pub content: String,
    /// 随消息原生发送的图片（仅用户消息；仅在模型声明支持图片输入时编码）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<MessageImage>,
    #[serde(default)]
    pub reasoning: String,
    #[serde(default)]
    pub tool_calls: Vec<ToolCall>,
    pub tool_call_id: Option<String>,
    #[serde(default)]
    pub is_error: bool,
    pub replay: Option<ProtocolReplay>,
}
impl ModelMessage {
    pub fn system(content: impl Into<String>) -> Self {
        Self {
            role: MessageRole::System,
            content: content.into(),
            ..Default::default()
        }
    }
    pub fn user(content: impl Into<String>) -> Self {
        Self {
            content: content.into(),
            ..Default::default()
        }
    }
    pub fn tool(id: impl Into<String>, content: impl Into<String>, is_error: bool) -> Self {
        Self {
            role: MessageRole::Tool,
            content: content.into(),
            tool_call_id: Some(id.into()),
            is_error,
            ..Default::default()
        }
    }
}
#[derive(Debug, Default, Clone)]
pub struct ModelAnswer {
    pub content: String,
    pub reasoning: String,
    pub calls: Vec<ToolCall>,
    pub usage: Value,
    pub replay: Option<ProtocolReplay>,
}
#[derive(Debug, Clone)]
pub struct StreamDelta {
    pub text: String,
    pub reasoning: bool,
}
pub type DeltaSink = Arc<dyn Fn(StreamDelta) + Send + Sync>;
pub type PartialUsageSink = Arc<dyn Fn(Value) + Send + Sync>;
#[async_trait]
pub trait ModelProvider: Send + Sync {
    fn route(&self) -> Option<ModelRoute> {
        None
    }
    /// 模型上下文窗口（token）：请求前自动压缩的阈值检查用；未知时为 None（不自动压缩）。
    fn context_window(&self) -> Option<u32> {
        None
    }
    /// 是否声明支持图片输入（None/未知按不支持处理；编码层据此决定是否携带图片内容）。
    fn supports_vision(&self) -> bool {
        false
    }
    async fn complete(
        &self,
        messages: Vec<ModelMessage>,
        tools: Vec<ToolDefinition>,
        cancel: CancellationToken,
        sink: DeltaSink,
    ) -> AppResult<ModelAnswer>;
    async fn complete_with_partial_usage(
        &self,
        messages: Vec<ModelMessage>,
        tools: Vec<ToolDefinition>,
        cancel: CancellationToken,
        sink: DeltaSink,
        _partial_usage: PartialUsageSink,
    ) -> AppResult<ModelAnswer> {
        self.complete(messages, tools, cancel, sink).await
    }
}
pub struct HttpModel {
    pub config: ModelConfig,
    pub secret: String,
    /// 逐请求附加的额外 header（ChatGPT OAuth 的 account-id / originator / session-id）。
    pub extra_headers: Vec<(String, String)>,
    /// 流式空闲超时：等待响应头、以及相邻两个数据块之间的最长静默时长；
    /// 只在没有数据到达时计时，持续输出的长流不受总时长限制。
    pub stream_idle_timeout: Duration,
    /// 进程级连接复用开关：开启时按传输配置共享 `reqwest::Client`（keep-alive 连接池），
    /// 关闭时保持既有行为（每次调用新建客户端）。
    pub connection_reuse: bool,
    /// 全局代理设置（模型与 OAuth 流量共用，见「网络代理」规范）。
    pub proxy: ProxySettings,
}
/// 代理地址合法性：http/https/socks5/socks5h scheme 且带主机；`reqwest::Proxy::all`
/// 对任意可解析 URL 都返回 Ok（未知 scheme 要到连接期才失败），不能用作校验。
pub(crate) fn valid_proxy_url(raw: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(raw.trim()) else {
        return false;
    };
    matches!(url.scheme(), "http" | "https" | "socks5" | "socks5h") && url.host_str().is_some()
}
/// 按 [`ProxySettings`] 配置 `reqwest::ClientBuilder`：direct 显式禁用一切代理
/// （含环境变量）；system 不干预（读环境变量与操作系统代理设置）；custom 挂指定地址。
/// 模型请求、模型列表、额度与 OAuth 客户端共用的唯一装配点。
pub(crate) fn apply_proxy(
    builder: reqwest::ClientBuilder,
    proxy: &ProxySettings,
) -> AppResult<reqwest::ClientBuilder> {
    match proxy.mode {
        ProxyMode::Direct => Ok(builder.no_proxy()),
        ProxyMode::System => Ok(builder),
        ProxyMode::Custom => {
            let url = proxy.url.trim();
            if !valid_proxy_url(url) {
                return Err(AppError::new("MODEL_PROXY", "代理地址无效"));
            }
            Ok(builder.proxy(
                reqwest::Proxy::all(url)
                    .map_err(|_| AppError::new("MODEL_PROXY", "代理地址无效"))?,
            ))
        }
    }
}
/// 影响 HTTP 传输的完整配置面：代理与 OAuth User-Agent。
/// redirect 策略与连接超时全局固定；密钥、x-api-key、anthropic-version 与
/// 会话专属 header 均按请求注入（`RequestBuilder`），不参与 key、不跨配置泄漏。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct HttpClientKey {
    proxy: ProxySettings,
    oauth_user_agent: bool,
}
/// 进程级共享客户端缓存：同配置复用连接池，配置变化即新客户端；
/// 进行中的请求持有 Arc 快照按原配置完成。上限有界，淘汰最旧。
static HTTP_CLIENTS: std::sync::OnceLock<Mutex<Vec<(HttpClientKey, reqwest::Client)>>> =
    std::sync::OnceLock::new();
const HTTP_CLIENT_CACHE_LIMIT: usize = 8;
fn shared_http_client(key: &HttpClientKey) -> AppResult<reqwest::Client> {
    let cache = HTTP_CLIENTS.get_or_init(|| Mutex::new(Vec::new()));
    let mut cache = cache.lock().unwrap();
    if let Some((_, client)) = cache.iter().find(|(k, _)| k == key) {
        return Ok(client.clone());
    }
    let builder = apply_proxy(
        reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(20))
            .redirect(reqwest::redirect::Policy::none()),
        &key.proxy,
    )?;
    let builder = if key.oauth_user_agent {
        // ChatGPT 后端按客户端身份识别请求；与 codex CLI 的 User-Agent 形态保持一致。
        builder.user_agent(format!(
            "{}/{} ({}; {})",
            crate::chatgpt::ORIGINATOR,
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            std::env::consts::ARCH
        ))
    } else {
        builder
    };
    let client = builder.build().map_err(transport_error)?;
    cache.push((key.clone(), client.clone()));
    if cache.len() > HTTP_CLIENT_CACHE_LIMIT {
        cache.remove(0);
    }
    Ok(client)
}
impl HttpModel {
    /// 对齐 codex 参考实现的 5 分钟空闲窗口。
    pub const DEFAULT_STREAM_IDLE_TIMEOUT: Duration = Duration::from_secs(300);

    async fn complete_inner(
        &self,
        messages: Vec<ModelMessage>,
        tools: Vec<ToolDefinition>,
        cancel: CancellationToken,
        sink: DeltaSink,
        partial_usage: Option<PartialUsageSink>,
    ) -> AppResult<ModelAnswer> {
        let mut capture = SseCapture::start();
        let result = self
            .complete_inner_captured(messages, tools, cancel, sink, partial_usage, &mut capture)
            .await;
        capture.finish(&result);
        result
    }

    async fn complete_inner_captured(
        &self,
        messages: Vec<ModelMessage>,
        tools: Vec<ToolDefinition>,
        cancel: CancellationToken,
        sink: DeltaSink,
        partial_usage: Option<PartialUsageSink>,
        capture: &mut SseCapture,
    ) -> AppResult<ModelAnswer> {
        let client = if self.connection_reuse {
            shared_http_client(&HttpClientKey {
                proxy: self.proxy.clone(),
                oauth_user_agent: self.config.auth == ProviderAuth::ChatGptOAuth,
            })?
        } else {
            let builder = apply_proxy(
                reqwest::Client::builder()
                    .connect_timeout(Duration::from_secs(20))
                    .redirect(reqwest::redirect::Policy::none()),
                &self.proxy,
            )?;
            let builder = if self.config.auth == ProviderAuth::ChatGptOAuth {
                // ChatGPT 后端按客户端身份识别请求；与 codex CLI 的 User-Agent 形态保持一致。
                builder.user_agent(format!(
                    "{}/{} ({}; {})",
                    crate::chatgpt::ORIGINATOR,
                    env!("CARGO_PKG_VERSION"),
                    std::env::consts::OS,
                    std::env::consts::ARCH
                ))
            } else {
                builder
            };
            builder.build().map_err(transport_error)?
        };
        let (url, body) = encode_request(&self.config, &messages, &tools)?;
        let mut request = client.post(url).json(&body);
        if self.config.auth == ProviderAuth::ChatGptOAuth {
            // 后端为纯流式协议，必须显式声明 SSE 接受类型。
            request = request.header("accept", "text/event-stream");
        }
        for (name, value) in &self.extra_headers {
            request = request.header(name.as_str(), value.as_str());
        }
        match self.config.api_mode {
            ApiMode::Anthropic => {
                request = request.header("anthropic-version", "2023-06-01");
                if !self.secret.is_empty() {
                    request = request.header("x-api-key", &self.secret);
                }
            }
            _ => {
                if !self.secret.is_empty() {
                    request = request.bearer_auth(&self.secret);
                }
            }
        }
        let response = tokio::select! {
            _ = cancel.cancelled() => return Err(cancelled()),
            r = tokio::time::timeout(self.stream_idle_timeout, request.send()) => match r {
                Ok(r) => r.map_err(transport_error)?,
                Err(_) => return Err(stream_idle_timeout(self.stream_idle_timeout)),
            },
        };
        let status = response.status();
        capture.set_http_status(status.as_u16());
        if !status.is_success() {
            return Err(http_error(response, cancel.clone()).await?);
        }
        let mut stream = response.bytes_stream();
        let mut decoder = SseDecoder::for_route(ModelRoute::from(&self.config));
        while !decoder.is_finished() {
            let next = tokio::select! {
                _ = cancel.cancelled() => Err(cancelled()),
                n = tokio::time::timeout(self.stream_idle_timeout, stream.next()) => match n {
                    Ok(next) => Ok(next),
                    Err(_) => Err(stream_idle_timeout(self.stream_idle_timeout)),
                },
            };
            let next = match next {
                Ok(next) => next,
                Err(error) => {
                    if let Some(observer) = &partial_usage {
                        observer(decoder.usage());
                    }
                    return Err(error);
                }
            };
            let Some(chunk) = next else { break };
            let chunk = match chunk {
                Ok(chunk) => chunk,
                Err(error) => {
                    if let Some(observer) = &partial_usage {
                        observer(decoder.usage());
                    }
                    return Err(transport_error(error));
                }
            };
            capture.push(&chunk);
            let decoded = decoder.push(&chunk);
            if capture.is_enabled() {
                capture.observe_usage(&decoder.usage());
            }
            let deltas = match decoded {
                Ok(deltas) => deltas,
                Err(error) => {
                    capture.note_failure(&error, decoder.failure());
                    if let Some(observer) = &partial_usage {
                        observer(decoder.usage());
                    }
                    return Err(error);
                }
            };
            for delta in deltas {
                sink(delta);
            }
        }
        if cancel.is_cancelled() {
            if let Some(observer) = &partial_usage {
                observer(decoder.usage());
            }
            return Err(cancelled());
        }
        match decoder.finish_with_usage() {
            Ok(answer) => Ok(answer),
            Err((error, usage, failure)) => {
                if capture.is_enabled() {
                    capture.observe_usage(&usage);
                }
                capture.note_failure(&error, failure.as_deref());
                if let Some(observer) = partial_usage {
                    observer(usage);
                }
                Err(error)
            }
        }
    }
}
#[async_trait]
impl ModelProvider for HttpModel {
    fn supports_vision(&self) -> bool {
        self.config.supports_vision == Some(true)
    }
    fn route(&self) -> Option<ModelRoute> {
        Some(ModelRoute::from(&self.config))
    }
    fn context_window(&self) -> Option<u32> {
        self.config.context_window
    }
    async fn complete(
        &self,
        messages: Vec<ModelMessage>,
        tools: Vec<ToolDefinition>,
        cancel: CancellationToken,
        sink: DeltaSink,
    ) -> AppResult<ModelAnswer> {
        self.complete_inner(messages, tools, cancel, sink, None)
            .await
    }

    async fn complete_with_partial_usage(
        &self,
        messages: Vec<ModelMessage>,
        tools: Vec<ToolDefinition>,
        cancel: CancellationToken,
        sink: DeltaSink,
        partial_usage: PartialUsageSink,
    ) -> AppResult<ModelAnswer> {
        self.complete_inner(messages, tools, cancel, sink, Some(partial_usage))
            .await
    }
}
pub fn cancelled() -> AppError {
    AppError::new("CANCELLED", "操作已取消")
}
pub(crate) fn stream_idle_timeout(idle: Duration) -> AppError {
    AppError::new(
        "MODEL_TIMEOUT",
        format!("模型流 {} 秒未收到数据，连接已中断", idle.as_secs()),
    )
}
pub(crate) fn transport_error(e: reqwest::Error) -> AppError {
    AppError::new(
        if e.is_timeout() {
            "MODEL_TIMEOUT"
        } else {
            "MODEL_TRANSPORT"
        },
        if e.is_timeout() {
            "模型请求超时"
        } else {
            "无法连接或读取模型服务；请检查网络和代理"
        },
    )
}

// Only whitelisted error identifiers affect classification; provider text is never exposed.
async fn http_error(response: reqwest::Response, cancel: CancellationToken) -> AppResult<AppError> {
    let status = response.status().as_u16();
    let mut code = match status {
        401 | 403 => "MODEL_AUTH",
        404 | 405 => "MODEL_ENDPOINT",
        400 | 422 => "MODEL_REQUEST",
        429 => "MODEL_RATE_LIMIT",
        _ => "MODEL_HTTP",
    };
    let mut bytes = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) =
        tokio::select! {_=cancel.cancelled()=>return Err(cancelled()),next=stream.next()=>next}
    {
        let Ok(chunk) = chunk else { break };
        if bytes.len() + chunk.len() > 16 * 1024 {
            break;
        }
        bytes.extend_from_slice(&chunk);
    }
    if let Ok(value) = serde_json::from_slice::<Value>(&bytes) {
        let error = &value["error"];
        let kind = error["code"]
            .as_str()
            .or_else(|| error["type"].as_str())
            .unwrap_or("");
        if matches!(kind, "model_not_found" | "invalid_model" | "unknown_model")
            || error["param"] == "model"
        {
            code = "MODEL_ID";
        } else if matches!(
            kind,
            "invalid_api_key" | "authentication_error" | "permission_error"
        ) {
            code = "MODEL_AUTH";
        } else if matches!(
            kind,
            "unsupported_protocol" | "invalid_api_version" | "unsupported_api"
        ) {
            code = "MODEL_PROTOCOL";
        }
    }
    let message = match code {
        "MODEL_AUTH" => "供应商认证失败，请检查该供应商的 API Key 和权限",
        "MODEL_ID" => "模型不可用，请检查模型 ID 及账号模型权限",
        "MODEL_ENDPOINT" => "协议端点不可用，请检查供应商及协议选择",
        "MODEL_PROTOCOL" => "供应商不支持当前协议或协议版本",
        "MODEL_RATE_LIMIT" => "供应商限流或额度不足",
        _ => "模型请求失败，请检查协议参数和服务状态",
    };
    Ok(AppError::new(code, format!("{message}（HTTP {status}）")))
}

#[cfg(test)]
mod proxy_builder_tests {
    use super::*;

    #[test]
    fn apply_proxy_builds_clients_for_all_modes() {
        let build = |settings: ProxySettings| {
            apply_proxy(
                reqwest::Client::builder()
                    .connect_timeout(Duration::from_secs(5))
                    .redirect(reqwest::redirect::Policy::none()),
                &settings,
            )
            .unwrap()
            .build()
            .map_err(transport_error)
            .unwrap()
        };
        build(ProxySettings::direct());
        build(ProxySettings::system());
        build(ProxySettings::custom("http://127.0.0.1:1"));
    }

    #[test]
    fn apply_proxy_rejects_invalid_custom_url() {
        let err = apply_proxy(
            reqwest::Client::builder(),
            &ProxySettings::custom("bogus://nope"),
        )
        .unwrap_err();
        assert_eq!(err.code, "MODEL_PROXY");
    }
}
