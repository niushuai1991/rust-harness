//! Shared wire vocabulary. Persistent event cursors are decimal strings to avoid JS precision loss.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use specta::Type;
/// A named recursive JSON definition prevents infinite inlining during TS export.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(untagged)]
pub enum JsonValue {
    Null,
    Boolean(bool),
    Number(f64),
    Text(String),
    Array(Vec<JsonValue>),
    Object(std::collections::HashMap<String, JsonValue>),
}
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(transparent)]
pub struct JsonPayload(#[specta(type = JsonValue)] pub Value);

pub fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}
pub fn now() -> String {
    chrono::Utc::now().to_rfc3339()
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AppError {
    pub code: String,
    pub message: String,
}
impl AppError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }
}
impl std::fmt::Display for AppError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}
impl std::error::Error for AppError {}
pub type AppResult<T> = Result<T, AppError>;

/// 工作区默认执行位置与会话执行位置：直接写入源项目（新项目默认）、隔离副本
/// （改动经审阅同步）或宿主代建会话 worktree（改动直落真实分支工作区）。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ExecutionMode {
    /// 直接以源项目目录为执行根：不复制、不建 worktree、shell 无沙箱。
    Direct,
    /// 隔离副本（旧记录缺字段时的兼容默认）：改动经差异审阅后同步回源项目。
    #[default]
    Replica,
    Worktree,
}

/// 宿主为会话代建的 worktree 登记（见[执行模式规范](../../../docs/specs/worktree-execution.md)）。
#[derive(Debug, Clone, Serialize, Deserialize, Type, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SessionWorktree {
    pub path: String,
    pub branch: String,
    /// 沙箱 capability 派生用的会话 id：创建者会话；子代理复用时保持父会话值。
    #[serde(default)]
    pub capability_id: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceInfo {
    pub id: String,
    pub source_path: String,
    pub replica_path: String,
    pub created_at: String,
    /// 项目显示名；创建未填时归一化为源目录名，加载旧记录（无此字段）时空值同样归一化，永不为空。
    #[serde(default)]
    pub name: String,
    /// 会话列表「项目」视图置顶标记；工作区记录本身不落库，由桌面端从 settings KV 派生注入。
    #[serde(default)]
    pub pinned: bool,
    /// 项目移除（隐藏）标记：仅从任务列表入口隐藏，工作区记录与会话原样保留；
    /// 工作区记录本身不落库，由桌面端从 settings KV 派生注入。
    #[serde(default)]
    pub hidden: bool,
    /// 工作区默认执行位置；旧记录缺省为隔离副本（兼容语义），新建项目由调用方显式传直接模式。
    #[serde(default)]
    pub execution_mode: ExecutionMode,
    /// 宿主代建的会话 worktree 登记，键为会话 id；未选择 worktree 的会话不在其中。
    #[serde(default)]
    pub worktrees: std::collections::BTreeMap<String, SessionWorktree>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct FileChange {
    pub path: String,
    pub kind: String,
    pub before_hash: Option<String>,
    pub after_hash: Option<String>,
    pub source_hash: Option<String>,
    pub conflict: bool,
    pub before_text: Option<String>,
    pub after_text: Option<String>,
    /// 改动来源 worktree 的分支名（worktree 无分支时为目录名）：扫描源项目下
    /// git worktree（含手动创建）产生的改动填写；隔离副本模式为空。
    #[serde(default)]
    #[specta(optional)]
    pub worktree: Option<String>,
}

/// 单文件 unified diff 视图（桌面端右侧面板懒加载）；unified 为 None 表示二进制或超限。
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceFileDiff {
    pub path: String,
    pub unified: Option<String>,
}

/// 工作副本文件的有界预览（桌面端右侧面板）。
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceFilePreview {
    pub path: String,
    pub content: String,
    pub truncated: bool,
    pub binary: bool,
    #[specta(type = f64)]
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SessionInfo {
    pub id: String,
    pub workspace_id: String,
    pub title: String,
    pub created_at: String,
    pub updated_at: String,
    /// 子代理归属的父会话；由运行时从 subagent.created 事件推导，存储层恒为空。
    pub parent_id: Option<String>,
    /// 归档时刻（RFC3339）；None 表示未归档。归档只是桌面侧列表隐藏，不影响事件与跨端同步。
    #[serde(default)]
    pub archived_at: Option<String>,
    /// 会话固化的执行位置；None 表示跟随工作区默认（历史会话兼容）。
    #[serde(default)]
    pub execution_mode: Option<ExecutionMode>,
    /// 会话最后一次实际执行所用的模型（`ModelConfig.id`）；只在执行回合时写入，
    /// 选择器切换但未发送消息不改变它。None 表示会话尚未执行（历史会话兼容）。
    #[serde(default)]
    pub model_id: Option<String>,
    /// 该次执行使用的推理档位；模型无档位或未知时为 None。
    #[serde(default)]
    pub model_effort: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SessionEvent {
    pub id: String,
    pub session_id: String,
    pub seq: String,
    pub kind: String,
    #[specta(type = JsonValue)]
    pub data: Value,
    pub created_at: String,
}

/// `purge_request_snapshots` 的结果：删除的事件行数与释放字节估算（按 `LENGTH(data)` 计）。
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PurgeSummary {
    pub rows: u64,
    pub bytes: u64,
}

/// 会话时间线的全量快照：一次返回侧聊继承边界之后的全部事件与回合元数据。
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TimelineSnapshot {
    pub session_id: String,
    pub events: Vec<SessionEvent>,
    pub through_seq: String,
    pub turns: Vec<TimelineTurn>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TimelineTurn {
    pub start_seq: String,
    #[serde(default)]
    pub run_id: Option<String>,
    pub end_seq: Option<String>,
    pub status: Option<String>,
    pub final_message_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum LiveEvent {
    Durable {
        event: SessionEvent,
    },
    Delta {
        session_id: String,
        request_id: String,
        index: u32,
        text: String,
        reasoning: bool,
    },
    Status {
        session_id: String,
        status: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ToolDefinition {
    pub name: String,
    pub description: String,
    #[specta(type = JsonValue)]
    pub parameters: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    #[specta(type = JsonValue)]
    pub arguments: Value,
    /// 模型返回的工具参数无法解析为 JSON 时的原始文本；arguments 固定为空对象。
    /// 仅随内存中的调用对象传递：序列化与反序列化都不携带它，事件持久化、
    /// 历史投影与模型请求看到的都是空对象参数；恢复场景由 schema 校验兜底。
    #[serde(skip)]
    #[specta(optional)]
    pub unparsed_arguments: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ToolResult {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(type = Option<JsonValue>, optional)]
    pub structured_content: Option<Value>,
    pub content: String,
    pub is_error: bool,
    /// edit/write 成功结果的 unified diff（桌面对话流行级差异展示）；其余为 None。
    #[serde(default)]
    #[specta(optional)]
    pub diff: Option<String>,
    /// 本结果由提权重跑产生（用户审批后无沙箱重跑一次）。
    #[serde(default)]
    pub escalated: bool,
    /// 外部工具返回的图片附件：宿主结算时存为会话附件，字节不直接进入模型上下文。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[specta(optional)]
    pub images: Vec<ToolImage>,
}

/// 外部工具返回的单张图片（base64 编码；由宿主结算保存）。
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ToolImage {
    pub media_type: String,
    pub data: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalRequest {
    pub id: String,
    pub session_id: String,
    pub tool: String,
    #[specta(type = JsonValue)]
    pub arguments: Value,
    pub reason: String,
    /// 提权重跑标记：shell 命令被沙箱拦截且用户审批通过后，无沙箱重跑一次的裁决。
    #[serde(default)]
    pub escalated: bool,
}

/// `ask_user` 提问的候选项；`description` 为补充说明，可缺省。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AskOption {
    pub label: String,
    #[serde(default)]
    #[specta(optional)]
    pub description: Option<String>,
}

/// 一次向用户的提问请求（`ask.request` 事件 data）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AskRequest {
    pub id: String,
    pub session_id: String,
    pub question: String,
    /// 可选 Markdown 正文（计划审批时为计划全文）：`question` 保持简短引导句，
    /// 正文拆到 `detail` 由宿主按 Markdown 渲染；普通提问缺省，展示行为不变。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub detail: Option<String>,
    /// 候选项；为空表示纯自由文本提问。有候选项时仍允许自由输入。
    #[serde(default)]
    pub options: Vec<AskOption>,
}

/// 提问答复来源：用户选中的候选项、自由输入，或无人在场/超时的自动结算。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum AskSource {
    /// 用户选择的候选项。
    #[default]
    Selected,
    /// 用户自由输入的文本。
    Text,
    /// 宿主无人在场（非交互会话）自动结算。
    Unattended,
    /// 挂起超过等待上限自动结算。
    Timeout,
}

/// 提问答复：给模型的文本与来源（`ask.resolved` 事件 data 与回传入口共用）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AskAnswer {
    pub text: String,
    pub source: AskSource,
}

impl AskAnswer {
    /// 无人在场的统一结算答复（运行时 unattended、等待超时与宿主 EOF 共用语义）。
    pub fn unattended() -> Self {
        Self {
            text: "当前无用户在场（未答复）".into(),
            source: AskSource::Unattended,
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ApiMode {
    #[default]
    ChatCompletions,
    Responses,
    Anthropic,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ProtocolEndpoint {
    pub api_mode: ApiMode,
    pub base_url: String,
}
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ProviderCompatibility {
    #[default]
    Standard,
    DeepSeek,
    BigModel,
}

/// 供应商认证方式：静态 API key 或 ChatGPT 账号 OAuth（token 由登录流程动态维护）。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ProviderAuth {
    #[default]
    ApiKey,
    ChatGptOAuth,
}

/// 模型与 OAuth 流量的代理模式：不使用代理、跟随系统、自定义地址。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ProxyMode {
    /// 显式禁用代理：忽略环境变量与操作系统代理设置，全部直连。
    #[default]
    Direct,
    /// 跟随系统：读取环境变量与操作系统代理设置（Windows/macOS 读系统配置）。
    System,
    /// 自定义代理地址（`http(s)://` 或 `socks5://`），仅 `ProxySettings.url` 非空时合法。
    Custom,
}

/// 全局代理设置：KV `app.proxy`，缺省跟随系统；模型请求、ChatGPT OAuth、
/// 模型列表与供应商额度请求共用。存储损坏或缺字段时回退缺省值。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ProxySettings {
    pub mode: ProxyMode,
    /// 自定义代理地址；仅 `mode=custom` 时消费。
    #[serde(default)]
    pub url: String,
}

impl Default for ProxySettings {
    fn default() -> Self {
        Self {
            mode: ProxyMode::System,
            url: String::new(),
        }
    }
}

impl ProxySettings {
    pub fn direct() -> Self {
        Self {
            mode: ProxyMode::Direct,
            url: String::new(),
        }
    }
    pub fn system() -> Self {
        Self::default()
    }
    pub fn custom(url: impl Into<String>) -> Self {
        Self {
            mode: ProxyMode::Custom,
            url: url.into(),
        }
    }
}
/// 已知推理档位，语义强度从低到高；efforts 为空表示该模型不提供 effort 选择。
pub const KNOWN_EFFORTS: [&str; 6] = ["disabled", "minimal", "low", "medium", "high", "max"];

/// 已知审批策略档位（五档权限模式），与 CLI `--approval`、ACP modes、桌面选择器一一对应。
pub const KNOWN_APPROVALS: [&str; 5] = ["ask", "edit", "auto", "never", "guarded"];

/// 审批策略档位：一次审批请求由谁裁决。
///
/// `decide` 返回 `Some(allow)` 表示按档位直接结算；返回 `None` 表示该档位无法自动裁决，
/// 交由宿主（终端 y/n、桌面审批卡片、ACP `session/request_permission`）交互决定。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ApprovalPolicy {
    /// 每次确认：一律交互询问。
    #[default]
    Ask,
    /// 自动编辑：`write`/`edit` 自动放行，其余工具仍询问。
    Edit,
    /// 完全访问：全部自动放行（改动仍只落工作副本，进原项目仍需 apply）。
    Auto,
    /// 只读：需审批工具一律自动拒绝；内置 shell 的只读命令白名单（与计划模式同一判定）免审批放行。
    Never,
    /// 自主：全部自动放行，但 `shell` 命中[`dangerous_shell_rule`]时询问。
    Guarded,
}

impl ApprovalPolicy {
    /// 解析档位字符串（[`KNOWN_APPROVALS`] 内的值，大小写不敏感）。
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value.to_ascii_lowercase().as_str() {
            "ask" => Self::Ask,
            "edit" => Self::Edit,
            "auto" => Self::Auto,
            "never" => Self::Never,
            "guarded" => Self::Guarded,
            _ => return None,
        })
    }

    /// 档位的规范字符串形式（即 [`KNOWN_APPROVALS`] 中的值）。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ask => "ask",
            Self::Edit => "edit",
            Self::Auto => "auto",
            Self::Never => "never",
            Self::Guarded => "guarded",
        }
    }

    /// 单次审批裁决：各宿主共用的唯一决策实现。
    ///
    /// `request.escalated` 表示无沙箱重跑：绕过沙箱边界的操作不适用「自动编辑」档的
    /// 文件放行语义，仍交交互裁决；`never` 对只读白名单之外的工具一律拒绝，`auto` 放行，`guarded` 走危险规则。
    pub fn decide(self, request: &ApprovalRequest) -> Option<bool> {
        match self {
            Self::Ask => None,
            Self::Edit if request.escalated => None,
            Self::Edit => matches!(request.tool.as_str(), "write" | "edit").then_some(true),
            Self::Auto => Some(true),
            Self::Never if request.tool == "shell" && !request.escalated => {
                // 只读：内置 shell 沿用计划模式的只读命令白名单（`read_only_shell_command`），
                // 只放行可静态证明只读的命令；提权重跑绕过沙箱，不放宽。
                let command = request
                    .arguments
                    .get("command")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                Some(read_only_shell_command(command))
            }
            Self::Never => Some(false),
            Self::Guarded => {
                // 交互终端（ConPTY PowerShell）无法静态预审后续输入，一律保守询问；
                // 用户批准打开后，terminal_write 免审批即构成已确认闭环。
                if request.tool == "terminal_open" {
                    return None;
                }
                // 命令承载类工具与 shell 同守危险规则：background_run 执行任意命令，
                // 直接模式还是无沙箱宿主令牌，不能因工具名不同绕过检查。
                let command = match request.tool.as_str() {
                    "shell" | "background_run" => {
                        request.arguments.get("command").and_then(Value::as_str)?
                    }
                    _ => return Some(true),
                };
                if command.trim().is_empty() || dangerous_shell_rule(command).is_some() {
                    None
                } else {
                    Some(true)
                }
            }
        }
    }
}

/// 自主（guarded）档的危险 shell 命令识别：命中返回规则标识，未命中返回 `None`。
///
/// 纯文本启发式，不解析完整 shell 语法：
/// - 按 `&&`/`||`/`;`/`&`/`|`/换行分段逐段评估，支持一层常见包装命令（`cmd /c`、`powershell -c` 等）；
/// - 含动态展开（`%VAR%`、`$var`/`$()`、反引号）或超长命令一律保守视为需确认（`unsupported`）；
/// - 含 `--help`/`-h`/`/?` 的查询命令不拦；
/// - 覆盖破坏性 git 操作、递归删除与系统级命令（Windows 优先，兼容 POSIX 写法）。
pub fn dangerous_shell_rule(command: &str) -> Option<&'static str> {
    if command.len() > 4096 {
        return Some("unsupported");
    }
    split_segments(command)
        .iter()
        .find_map(|segment| evaluate_segment(segment, 0))
}

/// 引号感知的分段：分段符在引号外才生效，连续分段符合并。
fn split_segments(command: &str) -> Vec<String> {
    let mut segments = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut chars = command.chars().peekable();
    while let Some(c) = chars.next() {
        match quote {
            Some(q) => {
                current.push(c);
                if c == q {
                    quote = None;
                }
            }
            None => match c {
                '\'' | '"' => {
                    quote = Some(c);
                    current.push(c);
                }
                ';' | '&' | '|' | '\n' => {
                    while matches!(chars.peek(), Some('&' | '|' | ';')) {
                        chars.next();
                    }
                    segments.push(std::mem::take(&mut current));
                }
                _ => current.push(c),
            },
        }
    }
    segments.push(current);
    segments
}

/// 递归深度上限：包装命令最多剥三层。
const MAX_UNWRAP_DEPTH: u8 = 3;

fn evaluate_segment(segment: &str, depth: u8) -> Option<&'static str> {
    if depth >= MAX_UNWRAP_DEPTH {
        return Some("unsupported");
    }
    let tokens = tokenize(segment);
    if tokens.is_empty() {
        return None;
    }
    // 查询命令不拦。
    if tokens
        .iter()
        .any(|t| t == "-h" || t == "--help" || t == "/?")
    {
        return None;
    }
    // 引号外的动态展开无法静态求值，保守询问。
    if has_dynamic_expansion(segment) {
        return Some("unsupported");
    }
    // 包装命令（cmd /c …、powershell -command …、bash -c …）剥壳后评估内层。
    if let Some(inner) = unwrap_wrapper(&tokens) {
        return evaluate_segment(&inner, depth + 1);
    }
    rule_for(&tokens)
}

/// 引号感知分词：返回去引号后的 token 列表。
fn tokenize(segment: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut has_token = false;
    for c in segment.chars() {
        match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                } else {
                    current.push(c);
                }
            }
            None => match c {
                '\'' | '"' => {
                    quote = Some(c);
                    has_token = true;
                }
                c if c.is_whitespace() => {
                    if has_token {
                        tokens.push(std::mem::take(&mut current));
                        has_token = false;
                    }
                }
                _ => {
                    current.push(c);
                    has_token = true;
                }
            },
        }
    }
    if has_token {
        tokens.push(current);
    }
    tokens
}

/// 引号外（单引号内除外）出现变量或子命令展开记为动态片段。
fn has_dynamic_expansion(segment: &str) -> bool {
    let mut quote: Option<char> = None;
    for c in segment.chars() {
        match quote {
            Some('\'') => {
                if c == '\'' {
                    quote = None;
                }
            }
            Some(_) => {
                if c == '"' {
                    quote = None;
                }
            }
            None => match c {
                '\'' => quote = Some('\''),
                '"' => quote = Some('"'),
                '%' | '$' | '`' => return true,
                _ => {}
            },
        }
    }
    false
}

/// 已知包装命令：返回内层命令串（后续 token 重新拼接）。
fn unwrap_wrapper(tokens: &[String]) -> Option<String> {
    let program = tokens[0].rsplit(['/', '\\']).next().unwrap_or(&tokens[0]);
    let program = program.strip_suffix(".exe").unwrap_or(program);
    let is_wrapper = matches!(
        program.to_ascii_lowercase().as_str(),
        "cmd" | "powershell" | "pwsh" | "bash" | "sh" | "wsl" | "start"
    );
    if !is_wrapper {
        return None;
    }
    // 跳过包装参数（/c、/k、-c、-command、/d /s 等），内层命令从首个非 flag token 开始。
    let mut index = 1;
    while index < tokens.len() && tokens[index].starts_with('-')
        || (index < tokens.len() && tokens[index].starts_with('/'))
    {
        index += 1;
    }
    if index >= tokens.len() {
        return None;
    }
    Some(tokens[index..].join(" "))
}

/// 识别一条命令的规则；`tokens` 为去引号 token。
fn rule_for(tokens: &[String]) -> Option<&'static str> {
    let program = shell_program(&tokens[0]);
    let args = &tokens[1..];
    match program.as_str() {
        "git" => git_rule(args),
        "rm" => rm_rule(args),
        "rd" | "rmdir" => rd_rule(args),
        "del" | "erase" => del_rule(args),
        "remove-item" | "ri" => remove_item_rule(args),
        "dd" | "mkfs" | "mkfs.ntfs" | "mkfs.ext2" | "mkfs.ext3" | "mkfs.ext4" | "mkfs.vfat"
        | "mount" | "umount" | "diskpart" | "shutdown" | "format" => Some("system-storage"),
        "cipher"
            if args.iter().any(|t| {
                t.eq_ignore_ascii_case("/w") || t.to_ascii_lowercase().starts_with("/w:")
            }) =>
        {
            Some("system-storage")
        }
        "reg"
            if args
                .first()
                .is_some_and(|t| t.eq_ignore_ascii_case("delete")) =>
        {
            Some("system-storage")
        }
        "robocopy"
            if args
                .iter()
                .any(|t| t.eq_ignore_ascii_case("/mir") || t.eq_ignore_ascii_case("/purge")) =>
        {
            Some("system-storage")
        }
        _ => None,
    }
}

/// git 子命令规则：跳过全局选项（含取值选项）后按子命令判定。
fn git_rule(args: &[String]) -> Option<&'static str> {
    let mut index = 0;
    while index < args.len() {
        let token = args[index].as_str();
        if matches!(
            token,
            "-C" | "--git-dir" | "--work-tree" | "--namespace" | "-c"
        ) {
            index += 2;
        } else if token.starts_with('-') {
            index += 1;
        } else {
            break;
        }
    }
    let sub = args.get(index)?;
    let rest = &args[index + 1..];
    match sub.as_str() {
        "reset" if rest.iter().any(|t| t == "--hard") => Some("git-reset-hard"),
        "clean" if rest.iter().any(|t| clean_force_flag(t)) => Some("git-clean-force"),
        "push" if !rest.iter().any(|t| t == "--dry-run") => rest
            .iter()
            .any(|t| {
                t == "-f"
                    || t == "--force"
                    || t == "--force-with-lease"
                    || t == "--mirror"
                    || t.starts_with('+')
            })
            .then_some("git-push-force"),
        "stash" if rest.first().is_some_and(|t| t == "drop" || t == "clear") => {
            Some("git-stash-clear")
        }
        "worktree" if rest.first().is_some_and(|t| t == "remove") => rest
            .iter()
            .any(|t| t == "--force" || t == "-f")
            .then_some("git-worktree-force-remove"),
        "checkout" if rest.iter().any(|t| t == "--" || t == "." || t == "..") => {
            Some("git-discard-tree")
        }
        "restore" => Some("git-discard-tree"),
        _ => None,
    }
}

/// `git clean` 的删除性旗标：`-f`/`--force` 及含 `f` 的短旗标组合（`-fd` 等）。
fn clean_force_flag(token: &str) -> bool {
    token == "--force"
        || (token.starts_with('-') && !token.starts_with("--") && token[1..].contains('f'))
}

/// POSIX `rm`：递归删除且（多操作数或含 glob）判危险；根路径/主目录缩写无论操作数个数一律判危险。
fn rm_rule(args: &[String]) -> Option<&'static str> {
    let recursive = args.iter().any(|t| {
        t == "--recursive"
            || (t.starts_with('-') && !t.starts_with("--") && t[1..].contains(['r', 'R']))
    });
    if !recursive {
        return None;
    }
    let operands: Vec<&String> = args.iter().filter(|t| !t.starts_with('-')).collect();
    if operands.iter().any(|t| is_root_like(t)) {
        return Some("remove-critical-path");
    }
    let glob = operands.iter().any(|t| t.contains(['*', '?', '[']));
    (operands.len() >= 2 || glob).then_some("remove-critical-path")
}

/// 根路径、盘符根或 `~` 主目录缩写。
fn is_root_like(token: &str) -> bool {
    let t = token.trim();
    t == "/"
        || t == "\\"
        || t == "~"
        || t.starts_with("~/")
        || t.starts_with("~\\")
        || t.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
            && matches!(t.as_bytes().get(1), Some(b':'))
            && t[2..].chars().all(|c| c == '\\' || c == '/')
}

/// cmd `rd`/`rmdir`：`/s` 递归删除。
fn rd_rule(args: &[String]) -> Option<&'static str> {
    args.iter()
        .any(|t| t.eq_ignore_ascii_case("/s"))
        .then_some("remove-critical-path")
}

/// cmd `del`/`erase`：`/s` 递归子目录删除。
fn del_rule(args: &[String]) -> Option<&'static str> {
    args.iter()
        .any(|t| t.eq_ignore_ascii_case("/s"))
        .then_some("remove-critical-path")
}

/// PowerShell `Remove-Item`：`-Recurse`/`-r` 递归删除。
fn remove_item_rule(args: &[String]) -> Option<&'static str> {
    args.iter()
        .any(|t| t.eq_ignore_ascii_case("-recurse") || t.eq_ignore_ascii_case("-r"))
        .then_some("remove-critical-path")
}

/// 计划模式只读 shell 判定：引号感知分段后，每一段都必须是已知只读命令。
/// 与审批免检和危险命令黑名单相互独立：这里采用正向白名单，
/// 无法静态证明只读（动态展开、重定向落盘、未知程序）一律拒绝。
pub fn read_only_shell_command(command: &str) -> bool {
    !command.trim().is_empty()
        && command.len() <= 4096
        && split_segments(&strip_stderr_merge(command))
            .iter()
            .all(|segment| read_only_segment(segment, 0))
}

/// 引号外剔除 `2>&1`（stderr 并入 stdout，不落盘）。分段器会把其中的
/// `|`/`&` 当分段符切开，评估前先摘除；`2>&1 > file` 的落盘部分仍会拒绝。
fn strip_stderr_merge(command: &str) -> String {
    let mut result = String::with_capacity(command.len());
    let mut quote: Option<char> = None;
    let mut chars = command.chars().peekable();
    while let Some(c) = chars.next() {
        match quote {
            Some(q) => {
                result.push(c);
                if c == q {
                    quote = None;
                }
            }
            None => {
                if c == '\'' || c == '"' {
                    quote = Some(c);
                    result.push(c);
                } else if c == '2' && chars.peek() == Some(&'>') {
                    // 延迟判断：不匹配完整 `2>&1` 时按原样补回已读字符。
                    let mut lookahead = String::from("2");
                    while lookahead.len() < 4
                        && let Some(&next) = chars.peek()
                    {
                        lookahead.push(next);
                        chars.next();
                    }
                    if lookahead != "2>&1" {
                        result.push_str(&lookahead);
                    }
                } else {
                    result.push(c);
                }
            }
        }
    }
    result
}

fn read_only_segment(segment: &str, depth: u8) -> bool {
    if depth >= MAX_UNWRAP_DEPTH {
        return false;
    }
    let tokens = tokenize(segment);
    if tokens.is_empty() {
        return true;
    }
    // 重定向落盘拒绝；仅 `2>&1`（stderr 并入 stdout）不落盘可放行。`<` 亦不放行。
    if tokens
        .iter()
        .any(|t| (t.contains('>') && t != "2>&1") || t.contains('<'))
    {
        return false;
    }
    // 引号外动态展开无法静态求值，保守拒绝。
    if has_dynamic_expansion(segment) {
        return false;
    }
    // 包装命令（cmd /c …、powershell -Command …）剥壳后评估内层。
    if let Some(inner) = unwrap_wrapper(&tokens) {
        return read_only_segment(&inner, depth + 1);
    }
    read_only_rule(&tokens)
}

/// 帮助/版本查询旗标：任意程序仅带这些参数视为只读。`-v` 不在内（部分程序是 verbose 执行）。
fn is_info_flag(token: &str) -> bool {
    matches!(token, "--help" | "-h" | "/?" | "--version" | "-V")
}

/// 识别一条只读命令；`tokens` 为去引号 token。
fn read_only_rule(tokens: &[String]) -> bool {
    let program = shell_program(&tokens[0]);
    let args = &tokens[1..];
    if !args.is_empty() && args.iter().all(|t| is_info_flag(t)) {
        return true;
    }
    match program.as_str() {
        "git" => read_only_git_rule(args),
        "ls" | "dir" | "tree" | "du" | "df" | "cat" | "type" | "head" | "tail" | "wc" | "stat"
        | "file" | "get-content" | "gc" | "get-childitem" | "gci" | "get-item" | "gi" => true,
        "rg" | "grep" | "findstr" | "fd" | "where" | "which" | "get-command" | "gcm" => true,
        "ps" | "tasklist" | "whoami" | "hostname" | "uname" | "systeminfo" | "env" | "printenv"
        | "get-date" => true,
        // Unix date 的 -s/--set 会改系统时间。
        "date" => !args.iter().any(|t| t == "-s" || t == "--set"),
        // Unix find 的 -delete/-exec 系列会写删。
        "find" => !args.iter().any(|t| {
            matches!(
                t.as_str(),
                "-delete"
                    | "-exec"
                    | "-execdir"
                    | "-ok"
                    | "-okdir"
                    | "-fprint"
                    | "-fprintf"
                    | "-fls"
            )
        }),
        _ => false,
    }
}

/// git 只读子命令：跳过全局选项（含取值选项）后判定。
fn read_only_git_rule(args: &[String]) -> bool {
    let mut index = 0;
    while index < args.len() {
        let token = args[index].as_str();
        if matches!(
            token,
            "-C" | "--git-dir" | "--work-tree" | "--namespace" | "-c"
        ) {
            index += 2;
        } else if token.starts_with('-') {
            index += 1;
        } else {
            break;
        }
    }
    let Some(sub) = args.get(index) else {
        return false;
    };
    let rest = &args[index + 1..];
    match sub.as_str() {
        // 任意参数均只读；--output 是 git 自带的重定向落盘，排除。
        "status" | "log" | "diff" | "show" | "blame" | "rev-parse" | "describe" | "ls-files"
        | "shortlog" | "cat-file" | "grep" | "ls-remote" | "merge-base" | "cherry" => !rest
            .iter()
            .any(|t| t == "--output" || t.starts_with("--output=")),
        "branch" => {
            rest.is_empty()
                || rest.iter().all(|t| {
                    matches!(
                        t.as_str(),
                        "-a" | "--all" | "-l" | "--list" | "-v" | "-vv" | "--show-current"
                    )
                })
        }
        // tag 列出可带匹配模式（-l v1.*）；混入其他旗标（如 -d 删除）即拒绝。
        "tag" => {
            rest.is_empty()
                || (matches!(
                    rest.first().map(String::as_str),
                    Some("-l") | Some("--list")
                ) && rest[1..].iter().all(|t| !t.starts_with('-')))
        }
        "remote" => rest.is_empty() || rest.iter().all(|t| t == "-v" || t == "--verbose"),
        "stash" => matches!(
            rest.first().map(String::as_str),
            Some("list") | Some("show")
        ),
        "worktree" => matches!(rest.first().map(String::as_str), None | Some("list")),
        "reflog" => matches!(rest.first().map(String::as_str), None | Some("show")),
        "config" => rest
            .first()
            .is_some_and(|t| t == "--list" || t == "-l" || t.starts_with("--get")),
        _ => false,
    }
}

/// 程序名归一化：剥目录路径与可执行后缀，转小写。
fn shell_program(token: &str) -> String {
    let program = token.rsplit(['/', '\\']).next().unwrap_or(token);
    let program = program
        .strip_suffix(".exe")
        .or_else(|| program.strip_suffix(".cmd"))
        .or_else(|| program.strip_suffix(".bat"))
        .or_else(|| program.strip_suffix(".com"))
        .or_else(|| program.strip_suffix(".ps1"))
        .unwrap_or(program);
    program.to_ascii_lowercase()
}

/// 内置供应商随程序分发的只读模型条目；启用状态由个人层的 `disabled_models` 覆盖。
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct BuiltinModel {
    /// 模型图片输入能力，None 表示未知；不代表宿主支持原生图片输入。
    #[serde(default)]
    pub supports_vision: Option<bool>,
    /// 模型视频输入能力，None 表示未知；与图片能力独立记录。
    #[serde(default)]
    pub supports_video: Option<bool>,
    pub id: String,
    pub name: String,
    pub efforts: Vec<String>,
    /// 上下文窗口（tokens）；旧存储缺省为 None，未知窗口时前端隐藏用量指示器。
    #[serde(default)]
    pub context_window: Option<u32>,
    /// 最大输出（tokens）；旧存储缺省为 None，未配置时请求按协议方言的兜底值发送。
    #[serde(default)]
    pub max_output_tokens: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ProviderInfo {
    #[serde(default)]
    pub compatibility: ProviderCompatibility,
    #[serde(default)]
    pub auth: ProviderAuth,
    pub id: String,
    pub name: String,
    pub builtin: bool,
    pub endpoints: Vec<ProtocolEndpoint>,
    pub default_model: String,
    pub credential_ref: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub builtin_models: Vec<BuiltinModel>,
    #[serde(default)]
    pub disabled_models: Vec<String>,
    /// 供应商级端点优先级；设置后该供应商下所有模型一律使用指定协议端点，None 跟随模型自身协议。
    #[serde(default)]
    pub endpoint_priority: Option<ApiMode>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ModelConfig {
    #[serde(default)]
    pub compatibility: ProviderCompatibility,
    #[serde(default)]
    pub auth: ProviderAuth,
    #[serde(default)]
    pub provider_id: String,
    #[serde(default)]
    pub api_mode: ApiMode,
    #[serde(default)]
    pub max_output_tokens: Option<u32>,
    /// 上下文窗口（tokens）；旧存储缺省为 None，未知窗口时前端隐藏用量指示器。
    #[serde(default)]
    pub context_window: Option<u32>,
    pub id: String,
    pub name: String,
    pub base_url: String,
    pub model: String,
    pub credential_ref: String,
    /// 支持的推理档位；为空表示不支持，UI 隐藏 effort 选择。
    #[serde(default)]
    pub efforts: Vec<String>,
    /// 当前默认档位；None 表示不干预、跟随供应商默认行为。
    #[serde(default)]
    pub effort: Option<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// 模型是否支持图片输入；None 表示未知。
    #[serde(default)]
    pub supports_vision: Option<bool>,
    /// 模型是否支持视频输入；None 表示未知。
    #[serde(default)]
    pub supports_video: Option<bool>,
    /// 由内置目录合成的条目；不可编辑或删除，只能启用/禁用。
    #[serde(default)]
    pub builtin: bool,
}

impl Default for ModelConfig {
    fn default() -> Self {
        Self {
            compatibility: ProviderCompatibility::default(),
            auth: ProviderAuth::default(),
            provider_id: String::new(),
            api_mode: ApiMode::default(),
            max_output_tokens: None,
            context_window: None,
            id: String::new(),
            name: String::new(),
            base_url: String::new(),
            model: String::new(),
            credential_ref: String::new(),
            efforts: Vec::new(),
            effort: None,
            enabled: true,
            supports_vision: None,
            supports_video: None,
            builtin: false,
        }
    }
}

/// 供应商剩余额度的卡片类别；与智谱 quota/limit 接口的 type/unit 匹配规则对应。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum UsageCardKind {
    FiveHour,
    Weekly,
    Tools,
}

/// 单张剩余额度卡；`remaining_percent` 为剩余百分比（接口的已用口径已反转），`reset_at` 为毫秒时间戳。
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ProviderUsageCard {
    pub kind: UsageCardKind,
    pub remaining_percent: Option<f64>,
    /// 毫秒时间戳远小于 2^53，specta 以 f64 导出 number，绕开 BigInt 禁令。
    #[specta(type = f64)]
    pub reset_at: Option<i64>,
}

/// 供应商套餐与剩余额度快照；即查即返，不落库。
#[derive(Debug, Clone, Default, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ProviderUsageSnapshot {
    /// 套餐显示名（如 GLM Coding Pro）；由接口 level 字段归一化而来。
    pub plan_name: Option<String>,
    pub cards: Vec<ProviderUsageCard>,
}

/// ChatGPT 登录流程状态机（桌面端轮询）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ChatGptLoginStatus {
    /// 本窗口未发起过登录。
    #[default]
    Idle,
    /// 等待浏览器回调。
    Pending,
    /// 登录成功且凭据已保存。
    Completed,
    /// 登录失败（error 携带原因）。
    Failed,
    /// 用户取消。
    Cancelled,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ChatGptLoginState {
    pub status: ChatGptLoginStatus,
    pub email: Option<String>,
    pub plan_type: Option<String>,
    pub error: Option<String>,
}

/// ChatGPT 账号登录信息查询；不含任何 token。
#[derive(Debug, Clone, Default, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ChatGptAccountInfo {
    pub logged_in: bool,
    pub email: Option<String>,
    pub plan_type: Option<String>,
    /// access token 到期时间（Unix 秒，远小于 2^53）。
    #[specta(type = f64)]
    pub expires_at: Option<i64>,
}

fn default_true() -> bool {
    true
}

/// 桌面端跨重启保留的上次选择；effort 为 None 表示跟随模型默认，workspace_id 为 None 表示尚未记录打开过的项目。
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DefaultSelection {
    pub model_id: String,
    pub effort: Option<String>,
    #[serde(default)]
    pub workspace_id: Option<String>,
}

/// 用户自定义预设：命名的会话能力配置包（模型/effort/审批策略），可选字段缺省表示该项不覆盖。
#[derive(Debug, Clone, Serialize, Deserialize, Type, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PresetConfig {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub model_id: Option<String>,
    #[serde(default)]
    pub effort: Option<String>,
    #[serde(default)]
    pub approval: Option<String>,
}

/// 预设列表行：配置附运行时计算的 broken 标记（不落库），可读但不可直接构建模型。
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PresetInfo {
    #[serde(flatten)]
    pub preset: PresetConfig,
    /// 预设不可用的原因（模型缺失/停用、effort 不支持等）；None 表示可用。
    pub broken: Option<String>,
}

/// 技能目录行：SKILL.md 扫描结果附禁用标记（docs/specs/skills.md）。
#[derive(Debug, Clone, Serialize, Deserialize, Type, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SkillInfo {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    /// 项目级为相对工作副本的路径，用户级为绝对路径；统一正斜杠。
    pub path: String,
    pub scope: SkillScope,
    pub enabled: bool,
    /// 技能不可用的原因（name 非法等）；None 表示可用。
    #[serde(default)]
    pub broken_reason: Option<String>,
    /// Plugin skill version dir (absolute, forward slashes); None otherwise.
    #[serde(default)]
    pub plugin_root: Option<String>,
}

/// 技能来源层：项目级（工作副本）与用户级（主目录 `~/.agents/skills/`）。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, Type, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum SkillScope {
    Project,
    User,
    Plugin,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PluginInfo {
    pub id: String,
    pub name: String,
    pub version: String,
    pub kind: String,
    pub enabled: bool,
    pub permissions: Vec<String>,
    pub status: String,
    pub description: String,
}

/// Host-managed, content-addressed attachment metadata. Never includes the imported host path.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactMetadata {
    pub hash: String,
    pub name: String,
    pub media_type: String,
    pub size: u32,
}
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactChunk {
    pub encoding: String,
    pub content: String,
    pub next_offset: Option<u32>,
    pub total_size: u32,
}

/// One configured language server: the command runs inside the platform sandbox.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct LspServerConfig {
    pub id: String,
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub extensions: Vec<String>,
    /// Server-specific `initializationOptions`; the harness pushes file contents
    /// itself, so servers needing it may disable their internal file watchers here.
    #[serde(default)]
    #[specta(type = JsonValue)]
    pub initialization_options: Value,
}

impl LspServerConfig {
    pub fn default_servers() -> Vec<Self> {
        vec![Self {
            id: "rust-analyzer".into(),
            command: "rust-analyzer".into(),
            args: vec![],
            extensions: vec!["rs".into()],
            initialization_options: Value::Null,
        }]
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct LspSettings {
    pub enabled: bool,
    pub servers: Vec<LspServerConfig>,
}

/// Runtime state of one language server connection, for host status queries.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct LspStatusEntry {
    pub workspace_id: String,
    pub server_id: String,
    pub running: bool,
    pub documents: u32,
    pub diagnostics: u32,
    pub scope_id: Option<String>,
    pub execution_root: Option<String>,
    pub error: Option<String>,
    pub state: String,
}

/// Latest todo/plan/goal entry of one session for the desktop overview panel.
/// Derived view over the event log; the event stream stays the source of truth.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PlanStateOverview {
    pub session_id: String,
    pub session_title: String,
    pub workspace_id: String,
    pub kind: String,
    #[specta(type = JsonValue)]
    pub data: Value,
    pub updated_at: String,
}

#[cfg(test)]
mod lsp_config_tests {
    use super::*;

    #[test]
    fn default_servers_map_rust_to_rust_analyzer() {
        let servers = LspServerConfig::default_servers();
        assert_eq!(servers.len(), 1);
        assert_eq!(servers[0].id, "rust-analyzer");
        assert_eq!(servers[0].command, "rust-analyzer");
        assert_eq!(servers[0].extensions, vec!["rs"]);
        assert!(servers[0].args.is_empty());
    }

    #[test]
    fn config_roundtrips_with_missing_optional_fields() {
        let config: LspServerConfig = serde_json::from_str(
            r#"{"id":"pyright","command":"pyright-langserver","extensions":["py"]}"#,
        )
        .unwrap();
        assert_eq!(config.args, Vec::<String>::new());
        assert_eq!(config.extensions, vec!["py"]);
    }
}

#[cfg(test)]
mod preset_tests {
    use super::*;

    /// 预设可选字段序列化缺省；camelCase 键名与桌面绑定一致。
    #[test]
    fn preset_roundtrips_with_optional_fields() {
        let preset = PresetConfig {
            id: "refactor".into(),
            name: "批量重构".into(),
            description: Some("自动审批跑批量任务".into()),
            model_id: Some("builtin:bigmodel:glm-5.3".into()),
            effort: Some("high".into()),
            approval: Some("auto".into()),
        };
        let json = serde_json::to_string(&preset).unwrap();
        assert!(json.contains("\"modelId\""));
        let back: PresetConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(back.id, "refactor");
        assert_eq!(back.model_id.as_deref(), Some("builtin:bigmodel:glm-5.3"));
        assert_eq!(back.effort.as_deref(), Some("high"));
        assert_eq!(back.approval.as_deref(), Some("auto"));
    }

    /// 旧存储/手写 JSON 允许只给 id，其余字段全部缺省。
    #[test]
    fn preset_minimal_json_defaults() {
        let preset: PresetConfig = serde_json::from_str(r#"{"id":"p1","name":"p1"}"#).unwrap();
        assert_eq!(preset.description, None);
        assert_eq!(preset.model_id, None);
        assert_eq!(preset.effort, None);
        assert_eq!(preset.approval, None);
    }

    /// 审批档位集合与五档权限模式一一对应。
    #[test]
    fn known_approvals_cover_policy_set() {
        assert_eq!(KNOWN_APPROVALS, ["ask", "edit", "auto", "never", "guarded"]);
    }
}

#[cfg(test)]
mod approval_policy_tests {
    use super::*;

    fn request(tool: &str, arguments: Value) -> ApprovalRequest {
        ApprovalRequest {
            id: "a1".into(),
            session_id: "s1".into(),
            tool: tool.into(),
            arguments,
            reason: "测试".into(),
            escalated: false,
        }
    }

    fn shell(command: &str) -> ApprovalRequest {
        request("shell", serde_json::json!({"command": command}))
    }

    #[test]
    fn escalated_decisions_follow_policy_matrix() {
        let mut normal = shell("git push origin feat/session-abc");
        normal.escalated = true;
        assert_eq!(ApprovalPolicy::Never.decide(&normal), Some(false));
        assert_eq!(ApprovalPolicy::Ask.decide(&normal), None);
        // 提权重跑绕过沙箱，自动编辑档不放行，仍交交互裁决。
        assert_eq!(ApprovalPolicy::Edit.decide(&normal), None);
        assert_eq!(ApprovalPolicy::Auto.decide(&normal), Some(true));
        assert_eq!(ApprovalPolicy::Guarded.decide(&normal), Some(true));

        let mut danger = shell("git push --force origin main");
        danger.escalated = true;
        assert_eq!(ApprovalPolicy::Guarded.decide(&danger), None);

        let mut write_escalated = request("write", serde_json::json!({}));
        write_escalated.escalated = true;
        assert_eq!(ApprovalPolicy::Edit.decide(&write_escalated), None);

        // 未标记提权的请求沿用原矩阵。
        assert_eq!(
            ApprovalPolicy::Edit.decide(&request("write", serde_json::json!({}))),
            Some(true)
        );
        assert_eq!(
            ApprovalPolicy::Never.decide(&shell("cargo test")),
            Some(false)
        );
    }

    #[test]
    fn never_allows_readonly_shell_whitelist() {
        // 只读模式复用只读 shell 白名单（`read_only_shell_command`）：白名单命令免审批放行，其余仍一律拒绝。
        for command in [
            "Get-Content a.txt",
            "Get-Content -LiteralPath note.txt -Raw",
            "gc a.txt",
            "ls -la",
            "rg foo src",
            "git log --oneline",
        ] {
            assert_eq!(
                ApprovalPolicy::Never.decide(&shell(command)),
                Some(true),
                "只读模式应放行：{command}"
            );
        }
        for command in [
            "Set-Content a.txt hi",
            "Out-File a.txt",
            "cmd /c del x.txt",
            "cargo test",
            "Get-Content $env:TEMP",
            "Get-Content a.txt > out.txt",
            "",
        ] {
            assert_eq!(
                ApprovalPolicy::Never.decide(&shell(command)),
                Some(false),
                "只读模式应拒绝：{command}"
            );
        }
        // 提权重跑绕过沙箱，白名单不放宽。
        let mut escalated = shell("Get-Content a.txt");
        escalated.escalated = true;
        assert_eq!(ApprovalPolicy::Never.decide(&escalated), Some(false));
        // 白名单只作用于内置 shell：后台命令与文件编辑仍拒绝。
        assert_eq!(
            ApprovalPolicy::Never.decide(&request(
                "background_run",
                serde_json::json!({"command": "Get-Content a.txt"})
            )),
            Some(false)
        );
        assert_eq!(
            ApprovalPolicy::Never.decide(&request(
                "write",
                serde_json::json!({"path": "a.txt", "content": "x"})
            )),
            Some(false)
        );
    }

    #[test]
    fn workspace_info_defaults_to_replica_mode() {
        let info: WorkspaceInfo = serde_json::from_value(serde_json::json!({
            "id": "w1",
            "sourcePath": "D:/p",
            "replicaPath": "C:/r",
            "createdAt": "t"
        }))
        .unwrap();
        assert_eq!(info.execution_mode, ExecutionMode::Replica);
        assert!(info.worktrees.is_empty());

        let with_worktree = serde_json::json!({
            "id": "w1",
            "sourcePath": "D:/p",
            "replicaPath": "C:/r",
            "createdAt": "t",
            "executionMode": "worktree",
            "worktrees": {
                "s1": {
                    "path": "D:/p/.worktrees/harness-abc12345",
                    "branch": "feat/session-abc12345",
                    "createdAt": "t"
                }
            }
        });
        let roundtrip: WorkspaceInfo = serde_json::from_value(with_worktree).unwrap();
        assert_eq!(roundtrip.execution_mode, ExecutionMode::Worktree);
        assert_eq!(roundtrip.worktrees["s1"].branch, "feat/session-abc12345");
    }

    #[test]
    fn default_selection_defaults_workspace_id_to_none() {
        // 旧 KV 值没有 workspaceId 字段，反序列化后为 None。
        let legacy: DefaultSelection =
            serde_json::from_value(serde_json::json!({"modelId": "m", "effort": null})).unwrap();
        assert_eq!(legacy.workspace_id, None);

        // 新值含 workspaceId；序列化为 camelCase，可无损回读。
        let saved = DefaultSelection {
            model_id: "m".into(),
            effort: Some("high".into()),
            workspace_id: Some("w2".into()),
        };
        let json = serde_json::to_value(&saved).unwrap();
        assert_eq!(json["workspaceId"], "w2");
        let roundtrip: DefaultSelection = serde_json::from_value(json).unwrap();
        assert_eq!(roundtrip.workspace_id.as_deref(), Some("w2"));
    }

    #[test]
    fn parse_and_serde_roundtrip_all_policies() {
        for value in KNOWN_APPROVALS {
            let policy = ApprovalPolicy::parse(value).unwrap();
            assert_eq!(policy.as_str(), value);
            let json = serde_json::to_string(&policy).unwrap();
            assert_eq!(json, format!("\"{value}\""));
            let back: ApprovalPolicy = serde_json::from_str(&json).unwrap();
            assert_eq!(back, policy);
        }
        assert_eq!(ApprovalPolicy::parse("yolo"), None);
        assert_eq!(ApprovalPolicy::parse("ASK"), Some(ApprovalPolicy::Ask));
    }

    #[test]
    fn ask_auto_never_decide_uniformly() {
        let shell_req = shell("cargo test");
        let write_req = request("write", serde_json::json!({"path": "a.txt"}));
        let mcp_req = request("mcp__srv__tool", serde_json::json!({}));
        for req in [&shell_req, &write_req, &mcp_req] {
            assert_eq!(ApprovalPolicy::Ask.decide(req), None, "ask 恒交互");
            assert_eq!(ApprovalPolicy::Auto.decide(req), Some(true), "auto 恒放行");
            assert_eq!(
                ApprovalPolicy::Never.decide(req),
                Some(false),
                "never 对非只读白名单工具恒拒绝"
            );
        }
    }

    #[test]
    fn edit_allows_file_tools_only() {
        let write_req = request("write", serde_json::json!({"path": "a.txt"}));
        let edit_req = request("edit", serde_json::json!({"path": "a.txt"}));
        let shell_req = shell("npm test");
        let mcp_req = request("mcp__srv__tool", serde_json::json!({}));
        assert_eq!(ApprovalPolicy::Edit.decide(&write_req), Some(true));
        assert_eq!(ApprovalPolicy::Edit.decide(&edit_req), Some(true));
        assert_eq!(ApprovalPolicy::Edit.decide(&shell_req), None);
        assert_eq!(ApprovalPolicy::Edit.decide(&mcp_req), None);
    }

    #[test]
    fn guarded_allows_safe_tools_and_asks_on_danger() {
        assert_eq!(
            ApprovalPolicy::Guarded.decide(&request("write", serde_json::json!({}))),
            Some(true)
        );
        assert_eq!(
            ApprovalPolicy::Guarded.decide(&shell("cargo test")),
            Some(true)
        );
        assert_eq!(
            ApprovalPolicy::Guarded.decide(&shell("git push --force")),
            None
        );
        // 命令缺失或为空时保守询问。
        assert_eq!(
            ApprovalPolicy::Guarded.decide(&request("shell", serde_json::json!({}))),
            None
        );
        assert_eq!(ApprovalPolicy::Guarded.decide(&shell("   ")), None);
    }

    #[test]
    fn guarded_gates_command_carrying_tools_like_shell() {
        // background_run 本质执行任意命令，与 shell 同守危险规则。
        let background =
            |command: &str| request("background_run", serde_json::json!({"command": command}));
        assert_eq!(
            ApprovalPolicy::Guarded.decide(&background("cargo test --all-features")),
            Some(true),
            "安全后台命令应自动放行"
        );
        assert_eq!(
            ApprovalPolicy::Guarded.decide(&background("git push --force origin main")),
            None,
            "危险后台命令必须询问"
        );
        // 命令缺失或空白时保守询问。
        assert_eq!(
            ApprovalPolicy::Guarded.decide(&request("background_run", serde_json::json!({}))),
            None
        );
        assert_eq!(ApprovalPolicy::Guarded.decide(&background("  ")), None);
        // terminal_open 打开的是交互式 PowerShell，后续输入无法静态预审，一律保守询问。
        assert_eq!(
            ApprovalPolicy::Guarded.decide(&request("terminal_open", serde_json::json!({}))),
            None,
            "交互终端无法预审后续输入，Guarded 档应询问"
        );
        // 非命令承载工具维持自动放行：schedule_write 的 task 是提示词（到期回合内 shell 仍守卫），
        // agent 类投递符合「自主」语义。
        assert_eq!(
            ApprovalPolicy::Guarded.decide(&request(
                "schedule_write",
                serde_json::json!({"at":"2099-01-01T00:00:00Z","task":"备份","modelId":"m"})
            )),
            Some(true)
        );
        assert_eq!(
            ApprovalPolicy::Guarded.decide(&request(
                "agent_send",
                serde_json::json!({"sessionId":"c1","task":"梳理"})
            )),
            Some(true)
        );
        // Ask/Edit/Auto/Never 四档不受本次闸门调整影响（对照锚定）。
        let bg = background("git push --force origin main");
        assert_eq!(ApprovalPolicy::Ask.decide(&bg), None);
        assert_eq!(ApprovalPolicy::Edit.decide(&bg), None);
        assert_eq!(ApprovalPolicy::Auto.decide(&bg), Some(true));
        assert_eq!(ApprovalPolicy::Never.decide(&bg), Some(false));
    }

    #[test]
    fn dangerous_git_operations_match_rules() {
        assert_eq!(
            dangerous_shell_rule("git reset --hard"),
            Some("git-reset-hard")
        );
        assert_eq!(
            dangerous_shell_rule("git clean -fd"),
            Some("git-clean-force")
        );
        assert_eq!(dangerous_shell_rule("git clean -n"), None);
        assert_eq!(
            dangerous_shell_rule("git push --force origin main"),
            Some("git-push-force")
        );
        assert_eq!(
            dangerous_shell_rule("git push --force-with-lease"),
            Some("git-push-force")
        );
        assert_eq!(
            dangerous_shell_rule("git push origin +main"),
            Some("git-push-force")
        );
        assert_eq!(dangerous_shell_rule("git push --dry-run origin main"), None);
        assert_eq!(dangerous_shell_rule("git push -h"), None);
        assert_eq!(
            dangerous_shell_rule("git stash clear"),
            Some("git-stash-clear")
        );
        assert_eq!(
            dangerous_shell_rule("git stash drop"),
            Some("git-stash-clear")
        );
        assert_eq!(dangerous_shell_rule("git stash"), None);
        assert_eq!(
            dangerous_shell_rule("git worktree remove --force"),
            Some("git-worktree-force-remove")
        );
        assert_eq!(
            dangerous_shell_rule("git checkout -- ."),
            Some("git-discard-tree")
        );
        assert_eq!(dangerous_shell_rule("git checkout main"), None);
        assert_eq!(
            dangerous_shell_rule("git restore src/lib.rs"),
            Some("git-discard-tree")
        );
        // 全局选项不干扰子命令识别。
        assert_eq!(
            dangerous_shell_rule("git -C repo reset --hard"),
            Some("git-reset-hard")
        );
        assert_eq!(
            dangerous_shell_rule("git -c a=b push -f"),
            Some("git-push-force")
        );
        // 引号内文本不误判。
        assert_eq!(
            dangerous_shell_rule("git commit -m \"fix --hard bug\""),
            None
        );
    }

    #[test]
    fn dangerous_deletion_commands_match_rules() {
        assert_eq!(
            dangerous_shell_rule("rm -rf build dist"),
            Some("remove-critical-path")
        );
        assert_eq!(
            dangerous_shell_rule("rm -r *.tmp"),
            Some("remove-critical-path")
        );
        assert_eq!(
            dangerous_shell_rule("rm -rf /"),
            Some("remove-critical-path")
        );
        assert_eq!(
            dangerous_shell_rule("rm -rf ~"),
            Some("remove-critical-path")
        );
        assert_eq!(
            dangerous_shell_rule("rm -rf C:\\"),
            Some("remove-critical-path")
        );
        assert_eq!(dangerous_shell_rule("rm file.txt"), None);
        assert_eq!(
            dangerous_shell_rule("rm -rf build"),
            None,
            "单字面操作数不拦"
        );
        assert_eq!(
            dangerous_shell_rule("rd /s /q temp"),
            Some("remove-critical-path")
        );
        assert_eq!(
            dangerous_shell_rule("RD /S /Q temp"),
            Some("remove-critical-path")
        );
        assert_eq!(dangerous_shell_rule("rmdir temp"), None);
        assert_eq!(
            dangerous_shell_rule("del /f /s *.log"),
            Some("remove-critical-path")
        );
        assert_eq!(dangerous_shell_rule("del temp.txt"), None);
        assert_eq!(
            dangerous_shell_rule("Remove-Item -Recurse -Force dist"),
            Some("remove-critical-path")
        );
        assert_eq!(dangerous_shell_rule("Remove-Item dist"), None);
    }

    #[test]
    fn dangerous_system_commands_match_rules() {
        assert_eq!(
            dangerous_shell_rule("dd if=/dev/zero of=disk"),
            Some("system-storage")
        );
        assert_eq!(dangerous_shell_rule("shutdown /r"), Some("system-storage"));
        assert_eq!(dangerous_shell_rule("format D:"), Some("system-storage"));
        assert_eq!(
            dangerous_shell_rule("robocopy a b /mir"),
            Some("system-storage")
        );
        assert_eq!(dangerous_shell_rule("robocopy a b"), None);
        assert_eq!(
            dangerous_shell_rule("reg delete HKLM\\\\X"),
            Some("system-storage")
        );
        assert_eq!(dangerous_shell_rule("reg query HKLM\\\\X"), None);
        assert_eq!(dangerous_shell_rule("cipher /w:C"), Some("system-storage"));
        // 路径形式不干扰识别；`-h` 豁免覆盖 `shutdown -h`（已知局限）。
        assert_eq!(
            dangerous_shell_rule("/sbin/shutdown /r"),
            Some("system-storage")
        );
    }

    #[test]
    fn segments_chains_and_wrappers_are_evaluated() {
        assert_eq!(
            dangerous_shell_rule("git add . && git reset --hard"),
            Some("git-reset-hard")
        );
        assert_eq!(
            dangerous_shell_rule("git add .; git push --force"),
            Some("git-push-force")
        );
        assert_eq!(
            dangerous_shell_rule("echo hi | git reset --hard"),
            Some("git-reset-hard")
        );
        assert_eq!(
            dangerous_shell_rule("cmd /c \"git reset --hard\""),
            Some("git-reset-hard")
        );
        assert_eq!(
            dangerous_shell_rule("cmd /c git reset --hard"),
            Some("git-reset-hard")
        );
        assert_eq!(
            dangerous_shell_rule("powershell -Command \"git push --force\""),
            Some("git-push-force")
        );
        assert_eq!(dangerous_shell_rule("cmd /c \"cargo test\""), None);
    }

    #[test]
    fn dynamic_fragments_and_help_queries_are_conservative() {
        assert_eq!(
            dangerous_shell_rule("git push $BRANCH"),
            Some("unsupported")
        );
        assert_eq!(
            dangerous_shell_rule("git push origin %BRANCH%"),
            Some("unsupported")
        );
        assert_eq!(dangerous_shell_rule("del `ls`"), Some("unsupported"));
        // 单引号内的文本不视为动态展开。
        assert_eq!(dangerous_shell_rule("grep '$foo' file"), None);
        assert_eq!(dangerous_shell_rule("rm --help"), None);
        assert_eq!(dangerous_shell_rule("git reset --hard --help"), None);
        assert_eq!(dangerous_shell_rule("shutdown /?"), None);
        let long = format!("git push --force {}", "a".repeat(5000));
        assert_eq!(dangerous_shell_rule(&long), Some("unsupported"));
    }
}

#[cfg(test)]
mod model_settings_tests {
    use super::*;

    #[test]
    fn video_metadata_defaults_and_roundtrips() {
        // 旧配置（无 supportsVideo）读入为未知。
        let legacy: BuiltinModel =
            serde_json::from_str(r#"{"id":"m","name":"M","efforts":[]}"#).unwrap();
        assert_eq!(legacy.supports_video, None);
        let legacy_model: ModelConfig = serde_json::from_str(
            r#"{"id":"m1","name":"测试","baseUrl":"https://api.deepseek.com","model":"m",
                "credentialRef":"provider/x","providerId":"x","compatibility":"standard",
                "apiMode":"chatCompletions"}"#,
        )
        .unwrap();
        assert_eq!(legacy_model.supports_video, None);
        for value in [None, Some(true), Some(false)] {
            let model = ModelConfig {
                supports_video: value,
                ..Default::default()
            };
            let json = serde_json::to_string(&model).unwrap();
            assert!(json.contains("\"supportsVideo\""));
            let restored: ModelConfig = serde_json::from_str(&json).unwrap();
            assert_eq!(restored.supports_video, value);
        }
    }

    #[test]
    fn vision_metadata_defaults_and_roundtrips() {
        let legacy: BuiltinModel =
            serde_json::from_str(r#"{"id":"m","name":"M","efforts":[]}"#).unwrap();
        assert_eq!(legacy.supports_vision, None);
        for value in [None, Some(true), Some(false)] {
            let model = ModelConfig {
                supports_vision: value,
                ..Default::default()
            };
            let json = serde_json::to_string(&model).unwrap();
            let restored: ModelConfig = serde_json::from_str(&json).unwrap();
            assert_eq!(restored.supports_vision, value);
        }
    }

    /// 升级兼容：v2 存储中的旧供应商/模型 JSON 不含新增字段，必须原样读入并取默认值。
    #[test]
    fn legacy_provider_and_model_json_defaults() {
        let provider: ProviderInfo = serde_json::from_str(
            r#"{"id":"deepseek","name":"DeepSeek","builtin":true,
                "endpoints":[{"apiMode":"anthropic","baseUrl":"https://api.deepseek.com/anthropic"}],
                "defaultModel":"deepseek-flash","credentialRef":"provider/deepseek"}"#,
        )
        .unwrap();
        assert!(provider.enabled, "旧数据供应商默认启用");
        assert!(provider.builtin_models.is_empty());
        assert!(provider.disabled_models.is_empty());

        let model: ModelConfig = serde_json::from_str(
            r#"{"id":"m1","name":"测试","baseUrl":"https://api.deepseek.com/anthropic",
                "model":"deepseek-flash","credentialRef":"provider/deepseek",
                "providerId":"deepseek","compatibility":"deepSeek","apiMode":"anthropic",
                "maxOutputTokens":null}"#,
        )
        .unwrap();
        assert!(model.enabled, "旧数据模型默认启用");
        assert!(!model.builtin);
        assert_eq!(model.effort, None);
        assert!(model.efforts.is_empty());
    }

    #[test]
    fn effort_lists_roundtrip() {
        let model = ModelConfig {
            efforts: vec!["low".into(), "high".into()],
            effort: Some("high".into()),
            ..Default::default()
        };
        let json = serde_json::to_string(&model).unwrap();
        let back: ModelConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(back.efforts, model.efforts);
        assert_eq!(back.effort, model.effort);
    }

    #[test]
    fn known_efforts_are_ordered_low_to_high() {
        assert_eq!(
            KNOWN_EFFORTS,
            ["disabled", "minimal", "low", "medium", "high", "max"]
        );
    }

    /// 上下文窗口：旧 JSON 缺省为 None；新 JSON 以 camelCase `contextWindow` 序列化。
    #[test]
    fn context_window_defaults_and_roundtrip() {
        let legacy: ModelConfig = serde_json::from_str(
            r#"{"id":"m1","name":"测试","baseUrl":"https://api.deepseek.com",
                "model":"deepseek-flash","credentialRef":"provider/deepseek",
                "providerId":"deepseek","compatibility":"deepSeek","apiMode":"anthropic",
                "maxOutputTokens":null}"#,
        )
        .unwrap();
        assert_eq!(legacy.context_window, None, "旧数据模型窗口缺省为 None");

        let builtin: BuiltinModel =
            serde_json::from_str(r#"{"id":"glm-4.7","name":"GLM-4.7","efforts":["low","high"]}"#)
                .unwrap();
        assert_eq!(
            builtin.context_window, None,
            "旧内置模型条目窗口缺省为 None"
        );
        assert_eq!(
            builtin.max_output_tokens, None,
            "旧内置模型条目输出上限缺省为 None"
        );

        let model = ModelConfig {
            context_window: Some(200_000),
            ..Default::default()
        };
        let json = serde_json::to_string(&model).unwrap();
        assert!(json.contains("\"contextWindow\":200000"));
        let back: ModelConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(back.context_window, Some(200_000));
    }

    /// 新增 auth 字段对旧 JSON 缺省为 ApiKey；ChatGptOAuth 以 camelCase 序列化。
    #[test]
    fn provider_auth_defaults_and_roundtrip() {
        let provider: ProviderInfo = serde_json::from_str(
            r#"{"id":"chatgpt","name":"ChatGPT","builtin":true,
                "endpoints":[{"apiMode":"responses","baseUrl":"https://chatgpt.com/backend-api/codex"}],
                "defaultModel":"gpt-5.5","credentialRef":"provider/chatgpt",
                "auth":"chatGptOAuth"}"#,
        )
        .unwrap();
        assert_eq!(provider.auth, ProviderAuth::ChatGptOAuth);

        let legacy: ProviderInfo = serde_json::from_str(
            r#"{"id":"deepseek","name":"DeepSeek","builtin":true,
                "endpoints":[],"defaultModel":"deepseek-flash",
                "credentialRef":"provider/deepseek"}"#,
        )
        .unwrap();
        assert_eq!(legacy.auth, ProviderAuth::ApiKey);

        let model = ModelConfig {
            auth: ProviderAuth::ChatGptOAuth,
            ..Default::default()
        };
        let json = serde_json::to_string(&model).unwrap();
        assert!(json.contains("\"auth\":\"chatGptOAuth\""));
    }
}

#[cfg(test)]
mod ask_request_tests {
    use super::*;

    /// ask.request 数据 camelCase 键名与桌面绑定一致，往返不丢字段。
    #[test]
    fn ask_request_roundtrips_camel_case() {
        let request = AskRequest {
            id: "q1".into(),
            session_id: "s1".into(),
            question: "先改哪个文件？".into(),
            detail: None,
            options: vec![AskOption {
                label: "session.rs".into(),
                description: Some("会话存储层".into()),
            }],
        };
        let json = serde_json::to_string(&request).unwrap();
        assert!(json.contains("\"sessionId\""));
        assert!(json.contains("\"label\":\"session.rs\""));
        assert!(json.contains("\"description\":\"会话存储层\""));
        let back: AskRequest = serde_json::from_str(&json).unwrap();
        assert_eq!(back, request);
    }

    /// detail 为可选 Markdown 正文：携带时以 camelCase 序列化并往返保留；
    /// 缺省 None 不产生键，旧 JSON（无 detail）读入为 None。
    #[test]
    fn ask_request_detail_roundtrips_and_omits_when_none() {
        let request = AskRequest {
            id: "q1".into(),
            session_id: "s1".into(),
            question: "是否批准以下计划并退出只读模式？".into(),
            detail: Some("# 计划".into()),
            options: vec![],
        };
        let json = serde_json::to_string(&request).unwrap();
        assert!(json.contains("\"detail\":\"# 计划\""));
        let back: AskRequest = serde_json::from_str(&json).unwrap();
        assert_eq!(back, request);

        let legacy: AskRequest =
            serde_json::from_str(r#"{"id":"q1","sessionId":"s1","question":"继续吗？"}"#).unwrap();
        assert_eq!(legacy.detail, None);
        assert!(
            !serde_json::to_string(&legacy)
                .unwrap()
                .contains("\"detail\"")
        );
    }

    /// 纯自由文本提问允许省略 options；旧存储缺省为空集合。
    #[test]
    fn ask_request_minimal_json_defaults() {
        let request: AskRequest =
            serde_json::from_str(r#"{"id":"q1","sessionId":"s1","question":"继续吗？"}"#).unwrap();
        assert!(request.options.is_empty());

        // 选项 description 可缺省。
        let option: AskOption = serde_json::from_str(r#"{"label":"auth.rs"}"#).unwrap();
        assert_eq!(option.description, None);
    }

    /// 答复来源枚举以 camelCase 字符串序列化；缺省为 selected。
    #[test]
    fn ask_answer_sources_serialize_as_strings() {
        let answer = AskAnswer {
            text: "session.rs".into(),
            source: AskSource::Selected,
        };
        assert_eq!(
            serde_json::to_string(&answer).unwrap(),
            r#"{"text":"session.rs","source":"selected"}"#
        );
        for (json, expected) in [
            (r#""text""#, AskSource::Text),
            (r#""unattended""#, AskSource::Unattended),
            (r#""timeout""#, AskSource::Timeout),
        ] {
            let source: AskSource = serde_json::from_str(json).unwrap();
            assert_eq!(source, expected);
        }
        assert_eq!(AskSource::default(), AskSource::Selected);
        assert_eq!(
            AskAnswer::unattended(),
            AskAnswer {
                text: "当前无用户在场（未答复）".into(),
                source: AskSource::Unattended,
            }
        );
    }
}

#[cfg(test)]
mod read_only_shell_tests {
    use super::*;

    #[test]
    fn allows_readonly_git_queries_with_any_arguments() {
        for command in [
            "git status",
            "git status --porcelain -b",
            "git log --oneline -20",
            "git diff HEAD~1",
            "git show abc123",
            "git blame src/main.rs",
            "git rev-parse HEAD",
            "git ls-files",
            "git cat-file -p HEAD",
            "git grep TODO",
            "git ls-remote origin",
            "git merge-base main feat/x",
            "git -C sub log --oneline",
        ] {
            assert!(read_only_shell_command(command), "应放行：{command}");
        }
    }

    #[test]
    fn restricts_git_subcommands_with_write_forms() {
        assert!(read_only_shell_command("git branch"));
        assert!(read_only_shell_command("git branch -a -v"));
        assert!(
            !read_only_shell_command("git branch -D tmp"),
            "git branch -D 是删除"
        );
        assert!(read_only_shell_command("git tag"));
        assert!(read_only_shell_command("git tag -l v1.*"));
        assert!(
            !read_only_shell_command("git tag v1.0.0"),
            "git tag 带名是创建"
        );
        assert!(read_only_shell_command("git remote -v"));
        assert!(
            !read_only_shell_command("git remote add origin url"),
            "remote add 是写"
        );
        assert!(read_only_shell_command("git stash list"));
        assert!(
            !read_only_shell_command("git stash"),
            "裸 git stash 等价于 push，是写操作"
        );
        assert!(
            !read_only_shell_command("git stash drop"),
            "stash drop 是删除"
        );
        assert!(read_only_shell_command("git worktree list"));
        assert!(
            !read_only_shell_command("git worktree add ../x"),
            "worktree add 是写"
        );
        assert!(read_only_shell_command("git reflog"));
        assert!(
            !read_only_shell_command("git reflog expire --expire=now"),
            "reflog expire 是删除"
        );
        assert!(read_only_shell_command("git config --get user.name"));
        assert!(read_only_shell_command("git config --list"));
        assert!(
            !read_only_shell_command("git config user.name foo"),
            "git config 写入"
        );
        assert!(!read_only_shell_command("git commit -m x"));
        assert!(!read_only_shell_command("git push origin main"));
        assert!(!read_only_shell_command("git checkout main"));
        assert!(!read_only_shell_command("git reset --hard HEAD"));
        assert!(!read_only_shell_command("git format-patch -1"));
        assert!(!read_only_shell_command("git"), "裸 git 不放行");
        // log/diff/show 的 --output 是 git 自带重定向落盘。
        assert!(!read_only_shell_command("git diff --output=x.patch"));
    }

    #[test]
    fn allows_file_read_search_and_system_commands() {
        for command in [
            "ls",
            "ls -la src",
            "dir /b",
            "tree src",
            "cat README.md",
            "type package.json",
            "head -5 lib.rs",
            "tail -n 20 log.txt",
            "wc -l src/lib.rs",
            "stat README.md",
            "rg \"plan_safe\" crates",
            "grep -rn TODO src",
            "findstr /s plan src",
            "fd plan",
            "where cargo",
            "which git",
            "ps",
            "tasklist",
            "whoami",
            "hostname",
            "Get-Content a.txt",
            "Get-ChildItem src",
            "Get-Date",
            "git log | head -5",
            "rg foo src | wc -l",
        ] {
            assert!(read_only_shell_command(command), "应放行：{command}");
        }
    }

    #[test]
    fn rejects_write_build_and_unknown_commands() {
        for command in [
            "rm x",
            "rm -rf build",
            "del x.txt",
            "Remove-Item x",
            "New-Item a.txt",
            "Set-Content a.txt hi",
            "Out-File a.txt",
            "mkdir build",
            "cargo test",
            "cargo build",
            "npm install",
            "npm run build",
            "curl https://example.com",
            "echo hi",
            "tee out.txt",
            "find . -name x -delete",
            "find . -name x -exec rm {} \\;",
            "not-a-program",
            "",
            "   ",
        ] {
            assert!(!read_only_shell_command(command), "应拒绝：{command}");
        }
    }

    #[test]
    fn allows_help_and_version_queries_for_any_program() {
        for command in [
            "cargo --version",
            "git --help",
            "rg --version",
            "not-a-program --help",
            "python3 -V",
            "anything /?",
        ] {
            assert!(read_only_shell_command(command), "应放行：{command}");
        }
        assert!(
            !read_only_shell_command("cargo test --version"),
            "混合参数不豁免"
        );
        // -v 在部分程序中是 verbose 执行而非版本查询，不进豁免集合。
        assert!(!read_only_shell_command("node -v"));
        assert!(
            !read_only_shell_command("node -v --eval evil"),
            "混合参数不豁免"
        );
    }

    #[test]
    fn rejects_redirection_and_dynamic_expansion() {
        assert!(!read_only_shell_command("git log > out.txt"));
        assert!(!read_only_shell_command("git log >> out.txt"));
        assert!(!read_only_shell_command("rg foo > out.txt"));
        assert!(!read_only_shell_command("git log 2> err.txt"));
        assert!(!read_only_shell_command("git log 2>&1 > out.txt"));
        assert!(
            read_only_shell_command("git log 2>&1"),
            "stderr 并入 stdout 不落盘"
        );
        assert!(read_only_shell_command("rg foo 2>&1 | head -5"));
        assert!(!read_only_shell_command("git log $(git rev-parse HEAD)"));
        assert!(!read_only_shell_command("git log %BRANCH%"));
        assert!(!read_only_shell_command("ls `whoami`"));
        assert!(!read_only_shell_command("git log < input.txt"));
        assert!(
            read_only_shell_command("git log 'master..%x'"),
            "单引号内展开可静态豁免"
        );
    }

    #[test]
    fn evaluates_wrapped_inner_commands() {
        assert!(read_only_shell_command(
            "powershell -Command \"git status\""
        ));
        assert!(read_only_shell_command("cmd /c \"git log --oneline\""));
        assert!(read_only_shell_command("bash -c \"rg foo src\""));
        assert!(!read_only_shell_command("powershell -Command \"rm x\""));
        assert!(!read_only_shell_command("bash -c \"git push\""));
        assert!(!read_only_shell_command("cmd /c git push origin main"));
    }

    #[test]
    fn rejects_commands_over_length_limit() {
        let long = format!("git log --oneline {}", "x".repeat(4200));
        assert!(!read_only_shell_command(&long));
    }
}
