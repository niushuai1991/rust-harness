//! Scoped agent ownership, durable tool settlements, and human approvals.
use crate::artifacts::sniff_image_media_type;
use crate::model::{
    MessageImage, MessageRole, ModelAnswer, ModelMessage, ModelProvider, StreamDelta, cancelled,
};
use crate::request_timing::RequestTiming;
use crate::token_budget::{
    BudgetSnapshot, BudgetStop, DEFAULT_LIMIT_TOKENS, LIMIT_SETTING_KEY, TurnBudget,
    consumed_tokens, total_input_tokens, validate_limit,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use harness_contracts::*;
use harness_extensions::{HostPolicy, PluginManager};
use harness_platform::{ShellService, WorkspaceManager};
use harness_storage::Store;
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use tokio::sync::{broadcast, oneshot};
use tokio_util::sync::CancellationToken;

type PendingApproval = (ApprovalRequest, oneshot::Sender<bool>);
type McpStartupStatuses = Mutex<HashMap<(String, String), (String, Option<String>)>>;
static FILE_MUTATION: Mutex<()> = Mutex::new(());
fn benchmark_timing(session: &str, phase: &str, started: std::time::Instant) {
    if std::env::var_os("RUST_HARNESS_BENCHMARK_TRACE").is_some() {
        eprintln!(
            "BENCHMARK {}",
            json!({"session_id":session,"phase":phase,"duration_ms":started.elapsed().as_secs_f64()*1000.0})
        );
    }
}
/// 工具批次并发调度开关（KV，缺省开启）。
const TOOL_CONCURRENCY_KEY: &str = "app.tool_concurrency";
/// 工具批次并发上限（KV，缺省 8，允许 1–16）。
const TOOL_CONCURRENCY_LIMIT_KEY: &str = "app.tool_concurrency_limit";
const DEFAULT_TOOL_CONCURRENCY_LIMIT: u32 = 8;
/// 工具执行时限（KV，秒；缺省 120，允许 5–3600）。shell 到限自动转后台任务，其余工具超时取消。
const TOOL_TIMEOUT_SECS_KEY: &str = "app.tool_timeout_secs";
const DEFAULT_TOOL_TIMEOUT_SECS: u64 = 120;
/// 请求前自动压缩开关（KV，缺省开启）。
const AUTO_COMPACTION_KEY: &str = "app.auto_compaction";
/// 工作区自动记忆开关（KV，缺省开启）。
const AUTO_MEMORY_KEY: &str = "app.auto_memory";
/// memory_write 单次写入字节上限；超限拒绝，防止记忆索引失控膨胀。
const MEMORY_WRITE_LIMIT_BYTES: usize = 64 * 1024;
/// 自动压缩触发阈值：总输入 token 达到窗口的 80% 时在下一次请求前压缩。
/// 预留隐含在 20% 余量中；该默认值未经基准验证，规范要求后续测量后调整。
const AUTO_COMPACTION_THRESHOLD_RATIO: f64 = 0.8;
/// 计划模式 system 追加提示（投影重建时重复使用）。
const PLAN_MODE_HINT: &str = "\n\n当前处于计划模式：只能只读调查，不得产生项目或外部副作用。shell 工具仅允许只读命令（git 查询、文件查看与列表、搜索、系统信息、--version/--help），写文件、重定向、安装、构建、提权命令会被拒绝。请使用 plan_write 记录计划。如需并行调查，可用 agent_spawn 创建只读调研子代理（子代理同样处于计划模式，仅能只读探索），用 agent_wait 等待并收集其报告，agent_status 查询状态、agent_interrupt 中断。若需要开始执行，请调用 plan_exit 并等待用户明确批准；用户拒绝或无人在场时继续只读。";

/// 工具并发上限合法性：必须有界（规范要求并发上限受控），上限 16 足够覆盖本地开发场景。
fn resolve_mcp_cwd(root: &Path, requested: Option<&str>) -> AppResult<PathBuf> {
    let root = std::fs::canonicalize(root).map_err(internal)?;
    let Some(requested) = requested.filter(|path| !path.is_empty()) else {
        return Ok(root);
    };
    let relative = Path::new(requested);
    if relative.is_absolute()
        || relative
            .components()
            .any(|c| !matches!(c, std::path::Component::Normal(_)))
    {
        return Err(AppError::new(
            "MCP_CONFIG",
            "MCP 工作目录必须位于会话执行根内",
        ));
    }
    let mut path = root.clone();
    for part in relative.components() {
        path.push(part.as_os_str());
        let metadata = std::fs::symlink_metadata(&path).map_err(internal)?;
        if metadata.file_type().is_symlink() {
            return Err(AppError::new("MCP_CONFIG", "MCP 工作目录不能包含链接"));
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if metadata.file_attributes() & 0x400 != 0 {
                return Err(AppError::new("MCP_CONFIG", "MCP 工作目录不能包含链接"));
            }
        }
    }
    let path = std::fs::canonicalize(path).map_err(internal)?;
    if !path.starts_with(&root) || !path.is_dir() {
        return Err(AppError::new(
            "MCP_CONFIG",
            "MCP 工作目录必须位于会话执行根内",
        ));
    }
    Ok(path)
}

fn validate_concurrency_limit(limit: u64) -> AppResult<u32> {
    if !(1..=16).contains(&limit) {
        return Err(AppError::new(
            "TOOL_CONCURRENCY_LIMIT",
            "工具并发上限必须在 1–16 之间",
        ));
    }
    Ok(limit as u32)
}
/// 工具执行时限合法性：下限 5 秒避免误配置让所有工具即刻超时，上限 1 小时兜底。
fn validate_tool_timeout_secs(secs: u64) -> AppResult<u64> {
    if !(5..=3600).contains(&secs) {
        return Err(AppError::new(
            "TOOL_TIMEOUT_SECS",
            "工具执行时限必须在 5–3600 秒之间",
        ));
    }
    Ok(secs)
}
/// 会话树内仍在运行的活动原因：回合运行中、子代理创建中、后台任务运行中；
/// 空列表即无活动。存档等「会话必须停稳」的前置检查共用。
fn tree_busy_reasons(
    tree: &[String],
    active: &HashMap<String, CancellationToken>,
    pending_children: &HashSet<String>,
    jobs_running: usize,
) -> Vec<String> {
    let mut reasons = Vec::new();
    if tree.iter().any(|id| active.contains_key(id)) {
        reasons.push("回合仍在运行".to_string());
    }
    if tree.iter().any(|id| pending_children.contains(id)) {
        reasons.push("子代理创建中".to_string());
    }
    if jobs_running > 0 {
        reasons.push(format!("{jobs_running} 个后台任务仍在运行"));
    }
    reasons
}
#[derive(Default)]
pub struct Approvals {
    pending: Mutex<HashMap<String, PendingApproval>>,
}
impl Approvals {
    pub fn list(&self) -> Vec<ApprovalRequest> {
        self.pending
            .lock()
            .unwrap()
            .values()
            .map(|(r, _)| r.clone())
            .collect()
    }
    pub fn resolve(&self, id: &str, allow: bool) -> AppResult<()> {
        let (_, tx) = self
            .pending
            .lock()
            .unwrap()
            .remove(id)
            .ok_or_else(|| AppError::new("APPROVAL_EXPIRED", "审批不存在或已过期"))?;
        tx.send(allow)
            .map_err(|_| AppError::new("APPROVAL_EXPIRED", "调用已结束"))
    }
}

type PendingQuestion = (AskRequest, oneshot::Sender<AskAnswer>);
/// ask_user 提问的挂起等待表；pending 全局共享，子代理提问按 `AskRequest.session_id` 路由到宿主。
#[derive(Default)]
pub struct Questions {
    pending: Mutex<HashMap<String, PendingQuestion>>,
}
impl Questions {
    pub fn list(&self) -> Vec<AskRequest> {
        self.pending
            .lock()
            .unwrap()
            .values()
            .map(|(r, _)| r.clone())
            .collect()
    }
    pub fn resolve(&self, id: &str, answer: AskAnswer) -> AppResult<()> {
        let (_, tx) = self
            .pending
            .lock()
            .unwrap()
            .remove(id)
            .ok_or_else(|| AppError::new("ASK_EXPIRED", "提问不存在或已过期"))?;
        tx.send(answer)
            .map_err(|_| AppError::new("ASK_EXPIRED", "调用已结束"))
    }
}

pub struct Runtime {
    pub store: Store,
    pub models: crate::providers::ModelService,
    pub presets: crate::presets::PresetService,
    pub skills: crate::skills::SkillService,
    pub workspaces: WorkspaceManager,
    pub plugins: Arc<PluginManager>,
    /// 会话后台任务内存注册表：background_run 与前台转后台共用，停机统一取消。
    pub jobs: crate::jobs::JobRegistry,
    pub approvals: Approvals,
    pub questions: Questions,
    /// 无人值守模式：ask_user 提问不经挂起，直接以「无人在场」自动结算（非交互宿主设置）。
    unattended: std::sync::atomic::AtomicBool,
    approval_policies: Mutex<HashMap<String, ApprovalPolicy>>,
    default_approval_policy: Mutex<Option<ApprovalPolicy>>,
    pub mcp: Arc<harness_extensions::mcp::McpManager>,
    pub mcp_config: crate::mcp_config::McpConfigService,
    pub lsp: Arc<harness_extensions::lsp::LspManager>,
    lsp_gate: tokio::sync::Mutex<()>,
    lsp_start_gates: LspStartGates,
    lsp_start_cancellations: Mutex<HashMap<(String, String), CancellationToken>>,
    lsp_pending_edits: Mutex<LspPendingEdits>,
    lsp_generation: Mutex<CancellationToken>,
    lsp_statuses: Mutex<HashMap<(String, String), LspStatusEntry>>,
    mcp_scopes: Mutex<HashMap<String, (String, String)>>,
    mcp_gate: tokio::sync::Mutex<()>,
    mcp_pending: Mutex<HashMap<(String, String), String>>,
    mcp_startup_status: McpStartupStatuses,
    mcp_session_owners: Mutex<HashMap<String, String>>,
    mcp_bound_configs: Mutex<HashMap<String, crate::mcp_config::EffectiveMcpConfig>>,
    mcp_leases: Mutex<HashMap<String, harness_platform::WorkspaceLease>>,
    events: broadcast::Sender<LiveEvent>,
    pub(crate) active: Mutex<HashMap<String, CancellationToken>>,
    queues: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    steering: Mutex<HashMap<String, Arc<tokio::sync::Mutex<SteeringState>>>>,
    hook_started_sessions: Mutex<HashSet<String>>,
    hook_trust_changed: tokio::sync::Notify,
    cancelled_messages: Mutex<HashSet<(String, String)>>,
    children: Mutex<HashMap<String, Vec<String>>>,
    pending_children: Mutex<HashSet<String>>,
    deleting_sessions: Mutex<HashSet<String>>,
    session_operations: Mutex<HashMap<String, HashMap<String, CancellationToken>>>,
    parents: Mutex<HashMap<String, String>>,
    custom: crate::registry::Tools,
    _host_lock: Option<std::fs::File>,
}

#[derive(Default)]
struct SteeringState {
    run_id: Option<String>,
}

pub struct SessionOperation<'a> {
    runtime: &'a Runtime,
    session: String,
    id: String,
}
impl Drop for SessionOperation<'_> {
    fn drop(&mut self) {
        let mut operations = self.runtime.session_operations.lock().unwrap();
        if let Some(entries) = operations.get_mut(&self.session) {
            entries.remove(&self.id);
            if entries.is_empty() {
                operations.remove(&self.session);
            }
        }
    }
}

struct McpStartupGuard<'a> {
    statuses: &'a McpStartupStatuses,
    key: (String, String),
    done: bool,
}
impl Drop for McpStartupGuard<'_> {
    fn drop(&mut self) {
        if !self.done {
            self.statuses.lock().unwrap().insert(
                self.key.clone(),
                ("failed".into(), Some("CANCELLED".into())),
            );
        }
    }
}

struct McpConnectionGuard {
    manager: Arc<harness_extensions::mcp::McpManager>,
    id: String,
    armed: bool,
}
impl Drop for McpConnectionGuard {
    fn drop(&mut self) {
        if self.armed
            && let Ok(handle) = tokio::runtime::Handle::try_current()
        {
            let manager = self.manager.clone();
            let id = self.id.clone();
            handle.spawn(async move {
                let _ = manager.disconnect(&id).await;
            });
        }
    }
}

struct McpPending<'a> {
    pending: &'a Mutex<HashMap<(String, String), String>>,
    key: (String, String),
}
impl Drop for McpPending<'_> {
    fn drop(&mut self) {
        self.pending.lock().unwrap().remove(&self.key);
    }
}

type LspStartGates = Mutex<HashMap<(String, String), Arc<tokio::sync::Mutex<()>>>>;
type LspEditKey = (String, String, String);
type LspDiagnosticResult = AppResult<Option<(Value, Option<u64>)>>;
#[derive(Clone)]
enum LspEditUpdate {
    Pending(u64),
    Complete(u64, LspDiagnosticResult),
}
struct LspPendingEntry {
    revision: u64,
    updates: tokio::sync::watch::Sender<LspEditUpdate>,
}
#[derive(Default)]
struct LspPendingEdits(HashMap<LspEditKey, LspPendingEntry>);
impl LspPendingEdits {
    fn enqueue(
        &mut self,
        key: &LspEditKey,
    ) -> (bool, u64, tokio::sync::watch::Receiver<LspEditUpdate>) {
        match self.0.entry(key.clone()) {
            std::collections::hash_map::Entry::Occupied(mut entry) => {
                let item = entry.get_mut();
                item.revision += 1;
                item.updates
                    .send_replace(LspEditUpdate::Pending(item.revision));
                (false, item.revision, item.updates.subscribe())
            }
            std::collections::hash_map::Entry::Vacant(entry) => {
                let (updates, receiver) = tokio::sync::watch::channel(LspEditUpdate::Pending(0));
                entry.insert(LspPendingEntry {
                    revision: 0,
                    updates,
                });
                (true, 0, receiver)
            }
        }
    }
    fn revision(&self, key: &LspEditKey) -> Option<u64> {
        self.0.get(key).map(|item| item.revision)
    }
    fn finish_if_current(
        &mut self,
        key: &LspEditKey,
        revision: u64,
        result: LspDiagnosticResult,
    ) -> bool {
        if self.revision(key) == Some(revision) {
            if let Some(entry) = self.0.remove(key) {
                entry
                    .updates
                    .send_replace(LspEditUpdate::Complete(revision, result));
            }
            true
        } else {
            false
        }
    }
    fn remove(&mut self, key: &LspEditKey) {
        self.0.remove(key);
    }
}

async fn wait_lsp_revision(
    mut updates: tokio::sync::watch::Receiver<LspEditUpdate>,
    revision: u64,
) -> LspDiagnosticResult {
    loop {
        let update = updates.borrow_and_update().clone();
        match update {
            LspEditUpdate::Pending(current) if current > revision => {
                return Err(AppError::new("LSP_SUPERSEDED", "诊断已被后续编辑取代"));
            }
            LspEditUpdate::Complete(current, result) if current == revision => return result,
            LspEditUpdate::Complete(current, _) if current > revision => {
                return Err(AppError::new("LSP_SUPERSEDED", "诊断已被后续编辑取代"));
            }
            _ => {}
        }
        if updates.changed().await.is_err() {
            return Err(AppError::new("LSP", "诊断任务已结束"));
        }
    }
}
fn lsp_diagnostic_text(value: Value, version: Option<u64>, delayed: bool) -> Option<String> {
    if !value.as_array().is_some_and(|items| !items.is_empty()) {
        return None;
    }
    let output = lsp_text(value).ok()?;
    let preview: String = output.chars().take(4000).collect();
    let suffix = if output.chars().count() > 4000 {
        "（诊断已截断）"
    } else {
        ""
    };
    let freshness = if delayed {
        "延迟收到，文件可能已再次变更"
    } else if version.is_some() {
        "当前文件版本"
    } else {
        "服务器未提供文件版本，结果可能滞后"
    };
    Some(format!("LSP 诊断（{freshness}）：{preview}{suffix}"))
}

struct LspPendingGuard {
    runtime: Arc<Runtime>,
    key: LspEditKey,
    armed: bool,
}
impl Drop for LspPendingGuard {
    fn drop(&mut self) {
        if self.armed {
            self.runtime
                .lsp_pending_edits
                .lock()
                .unwrap()
                .remove(&self.key);
        }
    }
}

/// 回合执行上下文：执行根、执行模式、shell 沙箱 capability 派生 id 与 worktree 模式的分支名。
#[derive(Clone)]
pub(crate) struct ExecContext {
    root: PathBuf,
    mode: ExecutionMode,
    capability_id: String,
    branch: Option<String>,
}
/// 单个工具调用的执行输入；owned 结构使并发段成员可独立 `tokio::spawn`。
struct ToolExecution {
    session: String,
    workspace: String,
    exec: Arc<ExecContext>,
    call: ToolCall,
    reads: Arc<Mutex<HashMap<String, String>>>,
    provider: Arc<dyn ModelProvider>,
    token_budget: Arc<TurnBudget>,
    cancel: CancellationToken,
}
/// 批次执行上下文：steps 循环内共享的借用集合，避免长参数列表。
struct CallCtx<'a> {
    session: &'a str,
    workspace: &'a str,
    exec: &'a ExecContext,
    reads: &'a Arc<Mutex<HashMap<String, String>>>,
    provider: &'a Arc<dyn ModelProvider>,
    token_budget: &'a Arc<TurnBudget>,
    cancel: &'a CancellationToken,
}
impl Runtime {
    pub async fn open(data_dir: PathBuf) -> AppResult<Arc<Self>> {
        Self::open_with(data_dir, true).await
    }
    /// 免 host.lock 打开：只用于不承载会话执行的 settings KV 读写客户端
    /// （CLI config）。跳过宿主互斥与 recover（后者会把宿主运行中的回合
    /// 误标为中断）；不产生事件、不管理工作区状态，不得用于承载会话执行。
    pub async fn open_without_host_lock(data_dir: PathBuf) -> AppResult<Arc<Self>> {
        Self::open_with(data_dir, false).await
    }
    async fn open_with(data_dir: PathBuf, with_host_lock: bool) -> AppResult<Arc<Self>> {
        harness_extensions::mcp::init_tls();
        std::fs::create_dir_all(&data_dir).map_err(internal)?;
        let host_lock = if with_host_lock {
            let lock = std::fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .read(true)
                .write(true)
                .open(data_dir.join("host.lock"))
                .map_err(internal)?;
            lock.try_lock().map_err(|_| {
                AppError::new(
                    "HOST_RUNNING",
                    "此数据目录已由另一个宿主使用；请关闭现有实例或指定独立数据目录",
                )
            })?;
            Some(lock)
        } else {
            None
        };
        let store = Store::open(&data_dir.join("harness.db")).await?;
        if with_host_lock {
            store.recover().await?;
        }
        let workspaces = WorkspaceManager::new(data_dir.clone())?;
        let plugins = Arc::new(PluginManager::new(data_dir.join("plugins"))?);
        plugins.set_host_policy(Arc::new(ReplicaHost));
        if with_host_lock {
            // 启动时清扫一次插件缓存孤儿（无存活占用且超 30 天）。
            {
                let plugins_dir = data_dir.join("plugins");
                std::thread::spawn(move || {
                    let _ = crate::file_plugins::sweep::sweep_cache_root(&plugins_dir);
                });
            }
        }
        let (events, _) = broadcast::channel(4096);
        let mut children: HashMap<String, Vec<String>> = HashMap::new();
        let mut parents: HashMap<String, String> = HashMap::new();
        if with_host_lock {
            // 会话树推导读取全部会话的全部事件，代价随数据量线性增长；
            // 免锁 settings 客户端不承载会话执行，不需要父子关系，跳过。
            for session in store.sessions(None).await? {
                for event in store.events(&session.id, 0).await? {
                    if event.kind == "subagent.created"
                        && event.data["historyOnly"] != true
                        && let Some(child) = event.data["sessionId"].as_str()
                        && let Ok(child_info) = store.session(child).await
                        && child_info.workspace_id == session.workspace_id
                        && !children
                            .values()
                            .any(|ids| ids.iter().any(|id| id == child))
                    {
                        children
                            .entry(session.id.clone())
                            .or_default()
                            .push(child.into());
                        parents.insert(child.into(), session.id.clone());
                    }
                }
            }
        }
        let models = crate::providers::ModelService::new(store.clone());
        Ok(Arc::new(Self {
            presets: crate::presets::PresetService::new(store.clone(), models.clone()),
            skills: crate::skills::SkillService::new(store.clone()),
            models,
            mcp_config: crate::mcp_config::McpConfigService::new(store.clone()),
            store,
            workspaces,
            plugins,
            approvals: Approvals::default(),
            questions: Questions::default(),
            unattended: std::sync::atomic::AtomicBool::new(false),
            approval_policies: Mutex::new(HashMap::new()),
            default_approval_policy: Mutex::new(None),
            mcp: Arc::new(harness_extensions::mcp::McpManager::new()),
            lsp: Arc::new(harness_extensions::lsp::LspManager::new()),
            lsp_gate: tokio::sync::Mutex::new(()),
            lsp_start_gates: Mutex::new(HashMap::new()),
            lsp_start_cancellations: Mutex::new(HashMap::new()),
            lsp_pending_edits: Mutex::new(LspPendingEdits::default()),
            lsp_generation: Mutex::new(CancellationToken::new()),
            lsp_statuses: Mutex::new(HashMap::new()),
            jobs: Default::default(),
            mcp_scopes: Mutex::new(HashMap::new()),
            mcp_gate: tokio::sync::Mutex::new(()),
            mcp_pending: Mutex::new(HashMap::new()),
            mcp_startup_status: Mutex::new(HashMap::new()),
            mcp_session_owners: Mutex::new(HashMap::new()),
            mcp_bound_configs: Mutex::new(HashMap::new()),
            mcp_leases: Mutex::new(HashMap::new()),
            events,
            active: Mutex::new(HashMap::new()),
            queues: Mutex::new(HashMap::new()),
            steering: Mutex::new(HashMap::new()),
            hook_started_sessions: Mutex::new(HashSet::new()),
            hook_trust_changed: tokio::sync::Notify::new(),
            cancelled_messages: Mutex::new(HashSet::new()),
            children: Mutex::new(children),
            pending_children: Mutex::new(HashSet::new()),
            deleting_sessions: Mutex::new(HashSet::new()),
            session_operations: Mutex::new(HashMap::new()),
            parents: Mutex::new(parents),
            custom: Arc::new(Mutex::new(Default::default())),
            _host_lock: host_lock,
        }))
    }
    pub fn subscribe(&self) -> broadcast::Receiver<LiveEvent> {
        self.events.subscribe()
    }
    /// 设置无人值守模式：ask_user 提问不经挂起，直接以「无人在场」自动结算（非交互宿主设置）。
    pub fn set_unattended(&self, unattended: bool) {
        self.unattended
            .store(unattended, std::sync::atomic::Ordering::Relaxed);
    }
    /// 无人值守模式当前状态。
    pub fn unattended(&self) -> bool {
        self.unattended.load(std::sync::atomic::Ordering::Relaxed)
    }
    pub fn active_count(&self) -> usize {
        self.active.lock().unwrap().len()
    }
    pub fn is_active(&self, id: &str) -> bool {
        self.active.lock().unwrap().contains_key(id)
    }
    /// 设置会话审批策略（权限模式）；`None` 清除，回落运行时默认或宿主交互裁决。
    pub fn set_approval_policy(&self, session: &str, policy: Option<ApprovalPolicy>) {
        let mut policies = self.approval_policies.lock().unwrap();
        match policy {
            Some(policy) => {
                policies.insert(session.to_owned(), policy);
            }
            None => {
                policies.remove(session);
            }
        }
    }
    /// 设置运行时默认审批策略：未显式设置会话策略时生效（含子代理继承与定时任务会话）。
    pub fn set_default_approval_policy(&self, policy: Option<ApprovalPolicy>) {
        *self.default_approval_policy.lock().unwrap() = policy;
    }
    /// 运行时默认审批策略。
    pub fn default_approval_policy(&self) -> Option<ApprovalPolicy> {
        *self.default_approval_policy.lock().unwrap()
    }
    /// 会话生效的审批策略：会话显式设置优先，其次运行时默认；两者皆无返回 `None`（宿主交互裁决）。
    pub fn approval_policy(&self, session: &str) -> Option<ApprovalPolicy> {
        self.approval_policies
            .lock()
            .unwrap()
            .get(session)
            .copied()
            .or_else(|| *self.default_approval_policy.lock().unwrap())
    }
    pub fn children_of(&self, session: &str) -> Vec<String> {
        self.children
            .lock()
            .unwrap()
            .get(session)
            .cloned()
            .unwrap_or_default()
    }
    /// Reserve sessions against new turns while a permanent deletion is in progress.
    pub fn reserve_deletion(&self, ids: &[String]) -> AppResult<()> {
        let mut deleting = self.deleting_sessions.lock().unwrap();
        if ids.iter().any(|id| deleting.contains(id)) {
            return Err(AppError::new("BUSY", "会话正在删除"));
        }
        deleting.extend(ids.iter().cloned());
        Ok(())
    }
    pub fn release_deletion(&self, ids: &[String]) {
        let mut deleting = self.deleting_sessions.lock().unwrap();
        for id in ids {
            deleting.remove(id);
        }
    }
    pub fn is_deleting(&self, id: &str) -> bool {
        self.deleting_sessions.lock().unwrap().contains(id)
    }
    pub fn start_session_operation(
        &self,
        session: &str,
        cancel: CancellationToken,
    ) -> AppResult<SessionOperation<'_>> {
        let deleting = self.deleting_sessions.lock().unwrap();
        if deleting.contains(session) {
            return Err(AppError::new("BUSY", "会话正在删除"));
        }
        let id = new_id();
        self.session_operations
            .lock()
            .unwrap()
            .entry(session.to_owned())
            .or_default()
            .insert(id.clone(), cancel);
        drop(deleting);
        Ok(SessionOperation {
            runtime: self,
            session: session.to_owned(),
            id,
        })
    }
    pub fn has_pending_child(&self, id: &str) -> bool {
        self.pending_children.lock().unwrap().contains(id)
    }
    pub fn has_session_operations(&self, id: &str) -> bool {
        self.session_operations
            .lock()
            .unwrap()
            .get(id)
            .is_some_and(|ops| !ops.is_empty())
    }
    pub fn forget_deleted_sessions(&self, ids: &[String]) {
        let mut children = self.children.lock().unwrap();
        children.retain(|id, _| !ids.contains(id));
        for descendants in children.values_mut() {
            descendants.retain(|id| !ids.contains(id));
        }
        self.parents
            .lock()
            .unwrap()
            .retain(|id, parent| !ids.contains(id) && !ids.contains(parent));
    }
    pub fn try_session_boundary(&self, id: &str) -> Option<tokio::sync::OwnedMutexGuard<()>> {
        self.session_queue(id).try_lock_owned().ok()
    }
    /// 子代理归属的父会话；非子代理返回 None。
    pub fn parent_of(&self, session: &str) -> Option<String> {
        self.parents.lock().unwrap().get(session).cloned()
    }
    /// 会话列表并附加父子关系；`workspace` 过滤工作区。
    /// 会话列表并附加父子关系；`workspace` 过滤工作区，`archived` 过滤归档状态（None=仅活跃）。
    pub async fn list_sessions(
        &self,
        workspace: Option<&str>,
        archived: Option<bool>,
    ) -> AppResult<Vec<SessionInfo>> {
        let mut sessions = self.store.sessions_filtered(workspace, archived).await?;
        let parents = self.parents.lock().unwrap();
        for session in &mut sessions {
            if let Some(parent) = parents.get(&session.id) {
                session.parent_id = Some(parent.clone());
            }
        }
        Ok(sessions)
    }
    /// 正在执行回合的会话标识，供界面展示子代理等后台活动状态。
    pub fn active_ids(&self) -> Vec<String> {
        self.active.lock().unwrap().keys().cloned().collect()
    }
    /// 会话树（含全部后代子代理）的会话标识；存档与删除类前置检查共用。
    pub fn session_tree(&self, session: &str) -> Vec<String> {
        let children = self.children.lock().unwrap();
        let mut tree = vec![session.to_string()];
        let mut index = 0;
        while index < tree.len() {
            if let Some(ids) = children.get(&tree[index]) {
                for id in ids {
                    if !tree.contains(id) {
                        tree.push(id.clone());
                    }
                }
            }
            index += 1;
        }
        tree
    }
    /// 会话树内仍在运行的活动原因；空列表即无活动，供存档等前置检查使用。
    pub fn busy_reasons(&self, session: &str) -> Vec<String> {
        let tree = self.session_tree(session);
        let active = self.active.lock().unwrap();
        let pending_children = self.pending_children.lock().unwrap();
        tree_busy_reasons(
            &tree,
            &active,
            &pending_children,
            self.jobs.running_count(&tree),
        )
    }
    pub fn adopt_child(&self, parent: &str, child: &str) -> AppResult<()> {
        if parent == child {
            return Err(AppError::new("AGENT_SCOPE", "不能将自己登记为子代理"));
        }
        let mut children = self.children.lock().unwrap();
        if children
            .values()
            .any(|ids| ids.iter().any(|id| id == child))
        {
            return Err(AppError::new("AGENT_SCOPE", "子代理已归其他所有者管理"));
        }
        children
            .entry(parent.into())
            .or_default()
            .push(child.into());
        self.parents
            .lock()
            .unwrap()
            .insert(child.into(), parent.into());
        Ok(())
    }
    fn session_queue(&self, id: &str) -> Arc<tokio::sync::Mutex<()>> {
        self.queues
            .lock()
            .unwrap()
            .entry(id.into())
            .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
            .clone()
    }
    pub async fn session_boundary(&self, id: &str) -> tokio::sync::OwnedMutexGuard<()> {
        self.session_queue(id).lock_owned().await
    }
    /// Return the durable mode, including for archived, forked and imported sessions.
    pub async fn session_plan_get(&self, session: &str) -> AppResult<bool> {
        self.store.session(session).await?;
        let events = self.store.events(session, 0).await?;
        Ok(events
            .iter()
            .rev()
            .find(|e| e.kind == "session.plan")
            .map(|e| e.data["enabled"].as_bool().unwrap_or(true))
            .unwrap_or(false))
    }
    /// Refuse to enter while the session is busy or has unverified previous work.
    pub async fn session_plan_set(&self, session: &str, enabled: bool) -> AppResult<()> {
        let _boundary = self
            .session_queue(session)
            .try_lock_owned()
            .map_err(|_| AppError::new("PLAN_MODE_BUSY", "会话正在运行，不能切换计划模式"))?;
        let _mcp_guard = if enabled {
            Some(self.mcp_gate.try_lock().map_err(|_| {
                AppError::new("PLAN_MODE_BUSY", "MCP 连接正在变化，不能切换计划模式")
            })?)
        } else {
            None
        };
        let info = self.store.session(session).await?;
        if self.session_plan_get(session).await? == enabled {
            return Ok(());
        }
        if enabled {
            let has_mcp = self
                .mcp_session_owners
                .lock()
                .unwrap()
                .values()
                .any(|owner| owner == session)
                || self
                    .mcp_pending
                    .lock()
                    .unwrap()
                    .keys()
                    .any(|(owner, _)| owner == session);
            if has_mcp {
                return Err(AppError::new(
                    "PLAN_MODE_BUSY",
                    "请先断开此会话的 MCP 连接，再进入计划模式",
                ));
            }
            // 无项目会话（workspace_id 哨兵空串）无 worktree 语义，直接进入计划模式。
            let workspace = if info.workspace_id.is_empty() {
                None
            } else {
                Some(self.workspaces.get(&info.workspace_id)?)
            };
            if let Some(workspace) = &workspace {
                // 会话固化执行位置优先：直接模式会话进入计划模式不触发 worktree 预建；
                // 子代理沿父会话登记判断是否已有 worktree。
                let mode = self.workspaces.resolved_mode(
                    &info.workspace_id,
                    session,
                    info.execution_mode,
                )?;
                let parent = self.parents.lock().unwrap().get(session).cloned();
                let has_worktree = workspace.worktrees.contains_key(session)
                    || parent
                        .as_deref()
                        .is_some_and(|parent| workspace.worktrees.contains_key(parent));
                if mode == ExecutionMode::Worktree && !has_worktree {
                    return Err(AppError::new(
                        "PLAN_MODE_WORKTREE",
                        "只读模式不能创建会话 worktree",
                    ));
                }
            }
            // 首次进入仍拒绝普通历史；计划模式用过后，普通回合必须完整结算才能重入。
            let events = self.store.events(session, 0).await?;
            let mut verified_plan = false;
            let mut has_plan_history = false;
            let mut turn_plan_mode = None;
            let mut pending_calls = HashSet::new();
            let mut research_children = std::collections::HashSet::new();
            let unverified = || {
                AppError::new(
                    "PLAN_MODE_UNVERIFIED",
                    "存在未结算或无法验证的活动，暂不能进入计划模式",
                )
            };
            for event in &events {
                if event.kind == "session.plan" {
                    verified_plan = event.data["enabled"].as_bool().unwrap_or(true);
                    has_plan_history |= verified_plan;
                    continue;
                }
                // 只读调研子代理（计划模式派生）不构成未验证后台工作。
                if event.kind == "subagent.created"
                    && event.data["planMode"].as_bool() == Some(true)
                    && let Some(id) = event.data["sessionId"].as_str()
                {
                    research_children.insert(id.to_owned());
                }
                match event.kind.as_str() {
                    "turn.start" => {
                        if turn_plan_mode.is_some() || (!verified_plan && !has_plan_history) {
                            return Err(unverified());
                        }
                        // 整个退出计划模式的回合仍属于已审批的计划执行回合。
                        turn_plan_mode = Some(verified_plan);
                    }
                    "turn.end" => {
                        let Some(started_in_plan) = turn_plan_mode.take() else {
                            if has_plan_history {
                                return Err(unverified());
                            }
                            continue;
                        };
                        if !pending_calls.is_empty()
                            || (!started_in_plan
                                && event.data["status"].as_str() != Some("completed"))
                        {
                            return Err(unverified());
                        }
                    }
                    "tool.call" => {
                        if turn_plan_mode.is_none()
                            || !event.data["id"]
                                .as_str()
                                .is_some_and(|id| pending_calls.insert(id.to_owned()))
                        {
                            return Err(unverified());
                        }
                    }
                    "tool.result" => {
                        let Some(call_id) = event.data["callId"].as_str() else {
                            return Err(unverified());
                        };
                        if turn_plan_mode.is_none()
                            || event.data["status"] == "unknown"
                            || !pending_calls.remove(call_id)
                        {
                            return Err(unverified());
                        }
                    }
                    "job.started"
                    | "terminal.opened"
                    | "schedule.created"
                    | "plugin.command.started"
                    | "plugin.command.result" => return Err(unverified()),
                    "subagent.created" if event.data["planMode"].as_bool() != Some(true) => {
                        return Err(unverified());
                    }
                    _ => {}
                }
            }
            if turn_plan_mode.is_some() || !pending_calls.is_empty() {
                return Err(unverified());
            }
            let children = self.children_of(session);
            if !children.is_empty() {
                // 只读调研子代理无副作用，全部结束即可重新进入；其余子代理仍拒绝。
                let all_research = children.iter().all(|c| research_children.contains(c));
                let any_active = {
                    let active = self.active.lock().unwrap();
                    children.iter().any(|c| active.contains_key(c))
                };
                if !all_research || any_active {
                    return Err(AppError::new(
                        "PLAN_MODE_UNVERIFIED",
                        "存在未完成的子代理，请等待调研子代理结束后再进入",
                    ));
                }
            }
        }
        self.append(session, "session.plan", json!({"enabled":enabled}))
            .await?;
        Ok(())
    }
    pub fn register_tool(
        &self,
        tool: Arc<dyn crate::ExternalTool>,
    ) -> AppResult<crate::Registration> {
        let name = tool.definition().name;
        let mut registry = self.custom.lock().unwrap();
        if name.is_empty()
            || builtin_tools().iter().any(|t| t.name == name)
            || name.starts_with("plugin__")
            || name.starts_with("mcp__")
            || registry.contains_key(&name)
        {
            return Err(AppError::new("DUPLICATE_TOOL", name));
        }
        registry.insert(name.clone(), tool);
        Ok(crate::Registration {
            name,
            registry: Arc::downgrade(&self.custom),
        })
    }
    pub fn cancel(&self, id: &str) {
        if let Some(token) = self.active.lock().unwrap().get(id) {
            token.cancel();
        }
        if let Some(operations) = self.session_operations.lock().unwrap().get(id) {
            for token in operations.values() {
                token.cancel();
            }
        }
    }
    pub fn cancel_all(&self) {
        for token in self.active.lock().unwrap().values() {
            token.cancel();
        }
        for operations in self.session_operations.lock().unwrap().values() {
            for token in operations.values() {
                token.cancel();
            }
        }
    }
    /// This entrypoint is exposed only to explicit human configuration commands, never model tools.
    pub async fn connect_mcp(
        &self,
        workspace: &str,
        config: harness_extensions::mcp::ServerConfig,
    ) -> AppResult<()> {
        use harness_extensions::mcp::ServerConfig;
        let info = self.workspaces.get(workspace)?;
        let external_id = config.id().to_owned();
        if !crate::mcp_config::valid_server_id(&external_id) {
            return Err(AppError::new("MCP_CONFIG", "服务器标识无效"));
        }
        let _gate = self.mcp_gate.lock().await;
        let internal_id = loop {
            let candidate = format!(
                "{}-{}",
                external_id[..external_id.len().min(8)]
                    .to_ascii_lowercase()
                    .replace('_', "-"),
                &uuid::Uuid::new_v4().simple().to_string()[..24]
            );
            if !self.mcp_scopes.lock().unwrap().contains_key(&candidate) {
                break candidate;
            }
        };
        if self
            .mcp_scopes
            .lock()
            .unwrap()
            .values()
            .any(|(owner, name)| owner == workspace && name == &external_id)
        {
            return Err(AppError::new("MCP_DUPLICATE", "请先断开同名MCP连接"));
        }
        let internal_config = match config {
            ServerConfig::StreamableHttp { url, .. } => ServerConfig::StreamableHttp {
                id: internal_id.clone(),
                url,
            },
            ServerConfig::Stdio { command, args, .. } => ServerConfig::Stdio {
                id: internal_id.clone(),
                command,
                args,
            },
        };
        match &internal_config {
            ServerConfig::StreamableHttp { .. } => {
                self.mcp.connect_http(&internal_config, true).await?
            }
            ServerConfig::Stdio { command, args, .. } => {
                if info.execution_mode != ExecutionMode::Replica {
                    return Err(AppError::new(
                        "UNSUPPORTED",
                        "直接/worktree 执行位置暂不支持 stdio MCP 服务器",
                    ));
                }
                let child = ShellService::spawn_stdio(
                    Path::new(&info.replica_path),
                    command,
                    args,
                    CancellationToken::new(),
                )
                .await?;
                let (read, write) = tokio::io::split(child);
                self.mcp
                    .connect_sandboxed_stdio(&internal_config, read, write, true)
                    .await?;
            }
        }
        self.mcp_scopes
            .lock()
            .unwrap()
            .insert(internal_id, (workspace.into(), external_id));
        Ok(())
    }

    pub async fn save_mcp_config(
        &self,
        scope: crate::mcp_config::McpScope,
        config: crate::mcp_config::McpServerConfig,
    ) -> AppResult<()> {
        {
            let _gate = self.mcp_gate.lock().await;
            self.mcp_config.save(scope, config).await?;
        }
        self.close_stale_mcp_connections().await
    }

    pub async fn create_mcp_config(
        &self,
        scope: crate::mcp_config::McpScope,
        config: crate::mcp_config::McpServerConfig,
    ) -> AppResult<()> {
        {
            let _gate = self.mcp_gate.lock().await;
            self.mcp_config.create(scope, config).await?;
        }
        self.close_stale_mcp_connections().await
    }

    pub async fn remove_mcp_config(
        &self,
        scope: crate::mcp_config::McpScope,
        id: &str,
    ) -> AppResult<()> {
        {
            let _gate = self.mcp_gate.lock().await;
            self.mcp_config.remove(scope, id).await?;
        }
        self.close_stale_mcp_connections().await
    }

    async fn close_stale_mcp_connections(&self) -> AppResult<()> {
        let bindings = self.mcp_bound_configs.lock().unwrap().clone();
        let owners = self.mcp_session_owners.lock().unwrap().clone();
        for (key, binding) in bindings {
            let Some(session_id) = owners.get(&key) else {
                continue;
            };
            let valid = if let Ok(session) = self.store.session(session_id).await {
                self.mcp_effective_with_plugins(Some(&session.workspace_id))
                    .await?
                    .contains(&binding)
            } else {
                false
            };
            if !valid {
                match self.disconnect_session_mcp_key(session_id, &key).await {
                    Ok(()) => {}
                    Err(error) if error.code == "MCP_UNAVAILABLE" => {}
                    Err(error) => return Err(error),
                }
            }
        }
        Ok(())
    }

    /// 有效 MCP 服务器（含启用插件提供的服务器，信任随安装授予）。
    async fn mcp_effective_with_plugins(
        &self,
        workspace: Option<&str>,
    ) -> AppResult<Vec<crate::mcp_config::EffectiveMcpConfig>> {
        let mut list = self.mcp_config.effective(workspace).await?;
        let root = match workspace {
            Some(w) if !w.is_empty() => self
                .workspaces
                .get(w)
                .ok()
                .map(|info| std::path::PathBuf::from(info.replica_path)),
            _ => None,
        };
        if let Ok(servers) = crate::file_plugins::active::active_mcp_configs(
            self.workspaces.data_dir(),
            root.as_deref(),
        ) {
            for config in servers {
                list.push(crate::mcp_config::EffectiveMcpConfig {
                    scope: crate::mcp_config::McpScope::Global,
                    config,
                    trusted: true,
                    trust_digest: None,
                });
            }
        }
        Ok(list)
    }

    async fn ensure_session_mcp(
        &self,
        session_id: &str,
        workspace: &str,
        cancel: &CancellationToken,
    ) -> AppResult<()> {
        use futures::StreamExt;
        let servers = self.mcp_effective_with_plugins(Some(workspace)).await?;
        let parent = self.parents.lock().unwrap().get(session_id).cloned();
        let mut jobs = futures::stream::iter(servers.into_iter().filter(|entry| entry.config.enabled))
            .map(|entry| {
                let parent = parent.clone();
                async move {
                    if !entry.trusted {
                        self.append(session_id, "mcp.startup.failed", json!({"server":entry.config.id,"code":"MCP_UNTRUSTED"})).await?;
                        return Ok(());
                    }
                    let existing = {
                        let scopes = self.mcp_scopes.lock().unwrap();
                        let owners = self.mcp_session_owners.lock().unwrap();
                        scopes.iter().find_map(|(id, (_, name))| {
                            let owner = owners.get(id)?;
                            if name == &entry.config.id && (owner == session_id || parent.as_ref() == Some(owner)) {
                                Some((id.clone(), owner.clone()))
                            } else { None }
                        })
                    };
                    let exists = if let Some((id, owner)) = existing {
                        if self.mcp.is_connected(&id).await { true } else {
                            let _ = self.disconnect_session_mcp_key(&owner, &id).await;
                            false
                        }
                    } else { false };
                    if !exists {
                        let result = tokio::select! {
                            _ = cancel.cancelled() => return Err(cancelled()),
                            result = self.connect_saved_session_mcp(session_id, &entry.config.id) => result,
                        };
                        if let Err(error) = result {
                            self.append(session_id, "mcp.startup.failed", json!({"server":entry.config.id,"code":error.code})).await?;
                        }
                    }
                    Ok(())
                }
            })
            .buffer_unordered(4);
        while let Some(result) = jobs.next().await {
            result?;
        }
        Ok(())
    }

    pub async fn connect_saved_session_mcp(&self, session_id: &str, id: &str) -> AppResult<()> {
        let key = (session_id.to_owned(), id.to_owned());
        self.mcp_startup_status
            .lock()
            .unwrap()
            .insert(key.clone(), ("connecting".into(), None));
        let mut guard = McpStartupGuard {
            statuses: &self.mcp_startup_status,
            key: key.clone(),
            done: false,
        };
        let result = self.connect_saved_session_mcp_inner(session_id, id).await;
        let status = match &result {
            Ok(()) => ("connected".into(), None),
            Err(error) => ("failed".into(), Some(error.code.clone())),
        };
        self.mcp_startup_status.lock().unwrap().insert(key, status);
        guard.done = true;
        result
    }

    async fn connect_saved_session_mcp_inner(&self, session_id: &str, id: &str) -> AppResult<()> {
        use crate::mcp_config::McpTransport;
        use harness_extensions::mcp::ServerConfig;
        let session = self.store.session(session_id).await?;
        let entry = self
            .mcp_effective_with_plugins(Some(&session.workspace_id))
            .await?
            .into_iter()
            .find(|entry| entry.config.id == id)
            .ok_or_else(|| AppError::new("MCP_CONFIG", "服务器配置不存在"))?;
        if !entry.config.enabled || !entry.trusted {
            return Err(AppError::new("MCP_UNTRUSTED", "服务器未启用或尚未获得信任"));
        }
        let config = match entry.config.transport.clone() {
            McpTransport::StreamableHttp { url, .. } => ServerConfig::StreamableHttp {
                id: id.to_owned(),
                url,
            },
            McpTransport::Stdio { command, args, .. } => ServerConfig::Stdio {
                id: id.to_owned(),
                command,
                args,
            },
        };
        self.connect_session_mcp_inner(session_id, config, Some(entry))
            .await
    }

    pub async fn session_mcp_status(&self, session_id: &str) -> AppResult<Vec<Value>> {
        let session = self.store.session(session_id).await?;
        let configs = self
            .mcp_effective_with_plugins(Some(&session.workspace_id))
            .await?;
        let connections = self.mcp_connections().await;
        let statuses = self.mcp_startup_status.lock().unwrap().clone();
        Ok(configs.into_iter().map(|entry| {
            let key = (session_id.to_owned(), entry.config.id.clone());
            let existing = connections.iter().find(|value| value["sessionId"].as_str() == Some(session_id) && value["id"].as_str() == Some(entry.config.id.as_str()));
            let stored = statuses.get(&key);
            let status = if !entry.config.enabled { "disabled" }
                else if !entry.trusted { "untrusted" }
                else if let Some(connection) = existing { connection["status"].as_str().unwrap_or("disconnected") }
                else { stored.map(|value| value.0.as_str()).unwrap_or("disconnected") };
            json!({"id":entry.config.id,"status":status,"code":stored.and_then(|value| value.1.as_deref()), "missingVariables": crate::mcp_config::missing_variables(&entry.config)})
        }).collect())
    }

    pub async fn connect_session_mcp(
        &self,
        session_id: &str,
        config: harness_extensions::mcp::ServerConfig,
    ) -> AppResult<()> {
        self.connect_session_mcp_inner(session_id, config, None)
            .await
    }

    async fn connect_session_mcp_inner(
        &self,
        session_id: &str,
        config: harness_extensions::mcp::ServerConfig,
        binding: Option<crate::mcp_config::EffectiveMcpConfig>,
    ) -> AppResult<()> {
        use harness_extensions::mcp::ServerConfig;
        let session = self.store.session(session_id).await?;
        if self.session_plan_get(session_id).await? {
            return Err(AppError::new(
                "PLAN_MODE_READ_ONLY",
                "计划模式不启动 MCP 服务器",
            ));
        }
        let external_id = config.id().to_owned();
        if !(crate::mcp_config::valid_server_id(&external_id)
            || binding.is_some() && crate::mcp_config::valid_existing_server_id(&external_id))
        {
            return Err(AppError::new("MCP_CONFIG", "服务器标识无效"));
        }
        let parent = self.parents.lock().unwrap().get(session_id).cloned();
        let exec = self
            .resolve_exec_root(
                &session.workspace_id,
                session_id,
                session.execution_mode,
                parent.as_deref(),
            )
            .await?;
        let key = (session_id.to_owned(), external_id.clone());
        let internal_id = {
            let _gate = self.mcp_gate.lock().await;
            if self.session_plan_get(session_id).await? {
                return Err(AppError::new(
                    "PLAN_MODE_READ_ONLY",
                    "计划模式不启动 MCP 服务器",
                ));
            }
            let scopes = self.mcp_scopes.lock().unwrap();
            let owners = self.mcp_session_owners.lock().unwrap();
            let mut pending = self.mcp_pending.lock().unwrap();
            if pending.contains_key(&key)
                || scopes.iter().any(|(id, (_, name))| {
                    name == &external_id && owners.get(id).is_some_and(|owner| owner == session_id)
                })
            {
                return Err(AppError::new("MCP_DUPLICATE", "请先断开同名 MCP 连接"));
            }
            let internal_id = loop {
                let candidate = format!(
                    "{}-{}",
                    external_id[..external_id.len().min(8)]
                        .to_ascii_lowercase()
                        .replace('_', "-"),
                    &uuid::Uuid::new_v4().simple().to_string()[..24]
                );
                if !scopes.contains_key(&candidate) && !pending.values().any(|id| id == &candidate)
                {
                    break candidate;
                }
            };
            pending.insert(key.clone(), internal_id.clone());
            internal_id
        };
        let _pending = McpPending {
            pending: &self.mcp_pending,
            key,
        };
        let config = match config {
            ServerConfig::StreamableHttp { url, .. } => ServerConfig::StreamableHttp {
                id: internal_id.clone(),
                url,
            },
            ServerConfig::Stdio { command, args, .. } => ServerConfig::Stdio {
                id: internal_id.clone(),
                command,
                args,
            },
        };
        let options = binding
            .as_ref()
            .map(|entry| &entry.config)
            .map(|config| harness_extensions::mcp::ConnectionOptions {
                startup_timeout: std::time::Duration::from_secs(config.startup_timeout_secs),
                tool_timeout: std::time::Duration::from_secs(config.tool_timeout_secs),
                enabled_tools: config
                    .enabled_tools
                    .as_ref()
                    .map(|tools| tools.iter().cloned().collect()),
                disabled_tools: config.disabled_tools.iter().cloned().collect(),
            })
            .unwrap_or_default();
        let lease = if session.workspace_id.is_empty()
            || matches!(config, ServerConfig::StreamableHttp { .. })
        {
            None
        } else {
            Some(self.workspaces.acquire(&session.workspace_id)?)
        };
        let mut missing = Vec::new();
        let config = if let Some(entry) = &binding {
            use crate::mcp_config::{McpScope, McpTarget, resolved_target};
            let target = resolved_target(&entry.config, &mut missing);
            if matches!(entry.scope, McpScope::Project(_)) {
                let current = self
                    .mcp_effective_with_plugins(Some(&session.workspace_id))
                    .await?;
                let digest = target.digest();
                if !current.contains(entry)
                    || entry
                        .trust_digest
                        .as_ref()
                        .is_some_and(|approved| approved != &digest)
                {
                    return Err(AppError::new(
                        "MCP_UNTRUSTED",
                        "展开后的服务器配置已变化，请重新确认",
                    ));
                }
            }
            match target {
                McpTarget::Stdio { command, args } => ServerConfig::Stdio {
                    id: internal_id.clone(),
                    command,
                    args,
                },
                McpTarget::Http { url } => ServerConfig::StreamableHttp {
                    id: internal_id.clone(),
                    url,
                },
            }
        } else {
            config
        };
        let resolved = match &binding {
            Some(entry) => match &entry.config.transport {
                crate::mcp_config::McpTransport::StreamableHttp { headers, .. } => {
                    crate::mcp_config::resolve_references(headers, true, &mut missing)?
                }
                crate::mcp_config::McpTransport::Stdio { env, .. } => {
                    crate::mcp_config::resolve_references(env, false, &mut missing)?
                }
            },
            None => Default::default(),
        };
        if !missing.is_empty() {
            missing.sort();
            missing.dedup();
            self.append(
                session_id,
                "mcp.config.warning",
                json!({"server": external_id, "missingVariables": missing}),
            )
            .await?;
        }
        // Saved configurations can embed secrets in the URL, arguments, or server response.
        let connection_error = |error: AppError, message: &str| {
            if binding.is_some() {
                AppError::new("MCP_CONNECT", message)
            } else {
                error
            }
        };
        match &config {
            ServerConfig::StreamableHttp { .. } => self
                .mcp
                .connect_http_with_options(&config, &resolved, true, &options)
                .await
                .map_err(|error| connection_error(error, "MCP HTTP 连接失败"))?,
            ServerConfig::Stdio { command, args, .. } => {
                let (cwd, env) = match &binding {
                    Some(entry) => match &entry.config.transport {
                        crate::mcp_config::McpTransport::Stdio { cwd, .. } => (
                            resolve_mcp_cwd(&exec.root, cwd.as_deref())?,
                            resolved.clone(),
                        ),
                        _ => return Err(AppError::new("MCP_CONFIG", "传输配置不匹配")),
                    },
                    None => (exec.root.clone(), Default::default()),
                };
                let child = ShellService::spawn_stdio_with_env(
                    &cwd,
                    &exec.capability_id,
                    command,
                    args,
                    CancellationToken::new(),
                    exec.mode != ExecutionMode::Direct,
                    &env,
                )
                .await
                .map_err(|error| connection_error(error, "MCP 进程启动失败"))?;
                let (read, write) = tokio::io::split(child);
                self.mcp
                    .connect_stdio_with_options(&config, read, write, true, &options)
                    .await
                    .map_err(|error| connection_error(error, "MCP 进程握手失败"))?;
            }
        }
        let mut connection_guard = McpConnectionGuard {
            manager: self.mcp.clone(),
            id: internal_id.clone(),
            armed: true,
        };
        let _publish = self.mcp_gate.lock().await;
        if let Some(entry) = &binding {
            let current = match self
                .mcp_effective_with_plugins(Some(&session.workspace_id))
                .await
            {
                Ok(current) => current,
                Err(error) => {
                    let _ = self.mcp.disconnect(&internal_id).await;
                    return Err(error);
                }
            };
            if !current.contains(entry) {
                let _ = self.mcp.disconnect(&internal_id).await;
                return Err(AppError::new("MCP_CONFIG", "连接期间服务器配置已变更"));
            }
        }
        self.mcp_scopes
            .lock()
            .unwrap()
            .insert(internal_id.clone(), (session.workspace_id, external_id));
        if let Some(binding) = binding {
            self.mcp_bound_configs
                .lock()
                .unwrap()
                .insert(internal_id.clone(), binding);
        }
        self.mcp_session_owners
            .lock()
            .unwrap()
            .insert(internal_id.clone(), session_id.to_owned());
        if let Some(lease) = lease {
            self.mcp_leases.lock().unwrap().insert(internal_id, lease);
        }
        connection_guard.armed = false;
        Ok(())
    }

    pub async fn session_mcp_tools(&self, session_id: &str) -> AppResult<Vec<ToolDefinition>> {
        let session = self.store.session(session_id).await?;
        let parent = self.parents.lock().unwrap().get(session_id).cloned();
        let ids: Vec<String> = {
            let owners = self.mcp_session_owners.lock().unwrap();
            owners
                .iter()
                .filter(|(_, owner)| {
                    owner.as_str() == session_id || parent.as_deref() == Some(owner.as_str())
                })
                .map(|(id, _)| id.clone())
                .collect()
        };
        let bindings = self.mcp_bound_configs.lock().unwrap().clone();
        let effective = self
            .mcp_effective_with_plugins(Some(&session.workspace_id))
            .await?;
        let prefixes: Vec<String> = ids
            .into_iter()
            .filter(|id| match bindings.get(id) {
                None => true,
                Some(binding) => effective.contains(binding),
            })
            .map(|id| format!("mcp__{id}__"))
            .collect();
        Ok(self
            .mcp
            .tool_definitions()
            .await
            .into_iter()
            .filter(|tool| prefixes.iter().any(|prefix| tool.name.starts_with(prefix)))
            .collect())
    }

    pub async fn call_session_mcp(
        &self,
        session_id: &str,
        name: &str,
        args: Value,
        cancel: CancellationToken,
    ) -> AppResult<ToolResult> {
        let id = name
            .strip_prefix("mcp__")
            .and_then(|n| n.split_once("__"))
            .map(|(id, _)| id)
            .ok_or_else(|| AppError::new("MCP_UNAVAILABLE", "MCP 工具名称无效"))?;
        let parent = self.parents.lock().unwrap().get(session_id).cloned();
        let allowed = self
            .mcp_session_owners
            .lock()
            .unwrap()
            .get(id)
            .is_some_and(|owner| owner == session_id || parent.as_ref() == Some(owner));
        if !allowed {
            return Err(AppError::new(
                "MCP_UNAVAILABLE",
                "当前会话无法使用此 MCP 工具",
            ));
        }
        if !self
            .session_mcp_tools(session_id)
            .await?
            .iter()
            .any(|tool| tool.name == name)
        {
            return Err(AppError::new("MCP_UNAVAILABLE", "服务器配置已变更或不可用"));
        }
        self.mcp.execute_tool(name, args, cancel).await
    }

    pub async fn disconnect_session_mcp(&self, session_id: &str, name: &str) -> AppResult<()> {
        let internal = {
            let scopes = self.mcp_scopes.lock().unwrap();
            let owners = self.mcp_session_owners.lock().unwrap();
            scopes
                .iter()
                .find(|(id, (_, server))| {
                    server == name && owners.get(*id).is_some_and(|owner| owner == session_id)
                })
                .map(|(id, _)| id.clone())
                .ok_or_else(|| AppError::new("MCP_UNAVAILABLE", "会话 MCP 连接不存在"))?
        };
        self.disconnect_session_mcp_key(session_id, &internal).await
    }

    async fn disconnect_session_mcp_key(&self, session_id: &str, internal: &str) -> AppResult<()> {
        let _gate = self.mcp_gate.lock().await;
        let name = {
            let scopes = self.mcp_scopes.lock().unwrap();
            let owners = self.mcp_session_owners.lock().unwrap();
            if !owners
                .get(internal)
                .is_some_and(|owner| owner == session_id)
            {
                return Err(AppError::new("MCP_UNAVAILABLE", "会话 MCP 连接不存在"));
            }
            scopes
                .get(internal)
                .map(|(_, name)| name.clone())
                .ok_or_else(|| AppError::new("MCP_UNAVAILABLE", "会话 MCP 连接不存在"))?
        };
        self.mcp_session_owners.lock().unwrap().remove(internal);
        self.mcp_bound_configs.lock().unwrap().remove(internal);
        self.mcp_scopes.lock().unwrap().remove(internal);
        let result = self.mcp.disconnect(internal).await;
        self.mcp_leases.lock().unwrap().remove(internal);
        self.mcp_startup_status
            .lock()
            .unwrap()
            .insert((session_id.to_owned(), name), ("disconnected".into(), None));
        result
    }

    pub async fn scoped_mcp_tools(&self, workspace: &str) -> Vec<ToolDefinition> {
        let session_owned: HashSet<String> = self
            .mcp_session_owners
            .lock()
            .unwrap()
            .keys()
            .cloned()
            .collect();
        let allowed: Vec<String> = self
            .mcp_scopes
            .lock()
            .unwrap()
            .iter()
            .filter(|(id, (owner, _))| owner == workspace && !session_owned.contains(*id))
            .map(|(id, _)| format!("mcp__{id}__"))
            .collect();
        self.mcp
            .tool_definitions()
            .await
            .into_iter()
            .filter(|tool| allowed.iter().any(|prefix| tool.name.starts_with(prefix)))
            .collect()
    }

    pub async fn call_scoped_mcp(
        &self,
        workspace: &str,
        name: &str,
        args: Value,
        cancel: CancellationToken,
    ) -> AppResult<ToolResult> {
        let id = name
            .strip_prefix("mcp__")
            .and_then(|n| n.split_once("__"))
            .map(|(id, _)| id)
            .ok_or_else(|| AppError::new("MCP_UNAVAILABLE", "MCP 工具名称无效"))?;
        let gate = self.mcp_gate.lock().await;
        if self.mcp_session_owners.lock().unwrap().contains_key(id) {
            return Err(AppError::new(
                "MCP_UNAVAILABLE",
                "当前工作区无法使用此 MCP 工具",
            ));
        }
        let allowed = self
            .mcp_scopes
            .lock()
            .unwrap()
            .get(id)
            .is_some_and(|(owner, _)| owner == workspace);
        if !allowed {
            return Err(AppError::new(
                "MCP_UNAVAILABLE",
                "当前工作区无法使用此 MCP 工具",
            ));
        }
        drop(gate);
        self.mcp.execute_tool(name, args, cancel).await
    }

    pub async fn scoped_mcp_resources(
        &self,
        workspace: &str,
        id: &str,
        uri: Option<&str>,
    ) -> AppResult<Value> {
        let gate = self.mcp_gate.lock().await;
        let session_owned: HashSet<String> = self
            .mcp_session_owners
            .lock()
            .unwrap()
            .keys()
            .cloned()
            .collect();
        let internal = self
            .mcp_scopes
            .lock()
            .unwrap()
            .iter()
            .find(|(key, (owner, external))| {
                owner == workspace && external == id && !session_owned.contains(*key)
            })
            .map(|(id, _)| id.clone())
            .ok_or_else(|| AppError::new("MCP_UNAVAILABLE", "MCP 连接不存在"))?;
        drop(gate);
        match uri {
            Some(uri) => self.mcp.read_resource(&internal, uri).await,
            None => self.mcp.list_resources(&internal).await,
        }
    }

    pub async fn disconnect_scoped_mcp(&self, workspace: &str, id: &str) -> AppResult<()> {
        let _gate = self.mcp_gate.lock().await;
        let session_owned: HashSet<String> = self
            .mcp_session_owners
            .lock()
            .unwrap()
            .keys()
            .cloned()
            .collect();
        let internal = self
            .mcp_scopes
            .lock()
            .unwrap()
            .iter()
            .find(|(key, (owner, external))| {
                owner == workspace && external == id && !session_owned.contains(*key)
            })
            .map(|(id, _)| id.clone())
            .ok_or_else(|| AppError::new("MCP_UNAVAILABLE", "MCP 连接不存在"))?;
        self.mcp.disconnect(&internal).await?;
        self.mcp_scopes.lock().unwrap().remove(&internal);
        Ok(())
    }

    pub async fn disconnect_mcp(&self, id: &str) -> AppResult<()> {
        let session_owned: HashSet<String> = self
            .mcp_session_owners
            .lock()
            .unwrap()
            .keys()
            .cloned()
            .collect();
        let scopes: Vec<String> = self
            .mcp_scopes
            .lock()
            .unwrap()
            .iter()
            .filter(|(key, (_, external))| external == id && !session_owned.contains(*key))
            .map(|(_, (workspace, _))| workspace.clone())
            .collect();
        match scopes.as_slice() {
            [workspace] => self.disconnect_scoped_mcp(workspace, id).await,
            [] => Err(AppError::new("MCP_UNAVAILABLE", "MCP 连接不存在")),
            _ => Err(AppError::new(
                "MCP_AMBIGUOUS",
                "同名连接属于多个工作区，请指定工作区",
            )),
        }
    }
    /// Test and SDK seam: register an LSP connection whose pipes the caller created.
    /// Production spawns the server via `ShellService::spawn_stdio` in `ensure_running`.
    pub async fn connect_lsp_streams<R, W>(
        &self,
        workspace: &str,
        config: &LspServerConfig,
        read: R,
        write: W,
    ) -> AppResult<Arc<harness_extensions::lsp::LspConnection>>
    where
        R: tokio::io::AsyncRead + Unpin + Send + 'static,
        W: tokio::io::AsyncWrite + Unpin + Send + 'static,
    {
        let info = self.workspaces.get(workspace)?;
        let exec = ExecContext {
            root: PathBuf::from(&info.replica_path),
            mode: ExecutionMode::Replica,
            capability_id: workspace.to_owned(),
            branch: None,
        };
        let scope = lsp_scope(workspace, &exec);
        let connection = self
            .lsp
            .connect(&scope, config, &exec.root, read, write)
            .await?;
        self.lsp_statuses.lock().unwrap().insert(
            (scope.clone(), config.id.clone()),
            LspStatusEntry {
                workspace_id: workspace.to_owned(),
                server_id: config.id.clone(),
                running: true,
                documents: 0,
                diagnostics: 0,
                scope_id: Some(scope),
                execution_root: Some(exec.root.to_string_lossy().into_owned()),
                error: None,
                state: "running".into(),
            },
        );
        Ok(connection)
    }
    pub async fn lsp_status(&self) -> Vec<LspStatusEntry> {
        let running = self.lsp.status().await;
        let mut statuses = self.lsp_statuses.lock().unwrap().clone();
        for entry in statuses.values_mut() {
            entry.running = false;
        }
        for entry in running {
            let scope = entry
                .scope_id
                .clone()
                .unwrap_or_else(|| entry.workspace_id.clone());
            let key = (scope, entry.server_id.clone());
            if let Some(existing) = statuses.get_mut(&key) {
                existing.running = entry.running;
                existing.documents = entry.documents;
                existing.diagnostics = entry.diagnostics;
                existing.state = entry.state;
            } else {
                statuses.insert(key, entry);
            }
        }
        statuses.into_values().collect()
    }
    /// Drop the server connection; the next LSP tool call respawns it from config.
    pub async fn lsp_restart(&self, workspace: &str, server_id: &str) -> AppResult<()> {
        let matching: Vec<_> = self
            .lsp_statuses
            .lock()
            .unwrap()
            .iter()
            .filter(|((_, id), entry)| id == server_id && entry.workspace_id == workspace)
            .map(|((scope, _), _)| scope.clone())
            .collect();
        match matching.as_slice() {
            [scope] => self.lsp_restart_at(workspace, scope, server_id).await,
            [] => Err(AppError::new("LSP_UNAVAILABLE", "语言服务器未连接")),
            _ => Err(AppError::new(
                "LSP_AMBIGUOUS",
                "存在多个执行位置，请指定 scopeId",
            )),
        }
    }
    pub async fn lsp_restart_at(
        &self,
        workspace: &str,
        scope: &str,
        server_id: &str,
    ) -> AppResult<()> {
        let _guard = self.lsp_gate.lock().await;
        let key = (scope.to_owned(), server_id.to_owned());
        let belongs = self
            .lsp_statuses
            .lock()
            .unwrap()
            .get(&key)
            .is_some_and(|entry| entry.workspace_id == workspace);
        if !belongs {
            return Err(AppError::new(
                "LSP_UNAVAILABLE",
                "语言服务器不属于此工作区或已停止",
            ));
        }
        if let Some(token) = self.lsp_start_cancellations.lock().unwrap().get(&key) {
            token.cancel();
        }
        let _ = self.lsp.disconnect(scope, server_id).await;
        self.lsp_statuses.lock().unwrap().remove(&key);
        Ok(())
    }
    pub async fn lsp_settings_get(&self) -> AppResult<LspSettings> {
        if let Some(value) = self.store.get("lsp.settings.v1").await? {
            return serde_json::from_value(value)
                .map_err(|e| AppError::new("LSP_CONFIG", e.to_string()));
        }
        let enabled = self
            .store
            .get("lsp.enabled.v1")
            .await?
            .and_then(|value| value.as_bool())
            .unwrap_or(false);
        let servers = match self.store.get("lsp.servers.v1").await? {
            Some(value) => serde_json::from_value(value).map_err(|e| {
                AppError::new("LSP_CONFIG", format!("lsp.servers.v1 配置无效：{e}"))
            })?,
            None => LspServerConfig::default_servers(),
        };
        Ok(LspSettings { enabled, servers })
    }
    pub async fn lsp_settings_set(
        &self,
        enabled: bool,
        servers: Vec<LspServerConfig>,
    ) -> AppResult<()> {
        let mut ids = HashSet::new();
        for server in &servers {
            if server.id.is_empty()
                || server.id.len() > 100
                || !server
                    .id
                    .bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
                || !ids.insert(&server.id)
                || server.command.trim().is_empty()
                || server
                    .extensions
                    .iter()
                    .any(|ext| ext.is_empty() || ext.contains('.'))
            {
                return Err(AppError::new(
                    "LSP_CONFIG",
                    "服务器标识、命令或扩展名无效，或标识重复",
                ));
            }
        }
        self.lsp_generation.lock().unwrap().cancel();
        let _guard = self.lsp_gate.lock().await;
        self.lsp_generation.lock().unwrap().cancel();
        *self.lsp_generation.lock().unwrap() = CancellationToken::new();
        self.store
            .set(
                "lsp.settings.v1",
                &json!({"enabled":enabled,"servers":servers}),
            )
            .await?;
        self.lsp.disconnect_all().await;
        self.lsp_statuses.lock().unwrap().clear();
        Ok(())
    }
    pub async fn lsp_enabled(&self) -> AppResult<bool> {
        Ok(self.lsp_settings_get().await?.enabled)
    }
    /// 会话有效 LSP 服务器：用户配置在前，启用插件的清单 `lspServers` 追加在后
    /// （同一扩展名用户配置优先，插件服务器只增不覆盖）。
    async fn lsp_servers(&self, root: &Path) -> AppResult<Vec<LspServerConfig>> {
        let mut servers = self.lsp_settings_get().await?.servers;
        if let Ok(plugin_servers) =
            crate::file_plugins::active::active_lsp_configs(self.workspaces.data_dir(), Some(root))
        {
            servers = crate::file_plugins::active::merge_lsp_servers(servers, plugin_servers);
        }
        Ok(servers)
    }

    /// 启用插件版本目录下的 bin 目录（附带沙箱执行所需的 World 授权），
    /// 供 shell 子进程 PATH 追加。
    pub fn plugin_bin_dirs(&self, root: &Path) -> Vec<PathBuf> {
        crate::file_plugins::active::active_plugin_bin_dirs(self.workspaces.data_dir(), Some(root))
            .unwrap_or_default()
    }
    async fn ensure_running(
        &self,
        workspace: &str,
        exec: &ExecContext,
        server: &LspServerConfig,
        cancel: &CancellationToken,
    ) -> AppResult<Arc<harness_extensions::lsp::LspConnection>> {
        let scope = lsp_scope(workspace, exec);
        let key = (scope.clone(), server.id.clone());
        let start_gate = self
            .lsp_start_gates
            .lock()
            .unwrap()
            .entry(key.clone())
            .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
            .clone();
        let _start_guard = tokio::select! {
            _ = cancel.cancelled() => return Err(AppError::new("CANCELLED", "LSP 请求已取消")),
            guard = start_gate.lock() => guard,
        };
        let (generation, start_cancel) = {
            let _guard = tokio::select! {
                _ = cancel.cancelled() => return Err(AppError::new("CANCELLED", "LSP 请求已取消")),
                guard = self.lsp_gate.lock() => guard,
            };
            let current = self.lsp_settings_get().await?;
            if !current.enabled {
                return Err(AppError::new("LSP_DISABLED", "LSP 已关闭"));
            }
            // 一致性校验必须用与服务器解析相同的合并列表：插件服务器不在用户原始配置里。
            if !self.lsp_servers(&exec.root).await?.contains(server) {
                return Err(AppError::new("LSP_CONFIG", "语言服务器配置已更改，请重试"));
            }
            if let Some(existing) = self.lsp.connection(&scope, &server.id).await {
                return Ok(existing);
            }
            self.lsp_statuses.lock().unwrap().insert(
                key.clone(),
                LspStatusEntry {
                    workspace_id: workspace.to_owned(),
                    server_id: server.id.clone(),
                    running: false,
                    documents: 0,
                    diagnostics: 0,
                    scope_id: Some(scope.clone()),
                    execution_root: Some(exec.root.to_string_lossy().into_owned()),
                    error: None,
                    state: "starting".into(),
                },
            );
            let generation = self.lsp_generation.lock().unwrap().clone();
            let start_cancel = CancellationToken::new();
            self.lsp_start_cancellations
                .lock()
                .unwrap()
                .insert(key.clone(), start_cancel.clone());
            (generation, start_cancel)
        };
        let startup = async {
            let child = ShellService::spawn_stdio_in(
                &exec.root,
                &exec.capability_id,
                &server.command,
                &server.args,
                CancellationToken::new(),
                exec.mode != ExecutionMode::Direct,
            )
            .await
            .map_err(|e| AppError::new(e.code.clone(), format!("{e}；请检查 LSP 设置")))?;
            let (read, write) = tokio::io::split(child);
            self.lsp
                .connect(&scope, server, &exec.root, read, write)
                .await
                .map_err(|e| AppError::new(e.code.clone(), format!("{e}；请检查 LSP 设置")))
        };
        let result = tokio::select! {
            _ = cancel.cancelled() => Err(AppError::new("CANCELLED", "LSP 请求已取消")),
            _ = start_cancel.cancelled() => Err(AppError::new("LSP_CANCELLED", "语言服务器已重置")),
            _ = generation.cancelled() => Err(AppError::new("LSP_CANCELLED", "语言服务器配置已更改")),
            result = startup => result,
        };
        let _guard = self.lsp_gate.lock().await;
        self.lsp_start_cancellations.lock().unwrap().remove(&key);
        if cancel.is_cancelled() {
            if result.is_ok() {
                let _ = self.lsp.disconnect(&scope, &server.id).await;
            }
            self.lsp_statuses.lock().unwrap().remove(&key);
            return Err(AppError::new("CANCELLED", "LSP 请求已取消"));
        }
        if generation.is_cancelled() || start_cancel.is_cancelled() {
            if result.is_ok() {
                let _ = self.lsp.disconnect(&scope, &server.id).await;
            }
            return Err(AppError::new("LSP_CANCELLED", "语言服务器配置已更改"));
        }
        let entry = LspStatusEntry {
            workspace_id: workspace.to_owned(),
            server_id: server.id.clone(),
            running: result.is_ok(),
            documents: 0,
            diagnostics: 0,
            scope_id: Some(scope.clone()),
            execution_root: Some(exec.root.to_string_lossy().into_owned()),
            error: result.as_ref().err().map(ToString::to_string),
            state: if result.is_ok() { "running" } else { "failed" }.into(),
        };
        self.lsp_statuses
            .lock()
            .unwrap()
            .insert((scope, server.id.clone()), entry);
        result
    }
    /// Resolve the configured server for a file extension, ensure it runs, and sync the file.
    async fn ensure_lsp(
        &self,
        workspace: &str,
        exec: &ExecContext,
        servers: &[LspServerConfig],
        path: &str,
        cancel: &CancellationToken,
    ) -> AppResult<(Arc<harness_extensions::lsp::LspConnection>, String)> {
        let extension = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
        let server = servers
            .iter()
            .find(|s| {
                s.extensions
                    .iter()
                    .any(|e| e.eq_ignore_ascii_case(&extension))
            })
            .ok_or_else(|| {
                AppError::new(
                    "LSP_NO_SERVER",
                    format!(
                        "未配置处理 .{extension} 的语言服务器；可在 settings 键 lsp.servers.v1 配置"
                    ),
                )
            })?;
        let connection = self.ensure_running(workspace, exec, server, cancel).await?;
        let text = harness_platform::read_file(&exec.root, path)?;
        let uri = harness_extensions::lsp::file_uri(&exec.root, path)?;
        connection
            .sync_document(
                &uri,
                harness_extensions::lsp::language_for_extension(&extension),
                &text,
            )
            .await?;
        Ok((connection, uri))
    }
    async fn execute_lsp_tool(
        &self,
        name: &str,
        workspace: &str,
        exec: &ExecContext,
        a: &Value,
        cancel: CancellationToken,
    ) -> AppResult<String> {
        if workspace.is_empty() {
            return Err(AppError::new("UNSUPPORTED", "无项目会话暂不支持语言服务器"));
        }
        if !self.lsp_enabled().await? {
            return Err(AppError::new("LSP_DISABLED", "LSP 已关闭，可在设置中启用"));
        }
        let servers = self.lsp_servers(&exec.root).await?;
        match name {
            "lsp_diagnostics" => {
                let Some(path) = a["path"].as_str() else {
                    let mut all = Vec::new();
                    for server in &servers {
                        if let Some(connection) = self
                            .lsp
                            .connection(&lsp_scope(workspace, exec), &server.id)
                            .await
                        {
                            let value = connection.diagnostics(None).await;
                            if let Some(list) = value.as_array() {
                                all.extend(list.iter().cloned());
                            }
                        }
                    }
                    return lsp_text(Value::Array(all));
                };
                let (connection, uri) = self
                    .ensure_lsp(workspace, exec, &servers, path, &cancel)
                    .await?;
                if a["wait"].as_bool().unwrap_or(false) {
                    connection
                        .wait_diagnostics(&uri, LSP_DIAGNOSTICS_IDLE, LSP_DIAGNOSTICS_CAP, &cancel)
                        .await?;
                }
                lsp_text(connection.diagnostics(Some(&uri)).await)
            }
            "lsp_hover" | "lsp_definition" | "lsp_references" => {
                let path = arg(a, "path")?;
                let (connection, uri) = self
                    .ensure_lsp(workspace, exec, &servers, path, &cancel)
                    .await?;
                let mut params = json!({
                    "textDocument": {"uri": uri},
                    "position": {"line": lsp_position(a, "line")?, "character": lsp_position(a, "character")?}
                });
                let method = match name {
                    "lsp_hover" => "textDocument/hover",
                    "lsp_definition" => "textDocument/definition",
                    _ => {
                        params["context"] = json!({"includeDeclaration": a["includeDeclaration"].as_bool().unwrap_or(true)});
                        "textDocument/references"
                    }
                };
                lsp_text(connection.request(method, params, &cancel).await?)
            }
            "lsp_implementation"
            | "lsp_prepare_call_hierarchy"
            | "lsp_incoming_calls"
            | "lsp_outgoing_calls" => {
                let path = arg(a, "path")?;
                let (connection, uri) = self
                    .ensure_lsp(workspace, exec, &servers, path, &cancel)
                    .await?;
                let params = json!({"textDocument":{"uri":uri}, "position":{"line":lsp_position(a,"line")?,"character":lsp_position(a,"character")?}});
                if name == "lsp_implementation" {
                    lsp_text(
                        connection
                            .request("textDocument/implementation", params, &cancel)
                            .await?,
                    )
                } else {
                    let items = connection
                        .request("textDocument/prepareCallHierarchy", params, &cancel)
                        .await?;
                    if name == "lsp_prepare_call_hierarchy" {
                        return lsp_text(items);
                    }
                    let Some(items) = items.as_array() else {
                        return lsp_text(items);
                    };
                    let method = if name == "lsp_incoming_calls" {
                        "callHierarchy/incomingCalls"
                    } else {
                        "callHierarchy/outgoingCalls"
                    };
                    let mut calls = Vec::new();
                    for item in items {
                        let result = connection
                            .request(method, json!({"item":item}), &cancel)
                            .await?;
                        if let Some(entries) = result.as_array() {
                            calls.extend(entries.iter().cloned());
                        }
                    }
                    lsp_text(Value::Array(calls))
                }
            }
            "lsp_symbols" => {
                if let Some(path) = a["path"].as_str() {
                    let (connection, uri) = self
                        .ensure_lsp(workspace, exec, &servers, path, &cancel)
                        .await?;
                    lsp_text(
                        connection
                            .request(
                                "textDocument/documentSymbol",
                                json!({"textDocument": {"uri": uri}}),
                                &cancel,
                            )
                            .await?,
                    )
                } else {
                    let query = arg(a, "query")?;
                    let server = servers
                        .first()
                        .ok_or_else(|| AppError::new("LSP_NO_SERVER", "未配置任何语言服务器"))?;
                    let connection = self
                        .ensure_running(workspace, exec, server, &cancel)
                        .await?;
                    lsp_text(
                        connection
                            .request("workspace/symbol", json!({"query": query}), &cancel)
                            .await?,
                    )
                }
            }
            _ => Err(AppError::new("TOOL_UNAVAILABLE", name)),
        }
    }
    pub async fn mcp_connections(&self) -> Vec<Value> {
        let (owners, scopes) = {
            let _gate = self.mcp_gate.lock().await;
            let scopes = self.mcp_scopes.lock().unwrap().clone();
            let owners = self.mcp_session_owners.lock().unwrap().clone();
            (owners, scopes)
        };
        let mut result = Vec::new();
        for (key, (workspace, id)) in scopes {
            let status = if self.mcp.is_connected(&key).await {
                "connected"
            } else {
                "disconnected"
            };
            result.push(json!({"id":id,"workspaceId":workspace,"sessionId":owners.get(&key),"status":status}));
        }
        result
    }
    pub async fn append(&self, id: &str, kind: &str, data: Value) -> AppResult<SessionEvent> {
        let event = self.store.append(id, kind, data).await?;
        let _ = self.events.send(LiveEvent::Durable {
            event: event.clone(),
        });
        Ok(event)
    }
    /// 处理器 spawn 前落库 `hook.started`，让界面在 Hook 运行期间显示状态提示。
    /// 返回的回调供 hooks 模块在每个处理器派发前 await；`call_id` 仅工具类事件有值。
    fn hook_start_recorder<'a>(
        &'a self,
        session: &'a str,
        call_id: Option<String>,
    ) -> crate::hooks::HookStartCallback<'a> {
        Arc::new(move |started| {
            let mut data = json!({"event":started.event, "index":started.index});
            if let Some(message) = started.status_message {
                data["statusMessage"] = json!(message);
            }
            if let Some(call_id) = &call_id {
                data["callId"] = json!(call_id);
            }
            let future = self.append(session, "hook.started", data);
            Box::pin(async move { future.await.map(|_| ()) })
        })
    }
    pub fn run_session(
        self: Arc<Self>,
        session_id: String,
        text: String,
        provider: Arc<dyn ModelProvider>,
    ) -> futures::future::BoxFuture<'static, AppResult<()>> {
        self.run_session_with_attachments(session_id, text, provider, vec![], vec![])
    }
    pub fn run_session_with_attachments(
        self: Arc<Self>,
        session_id: String,
        text: String,
        provider: Arc<dyn ModelProvider>,
        attachments: Vec<String>,
        quotes: Vec<String>,
    ) -> futures::future::BoxFuture<'static, AppResult<()>> {
        Box::pin(async move {
            let message_id = self
                .enqueue_message(&session_id, text, attachments, quotes)
                .await?;
            self.execute_message(session_id, message_id, provider).await
        })
    }
    /// 桌面交互请求可等待用户审核；无人值守入口继续返回待审核错误。
    pub fn run_session_with_attachments_interactive(
        self: Arc<Self>,
        session_id: String,
        text: String,
        provider: Arc<dyn ModelProvider>,
        attachments: Vec<String>,
        quotes: Vec<String>,
    ) -> futures::future::BoxFuture<'static, AppResult<()>> {
        Box::pin(async move {
            let message_id = self
                .enqueue_message(&session_id, text, attachments, quotes)
                .await?;
            self.execute_message_with_budget(session_id, message_id, provider, None, true)
                .await
        })
    }
    /// Continue only the exact interrupted turn selected by the caller.
    pub async fn resume_session(
        self: Arc<Self>,
        session_id: String,
        expected_end_seq: String,
        provider: Arc<dyn ModelProvider>,
    ) -> AppResult<()> {
        let initial = self.store.events(&session_id, 0).await?;
        let initial_start = initial
            .iter()
            .rev()
            .find(|e| e.kind == "turn.start")
            .ok_or_else(|| AppError::new("RESUME_STALE", "回合状态已变化，无法继续"))?;
        if initial_start.data["messageId"]
            .as_str()
            .is_none_or(str::is_empty)
            && initial_start.data["budgetTurnId"]
                .as_str()
                .is_none_or(str::is_empty)
            && let Some(parent) = self.parent_of(&session_id)
        {
            let parent_events = self.store.events(&parent, 0).await?;
            let independent_side = parent_events.iter().any(|event| {
                event.kind == "subagent.created"
                    && event.data["sessionId"] == session_id
                    && event.data["source"] == "side"
            });
            if !independent_side {
                return Err(AppError::new(
                    "TOKEN_USAGE_UNAVAILABLE",
                    "旧子代理的预算归属无法确认，无法继续",
                ));
            }
        }
        let initial_message = initial_start.data["messageId"]
            .as_str()
            .filter(|id| !id.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| format!("legacy-resume:{}", initial_start.id));
        let initial_budget = initial_start.data["budgetTurnId"]
            .as_str()
            .filter(|id| !id.is_empty())
            .unwrap_or(&initial_message)
            .to_owned();
        let mut root_id = session_id.clone();
        if initial_budget != initial_message {
            let parents = self.parents.lock().unwrap().clone();
            let mut visited = HashSet::new();
            while let Some(parent) = parents.get(&root_id) {
                if !visited.insert(root_id.clone()) {
                    return Err(AppError::new("RESUME_STALE", "会话关系无效"));
                }
                root_id = parent.clone();
                if self
                    .store
                    .events(&root_id, 0)
                    .await?
                    .iter()
                    .any(|e| e.kind == "turn.start" && e.data["messageId"] == initial_budget)
                {
                    break;
                }
            }
        }
        let root_queue = self
            .queues
            .lock()
            .unwrap()
            .entry(root_id.clone())
            .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
            .clone();
        let _root_serial = root_queue
            .try_lock_owned()
            .map_err(|_| AppError::new("RESUME_CHILD_ACTIVE", "原任务仍在运行，请等待后再继续"))?;
        let _child_serial = if root_id != session_id {
            let queue = self
                .queues
                .lock()
                .unwrap()
                .entry(session_id.clone())
                .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
                .clone();
            Some(queue.try_lock_owned().map_err(|_| {
                AppError::new("RESUME_CHILD_ACTIVE", "会话仍在运行，请等待后再继续")
            })?)
        } else {
            None
        };
        let session = self.store.session(&session_id).await?;
        if self.is_deleting(&session_id) {
            return Err(AppError::new("BUSY", "会话正在删除"));
        }
        let events = self.store.events(&session_id, 0).await?;
        events
            .iter()
            .rev()
            .find(|e| e.kind == "turn.start" || e.kind == "turn.end")
            .filter(|e| {
                e.kind == "turn.end"
                    && e.seq == expected_end_seq
                    && matches!(
                        e.data["status"].as_str(),
                        Some("cancelled" | "interrupted" | "error")
                    )
            })
            .ok_or_else(|| AppError::new("RESUME_STALE", "回合状态已变化，无法继续"))?;
        let latest_start = events
            .iter()
            .rev()
            .find(|e| e.kind == "turn.start")
            .ok_or_else(|| {
                AppError::new("TOKEN_USAGE_UNAVAILABLE", "无法确定原任务预算，无法继续")
            })?;
        let original_id = latest_start.data["messageId"]
            .as_str()
            .filter(|id| !id.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| format!("legacy-resume:{}", latest_start.id));
        let budget_id = latest_start.data["budgetTurnId"]
            .as_str()
            .unwrap_or(&original_id)
            .to_owned();
        if budget_id != initial_budget || original_id != initial_message {
            return Err(AppError::new("RESUME_STALE", "回合状态已变化，无法继续"));
        }
        let root_events = if root_id == session_id {
            events.clone()
        } else {
            self.store.events(&root_id, 0).await?
        };
        let first_start = root_events
            .iter()
            .position(|e| {
                e.kind == "turn.start"
                    && (e.data["messageId"] == budget_id
                        || (e.data["messageId"].as_str().is_none_or(str::is_empty)
                            && format!("legacy-resume:{}", e.id) == budget_id))
            })
            .ok_or_else(|| {
                AppError::new("TOKEN_USAGE_UNAVAILABLE", "无法确定原任务预算，无法继续")
            })?;
        let mut children: Vec<String> = root_events[first_start..]
            .iter()
            .filter(|e| e.kind == "subagent.created")
            .filter_map(|e| e.data["sessionId"].as_str().map(str::to_owned))
            .collect();
        let mut visited = std::collections::HashSet::new();
        while let Some(child) = children.pop() {
            if !visited.insert(child.clone()) {
                continue;
            }
            let child_events = self.store.events(&child, 0).await?;
            if self.is_active(&child) || self.pending_children.lock().unwrap().contains(&child) {
                return Err(AppError::new(
                    "RESUME_CHILD_ACTIVE",
                    "子代理尚未结束，请等待后再继续",
                ));
            }
            children.extend(
                child_events
                    .iter()
                    .filter(|e| e.kind == "subagent.created")
                    .filter_map(|e| e.data["sessionId"].as_str().map(str::to_owned)),
            );
        }
        // A child may have completed and published usage while it was being checked.
        let events = self.store.events(&session_id, 0).await?;
        let root_events = if root_id == session_id {
            events.clone()
        } else {
            self.store.events(&root_id, 0).await?
        };
        let budget_event = root_events[first_start..]
            .iter()
            .rev()
            .find(|e| e.kind == "token.budget");
        let turn_id = match budget_event {
            Some(event) => event.data["turnId"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    AppError::new("TOKEN_USAGE_UNAVAILABLE", "无法确定原任务预算，无法继续")
                })?
                .to_owned(),
            None => budget_id.clone(),
        };
        if turn_id != budget_id {
            return Err(AppError::new(
                "TOKEN_USAGE_UNAVAILABLE",
                "无法确定原任务预算，无法继续",
            ));
        }
        let used = match budget_event {
            Some(event) => event.data["usedTokens"].as_u64().ok_or_else(|| {
                AppError::new("TOKEN_USAGE_UNAVAILABLE", "无法确定原任务用量，无法继续")
            })?,
            None => 0,
        };
        let accounted: HashSet<&str> = root_events
            .iter()
            .filter(|e| e.kind == "model.request.accounted")
            .filter_map(|e| e.data["requestId"].as_str().filter(|id| !id.is_empty()))
            .collect();
        let pending = root_events
            .iter()
            .filter(|e| e.kind == "model.request.started" && e.data["turnId"] == turn_id)
            .any(|started| {
                !started.data["requestId"]
                    .as_str()
                    .is_some_and(|id| !id.is_empty() && accounted.contains(id))
            });
        let usage_incomplete = pending
            || !root_events
                .iter()
                .any(|e| e.kind == "model.request.started" && e.data["turnId"] == turn_id)
            || budget_event.is_none_or(|event| {
                !matches!(event.data["status"].as_str(), Some("active" | "exhausted"))
                    || event
                        .data
                        .get("usageIncomplete")
                        .is_some_and(|v| v.as_bool() != Some(false))
            });
        let limit = self.token_budget_limit().await?;
        let budget = Arc::new(TurnBudget::restored(
            root_id.clone(),
            turn_id.clone(),
            limit,
            used,
            usage_incomplete,
        ));
        budget.check_available()?;
        let parent = self.parents.lock().unwrap().get(&session_id).cloned();
        let exec = self
            .resolve_exec_root(
                &session.workspace_id,
                &session_id,
                session.execution_mode,
                parent.as_deref(),
            )
            .await?;
        if !self.session_plan_get(&session_id).await? {
            crate::hooks::validate_settings(
                &self.store,
                self.workspaces.data_dir(),
                (!session.workspace_id.is_empty()).then_some(exec.root.as_path()),
            )
            .await?;
            if !session.workspace_id.is_empty() {
                crate::hook_trust::HookTrustService::new(self.store.clone())
                    .require_trust(&exec.root)
                    .await?;
            }
        }
        let _lease = if session.workspace_id.is_empty() {
            None
        } else {
            Some(self.workspaces.acquire(&session.workspace_id)?)
        };
        // Complete orphaned calls conservatively before projecting history to a provider.
        let settled: HashSet<&str> = events
            .iter()
            .filter(|e| e.kind == "tool.result")
            .filter_map(|e| e.data["callId"].as_str())
            .collect();
        let mut missing = HashSet::new();
        for call in events
            .iter()
            .filter(|e| e.kind == "assistant.message")
            .flat_map(|e| e.data["toolCalls"].as_array().into_iter().flatten())
        {
            if let Some(id) = call["id"].as_str()
                && !settled.contains(id)
                && missing.insert(id.to_owned())
            {
                if !events
                    .iter()
                    .any(|e| e.kind == "tool.call" && e.data["id"] == id)
                {
                    self.append(&session_id, "tool.call", call.clone()).await?;
                }
                self.append(&session_id, "tool.result", json!({"callId":id,"name":call["name"],"content":"执行中断；外部操作是否完成未知，未自动重试。","isError":true,"status":"unknown"})).await?;
            }
        }
        let cancel = CancellationToken::new();
        budget.register_session(session_id.clone(), cancel.clone());
        self.active
            .lock()
            .unwrap()
            .insert(session_id.clone(), cancel.clone());
        let run_id = new_id();
        let result = async {
            self.run_session_start_hooks(&session_id, &exec, cancel.clone(), false).await?;
            let state = self.steering_state(&session_id);
            let mut state = state.lock().await;
            state.run_id = Some(run_id.clone());
            self.append(&session_id, "turn.start", json!({"runId":run_id,"messageId":original_id,"budgetTurnId":turn_id,"resumesEndSeq":expected_end_seq})).await?;
            self.append(&session_id, "turn.resume", json!({"content":"请继续此前被中断的任务。先确认当前状态和结果未知的操作，再继续完成任务。"})).await?;
            drop(state);
            self.publish_token_budget(&session_id, &budget, budget.snapshot()).await?;
            self.steps(&session_id, &session.workspace_id, &exec, provider, cancel.clone(), budget.clone(), false).await
        }.await;
        let steering_result = self.fail_pending_steering(&session_id).await;
        self.active.lock().unwrap().remove(&session_id);
        budget.unregister_session(&session_id);
        let result = match (result.and(steering_result), budget.error()) {
            (Err(_), Some(error)) => Err(error),
            (result, _) => result,
        };
        let status = match &result {
            Ok(()) => "completed",
            Err(e) if e.code == "CANCELLED" => "cancelled",
            Err(_) => "error",
        };
        self.append(&session_id, "turn.end", json!({"runId":run_id,"messageId":original_id,"status":status,"error":result.as_ref().err()})).await?;
        let _ = self.events.send(LiveEvent::Status {
            session_id,
            status: status.into(),
        });
        result
    }
    pub(crate) fn run_session_with_budget(
        self: Arc<Self>,
        session_id: String,
        text: String,
        provider: Arc<dyn ModelProvider>,
        token_budget: Arc<TurnBudget>,
    ) -> futures::future::BoxFuture<'static, AppResult<()>> {
        Box::pin(async move {
            let message_id = self
                .enqueue_message(&session_id, text, vec![], vec![])
                .await?;
            self.execute_message_with_budget(
                session_id,
                message_id,
                provider,
                Some(token_budget),
                false,
            )
            .await
        })
    }
    pub async fn token_budget_limit(&self) -> AppResult<u64> {
        let stored = self.store.get(LIMIT_SETTING_KEY).await?;
        match stored {
            None => Ok(DEFAULT_LIMIT_TOKENS),
            Some(value) => {
                let limit = value.as_u64().ok_or_else(|| {
                    AppError::new("TOKEN_BUDGET_LIMIT", "已保存的 Token 预算无效，请重新设置")
                })?;
                validate_limit(limit)
            }
        }
    }
    pub async fn set_token_budget_limit(&self, limit: u64) -> AppResult<()> {
        let limit = validate_limit(limit)?;
        self.store.set(LIMIT_SETTING_KEY, &json!(limit)).await
    }
    /// 工具批次并发调度开关（缺省开启；关闭时整批次回退串行）。
    pub async fn tool_concurrency_enabled(&self) -> AppResult<bool> {
        Ok(self
            .store
            .get(TOOL_CONCURRENCY_KEY)
            .await?
            .and_then(|v| v.as_bool())
            .unwrap_or(true))
    }
    pub async fn set_tool_concurrency(&self, enabled: bool) -> AppResult<()> {
        self.store.set(TOOL_CONCURRENCY_KEY, &json!(enabled)).await
    }
    /// 工具批次并发上限（缺省 8，允许 1–16）。
    pub async fn tool_concurrency_limit(&self) -> AppResult<u32> {
        let stored = self.store.get(TOOL_CONCURRENCY_LIMIT_KEY).await?;
        match stored {
            None => Ok(DEFAULT_TOOL_CONCURRENCY_LIMIT),
            Some(value) => {
                let limit = value.as_u64().ok_or_else(|| {
                    AppError::new(
                        "TOOL_CONCURRENCY_LIMIT",
                        "已保存的工具并发上限无效，请重新设置",
                    )
                })?;
                validate_concurrency_limit(limit)
            }
        }
    }
    pub async fn set_tool_concurrency_limit(&self, limit: u32) -> AppResult<()> {
        let limit = validate_concurrency_limit(u64::from(limit))?;
        self.store
            .set(TOOL_CONCURRENCY_LIMIT_KEY, &json!(limit))
            .await
    }
    /// 工具执行时限（秒，缺省 120；shell 到限自动转后台，其余工具超时取消）。
    pub async fn tool_timeout_secs(&self) -> AppResult<u64> {
        let stored = self.store.get(TOOL_TIMEOUT_SECS_KEY).await?;
        match stored {
            None => Ok(DEFAULT_TOOL_TIMEOUT_SECS),
            Some(value) => {
                let secs = value.as_u64().ok_or_else(|| {
                    AppError::new("TOOL_TIMEOUT_SECS", "已保存的工具执行时限无效，请重新设置")
                })?;
                validate_tool_timeout_secs(secs)
            }
        }
    }
    pub async fn set_tool_timeout_secs(&self, secs: u64) -> AppResult<()> {
        let secs = validate_tool_timeout_secs(secs)?;
        self.store.set(TOOL_TIMEOUT_SECS_KEY, &json!(secs)).await
    }
    /// 工作区自动记忆开关（缺省开启）。
    pub async fn auto_memory_enabled(&self) -> AppResult<bool> {
        Ok(self
            .store
            .get(AUTO_MEMORY_KEY)
            .await?
            .and_then(|v| v.as_bool())
            .unwrap_or(true))
    }
    pub async fn set_auto_memory(&self, enabled: bool) -> AppResult<()> {
        self.store.set(AUTO_MEMORY_KEY, &json!(enabled)).await
    }
    /// 请求前自动压缩开关（缺省开启）。
    pub async fn auto_compaction_enabled(&self) -> AppResult<bool> {
        Ok(self
            .store
            .get(AUTO_COMPACTION_KEY)
            .await?
            .and_then(|v| v.as_bool())
            .unwrap_or(true))
    }
    pub async fn set_auto_compaction(&self, enabled: bool) -> AppResult<()> {
        self.store.set(AUTO_COMPACTION_KEY, &json!(enabled)).await
    }
    async fn publish_token_budget(
        &self,
        session: &str,
        token_budget: &TurnBudget,
        snapshot: BudgetSnapshot,
    ) -> AppResult<()> {
        let status = match snapshot.stopped {
            None => "active",
            Some(BudgetStop::LimitReached) => "exhausted",
        };
        let data = json!({
            "turnId": token_budget.turn_id(),
            "usedTokens": snapshot.used_tokens,
            "limitTokens": snapshot.limit_tokens,
            "status": status,
            "usageIncomplete": snapshot.usage_incomplete,
        });
        self.append(token_budget.root_session_id(), "token.budget", data.clone())
            .await?;
        if session != token_budget.root_session_id() {
            self.append(session, "token.budget", data).await?;
        }
        Ok(())
    }
    async fn record_token_usage(
        &self,
        session: &str,
        token_budget: &TurnBudget,
        usage: &Value,
    ) -> AppResult<BudgetSnapshot> {
        let _updates = token_budget.serialize_updates().await;
        let snapshot = match consumed_tokens(usage) {
            Ok(tokens) => token_budget.add_usage(tokens),
            Err(_) => {
                // 模型未返回可识别用量时只跳过本次累计并标记不完整，回合继续运行。
                token_budget.mark_usage_incomplete()
            }
        };
        if snapshot.stopped.is_some() {
            token_budget.cancel_others(session);
        }
        self.publish_token_budget(session, token_budget, snapshot)
            .await?;
        Ok(snapshot)
    }
    async fn record_unknown_token_usage(
        &self,
        session: &str,
        token_budget: &TurnBudget,
    ) -> AppResult<()> {
        let _updates = token_budget.serialize_updates().await;
        self.publish_token_budget(session, token_budget, token_budget.mark_usage_incomplete())
            .await
    }
    fn steering_state(&self, session: &str) -> Arc<tokio::sync::Mutex<SteeringState>> {
        self.steering
            .lock()
            .unwrap()
            .entry(session.to_owned())
            .or_default()
            .clone()
    }

    /// 将输入绑定到当前运行回合，并持久化受理。
    pub async fn steer_session(
        &self,
        session_id: &str,
        expected_run_id: &str,
        message_id: &str,
        text: String,
        attachments: Vec<String>,
        quotes: Vec<String>,
    ) -> AppResult<()> {
        if message_id.is_empty()
            || message_id.len() > 128
            || (text.trim().is_empty()
                && attachments.is_empty()
                && quotes.iter().all(|q| q.trim().is_empty()))
            || text.len() > 1024 * 1024
            || attachments.len() > 20
            || quotes.len() > 10
        {
            return Err(AppError::new("INVALID_INPUT", "消息为空或超出限制"));
        }
        let quotes: Vec<String> = quotes
            .into_iter()
            .map(|q| q.trim().to_owned())
            .filter(|q| !q.is_empty())
            .collect();
        if self.is_deleting(session_id) {
            return Err(AppError::new("BUSY", "会话正在删除"));
        }
        self.store.session(session_id).await?;
        let mut attached = Vec::new();
        for hash in attachments {
            let metadata = self.artifact_metadata(session_id, &hash).await?;
            self.store.blob(&hash).await?;
            if !attached.iter().any(|a: &ArtifactMetadata| a.hash == hash) {
                attached.push(metadata);
            }
        }
        let queued = json!({"id":message_id,"runId":expected_run_id,"content":text,"attachments":attached,"quotes":quotes});
        let state = self.steering_state(session_id);
        let state = state.lock().await;
        let events = self.store.events(session_id, 0).await?;
        if let Some(previous) = events
            .iter()
            .find(|e| e.kind == "steer.queued" && e.data["id"] == message_id)
        {
            return if previous.data == queued {
                Ok(())
            } else {
                Err(AppError::new("STEER_CONFLICT", "消息标识已用于其他输入"))
            };
        }
        if state.run_id.as_deref() != Some(expected_run_id) {
            return Err(AppError::new(
                "STEER_STALE",
                "回合已结束或已改变，请重新发送",
            ));
        }
        self.append(session_id, "steer.queued", queued).await?;
        Ok(())
    }

    async fn apply_steering(
        &self,
        session: &str,
        exec: &ExecContext,
        cancel: &CancellationToken,
    ) -> AppResult<()> {
        let state = self.steering_state(session);
        let state = state.lock().await;
        let Some(run_id) = state.run_id.clone() else {
            return Ok(());
        };
        let pending = self.store.pending_steering(session, &run_id).await?;
        if pending.is_empty() {
            return Ok(());
        }
        drop(state);
        let mut records = Vec::new();
        let mut applied = Vec::new();
        for input in &pending {
            let text = input["content"].as_str().unwrap_or_default();
            let (denial, contexts) = self
                .run_user_prompt_hooks(session, exec, text, true, cancel.clone())
                .await?;
            if let Some(reason) = denial {
                records.push((
                    "steer.failed".into(),
                    json!({"id":input["id"],"runId":input["runId"],"reason":reason}),
                ));
                continue;
            }
            records.push(("user.message".into(), json!({"steerId":input["id"],"runId":input["runId"],"content":input["content"],"attachments":input["attachments"],"quotes":input["quotes"]})));
            for context in contexts {
                records.push(("hook.context".into(), json!({"content":context})));
            }
            records.push((
                "steer.applied".into(),
                json!({"id":input["id"],"runId":input["runId"]}),
            ));
            applied.push(input.clone());
        }
        let state = self.steering_state(session);
        let state = state.lock().await;
        if cancel.is_cancelled() {
            return Err(cancelled());
        }
        if state.run_id.as_deref() != Some(run_id.as_str()) {
            return Ok(());
        }
        let events = self.store.append_batch(session, records).await?;
        for event in events {
            let _ = self.events.send(LiveEvent::Durable { event });
        }
        drop(state);
        for input in applied {
            self.load_skill_mentions(
                session,
                input["content"].as_str().unwrap_or_default(),
                &exec.root,
            )
            .await?;
        }
        Ok(())
    }

    /// 在最终回复边界原子地决定继续还是关闭接收。
    async fn close_if_no_steering(&self, session: &str) -> AppResult<bool> {
        let state = self.steering_state(session);
        let mut state = state.lock().await;
        if let Some(run_id) = state.run_id.as_deref()
            && !self
                .store
                .pending_steering(session, run_id)
                .await?
                .is_empty()
        {
            return Ok(false);
        }
        state.run_id = None;
        Ok(true)
    }

    async fn fail_pending_steering(&self, session: &str) -> AppResult<()> {
        let state = self.steering_state(session);
        let mut state = state.lock().await;
        let Some(run_id) = state.run_id.take() else {
            return Ok(());
        };
        let pending = self.store.pending_steering(session, &run_id).await?;
        let records = pending.iter().map(|input| ("steer.failed".into(), json!({"id":input["id"],"runId":input["runId"],"reason":"回合结束，插话未处理"}))).collect();
        let events = self.store.append_batch(session, records).await?;
        for event in events {
            let _ = self.events.send(LiveEvent::Durable { event });
        }
        Ok(())
    }

    /// 校验输入并落 `inbox.queued`，立即返回消息标识；回合执行经 [`Self::execute_message`]。
    pub async fn enqueue_message(
        self: &Arc<Self>,
        session_id: &str,
        text: String,
        attachments: Vec<String>,
        quotes: Vec<String>,
    ) -> AppResult<String> {
        if self.is_deleting(session_id) {
            return Err(AppError::new("BUSY", "会话正在删除"));
        }
        if (text.trim().is_empty()
            && attachments.is_empty()
            && quotes.iter().all(|q| q.trim().is_empty()))
            || text.len() > 1024 * 1024
            || attachments.len() > 20
            || quotes.len() > 10
        {
            return Err(AppError::new("INVALID_INPUT", "消息不能为空或超过1MiB"));
        }
        let quotes: Vec<String> = quotes
            .into_iter()
            .map(|q| q.trim().to_owned())
            .filter(|q| !q.is_empty())
            .collect();
        self.store.session(session_id).await?;
        let mut attached = Vec::new();
        for hash in attachments {
            let metadata = self.artifact_metadata(session_id, &hash).await?;
            self.store.blob(&hash).await?;
            if !attached.iter().any(|a: &ArtifactMetadata| a.hash == hash) {
                attached.push(metadata);
            }
        }
        let message_id = new_id();
        let mut queued = json!({"id":message_id,"content":text,"attachments":attached});
        // 引用仅在有内容时落字段，避免空数组膨胀历史事件。
        if !quotes.is_empty() {
            queued["quotes"] = json!(quotes);
        }
        self.append(session_id, "inbox.queued", queued).await?;
        Ok(message_id)
    }
    /// 标记排队中的消息取消；`execute_message` 获得队列锁后结算为 `inbox.cancelled`。
    pub fn cancel_message(&self, session: &str, message_id: &str) {
        self.cancelled_messages
            .lock()
            .unwrap()
            .insert((session.to_owned(), message_id.to_owned()));
    }
    /// 执行已入队的消息；回合事件携带 `messageId`，排队时取消的消息不产生回合事件、不调用模型。
    pub async fn execute_message(
        self: Arc<Self>,
        session_id: String,
        message_id: String,
        provider: Arc<dyn ModelProvider>,
    ) -> AppResult<()> {
        self.execute_message_with_budget(session_id, message_id, provider, None, false)
            .await
    }
    async fn execute_message_with_budget(
        self: Arc<Self>,
        session_id: String,
        message_id: String,
        provider: Arc<dyn ModelProvider>,
        inherited_budget: Option<Arc<TurnBudget>>,
        interactive_hook_review: bool,
    ) -> AppResult<()> {
        let session = self.store.session(&session_id).await?;
        let queued = self
            .store
            .events(&session_id, 0)
            .await?
            .into_iter()
            .find(|e| {
                e.kind == "inbox.queued" && e.data["id"].as_str() == Some(message_id.as_str())
            })
            .ok_or_else(|| AppError::new("INVALID_MESSAGE", "消息不存在或已结算"))?;
        let queue = self
            .queues
            .lock()
            .unwrap()
            .entry(session_id.clone())
            .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
            .clone();
        let _serial = queue.lock().await;
        if self.is_deleting(&session_id) {
            self.append(&session_id, "inbox.cancelled", json!({"id":message_id}))
                .await?;
            return Err(AppError::new("BUSY", "会话正在删除"));
        }
        self.store.session(&session_id).await?;
        if self
            .cancelled_messages
            .lock()
            .unwrap()
            .remove(&(session_id.clone(), message_id.clone()))
        {
            self.append(&session_id, "inbox.cancelled", json!({"id":message_id}))
                .await?;
            return Err(AppError::new("CANCELLED", "消息已在排队时取消"));
        }
        // worktree 执行模式：会话首个 turn 前懒建宿主代建的会话 worktree
        // （写主仓 .git 由宿主完成，不经 agent 沙箱）；失败则本回合报错终止。
        // 子代理沿父会话登记复用父 worktree，避免回合内写记录与共享租约冲突。
        let parent_session = self.parents.lock().unwrap().get(&session_id).cloned();
        let exec = self
            .resolve_exec_root(
                &session.workspace_id,
                &session_id,
                session.execution_mode,
                parent_session.as_deref(),
            )
            .await?;
        // 租约持有至回合结束（序列化同一工作区的并发运行与同步）；无项目会话没有
        // 工作区级同步语义，跳过租约（会话队列已串行化同一会话的回合）。
        let _lease = if session.workspace_id.is_empty() {
            None
        } else {
            Some(self.workspaces.acquire(&session.workspace_id)?)
        };
        let token_budget = match inherited_budget {
            Some(budget) => budget,
            None => Arc::new(TurnBudget::new(
                session_id.clone(),
                message_id.clone(),
                self.token_budget_limit().await?,
            )),
        };
        let cancel = CancellationToken::new();
        token_budget.register_session(session_id.clone(), cancel.clone());
        self.active
            .lock()
            .unwrap()
            .insert(session_id.clone(), cancel.clone());
        let run_id = new_id();
        let result = async {
            let state = self.steering_state(&session_id);
            let mut state = state.lock().await;
            state.run_id = Some(run_id.clone());
            self.append(
                &session_id,
                "turn.start",
                json!({"runId":run_id,"messageId":message_id,"budgetTurnId":token_budget.turn_id()}),
            )
            .await?;
            self.append(&session_id, "inbox.claimed", json!({"id":message_id}))
                .await?;
            drop(state);
            if !self.session_plan_get(&session_id).await? {
                crate::hooks::validate_settings(&self.store, self.workspaces.data_dir(), (!session.workspace_id.is_empty()).then_some(exec.root.as_path())).await?;
                if !session.workspace_id.is_empty() {
                    self.wait_project_hook_trust(&session_id, &exec.root, &cancel, interactive_hook_review).await?;
                }
            }
            self.run_session_start_hooks(&session_id, &exec, cancel.clone(), true).await?;
            let text = queued.data["content"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            let (denial, contexts) = self.run_user_prompt_hooks(&session_id, &exec, &text, false, cancel.clone()).await?;
            if let Some(reason) = denial {
                return Err(AppError::new("HOOK_DENIED", reason));
            }
            let attached: Vec<ArtifactMetadata> =
                serde_json::from_value(queued.data["attachments"].clone()).map_err(internal)?;
            let mut message = json!({"content":text,"attachments":attached});
            if let Some(quotes) = queued.data.get("quotes") {
                message["quotes"] = quotes.clone();
            }
            if cancel.is_cancelled() { return Err(cancelled()); }
            let mut records = vec![("user.message".into(), message)];
            records.extend(contexts.into_iter().map(|context| ("hook.context".into(), json!({"content":context}))));
            for event in self.store.append_batch(&session_id, records).await? {
                let _ = self.events.send(LiveEvent::Durable { event });
            }
            {
                let _updates = token_budget.serialize_updates().await;
                self.publish_token_budget(&session_id, &token_budget, token_budget.snapshot())
                    .await?;
            }
            self.load_skill_mentions(&session_id, &text, &exec.root)
                .await?;
            self.steps(
                &session_id,
                &session.workspace_id,
                &exec,
                provider,
                cancel.clone(),
                token_budget.clone(),
                interactive_hook_review,
            )
            .await
        }
        .await;
        let steering_result = self.fail_pending_steering(&session_id).await;
        self.active.lock().unwrap().remove(&session_id);
        token_budget.unregister_session(&session_id);
        let result = match (result.and(steering_result), token_budget.error()) {
            (Err(_), Some(budget_error)) => Err(budget_error),
            (result, _) => result,
        };
        let status = match &result {
            Ok(()) => "completed",
            Err(e) if e.code == "CANCELLED" => "cancelled",
            Err(_) => "error",
        };
        let ending = self
            .append(
                &session_id,
                "turn.end",
                json!({"runId":run_id,"messageId":message_id,"status":status,"error":result.as_ref().err()}),
            )
            .await;
        let _ = self.events.send(LiveEvent::Status {
            session_id: session_id.clone(),
            status: status.into(),
        });
        ending?;
        result
    }
    async fn run_session_start_hooks(
        &self,
        session: &str,
        exec: &ExecContext,
        cancel: CancellationToken,
        current_turn_started: bool,
    ) -> AppResult<()> {
        if self.hook_started_sessions.lock().unwrap().contains(session)
            || self.session_plan_get(session).await?
        {
            return Ok(());
        }
        let workspace = self.store.session(session).await?.workspace_id;
        self.plugins.set_workspace_policy(
            &workspace,
            vec![
                "tools".into(),
                "hooks".into(),
                "hooks.command".into(),
                "log".into(),
                "workspace.read".into(),
                "workspace.write".into(),
                "http".into(),
                "kv".into(),
            ],
        );
        let history = self.store.events(session, 0).await?;
        let source = if history
            .iter()
            .filter(|event| event.kind == "turn.start")
            .count()
            > usize::from(current_turn_started)
        {
            "resume"
        } else {
            "startup"
        };
        let started = std::sync::atomic::AtomicBool::new(false);
        let on_start = self.hook_start_recorder(session, None);
        let result = crate::hooks::run_event_with_progress(
            &self.store,
            &self.plugins,
            self.workspaces.data_dir(),
            &exec.root,
            &exec.capability_id,
            exec.mode != ExecutionMode::Direct,
            session,
            "SessionStart",
            json!({"source":source}),
            cancel,
            Some(&started),
            Some(on_start),
        )
        .await;
        if let Err(error) = &result
            && started.load(std::sync::atomic::Ordering::Acquire)
        {
            self.hook_started_sessions
                .lock()
                .unwrap()
                .insert(session.to_owned());
            self.append(
                session,
                "hook.completed",
                json!({"event":"SessionStart", "status":"error", "error":error, "partial":true}),
            )
            .await?;
        }
        let runs = result?;
        for run in runs {
            self.append(
                session,
                "hook.completed",
                json!({"event":"SessionStart", "index":run.index, "status":run.status, "error":run.diagnostic}),
            )
            .await?;
            if let Some(context) = run.context {
                self.append(session, "hook.context", json!({"content":context}))
                    .await?;
            }
        }
        self.hook_started_sessions
            .lock()
            .unwrap()
            .insert(session.to_owned());
        Ok(())
    }
    async fn run_user_prompt_hooks(
        &self,
        session: &str,
        exec: &ExecContext,
        text: &str,
        steering: bool,
        cancel: CancellationToken,
    ) -> AppResult<(Option<String>, Vec<String>)> {
        if self.session_plan_get(session).await? {
            return Ok((None, Vec::new()));
        }
        let on_start = self.hook_start_recorder(session, None);
        let runs = crate::hooks::run_event(
            &self.store,
            &self.plugins,
            self.workspaces.data_dir(),
            &exec.root,
            &exec.capability_id,
            exec.mode != ExecutionMode::Direct,
            session,
            "UserPromptSubmit",
            json!({"prompt":text, "is_steering":steering}),
            cancel,
            Some(on_start),
        )
        .await?;
        let mut denial = None;
        let mut contexts = Vec::new();
        for run in runs {
            self.append(
                session,
                "hook.completed",
                json!({"event":"UserPromptSubmit", "index":run.index, "status":run.status, "error":run.diagnostic}),
            )
            .await?;
            if run.blocked && denial.is_none() {
                denial = Some(
                    run.diagnostic
                        .unwrap_or_else(|| "用户消息被 Hook 拒绝".into()),
                );
            }
            if let Some(context) = run.context {
                contexts.push(context);
            }
        }
        Ok((denial, contexts))
    }
    async fn run_notification_hook(
        &self,
        session: &str,
        exec: &ExecContext,
        notification_type: &str,
        message: &str,
        cancel: CancellationToken,
    ) {
        if self.session_plan_get(session).await.unwrap_or(true) {
            return;
        }
        let on_start = self.hook_start_recorder(session, None);
        match crate::hooks::run_event(
            &self.store,
            &self.plugins,
            self.workspaces.data_dir(),
            &exec.root,
            &exec.capability_id,
            exec.mode != ExecutionMode::Direct,
            session,
            "Notification",
            json!({"notification_type":notification_type,"message":message}),
            cancel,
            Some(on_start),
        )
        .await
        {
            Ok(runs) => {
                for run in runs {
                    let _ = self.append(session, "hook.completed", json!({"event":"Notification","index":run.index,"status":run.status,"error":run.diagnostic})).await;
                }
            }
            Err(error) => {
                let _ = self
                    .append(
                        session,
                        "hook.completed",
                        json!({"event":"Notification","status":"error","error":error}),
                    )
                    .await;
            }
        }
    }
    /// 解析用户消息中的 `$name` 提及：命中启用技能时 append `skill.loaded` 注入正文。
    /// 单个技能加载失败仅告警跳过，不阻塞回合。
    async fn load_skill_mentions(&self, session: &str, text: &str, root: &Path) -> AppResult<()> {
        let plugin_roots =
            crate::file_plugins::active::active_skill_roots(self.workspaces.data_dir(), Some(root))
                .unwrap_or_default();
        let skills = self.skills.list_with(root, &plugin_roots).await?;
        let known: std::collections::BTreeSet<String> = skills
            .iter()
            .filter(|s| s.enabled && s.broken_reason.is_none())
            .map(|s| s.name.clone())
            .collect();
        for name in crate::skills::extract_mentions(text, &known) {
            match self.skills.resolve_with(root, &plugin_roots, &name).await {
                Ok(Some(resolved)) => {
                    self.append(
                        session,
                        "skill.loaded",
                        json!({
                            "name":resolved.info.name,
                            "path":resolved.info.path,
                            "content":resolved.content
                        }),
                    )
                    .await?;
                }
                Ok(None) => {}
                Err(e) => tracing::warn!(session, name, error = %e, "技能加载失败，跳过"),
            }
        }
        Ok(())
    }
    #[allow(clippy::too_many_arguments)] // 运行时上下文和交互式审核策略共同决定执行行为。
    async fn steps(
        self: &Arc<Self>,
        session: &str,
        workspace: &str,
        exec: &ExecContext,
        provider: Arc<dyn ModelProvider>,
        cancel: CancellationToken,
        token_budget: Arc<TurnBudget>,
        interactive_hook_review: bool,
    ) -> AppResult<()> {
        let root = exec.root.as_path();
        self.plugins.set_workspace_policy(
            workspace,
            vec![
                "tools".into(),
                "hooks".into(),
                "hooks.command".into(),
                "log".into(),
                "workspace.read".into(),
                "workspace.write".into(),
                "http".into(),
                "kv".into(),
            ],
        );
        let plugin_roots =
            crate::file_plugins::active::active_skill_roots(self.workspaces.data_dir(), Some(root))
                .unwrap_or_default();
        let skills_catalog = self.skills.catalog_with(root, &plugin_roots).await?;
        // 全局指令：数据目录下的 AGENTS.md（默认 ~/.RustHarness/AGENTS.md），缺失或空白静默跳过，
        // 32000 字符截断与项目级一致；每回合重算，修改后下一回合生效。读取用普通文件读取而非
        // 副本工作区的受控 read_file：全局文件是用户自有配置，允许符号链接（受控读取会拒绝
        // reparse point），文件工具与项目级指令仍走沙箱读取。
        let data_dir = self.workspaces.data_dir().to_path_buf();
        let global_agents = tokio::fs::read_to_string(data_dir.join("AGENTS.md"))
            .await
            .ok()
            .filter(|text| !text.trim().is_empty())
            .map(|text| {
                format!(
                    "\n\n{}:\n{}",
                    data_dir.join("AGENTS.md").display(),
                    text.chars().take(32000).collect::<String>()
                )
            })
            .unwrap_or_default();
        // 工作区记忆：默认开启（KV app.auto_memory）；主对话会话注入 MEMORY.md 索引，
        // 子代理（agent_spawn 派生，见 parents 登记）不注入。
        // 每回合重算，写入后下一回合生效；缺失或空白静默跳过，32000 字符截断与项目级指令一致。
        let memory_section = if !workspace.is_empty()
            && self.auto_memory_enabled().await.unwrap_or(true)
            && !self.parents.lock().unwrap().contains_key(session)
        {
            let manager = self.workspaces.clone();
            let wid = workspace.to_owned();
            let memory_file = tokio::task::spawn_blocking(move || manager.memory_file(&wid))
                .await
                .map_err(internal)??;
            tokio::fs::read_to_string(&memory_file)
                .await
                .ok()
                .filter(|text| !text.trim().is_empty())
                .map(|text| {
                    format!(
                        "\n\n## 工作区记忆（自动记忆）\n以下是你在本项目跨会话维护的记忆索引（{}）。维护约定：只记录无法从代码推导的用户偏好、更正反馈与项目背景，跳过可从代码库推导的内容；可用 memory_write 工具全量更新索引，条目保持一行一条。\n\n{}",
                        memory_file.display(),
                        text.chars().take(32000).collect::<String>()
                    )
                })
                .unwrap_or_default()
        } else {
            String::new()
        };
        let context = workspace_context(
            workspace,
            root,
            exec,
            &skills_catalog,
            &global_agents,
            &memory_section,
        )?;

        self.append(session, "context.snapshot", json!({"content":context}))
            .await?;
        // read-before-edit 状态：并发段成员共享（read 登记为良性竞争），写类工具只在串行屏障执行。
        let reads = Arc::new(Mutex::new(HashMap::new()));
        let mut step = 0usize;
        // 请求前自动压缩每回合最多尝试一次：失败不无限重试，避免反复请求溢出。
        let mut auto_compaction_tried = false;
        let mut mcp_initialized = false;
        let mut stop_hook_continuations = 0u8;
        loop {
            if cancel.is_cancelled() {
                return Err(token_budget.error().unwrap_or_else(cancelled));
            }
            if !workspace.is_empty() && !self.session_plan_get(session).await? {
                self.wait_project_hook_trust(session, root, &cancel, interactive_hook_review)
                    .await?;
            }
            token_budget.check_available()?;
            self.apply_steering(session, exec, &cancel).await?;
            let mut tools = builtin_tools();
            let plan_mode = self.session_plan_get(session).await?;
            if !plan_mode && !mcp_initialized {
                self.ensure_session_mcp(session, workspace, &cancel).await?;
                mcp_initialized = true;
            }
            if plan_mode {
                // 计划模式仅额外暴露受信只读编排工具（agent_wait 收集调研子代理报告），
                // 按注册名过滤，不触碰未受信工具；其余插件/MCP/自定义扩展一律不加载、钩子不执行。
                tools.extend(
                    self.custom
                        .lock()
                        .unwrap()
                        .iter()
                        .filter(|(name, _)| name.as_str() == "agent_wait")
                        .map(|(_, t)| t.definition()),
                );
            } else {
                tools.extend(self.plugins.tool_definitions(workspace)?);
                tools.extend(self.custom.lock().unwrap().values().map(|t| t.definition()));
                tools.extend(self.session_mcp_tools(session).await?);
            }
            let context_hooks = if plan_mode {
                Vec::new()
            } else {
                self.plugins
                    .run_hook(
                        workspace,
                        root,
                        "before_request",
                        json!({"sessionId":session,"step":step}),
                        cancel.clone(),
                    )
                    .await?
            };
            for context in context_hooks {
                self.append(
                    session,
                    "plugin.context",
                    json!({"content":context["context"]}),
                )
                .await?;
            }
            let history_started = std::time::Instant::now();
            let mut history = self.store.events(session, 0).await?;
            benchmark_timing(session, "history_read", history_started);
            let projection_started = std::time::Instant::now();
            let (mut messages, image_sources) = project_turn(&history);
            benchmark_timing(session, "projection", projection_started);
            if plan_mode {
                messages[0].content.push_str(PLAN_MODE_HINT);
            }
            let request_id = new_id();
            if provider.supports_vision() {
                self.hydrate_or_report(session, &request_id, &mut messages, &image_sources)
                    .await?;
            }
            // —— 请求前自动压缩：输入接近窗口阈值时，先压缩投影再继续原请求 ——
            if !auto_compaction_tried
                && self.auto_compaction_enabled().await?
                && let Some(window) = provider.context_window()
                && let Some(input) = last_input_tokens(&history)?
            {
                auto_compaction_tried = true;
                let threshold = (f64::from(window) * AUTO_COMPACTION_THRESHOLD_RATIO) as u64;
                if input >= threshold {
                    let compaction_started = std::time::Instant::now();
                    let compaction_id = new_id();
                    self.append(
                        token_budget.root_session_id(),
                        "model.request.started",
                        json!({"requestId":compaction_id,"turnId":token_budget.turn_id()}),
                    )
                    .await?;
                    let compaction = self
                        .compact_projection(
                            session,
                            provider.clone(),
                            cancel.clone(),
                            CompactionTrigger::Auto,
                        )
                        .await;
                    benchmark_timing(session, "compaction", compaction_started);
                    match compaction {
                        Ok(answer) => {
                            // 压缩请求的 usage 计入回合共享预算（不得通过压缩绕过预算）。
                            self.record_token_usage(session, &token_budget, &answer.usage)
                                .await?;
                            self.append(
                                token_budget.root_session_id(),
                                "model.request.accounted",
                                json!({"requestId":compaction_id}),
                            )
                            .await?;
                            token_budget.check_available()?;
                            // 基于摘要重建投影后继续原请求。
                            let started = std::time::Instant::now();
                            history = self.store.events(session, 0).await?;
                            benchmark_timing(session, "history_read", started);
                            let started = std::time::Instant::now();
                            let projected = project_turn(&history);
                            messages = projected.0;
                            benchmark_timing(session, "projection", started);
                            if plan_mode {
                                messages[0].content.push_str(PLAN_MODE_HINT);
                            }
                            if provider.supports_vision() {
                                self.hydrate_or_report(
                                    session,
                                    &request_id,
                                    &mut messages,
                                    &projected.1,
                                )
                                .await?;
                            }
                        }
                        Err(error) => {
                            self.record_unknown_token_usage(session, &token_budget)
                                .await?;
                            if input >= u64::from(window) {
                                // 压缩失败且继续请求必然溢出：给出明确可诊断结果。
                                self.append(
                                    session,
                                    "assistant.attempt",
                                    json!({"requestId":request_id,"error":error}),
                                )
                                .await?;
                                return Err(AppError::new(
                                    "CONTEXT_WINDOW_EXCEEDED",
                                    format!("上下文已达模型窗口上限且自动压缩失败：{error}"),
                                ));
                            }
                            // 仍有余量：不替换有效投影，本回合不再重试。
                            self.append(
                                session,
                                "assistant.attempt",
                                json!({"requestId":request_id,"error":format!("自动压缩失败：{error}")}),
                            )
                            .await?;
                        }
                    }
                }
            }
            // Tool discovery, hooks and history reads can await while a
            // sibling consumes the shared budget. Recheck at the provider-call boundary.
            token_budget.check_available()?;
            let sender = self.events.clone();
            let sid = session.to_owned();
            let rid = request_id.clone();
            let model_started = std::time::Instant::now();
            let first_delta = std::sync::atomic::AtomicBool::new(false);
            let index = Arc::new(std::sync::atomic::AtomicU32::new(0));
            let partial = Arc::new(Mutex::new((String::new(), String::new())));
            let partial_sink = partial.clone();
            let sink = Arc::new(move |d: StreamDelta| {
                if !first_delta.swap(true, std::sync::atomic::Ordering::Relaxed) {
                    benchmark_timing(&sid, "model_first_delta", model_started);
                }
                let mut p = partial_sink.lock().unwrap();
                if d.reasoning {
                    p.1.push_str(&d.text);
                } else {
                    p.0.push_str(&d.text);
                }
                drop(p);
                let _ = sender.send(LiveEvent::Delta {
                    session_id: sid.clone(),
                    request_id: rid.clone(),
                    index: index.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
                    text: d.text,
                    reasoning: d.reasoning,
                });
            });
            let partial_usage = Arc::new(Mutex::new(None::<Value>));
            let partial_usage_for_sink = partial_usage.clone();
            let partial_usage_sink = Arc::new(move |usage| {
                *partial_usage_for_sink.lock().unwrap() = Some(usage);
            });
            let mut request_timing = RequestTiming::start(session, "main_turn");
            let sink = request_timing.wrap_sink(sink);
            self.append(
                token_budget.root_session_id(),
                "model.request.started",
                json!({"requestId":request_id,"turnId":token_budget.turn_id()}),
            )
            .await?;
            let model_result = request_timing
                .scope(provider.complete_with_partial_usage(
                    messages,
                    tools.clone(),
                    cancel.clone(),
                    sink,
                    partial_usage_sink,
                ))
                .await;
            benchmark_timing(session, "model_request", model_started);
            if request_timing.is_enabled() {
                request_timing.finish(&model_result, partial_usage.lock().unwrap().as_ref());
            }
            let answer = match model_result {
                Ok(answer) => answer,
                Err(e) => {
                    let partial_usage =
                        partial_usage.lock().unwrap().take().filter(|usage| {
                            e.code != "CANCELLED" || consumed_tokens(usage).is_ok()
                        });
                    let error = if let Some(usage) = partial_usage {
                        match self
                            .record_token_usage(session, &token_budget, &usage)
                            .await
                        {
                            Ok(_) => {
                                self.append(
                                    token_budget.root_session_id(),
                                    "model.request.accounted",
                                    json!({"requestId":request_id}),
                                )
                                .await?;
                                e
                            }
                            Err(error) => error,
                        }
                    } else {
                        self.record_unknown_token_usage(session, &token_budget)
                            .await?;
                        e
                    };
                    let p = partial.lock().unwrap().clone();
                    self.append(
                        session,
                        "assistant.attempt",
                        json!({"requestId":request_id,"content":p.0,"reasoning":p.1,"error":error}),
                    )
                    .await?;
                    return Err(token_budget.error().unwrap_or(error));
                }
            };
            let budget_snapshot = match self
                .record_token_usage(session, &token_budget, &answer.usage)
                .await
            {
                Ok(snapshot) => snapshot,
                Err(error) => {
                    self.append(
                        session,
                        "assistant.attempt",
                        json!({"requestId":request_id,"content":answer.content,"reasoning":answer.reasoning,"error":error}),
                    )
                    .await?;
                    return Err(error);
                }
            };
            self.append(
                token_budget.root_session_id(),
                "model.request.accounted",
                json!({"requestId":request_id}),
            )
            .await?;
            let mut ids: BTreeSet<String> = history
                .iter()
                .filter(|e| e.kind == "tool.call")
                .filter_map(|e| e.data["id"].as_str().map(str::to_owned))
                .collect();
            if answer
                .calls
                .iter()
                .any(|c| c.id.is_empty() || c.name.is_empty() || !ids.insert(c.id.clone()))
            {
                let error = AppError::new("MODEL_TOOL", "工具批次包含空或重复的调用标识");
                self.append(
                    session,
                    "assistant.attempt",
                    json!({"content":answer.content,"reasoning":answer.reasoning,"error":error}),
                )
                .await?;
                return Err(error);
            }
            let mut records = vec![(
                "assistant.message".into(),
                json!({"content":answer.content,"reasoning":answer.reasoning,"toolCalls":answer.calls,"usage":answer.usage,"replay":answer.replay}),
            )];
            for call in &answer.calls {
                records.push((
                    "tool.call".into(),
                    serde_json::to_value(call).map_err(internal)?,
                ));
            }
            for event in self.store.append_batch(session, records).await? {
                let _ = self.events.send(LiveEvent::Durable { event });
            }
            if answer.calls.is_empty() {
                if budget_snapshot.stopped.is_some() {
                    return Ok(());
                }
                let has_pending = {
                    let state = self.steering_state(session);
                    let state = state.lock().await;
                    match state.run_id.as_deref() {
                        Some(run_id) => !self
                            .store
                            .pending_steering(session, run_id)
                            .await?
                            .is_empty(),
                        None => false,
                    }
                };
                if has_pending {
                    continue;
                }
                if stop_hook_continuations < 3 && !self.session_plan_get(session).await? {
                    let on_start = self.hook_start_recorder(session, None);
                    let runs = crate::hooks::run_event(&self.store, &self.plugins, self.workspaces.data_dir(), root, &exec.capability_id, exec.mode != ExecutionMode::Direct, session, "Stop", json!({"stop_hook_active":stop_hook_continuations > 0, "last_assistant_message":answer.content}), cancel.clone(), Some(on_start)).await?;
                    let mut feedback = Vec::new();
                    for run in runs {
                        self.append(
                            session,
                            "hook.completed",
                            json!({"event":"Stop", "index":run.index, "status":run.status, "error":run.diagnostic}),
                        )
                        .await?;
                        if run.blocked {
                            feedback.push(
                                run.context
                                    .or(run.diagnostic)
                                    .unwrap_or_else(|| "Hook 要求继续完成任务".into()),
                            );
                        }
                    }
                    if !feedback.is_empty() {
                        self.append(
                            session,
                            "hook.context",
                            json!({"content":feedback.join("\n")}),
                        )
                        .await?;
                        stop_hook_continuations += 1;
                        continue;
                    }
                }
                if self.close_if_no_steering(session).await? {
                    return Ok(());
                }
                continue;
            }
            if budget_snapshot.stopped.is_some() {
                let error = token_budget.error().unwrap_or_else(|| {
                    AppError::new("TOKEN_BUDGET_EXCEEDED", "本轮 Token 预算已耗尽")
                });
                for call in answer.calls {
                    self.append(
                        session,
                        "tool.result",
                        json!({
                            "callId": call.id,
                            "name": call.name,
                            "content": format!("{error}；工具未执行。"),
                            "isError": true,
                            "status": "denied",
                            "artifact": null,
                        }),
                    )
                    .await?;
                }
                return Err(error);
            }
            // 工具批次执行：白名单成员的连续段并发执行（上限受控），其余保持串行。
            // 段内 prepare（校验/钩子）保持串行语义；结果按声明顺序结算，保证事件回放一致。
            let batch_started = std::time::Instant::now();
            let concurrency = self.tool_concurrency_enabled().await?;
            let concurrency_limit = self.tool_concurrency_limit().await? as usize;
            let ctx = CallCtx {
                session,
                workspace,
                exec,
                reads: &reads,
                provider: &provider,
                token_budget: &token_budget,
                cancel: &cancel,
            };
            let batch_calls = answer.calls.clone();
            let mut pending_hook_contexts = Vec::new();
            let mut queue: VecDeque<ToolCall> = answer.calls.into_iter().collect();
            while let Some(first) = queue.pop_front() {
                let first_groupable = concurrency
                    && self.batch_concurrency_ok(&first.name)
                    && self.batch_approval_free(&first.name);
                if first_groupable {
                    // 收集连续白名单段；非白名单成员即屏障，不跨越重排。
                    let mut segment = vec![first];
                    while let Some(next) = queue.front() {
                        if self.batch_concurrency_ok(&next.name)
                            && self.batch_approval_free(&next.name)
                        {
                            segment.push(queue.pop_front().expect("front 已确认非空"));
                        } else {
                            break;
                        }
                    }
                    // 段内逐个串行 prepare（钩子可变状态安全），全部完成后统一执行与结算。
                    let mut prepared = Vec::with_capacity(segment.len());
                    let mut broken = false;
                    for call in segment {
                        let prepared_call = self
                            .prepare_call(call, &tools, session, workspace, exec, &cancel)
                            .await?;
                        if prepared_call.failure.is_none()
                            && (prepared_call.needs_approval
                                || !self.batch_concurrency_ok(&prepared_call.call.name))
                        {
                            // 钩子改写或改写后需审批：整段退回串行（复用已完成的 prepare，不重复钩子）。
                            broken = true;
                        }
                        prepared.push(prepared_call);
                    }
                    if broken || prepared.len() < 2 {
                        for prepared_call in prepared {
                            let (call, result, executed) =
                                self.execute_prepared(prepared_call, &ctx).await;
                            pending_hook_contexts.extend(
                                self.settle_call(
                                    &call, result, executed, session, workspace, exec, &cancel,
                                )
                                .await?,
                            );
                        }
                    } else {
                        // 并发执行：Semaphore 限流；全部完成后按声明顺序结算。
                        let semaphore = Arc::new(tokio::sync::Semaphore::new(concurrency_limit));
                        let mut handles = Vec::with_capacity(prepared.len());
                        for (index, prepared_call) in prepared.iter().enumerate() {
                            if prepared_call.failure.is_some() {
                                continue; // 准备期已失败的成员不执行，结算时直接落错误结果。
                            }
                            let runtime = self.clone();
                            let semaphore = semaphore.clone();
                            let input = ToolExecution {
                                session: ctx.session.to_owned(),
                                workspace: ctx.workspace.to_owned(),
                                exec: Arc::new(ctx.exec.clone()),
                                call: prepared_call.call.clone(),
                                reads: ctx.reads.clone(),
                                provider: ctx.provider.clone(),
                                token_budget: ctx.token_budget.clone(),
                                cancel: ctx.cancel.clone(),
                            };
                            handles.push((
                                index,
                                tokio::spawn(async move {
                                    let _permit =
                                        semaphore.acquire().await.expect("并发上限信号量不会关闭");
                                    run_tool_guarded(runtime, input).await
                                }),
                            ));
                        }
                        let mut outcomes: HashMap<usize, AppResult<ToolResult>> = HashMap::new();
                        for (index, handle) in handles {
                            outcomes.insert(index, handle.await.map_err(internal)?);
                        }
                        for (index, prepared_call) in prepared.into_iter().enumerate() {
                            let (result, executed) = match outcomes.remove(&index) {
                                Some(result) => (result, true),
                                None => (
                                    Err(prepared_call
                                        .failure
                                        .clone()
                                        .expect("未执行成员必有准备期失败")),
                                    false,
                                ),
                            };
                            pending_hook_contexts.extend(
                                self.settle_call(
                                    &prepared_call.call,
                                    result,
                                    executed,
                                    session,
                                    workspace,
                                    exec,
                                    &cancel,
                                )
                                .await?,
                            );
                        }
                    }
                } else {
                    // 串行完整路径：prepare → execute（含审批发起）→ settle，与既有行为一致。
                    let prepared_call = self
                        .prepare_call(first, &tools, session, workspace, exec, &cancel)
                        .await?;
                    let (call, result, executed) = self.execute_prepared(prepared_call, &ctx).await;
                    pending_hook_contexts.extend(
                        self.settle_call(
                            &call, result, executed, session, workspace, exec, &cancel,
                        )
                        .await?,
                    );
                }
            }
            if !workspace.is_empty() && !self.session_plan_get(session).await? {
                self.wait_project_hook_trust(session, root, &cancel, interactive_hook_review)
                    .await?;
            }
            let batch_events = self.store.events(session, 0).await?;
            for call in &batch_calls {
                for event in batch_events.iter().filter(|event| {
                    event.kind == "hook.pre_context" && event.data["callId"] == call.id
                }) {
                    self.append(
                        session,
                        "hook.context",
                        json!({"content":event.data["content"]}),
                    )
                    .await?;
                }
            }
            for context in pending_hook_contexts {
                self.append(session, "hook.context", json!({"content":context}))
                    .await?;
            }
            if !cancel.is_cancelled() && !self.session_plan_get(session).await? {
                let events = &batch_events;
                let mut calls = Vec::with_capacity(batch_calls.len());
                for call in &batch_calls {
                    let result = events
                        .iter()
                        .rev()
                        .find(|event| {
                            event.kind == "tool.result" && event.data["callId"] == call.id
                        })
                        .ok_or_else(|| AppError::new("HOOK_BATCH", "工具批次缺少结算结果"))?;
                    let effective = events
                        .iter()
                        .rev()
                        .find(|event| {
                            event.kind == "tool.rewrite" && event.data["callId"] == call.id
                        })
                        .map(|event| event.data["effective"].clone())
                        .unwrap_or(serde_json::to_value(call).map_err(internal)?);
                    calls.push(json!({"tool_name":effective["name"], "tool_input":effective["arguments"], "tool_use_id":call.id, "tool_response":result.data["content"], "is_error":result.data["isError"], "status":result.data["status"]}));
                }
                let on_start = self.hook_start_recorder(session, None);
                let runs = crate::hooks::run_event(
                    &self.store,
                    &self.plugins,
                    self.workspaces.data_dir(),
                    root,
                    &exec.capability_id,
                    exec.mode != ExecutionMode::Direct,
                    session,
                    "PostToolBatch",
                    json!({"tool_calls":calls}),
                    cancel.clone(),
                    Some(on_start),
                )
                .await?;
                let mut denied = None;
                for run in runs {
                    self.append(session, "hook.completed", json!({"event":"PostToolBatch", "index":run.index, "status":run.status, "error":run.diagnostic})).await?;
                    if run.blocked && denied.is_none() {
                        denied = Some(
                            run.diagnostic
                                .unwrap_or_else(|| "Hook 停止工具批次后的模型请求".into()),
                        );
                    }
                    if let Some(context) = run.context {
                        self.append(session, "hook.context", json!({"content":context}))
                            .await?;
                    }
                }
                if let Some(reason) = denied {
                    return Err(AppError::new("HOOK_DENIED", reason));
                }
            }
            benchmark_timing(session, "tool_batch", batch_started);
            step = step.saturating_add(1);
        }
    }
    async fn project_hook_root(&self, session_id: &str) -> AppResult<std::path::PathBuf> {
        let session = self.store.session(session_id).await?;
        if session.workspace_id.is_empty() {
            return Err(AppError::new("HOOK_TRUST", "当前会话没有项目"));
        }
        let parent = self.parents.lock().unwrap().get(session_id).cloned();
        Ok(self
            .resolve_exec_root(
                &session.workspace_id,
                session_id,
                session.execution_mode,
                parent.as_deref(),
            )
            .await?
            .root)
    }

    async fn wait_project_hook_trust(
        &self,
        session_id: &str,
        root: &Path,
        cancel: &CancellationToken,
        interactive: bool,
    ) -> AppResult<()> {
        let service = crate::hook_trust::HookTrustService::new(self.store.clone());
        let mut announced = false;
        loop {
            let notified = self.hook_trust_changed.notified();
            match service.require_trust(root).await {
                Ok(()) => return Ok(()),
                Err(error) if error.code == "HOOK_TRUST_REQUIRED" && interactive => {
                    if !announced {
                        self.append(
                            session_id,
                            "hook.trust.required",
                            json!({"message":"项目 Hook 需要审核，任务已暂停"}),
                        )
                        .await?;
                        announced = true;
                    }
                    tokio::select! {
                        _ = cancel.cancelled() => return Err(cancelled()),
                        _ = notified => {},
                        _ = tokio::time::sleep(std::time::Duration::from_secs(1)) => {},
                    }
                }
                Err(error) => return Err(error),
            }
        }
    }

    pub async fn review_project_hooks(
        &self,
        session_id: &str,
    ) -> AppResult<Vec<crate::hook_trust::HookReview>> {
        let root = self.project_hook_root(session_id).await?;
        crate::hook_trust::HookTrustService::new(self.store.clone())
            .review(&root)
            .await
    }

    pub async fn list_user_hooks(&self) -> AppResult<Vec<Value>> {
        crate::hooks::list_user_hooks(&self.store, self.workspaces.data_dir()).await
    }

    pub async fn list_project_hooks(
        &self,
        session_id: &str,
    ) -> AppResult<Vec<crate::hook_trust::HookReview>> {
        let root = self.project_hook_root(session_id).await?;
        crate::hook_trust::HookTrustService::new(self.store.clone())
            .list(&root)
            .await
    }

    fn workspace_hook_root(&self, workspace_id: &str) -> AppResult<std::path::PathBuf> {
        let workspace = self.workspaces.get(workspace_id)?;
        let root = std::path::PathBuf::from(workspace.source_path);
        if !root.is_dir() {
            return Err(AppError::new("HOOK_CONFIG", "项目源目录不存在或不可访问"));
        }
        Ok(root)
    }

    pub async fn list_workspace_hooks(
        &self,
        workspace_id: &str,
    ) -> AppResult<Vec<crate::hook_trust::HookReview>> {
        let root = self.workspace_hook_root(workspace_id)?;
        crate::hook_trust::HookTrustService::new(self.store.clone())
            .list(&root)
            .await
    }

    pub async fn add_workspace_hook(&self, workspace_id: &str, request: Value) -> AppResult<()> {
        let root = self.workspace_hook_root(workspace_id)?;
        crate::hooks::add_project_hook(&root, &self.store, request).await?;
        self.hook_trust_changed.notify_waiters();
        Ok(())
    }

    pub async fn trust_workspace_hook(&self, workspace_id: &str, digest: &str) -> AppResult<()> {
        let root = self.workspace_hook_root(workspace_id)?;
        crate::hook_trust::HookTrustService::new(self.store.clone())
            .trust(&root, digest)
            .await?;
        self.hook_trust_changed.notify_waiters();
        Ok(())
    }

    pub async fn revoke_workspace_hook(&self, workspace_id: &str, digest: &str) -> AppResult<()> {
        let root = self.workspace_hook_root(workspace_id)?;
        crate::hook_trust::HookTrustService::new(self.store.clone())
            .revoke(&root, digest)
            .await
    }

    pub async fn hook_compatibility_mode(&self) -> AppResult<String> {
        Ok(crate::hooks::HookMode::load(&self.store)
            .await?
            .as_str()
            .to_owned())
    }

    pub async fn set_hook_compatibility_mode(&self, mode: &str) -> AppResult<()> {
        crate::hooks::set_mode(&self.store, mode).await?;
        self.hook_trust_changed.notify_waiters();
        Ok(())
    }

    pub async fn add_project_hook(&self, session_id: &str, request: Value) -> AppResult<()> {
        let root = self.project_hook_root(session_id).await?;
        crate::hooks::add_project_hook(&root, &self.store, request).await?;
        self.hook_trust_changed.notify_waiters();
        Ok(())
    }

    pub async fn trust_project_hook(&self, session_id: &str, digest: &str) -> AppResult<()> {
        let root = self.project_hook_root(session_id).await?;
        crate::hook_trust::HookTrustService::new(self.store.clone())
            .trust(&root, digest)
            .await?;
        self.hook_trust_changed.notify_waiters();
        Ok(())
    }

    pub async fn revoke_project_hook(&self, session_id: &str, digest: &str) -> AppResult<()> {
        let root = self.project_hook_root(session_id).await?;
        crate::hook_trust::HookTrustService::new(self.store.clone())
            .revoke(&root, digest)
            .await
    }

    /// 解析会话执行根与执行上下文：直接模式为源项目目录（capability 为空、无沙箱）；
    /// replica 模式为隔离副本（capability 派生自工作区 id）；worktree 模式为宿主代建的
    /// 会话 worktree（capability 派生自会话 id，与 prepare 授权一致）。
    async fn resolve_exec_root(
        &self,
        workspace_id: &str,
        session_id: &str,
        session_mode: Option<ExecutionMode>,
        parent_session: Option<&str>,
    ) -> AppResult<ExecContext> {
        // 无项目会话（workspace_id 哨兵空串）：执行根为数据目录下的会话独立 scratch root，
        // 沙箱授权派生自会话 id；无隔离副本与同步审阅语义。
        if workspace_id.is_empty() {
            let manager = self.workspaces.clone();
            let sid = session_id.to_owned();
            let root = tokio::task::spawn_blocking(move || manager.ensure_scratch_root(&sid))
                .await
                .map_err(internal)??;
            return Ok(ExecContext {
                root,
                mode: ExecutionMode::Replica,
                capability_id: session_id.to_owned(),
                branch: None,
            });
        }
        let info = self.workspaces.get(workspace_id)?;
        let mode = self
            .workspaces
            .resolved_mode(workspace_id, session_id, session_mode)?;
        let has_worktree = info.worktrees.contains_key(session_id)
            || parent_session
                .and_then(|parent| info.worktrees.get(parent))
                .is_some();
        if mode == ExecutionMode::Worktree
            && self.session_plan_get(session_id).await?
            && !has_worktree
        {
            return Err(AppError::new(
                "PLAN_MODE_WORKTREE",
                "只读模式不能创建会话 worktree",
            ));
        }
        let manager = self.workspaces.clone();
        let wid = workspace_id.to_owned();
        let sid = session_id.to_owned();
        let parent = parent_session.map(str::to_owned);
        let target = tokio::task::spawn_blocking(move || {
            manager.execution_target(&wid, &sid, session_mode, parent.as_deref())
        })
        .await
        .map_err(internal)??;
        Ok(ExecContext {
            root: target.root,
            mode: target.mode,
            capability_id: target.capability_id,
            branch: target.branch,
        })
    }
    #[allow(clippy::too_many_arguments)] // 审批调用方与权限上下文保持显式。
    pub(crate) async fn approve(
        &self,
        session: &str,
        call: &ToolCall,
        cancel: &CancellationToken,
        escalated: bool,
        denial_rule: Option<&str>,
        exec_mode: ExecutionMode,
        force: bool,
        hook_exec: Option<&ExecContext>,
    ) -> AppResult<()> {
        let policy = self.approval_policy(session);
        // 自主档下命令承载类工具的危险命令在审批理由中点名规则，便于用户判断。
        let dangerous = (policy == Some(ApprovalPolicy::Guarded)
            && matches!(call.name.as_str(), "shell" | "background_run"))
        .then(|| {
            call.arguments
                .get("command")
                .and_then(Value::as_str)
                .unwrap_or_default()
        })
        .and_then(dangerous_shell_rule);
        let request = ApprovalRequest {
            id: new_id(),
            session_id: session.into(),
            tool: call.name.clone(),
            arguments: call.arguments.clone(),
            escalated,
            reason: match (escalated, dangerous) {
                (true, _) => match denial_rule {
                    Some(rule) => {
                        format!("命令疑似被沙箱拦截（{rule}）。是否不带沙箱重跑一次？")
                    }
                    None => "该命令请求不带沙箱直接执行。是否批准一次提权重跑？".into(),
                },
                (false, Some(rule)) => {
                    format!("自主模式检测到危险命令（{rule}），需要确认本次执行。")
                }
                (false, None) => match exec_mode {
                    // 直接模式没有隔离副本，通用文案会误导用户以为改动经审阅同步。
                    ExecutionMode::Direct => {
                        // 理由点名动作（开终端 / 写入终端输入），让用户能区分每次弹审批的是什么。
                        if call.name == "terminal_open" {
                            "允许打开无沙箱交互终端？本模式无沙箱，批准后每条输入将逐条审批。"
                                .into()
                        } else if call.name == "terminal_write" {
                            "允许向交互终端写入输入？本模式无沙箱，终端内命令将以你的权限直接执行。"
                                .into()
                        } else {
                            "允许此工具在源项目目录中直接执行？改动立即生效，无隔离副本。".into()
                        }
                    }
                    _ => "允许此工具在隔离工作副本中执行？原项目仍需单独确认同步。".into(),
                },
            },
        };
        // 会话级策略（桌面端设置）可自动裁决的档位不经 pending 等待；事件流仍完整记录请求与结算。
        if let Some(allowed) = policy
            .and_then(|p| p.decide(&request))
            .filter(|allowed| !force || !*allowed)
        {
            self.append(
                session,
                "approval.request",
                serde_json::to_value(&request).map_err(internal)?,
            )
            .await?;
            self.append(
                session,
                "approval.resolved",
                json!({"id":request.id,"allow":allowed}),
            )
            .await?;
            if allowed {
                return Ok(());
            }
            return Err(AppError::new(
                "APPROVAL_DENIED",
                "会话审批策略拒绝此工具调用",
            ));
        }
        if force && self.unattended() {
            return Err(AppError::new(
                "APPROVAL_DENIED",
                "Hook 要求人工审批，但当前无人在场",
            ));
        }
        if let Some(exec) = hook_exec {
            let on_start = self.hook_start_recorder(session, Some(call.id.clone()));
            let runs = crate::hooks::run_event(
                &self.store,
                &self.plugins,
                self.workspaces.data_dir(),
                &exec.root,
                &exec.capability_id,
                exec.mode != ExecutionMode::Direct,
                session,
                "PermissionRequest",
                json!({"tool_name":call.name,"tool_input":call.arguments,"tool_use_id":call.id}),
                cancel.clone(),
                Some(on_start),
            )
            .await?;
            let mut denial = None;
            for run in runs {
                self.append(session, "hook.completed", json!({"event":"PermissionRequest","callId":call.id,"index":run.index,"status":run.status,"error":run.diagnostic})).await?;
                if run.blocked && denial.is_none() {
                    denial = Some(
                        run.diagnostic
                            .unwrap_or_else(|| "权限请求被 Hook 拒绝".into()),
                    );
                }
            }
            if let Some(reason) = denial {
                return Err(AppError::new("HOOK_DENIED", reason));
            }
        }
        let (tx, rx) = oneshot::channel();
        self.approvals
            .pending
            .lock()
            .unwrap()
            .insert(request.id.clone(), (request.clone(), tx));
        let logged = self
            .append(
                session,
                "approval.request",
                serde_json::to_value(&request).map_err(internal)?,
            )
            .await;
        if let Err(e) = logged {
            self.approvals.pending.lock().unwrap().remove(&request.id);
            return Err(e);
        }
        if let Some(exec) = hook_exec {
            self.run_notification_hook(
                session,
                exec,
                "permission_prompt",
                "等待用户审批",
                cancel.clone(),
            )
            .await;
        }
        let allowed = tokio::select! {_ = cancel.cancelled()=>false,r=rx=>r.unwrap_or(false),_ = tokio::time::sleep(std::time::Duration::from_secs(600))=>false};
        self.approvals.pending.lock().unwrap().remove(&request.id);
        self.append(
            session,
            "approval.resolved",
            json!({"id":request.id,"allow":allowed}),
        )
        .await?;
        if allowed {
            Ok(())
        } else {
            Err(AppError::new(
                "APPROVAL_DENIED",
                "用户拒绝、取消或审批已过期",
            ))
        }
    }
    /// ask_user：向用户提问并挂起等待答复（免审批白名单工具）。
    ///
    /// 无人在场（[`Runtime::set_unattended`]）或超过 [`ASK_WAIT_SECS`] 秒自动结算，
    /// 均返回「请自行决策」答复让回合继续；取消时落结算事件保持请求/结算配对完整。
    /// ask_user：向用户提问并挂起等待答复，返回面向模型的文本结果。
    async fn ask_user(
        &self,
        session: &str,
        a: &Value,
        exec: &ExecContext,
        cancel: &CancellationToken,
    ) -> AppResult<String> {
        let (request, answer) = self.ask_user_answer(session, a, exec, cancel).await?;
        Ok(answer_text(&answer, &request))
    }
    async fn ask_user_answer(
        &self,
        session: &str,
        a: &Value,
        exec: &ExecContext,
        cancel: &CancellationToken,
    ) -> AppResult<(AskRequest, AskAnswer)> {
        let request = AskRequest {
            id: new_id(),
            session_id: session.into(),
            question: a["question"].as_str().unwrap_or_default().into(),
            detail: a["detail"].as_str().map(Into::into),
            options: a["options"]
                .as_array()
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| {
                            let label = item["label"].as_str()?;
                            Some(AskOption {
                                label: label.into(),
                                description: item["description"].as_str().map(Into::into),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default(),
        };
        let payload = serde_json::to_value(&request).map_err(internal)?;
        // 无人在场：不经挂起直接结算，事件流仍完整记录请求与结算（同审批策略直结算路径）。
        if self.unattended() {
            let answer = unattended_answer();
            self.append(session, "ask.request", payload).await?;
            self.append(
                session,
                "ask.resolved",
                resolved_value(&request.id, &answer),
            )
            .await?;
            return Ok((request, answer));
        }
        let (tx, rx) = oneshot::channel();
        self.questions
            .pending
            .lock()
            .unwrap()
            .insert(request.id.clone(), (request.clone(), tx));
        let logged = self.append(session, "ask.request", payload).await;
        if logged.is_err() {
            self.questions.pending.lock().unwrap().remove(&request.id);
            logged.map(|_| ())?;
        }
        self.run_notification_hook(
            session,
            exec,
            "user_input",
            &request.question,
            cancel.clone(),
        )
        .await;
        let answer = tokio::select! {
            _ = cancel.cancelled() => {
                // 回合取消：仍落结算事件保持配对完整；结果随回合取消收尾。
                Some(AskAnswer { text: "回合已取消，未获得答复".into(), source: AskSource::Timeout })
            }
            r = rx => Some(r.unwrap_or_else(|_| AskAnswer { text: "用户未能答复".into(), source: AskSource::Timeout })),
            _ = tokio::time::sleep(std::time::Duration::from_secs(ASK_WAIT_SECS)) => Some(unattended_answer()),
        };
        self.questions.pending.lock().unwrap().remove(&request.id);
        let answer = answer.expect("select 分支均产出答复");
        self.append(
            session,
            "ask.resolved",
            resolved_value(&request.id, &answer),
        )
        .await?;
        Ok((request, answer))
    }
    /// 工具体的 owned 形态：future 自持 Runtime 引用，可整体移入独立任务（前台转后台）。
    fn execute_tool_owned(
        self: Arc<Self>,
        input: ToolExecution,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = AppResult<ToolResult>> + Send>> {
        Box::pin(async move { self.execute_tool(input).await })
    }
    async fn execute_tool(self: &Arc<Self>, input: ToolExecution) -> AppResult<ToolResult> {
        let ToolExecution {
            session,
            workspace,
            exec,
            call,
            reads,
            provider,
            token_budget,
            cancel,
        } = input;
        let root = exec.root.as_path();
        let a = &call.arguments;
        // edit/write 的 unified diff（tool.result 事件展示用）；其余工具保持 None。
        let mut diff: Option<String> = None;
        let text = match call.name.as_str() {
            "read_artifact" => {
                let offset = a["offset"]
                    .as_u64()
                    .and_then(|v| u32::try_from(v).ok())
                    .ok_or_else(|| AppError::new("TOOL_ARGUMENTS", "无效偏移"))?;
                let length = a["length"]
                    .as_u64()
                    .and_then(|v| u32::try_from(v).ok())
                    .ok_or_else(|| AppError::new("TOOL_ARGUMENTS", "无效长度"))?;
                serde_json::to_string(
                    &self
                        .artifact_read(&session, arg(a, "hash")?, offset, length)
                        .await?,
                )
                .map_err(internal)?
            }
            "read" => {
                let path = arg(a, "path")?;
                let root = root.to_path_buf();
                let path_for_io = path.to_owned();
                let value =
                    blocking_io(move || harness_platform::read_file(&root, &path_for_io)).await?;
                reads.lock().unwrap().insert(path.into(), value.clone());
                value
            }
            "write" => {
                let path = arg(a, "path")?.to_owned();
                let content = arg(a, "content")?.to_owned();
                let root = root.to_path_buf();
                let reads = reads.clone();
                let replica = exec.mode == ExecutionMode::Replica;
                let (text, write_diff) = blocking_io(move || {
                    // 文件写入互斥：与并发段隔离（写类工具只在串行屏障执行）。
                    let _mutation = FILE_MUTATION.lock().unwrap();
                    let existing = harness_platform::resolve_path(&root, &path, false)?;
                    let before = if existing.exists() {
                        let current = harness_platform::read_file(&root, &path)?;
                        if reads.lock().unwrap().get(&path) != Some(&current) {
                            return Err(AppError::new(
                                "READ_BEFORE_EDIT",
                                "修改已有文件前必须读取当前版本",
                            ));
                        }
                        Some(current)
                    } else {
                        None
                    };
                    // 全量写回保留原文件行尾与 UTF-8 BOM；返回实际落盘的无 BOM 文本。
                    let written = harness_platform::write_file_preserving(&root, &path, &content)?;
                    reads.lock().unwrap().insert(path.clone(), written.clone());
                    let write_diff =
                        harness_platform::diffview::from_texts(&path, before.as_deref(), &written);
                    Ok::<_, AppError>((
                        format!("已写入{} {path}", if replica { "副本" } else { "" }),
                        write_diff,
                    ))
                })
                .await?;
                diff = write_diff;
                text
            }
            "edit" => {
                let path = arg(a, "path")?.to_owned();
                let old = arg(a, "oldText")?.to_owned();
                let new = arg(a, "newText")?.to_owned();
                let root = root.to_path_buf();
                let reads = reads.clone();
                let replica = exec.mode == ExecutionMode::Replica;
                let (text, edit_diff) = blocking_io(move || {
                    let _mutation = FILE_MUTATION.lock().unwrap();
                    if !reads.lock().unwrap().contains_key(&path) {
                        return Err(AppError::new("READ_BEFORE_EDIT", "edit前必须read"));
                    }
                    let (content, bom) = harness_platform::read_file_with_bom(&root, &path)?;
                    if reads.lock().unwrap().get(&path) != Some(&content) {
                        return Err(AppError::new(
                            "EDIT_CONFLICT",
                            "读取后文件已改变，请重新read",
                        ));
                    }
                    if old.is_empty() {
                        return Err(AppError::new("EDIT_CONFLICT", "待替换文本不能为空"));
                    }
                    // 待替换文本按行内容匹配（行尾差异不影响命中），替换行遵循文件
                    // 自身的行尾风格，写回时保留原文件的 UTF-8 BOM。
                    let updated = harness_platform::text::apply_text_edit(&content, &old, &new)
                        .map_err(|error| match error {
                            harness_platform::text::EditTextError::NotFound => {
                                AppError::new("EDIT_CONFLICT", "未在文件中找到待替换文本")
                            }
                            harness_platform::text::EditTextError::Ambiguous => AppError::new(
                                "EDIT_CONFLICT",
                                "待替换文本在文件中出现多处，必须恰好出现一处",
                            ),
                        })?;
                    harness_platform::write_file_with_bom(&root, &path, &updated, bom)?;
                    reads.lock().unwrap().insert(path.clone(), updated.clone());
                    let edit_diff =
                        harness_platform::diffview::from_texts(&path, Some(&content), &updated);
                    Ok::<_, AppError>((
                        format!("已修改{} {path}", if replica { "副本" } else { "" }),
                        edit_diff,
                    ))
                })
                .await?;
                diff = edit_diff;
                text
            }
            "list_files" => {
                let root = root.to_path_buf();
                serde_json::to_string(
                    &blocking_io(move || harness_platform::list_files(&root)).await?,
                )
                .map_err(internal)?
            }
            "search" => {
                let query = arg(a, "query")?.to_owned();
                let root = root.to_path_buf();
                blocking_io(move || {
                    let mut found = Vec::new();
                    for path in harness_platform::list_files(&root)?.into_iter().take(10000) {
                        if let Ok(text) = harness_platform::read_file(&root, &path) {
                            for (i, line) in text.lines().enumerate() {
                                if line.contains(&query) {
                                    found.push(format!(
                                        "{path}:{}:{}",
                                        i + 1,
                                        line.chars().take(300).collect::<String>()
                                    ));
                                    if found.len() >= 200 {
                                        break;
                                    }
                                }
                            }
                        }
                        if found.len() >= 200 {
                            break;
                        }
                    }
                    Ok::<_, AppError>(found.join("\n"))
                })
                .await?
            }
            "shell" => {
                let command = arg(a, "command")?;
                let plan_mode = self.session_plan_get(&session).await?;
                let mut escalated = false;
                let plugin_bins = self.plugin_bin_dirs(root);
                let output = if exec.mode == ExecutionMode::Direct {
                    // 直接模式：不对源项目目录打沙箱授权，宿主令牌直接执行；
                    // 命令审批已由本调用前的审批策略决定，无需再走提权兜底。
                    ShellService::run_in(root, "", command, cancel.clone(), false, &plugin_bins)
                        .await?
                } else if plan_mode {
                    // 计划模式只读命令：单次沙箱内执行，失败按普通失败呈现，不申请提权重跑。
                    ShellService::run_in(
                        root,
                        &exec.capability_id,
                        command,
                        cancel.clone(),
                        true,
                        &plugin_bins,
                    )
                    .await?
                } else if a["escalate"].as_bool().unwrap_or(false) {
                    // 主动提权：首次即审批，批准后无沙箱执行。
                    self.approve(
                        &session,
                        &call,
                        &cancel,
                        true,
                        None,
                        exec.mode,
                        false,
                        Some(&exec),
                    )
                    .await?;
                    escalated = true;
                    ShellService::run_in(
                        root,
                        &exec.capability_id,
                        command,
                        cancel.clone(),
                        false,
                        &plugin_bins,
                    )
                    .await?
                } else {
                    let first = ShellService::run_in(
                        root,
                        &exec.capability_id,
                        command,
                        cancel.clone(),
                        true,
                        &plugin_bins,
                    )
                    .await?;
                    // 沙箱拒绝归类：命中关键词则申请提权重跑一次，裁决走统一审批通道。
                    if first.exit_code != 0
                        && let Some(rule) = harness_platform::classify_sandbox_denial(&first)
                    {
                        self.approve(
                            &session,
                            &call,
                            &cancel,
                            true,
                            Some(rule),
                            exec.mode,
                            false,
                            Some(&exec),
                        )
                        .await?;
                        escalated = true;
                        ShellService::run_in(
                            root,
                            &exec.capability_id,
                            command,
                            cancel.clone(),
                            false,
                            &plugin_bins,
                        )
                        .await?
                    } else {
                        first
                    }
                };
                return Ok(ToolResult {
                    structured_content: None,
                    content: serde_json::to_string(&output).map_err(internal)?,
                    is_error: output.exit_code != 0,
                    diff: None,
                    escalated,
                    images: Vec::new(),
                });
            }
            "web_fetch" => fetch(arg(a, "url")?, cancel).await?,
            "memory_write" => {
                if workspace.is_empty() {
                    return Err(AppError::new(
                        "MEMORY_NO_PROJECT",
                        "无项目会话不支持工作区记忆",
                    ));
                }
                let content = arg(a, "content")?;
                if content.len() > MEMORY_WRITE_LIMIT_BYTES {
                    return Err(AppError::new(
                        "MEMORY_TOO_LARGE",
                        "记忆内容超过 64KiB 上限，请精简索引（每条一行，细节移入会话或文档）",
                    ));
                }
                let manager = self.workspaces.clone();
                let wid = workspace.to_owned();
                let path = tokio::task::spawn_blocking(move || manager.memory_file(&wid))
                    .await
                    .map_err(internal)??;
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent).map_err(internal)?;
                }
                std::fs::write(&path, content).map_err(internal)?;
                let note = if content.chars().count() > 32000 {
                    "注意：内容超过 32000 字符，注入时会截断，请精简索引。"
                } else {
                    ""
                };
                format!("已更新工作区记忆（MEMORY.md）。{note}")
            }
            "todo_write" | "plan_write" | "goal_write" => {
                if call.name == "todo_write" {
                    validate_todo_arguments(a)?;
                }
                self.append(
                    &session,
                    &format!("{}.state", call.name.trim_end_matches("_write")),
                    a.clone(),
                )
                .await?;
                a.to_string()
            }
            "agent_spawn" => {
                // 上限只统计仍在运行的子代理：先取 children 快照释放锁，再对照 active 判活。
                let child_ids: Vec<String> = self
                    .children
                    .lock()
                    .unwrap()
                    .values()
                    .flatten()
                    .cloned()
                    .collect();
                let running = {
                    let active = self.active.lock().unwrap();
                    child_ids
                        .iter()
                        .filter(|id| active.contains_key(*id))
                        .count()
                };
                if running >= 8 {
                    return Err(AppError::new(
                        "AGENT_LIMIT",
                        "当前实例最多同时运行8个子代理",
                    ));
                }
                let model_id = a
                    .get("modelId")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                // 先校验模型再创建子会话，失败时不留下未登记的空会话。
                let provider = match model_id {
                    Some(id) => self.models.build_model(id).await?,
                    None => provider,
                };
                let child = self
                    .store
                    .create_session_with_mode(
                        &workspace,
                        a.get("title").and_then(Value::as_str).unwrap_or("子任务"),
                        Some(exec.mode),
                    )
                    .await?;
                self.children
                    .lock()
                    .unwrap()
                    .entry(session.clone())
                    .or_default()
                    .push(child.id.clone());
                self.parents
                    .lock()
                    .unwrap()
                    .insert(child.id.clone(), session.clone());
                // 子代理继承发起会话的审批策略，避免策略在子代理处失效。
                if let Some(policy) = self.approval_policy(&session) {
                    self.set_approval_policy(&child.id, Some(policy));
                }
                let mut created = json!({"sessionId":child.id});
                if let Some(id) = model_id {
                    created["modelId"] = json!(id);
                }
                // 计划模式派生的调研子代理强制只读：直接落子会话计划事件（子会话全新无
                // 未验证历史，父会话进入计划模式时已过守卫），并标记来源供重进守卫识别。
                if self.session_plan_get(&session).await? {
                    self.append(&child.id, "session.plan", json!({"enabled":true}))
                        .await?;
                    created["planMode"] = json!(true);
                }
                self.append(&session, "subagent.created", created).await?;
                let runtime = self.clone();
                let id = child.id.clone();
                let task = arg(a, "task")?.to_owned();
                self.pending_children.lock().unwrap().insert(id.clone());
                tokio::spawn(async move {
                    if let Err(e) = runtime
                        .clone()
                        .run_session_with_budget(id.clone(), task, provider, token_budget)
                        .await
                    {
                        tracing::warn!(error=%e,"child agent ended");
                    }
                    runtime.pending_children.lock().unwrap().remove(&id);
                });
                json!({"sessionId":child.id}).to_string()
            }
            "agent_status" => {
                let ids = self
                    .children
                    .lock()
                    .unwrap()
                    .get(&session)
                    .cloned()
                    .unwrap_or_default();
                let active = self.active.lock().unwrap();
                json!(
                    ids.into_iter()
                        .map(|id| json!({"active":active.contains_key(&id),"sessionId":id}))
                        .collect::<Vec<_>>()
                )
                .to_string()
            }
            "agent_interrupt" => {
                let id = arg(a, "sessionId")?;
                if !self
                    .children
                    .lock()
                    .unwrap()
                    .get(&session)
                    .is_some_and(|ids| ids.iter().any(|x| x == id))
                {
                    return Err(AppError::new("AGENT_SCOPE", "只能控制本会话创建的子代理"));
                }
                self.cancel(id);
                "已请求中断".into()
            }
            "ask_user" => self.ask_user(&session, a, &exec, &cancel).await?,
            "plan_exit" => {
                if !self.session_plan_get(&session).await? {
                    return Err(AppError::new("PLAN_MODE_INACTIVE", "当前不在计划模式"));
                }
                // 引导句与计划正文拆分：正文以 Markdown 在宿主端渲染（浮层/回放卡/CLI）。
                let question = json!({
                    "question": "是否批准以下计划并退出只读模式？",
                    "detail": arg(a, "content")?,
                    "options": [{"label":"批准"},{"label":"拒绝"}]
                });
                let (request, answer) = self
                    .ask_user_answer(&session, &question, &exec, &cancel)
                    .await?;
                if cancel.is_cancelled() {
                    return Err(cancelled());
                }
                // 只有「选项选择 + 精确等于批准」才算批准；自由输入、无人值守、超时均不算。
                let approved =
                    matches!(answer.source, AskSource::Selected) && answer.text == "批准";
                if !approved {
                    return Err(AppError::new(
                        "PLAN_NOT_APPROVED",
                        format!("计划未获明确批准；{}", answer_text(&answer, &request)),
                    ));
                }
                // The turn owns session_boundary, so no external mode transition can race this commit.
                self.append(&session, "session.plan", json!({"enabled":false}))
                    .await?;
                "用户已批准计划并退出计划模式。".into()
            }
            name if name.starts_with("plugin__") => {
                return self
                    .plugins
                    .execute_tool(&workspace, root, name, a.clone(), cancel)
                    .await;
            }
            name if name.starts_with("mcp__") => {
                let id = name
                    .strip_prefix("mcp__")
                    .and_then(|n| n.split_once("__"))
                    .map(|(id, _)| id);
                if id.is_some_and(|id| self.mcp_session_owners.lock().unwrap().contains_key(id)) {
                    return self
                        .call_session_mcp(&session, name, a.clone(), cancel)
                        .await;
                }
                return self
                    .call_scoped_mcp(&workspace, name, a.clone(), cancel)
                    .await;
            }
            "LSP" => {
                let operation = arg(a, "operation")?;
                let name = match operation {
                    "hover" => "lsp_hover",
                    "goToDefinition" => "lsp_definition",
                    "findReferences" => "lsp_references",
                    "documentSymbol" | "workspaceSymbol" => "lsp_symbols",
                    "goToImplementation" => "lsp_implementation",
                    "prepareCallHierarchy" => "lsp_prepare_call_hierarchy",
                    "incomingCalls" => "lsp_incoming_calls",
                    "outgoingCalls" => "lsp_outgoing_calls",
                    "diagnostics" => "lsp_diagnostics",
                    _ => {
                        return Err(AppError::new(
                            "TOOL_ARGUMENTS",
                            format!("不支持的 LSP 操作：{operation}"),
                        ));
                    }
                };
                let mut args = a.clone();
                if operation != "workspaceSymbol" && !a["filePath"].is_null() {
                    args["path"] = a["filePath"].clone();
                }
                return Ok(ToolResult {
                    structured_content: None,
                    content: self
                        .execute_lsp_tool(name, &workspace, &exec, &args, cancel)
                        .await?,
                    is_error: false,
                    diff: None,
                    escalated: false,
                    images: Vec::new(),
                });
            }
            name if name.starts_with("lsp_") => {
                return Ok(ToolResult {
                    structured_content: None,
                    content: self
                        .execute_lsp_tool(name, &workspace, &exec, a, cancel)
                        .await?,
                    is_error: false,
                    diff: None,
                    escalated: false,
                    images: Vec::new(),
                });
            }
            _ => {
                let tool = self
                    .custom
                    .lock()
                    .unwrap()
                    .get(&call.name)
                    .cloned()
                    .ok_or_else(|| AppError::new("TOOL_UNAVAILABLE", &call.name))?;
                return tool
                    .execute(
                        crate::ToolContext {
                            session_id: session.clone(),
                            workspace_id: workspace.clone(),
                            root: root.into(),
                            mode: exec.mode,
                            capability_id: exec.capability_id.clone(),
                            provider,
                        },
                        a.clone(),
                        cancel,
                    )
                    .await;
            }
        };
        Ok(ToolResult {
            structured_content: None,
            content: text,
            is_error: false,
            diff,
            escalated: false,
            images: Vec::new(),
        })
    }
    /// 批次并发安全判定：内置白名单或外部工具的显式并发能力声明。
    fn batch_concurrency_ok(&self, name: &str) -> bool {
        concurrency_safe_tool(name)
            || self
                .custom
                .lock()
                .unwrap()
                .get(name)
                .is_some_and(|t| t.concurrency_safe())
    }
    /// 审批豁免判定（与执行点判定同源）：并发段成员必须免审批。
    fn batch_approval_free(&self, name: &str) -> bool {
        !self
            .custom
            .lock()
            .unwrap()
            .get(name)
            .map(|t| t.requires_approval())
            .unwrap_or_else(|| requires_approval(name))
    }
    /// 批次执行前的准备：定义查找、schema 校验、before_tool 钩子（含 rewrite 落库）、
    /// 计划模式判定与审批需求判定（不发起审批）。校验类错误记入 `failure`，
    /// 在结算阶段按既有错误语义落 tool.result；钩子可变状态操作保持串行调用。
    #[allow(clippy::too_many_arguments)] // prepare 上下文平铺比聚合结构更贴近既有调用形态
    async fn prepare_call(
        &self,
        mut call: ToolCall,
        tools: &[ToolDefinition],
        session: &str,
        workspace: &str,
        exec: &ExecContext,
        cancel: &CancellationToken,
    ) -> AppResult<PreparedCall> {
        let mut force_approval = false;
        let outcome = async {
            if !workspace.is_empty() && !self.session_plan_get(session).await? {
                crate::hook_trust::HookTrustService::new(self.store.clone()).require_trust(&exec.root).await?;
            }
            let definition = tools
                .iter()
                .find(|t| t.name == call.name)
                .ok_or_else(|| AppError::new("TOOL_UNAVAILABLE", &call.name))?;
            // 模型参数拼不成合法 JSON 时在执行前失败：工具不动副作用，
            // 错误随结果回给模型，下一轮可自行修正；回合整体不受影响。
            if let Some(raw) = call.unparsed_arguments.as_deref() {
                return Err(unparsed_tool_arguments_error(&call.name, raw));
            }
            let schema = jsonschema::validator_for(&definition.parameters).map_err(internal)?;
            if !schema.is_valid(&call.arguments) {
                return Err(AppError::new("TOOL_ARGUMENTS", "工具参数不符合JSON Schema"));
            }
            if cancel.is_cancelled() {
                return Err(cancelled());
            }
            let original = serde_json::to_value(&call).map_err(internal)?;
            if !self.session_plan_get(session).await? {
                for rewrite in self
                    .plugins
                    .run_hook(
                        workspace,
                        &exec.root,
                        "before_tool",
                        serde_json::to_value(&call).map_err(internal)?,
                        cancel.clone(),
                    )
                    .await?
                {
                    call.name = rewrite["name"]
                        .as_str()
                        .ok_or_else(|| AppError::new("PLUGIN_HOOK", "缺少工具名称"))?
                        .into();
                    call.arguments = rewrite["arguments"].clone();
                }
                let definition = tools.iter().find(|tool| tool.name == call.name).ok_or_else(|| AppError::new("TOOL_UNAVAILABLE", &call.name))?;
                if !jsonschema::validator_for(&definition.parameters).map_err(internal)?.is_valid(&call.arguments) {
                    return Err(AppError::new("TOOL_ARGUMENTS", "插件修改后的工具参数无效"));
                }
                let on_start = self.hook_start_recorder(session, Some(call.id.clone()));
                let runs = crate::hooks::run_event(&self.store, &self.plugins, self.workspaces.data_dir(), &exec.root, &exec.capability_id, exec.mode != ExecutionMode::Direct, session, "PreToolUse", json!({"tool_name":call.name,"tool_input":call.arguments,"tool_use_id":call.id}), cancel.clone(), Some(on_start)).await?;
                let mut denial = None;
                for run in runs {
                    self.append(session, "hook.completed", json!({"event":"PreToolUse", "callId":call.id, "index":run.index, "status":run.status, "error":run.diagnostic})).await?;
                    if run.blocked && denial.is_none() { denial = Some(run.diagnostic.unwrap_or_else(|| "工具调用被 Hook 拒绝".into())); }
                    if let Some(context) = run.context { self.append(session, "hook.pre_context", json!({"callId":call.id,"content":context})).await?; }
                    if let Some(updated) = run.updated_input { call.arguments = updated; }
                    force_approval |= run.ask;
                }
                if let Some(reason) = denial { return Err(AppError::new("HOOK_DENIED", reason)); }
            }
            if original != serde_json::to_value(&call).map_err(internal)? {
                self.append(
                    session,
                    "tool.rewrite",
                    json!({"callId": call.id, "original": original, "effective": call}),
                )
                .await?;
            }
            let effective = tools
                .iter()
                .find(|t| t.name == call.name)
                .ok_or_else(|| AppError::new("TOOL_UNAVAILABLE", &call.name))?;
            if !jsonschema::validator_for(&effective.parameters)
                .map_err(internal)?
                .is_valid(&call.arguments)
            {
                return Err(AppError::new("TOOL_ARGUMENTS", "钩子修改后的工具参数无效"));
            }
            let plan_mode = self.session_plan_get(session).await?;
            if plan_mode && !plan_tool_allowed(&call.name, &call.arguments) {
                return Err(AppError::new(
                    "PLAN_MODE_READ_ONLY",
                    plan_denial_reason(&call.name, &call.arguments),
                ));
            }
            // 计划模式走到这里的工具都已被白名单判定为只读（内置只读清单或只读 shell 命令），
            // 无需再走审批；提权请求已在白名单处拒绝，不存在待批事项。
            let declared = self
                .custom
                .lock()
                .unwrap()
                .get(&call.name)
                .map(|t| t.requires_approval())
                .unwrap_or_else(|| requires_approval(&call.name));
            // 直接模式无沙箱：交互终端的每条输入对齐 shell 逐条审批（参考 codex 对
            // 沙箱外终端的持续续审），避免「一次批准换整段免审命令」的审批套利。
            // 副本/worktree/scratch 终端在受限令牌内，维持打开时一次审批。
            let needs_approval = !plan_mode
                && (force_approval || declared
                    || (exec.mode == ExecutionMode::Direct && call.name == "terminal_write"));
            Ok(needs_approval)
        }
        .await;
        match outcome {
            Ok(needs_approval) => Ok(PreparedCall {
                call,
                needs_approval,
                force_approval,
                failure: None,
            }),
            Err(error) => Ok(PreparedCall {
                call,
                needs_approval: false,
                force_approval: false,
                failure: Some(error),
            }),
        }
    }
    /// 执行已准备的调用：审批发起（若需要）→ 子 token 取消/超时守卫下的工具执行。
    /// 返回调用本体（结算需要 id/name/arguments）与执行结果。
    async fn execute_prepared(
        self: &Arc<Self>,
        prepared: PreparedCall,
        ctx: &CallCtx<'_>,
    ) -> (ToolCall, AppResult<ToolResult>, bool) {
        let PreparedCall {
            call,
            needs_approval,
            force_approval,
            failure,
        } = prepared;
        if let Some(error) = failure {
            return (call, Err(error), false);
        }
        if needs_approval
            && let Err(error) = self
                .approve(
                    ctx.session,
                    &call,
                    ctx.cancel,
                    false,
                    None,
                    ctx.exec.mode,
                    force_approval,
                    Some(ctx.exec),
                )
                .await
        {
            return (call, Err(error), false);
        }
        if !ctx.workspace.is_empty() {
            match self.session_plan_get(ctx.session).await {
                Ok(false) => {
                    if let Err(error) = crate::hook_trust::HookTrustService::new(self.store.clone())
                        .require_trust(&ctx.exec.root)
                        .await
                    {
                        return (call, Err(error), false);
                    }
                }
                Ok(true) => (),
                Err(error) => return (call, Err(error), false),
            }
        }
        let result = run_tool_guarded(
            self.clone(),
            ToolExecution {
                session: ctx.session.to_owned(),
                workspace: ctx.workspace.to_owned(),
                exec: Arc::new(ctx.exec.clone()),
                call: call.clone(),
                reads: ctx.reads.clone(),
                provider: ctx.provider.clone(),
                token_budget: ctx.token_budget.clone(),
                cancel: ctx.cancel.clone(),
            },
        )
        .await;
        (call, result, true)
    }
    /// 结果结算：状态判定、后置钩子、溢出 blob 与 tool.result 事件落库（语义与既有串行路径一致）。
    #[allow(clippy::too_many_arguments)] // 结算需要调用、执行位置与取消上下文。
    async fn settle_call(
        self: &Arc<Self>,
        call: &ToolCall,
        result: AppResult<ToolResult>,
        executed: bool,
        session: &str,
        workspace: &str,
        exec: &ExecContext,
        cancel: &CancellationToken,
    ) -> AppResult<Vec<String>> {
        let status = match &result {
            Ok(_) => "completed",
            Err(e) if matches!(e.code.as_str(), "CANCELLED" | "TOOL_TIMEOUT") => "unknown",
            Err(e)
                if matches!(
                    e.code.as_str(),
                    "APPROVAL_DENIED" | "HOOK_DENIED" | "PLAN_MODE_READ_ONLY" | "PLAN_NOT_APPROVED"
                ) =>
            {
                "denied"
            }
            Err(_) => "error",
        };
        let protected_failure = result.is_err();
        let mut result = match result {
            Ok(r) => r,
            Err(e) => ToolResult {
                structured_content: None,
                content: if status == "unknown" {
                    format!("{e}；操作可能已产生副作用，结果未知，未自动重试。")
                } else {
                    e.to_string()
                },
                is_error: true,
                diff: None,
                escalated: false,
                images: Vec::new(),
            },
        };
        if !cancel.is_cancelled() && !self.session_plan_get(session).await? {
            match self
                .plugins
                .run_hook(
                    workspace,
                    &exec.root,
                    "after_tool",
                    json!({"call": call, "result": result}),
                    cancel.clone(),
                )
                .await
            {
                Ok(rewrites) => {
                    for rewrite in rewrites {
                        result = serde_json::from_value(rewrite).map_err(internal)?;
                    }
                }
                Err(error) => {
                    result.content.push_str(&format!("\n后置钩子失败：{error}"));
                    result.is_error = true;
                }
            }
        }
        if protected_failure {
            result.is_error = true;
        }
        let mut contexts = Vec::new();
        if executed && !cancel.is_cancelled() && !self.session_plan_get(session).await? {
            let event = if result.is_error {
                "PostToolUseFailure"
            } else {
                "PostToolUse"
            };
            let payload = if result.is_error {
                json!({"tool_name":call.name,"tool_input":call.arguments,"tool_use_id":call.id,"error":result.content,"is_interrupt":false})
            } else {
                json!({"tool_name":call.name,"tool_input":call.arguments,"tool_use_id":call.id,"tool_response":result})
            };
            let on_start = self.hook_start_recorder(session, Some(call.id.clone()));
            match crate::hooks::run_event(
                &self.store,
                &self.plugins,
                self.workspaces.data_dir(),
                &exec.root,
                &exec.capability_id,
                exec.mode != ExecutionMode::Direct,
                session,
                event,
                payload,
                cancel.clone(),
                Some(on_start),
            )
            .await
            {
                Ok(runs) => {
                    for run in runs {
                        self.append(session, "hook.completed", json!({"event":event,"callId":call.id,"index":run.index,"status":run.status,"error":run.diagnostic})).await?;
                        if let Some(context) = run.context {
                            contexts.push(context);
                        }
                    }
                }
                Err(error) => {
                    self.append(
                        session,
                        "hook.completed",
                        json!({"event":event,"callId":call.id,"status":"error","error":error}),
                    )
                    .await?;
                }
            }
        }
        let mut lsp_late_ready = None;
        if executed
            && !protected_failure
            && !result.is_error
            && !cancel.is_cancelled()
            && !workspace.is_empty()
            && matches!(call.name.as_str(), "write" | "edit")
            && self.lsp_enabled().await.unwrap_or(false)
            && let Some(path) = call.arguments["path"].as_str()
        {
            let extension = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
            let servers = self.lsp_servers(&exec.root).await.unwrap_or_default();
            let server_id = servers
                .iter()
                .find(|server| {
                    server
                        .extensions
                        .iter()
                        .any(|ext| ext.eq_ignore_ascii_case(&extension))
                })
                .map(|server| server.id.clone());
            if let Some(server_id) = server_id {
                let identity = std::fs::canonicalize(exec.root.join(path))
                    .map(|canonical| canonical.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_else(|_| {
                        let fallback = path.replace('\\', "/");
                        if cfg!(windows) {
                            fallback.to_lowercase()
                        } else {
                            fallback
                        }
                    });
                let key = (lsp_scope(workspace, exec), server_id, identity);
                let (start_worker, revision, updates) =
                    self.lsp_pending_edits.lock().unwrap().enqueue(&key);
                if start_worker {
                    let runtime = self.clone();
                    let workspace = workspace.to_owned();
                    let exec = exec.clone();
                    let path = path.to_owned();
                    let mut worker_updates = updates.clone();
                    tokio::spawn(async move {
                        let mut pending_guard = LspPendingGuard {
                            runtime: runtime.clone(),
                            key: key.clone(),
                            armed: true,
                        };
                        let cancellation = CancellationToken::new();
                        loop {
                            let revision = match worker_updates.borrow_and_update().clone() {
                                LspEditUpdate::Pending(revision) => revision,
                                LspEditUpdate::Complete(_, _) => return,
                            };
                            let attempt: Option<LspDiagnosticResult> = async {
                                let servers = match runtime.lsp_servers(&exec.root).await { Ok(value) => value, Err(error) => return Some(Err(error)) };
                                let since = std::time::Instant::now();
                                let (connection, uri) = match runtime.ensure_lsp(&workspace, &exec, &servers, &path, &cancellation).await { Ok(value) => value, Err(error) => return Some(Err(error)) };
                                let waiting = connection.diagnostics_since(&uri, since, std::time::Duration::from_secs(120), &cancellation);
                                tokio::select! {
                                    result = waiting => Some(result),
                                    changed = worker_updates.changed() => if changed.is_ok() { None } else { Some(Err(AppError::new("LSP", "诊断任务已结束"))) },
                                }
                            }
                            .await;
                            let Some(attempt) = attempt else {
                                continue;
                            };
                            let mut pending = runtime.lsp_pending_edits.lock().unwrap();
                            let complete_revision = if attempt.is_err() {
                                pending.revision(&key).unwrap_or(revision)
                            } else {
                                revision
                            };
                            if pending.finish_if_current(&key, complete_revision, attempt) {
                                pending_guard.armed = false;
                                return;
                            }
                        }
                    });
                }
                let mut wait_for_revision = Box::pin(wait_lsp_revision(updates, revision));
                let diagnostic = tokio::select! {
                    _ = cancel.cancelled() => Err(()),
                    result = tokio::time::timeout(std::time::Duration::from_millis(500), &mut wait_for_revision) => {
                        match result {
                            Ok(value) => Ok(value),
                            Err(_) => {
                                let (ready, ready_rx) = tokio::sync::oneshot::channel();
                                lsp_late_ready = Some(ready);
                                let runtime = self.clone();
                                let event_session = session.to_owned();
                                let event_path = path.to_owned();
                                let event_call = call.id.clone();
                                let event_cancel = cancel.clone();
                                tokio::spawn(async move {
                                    let result = tokio::select! { _ = event_cancel.cancelled() => return, value = &mut wait_for_revision => value };
                                    if let Ok(Some((value, version))) = result
                                        && let Some(content) = lsp_diagnostic_text(value, version, true)
                                        && ready_rx.await.is_ok()
                                        && !event_cancel.is_cancelled()
                                    {
                                        let content = format!("[编辑后语言服务器诊断：{event_path}] {content}");
                                        let _ = runtime.append(&event_session, "lsp.diagnostic", json!({"content":content,"path":event_path,"callId":event_call})).await;
                                    }
                                });
                                Err(())
                            }
                        }
                    },
                };
                match diagnostic {
                    Ok(Ok(Some((value, version)))) => {
                        if let Some(content) = lsp_diagnostic_text(value, version, false) {
                            result.content.push_str(&format!("\n{content}"));
                        }
                    }
                    Ok(Ok(None)) => result.content.push_str("\nLSP 诊断尚未完成"),
                    Ok(Err(error)) if error.code == "LSP_SUPERSEDED" => {
                        result.content.push_str("\nLSP 诊断已被后续编辑取代。")
                    }
                    Ok(Err(error)) if error.code == "LSP_NO_SERVER" => {}
                    Ok(Err(error)) => result
                        .content
                        .push_str(&format!("\nLSP 诊断暂不可用：{error}")),
                    Err(_) => result.content.push_str("\nLSP 诊断尚未完成"),
                }
            }
        }
        let mut content = result.content;
        let mut structured_content = result.structured_content;
        let mut structured_artifact = None;
        if let Some(value) = &structured_content {
            let bytes = serde_json::to_vec(value).map_err(internal)?;
            if bytes.len() > 64 * 1024 {
                let hash = self.store.put_blob(&bytes).await?;
                structured_artifact = Some(ArtifactMetadata {
                    hash,
                    name: format!("{}-structured.json", call.name),
                    media_type: "application/json".into(),
                    size: u32::try_from(bytes.len()).unwrap_or(u32::MAX),
                });
                structured_content = None;
            }
        }
        let result_diff = result.diff;
        // edit/write 结果事件带上文件路径（结果事件无 arguments，前端展示行级差异卡需要）。
        let result_path = if call.name.as_str() == "edit" || call.name.as_str() == "write" {
            call.arguments.get("path").cloned().unwrap_or(Value::Null)
        } else {
            Value::Null
        };
        let mut artifact = None;
        if content.len() > 64 * 1024 {
            let hash = self.store.put_blob(content.as_bytes()).await?;
            artifact = Some(ArtifactMetadata {
                hash: hash.clone(),
                name: format!("{}-output.txt", call.name),
                media_type: "text/plain; charset=utf-8".into(),
                size: content.len() as u32,
            });
            let preview = content.chars().take(12000).collect::<String>();
            content =
                format!("{preview}\n\n[完整输出 artifact:{hash}；使用 read_artifact 分块读取]");
        }
        // 外部工具（MCP）返回的图片：保存为会话附件并在结果文本中登记，字节不进入模型上下文。
        let mut tool_images = Vec::new();
        if !result.images.is_empty() {
            let (metas, note) = self.settle_tool_images(&call.name, &result.images).await?;
            content.push_str(&note);
            tool_images = metas;
        }
        self.append(
            session,
            "tool.result",
            json!({
                "callId": call.id,
                "name": call.name,
                "content": content,
                "structuredContent": structured_content,
                "structuredContentArtifact": structured_artifact,
                "isError": result.is_error,
                "status": status,
                "artifact": artifact,
                "diff": result_diff,
                "path": result_path,
                "escalated": result.escalated,
                "images": tool_images,
            }),
        )
        .await?;
        if let Some(ready) = lsp_late_ready {
            let _ = ready.send(());
        }
        Ok(contexts)
    }
    /// 压缩会话投影：清洗 replay/reasoning → 摘要请求 → 校验 → 落 `compaction.summary`。
    /// 原始事件保留；投影在 compaction.summary 处重置（见 [`project_messages`]）。
    /// 返回原始回答供调用方记账（自动压缩计入回合预算，手动压缩由宿主决定语义）。
    pub async fn compact_projection(
        &self,
        session: &str,
        provider: Arc<dyn ModelProvider>,
        cancel: CancellationToken,
        trigger: CompactionTrigger,
    ) -> AppResult<ModelAnswer> {
        let events = self.store.events(session, 0).await?;
        let mut messages = project_messages(&events);
        for message in &mut messages {
            message.replay = None;
            message.reasoning.clear();
        }
        let request = vec![
            ModelMessage::system(
                "请用中文总结会话目标、已完成工作、关键事实、未完成事项和工具执行结果。保留继续任务所需信息，不编造。",
            ),
            ModelMessage::user(serde_json::to_string(&messages).map_err(internal)?),
        ];
        let mut timing = RequestTiming::start(session, "compact");
        let sink = timing.wrap_sink(Arc::new(|_| {}));
        let result = timing
            .scope(provider.complete(request, vec![], cancel.clone(), sink))
            .await;
        timing.finish(&result, None);
        let answer = result?;
        if cancel.is_cancelled() {
            return Err(cancelled());
        }
        if answer.content.trim().is_empty() || !answer.calls.is_empty() {
            return Err(AppError::new(
                "COMPACTION_INVALID",
                "模型没有返回有效纯文本摘要",
            ));
        }
        self.append(
            session,
            "compaction.summary",
            json!({
                "content": answer.content,
                "throughSeq": events.last().map(|e| e.seq.clone()),
                "trigger": trigger.as_str(),
            }),
        )
        .await?;
        Ok(answer)
    }
    pub async fn fork(&self, id: &str, until_seq: Option<&str>) -> AppResult<SessionInfo> {
        let _boundary = self.session_boundary(id).await;
        let original = self.store.session(id).await?;
        let mut events = self.store.events(id, 0).await?;
        if let Some(bound) = until_seq {
            let bound = bound.parse::<i64>().map_err(|_| {
                AppError::new("INVALID_ARGUMENT", format!("无效的分叉边界序号：{bound}"))
            })?;
            // 截至「该回合结束」分叉：丢弃边界之后的事件；序号异常的事件按不复制处理。
            events.retain(|event| {
                event
                    .seq
                    .parse::<i64>()
                    .map(|seq| seq <= bound)
                    .unwrap_or(false)
            });
        }
        self.replay_into_new_session(&original, events, format!("{} · 副本", original.title))
            .await
    }

    /// 侧聊派生（/side）：复制父会话历史作为模型参考背景，但界面从空白开始——
    /// 复制事件后补齐未结算的工具调用、追加合成说明消息与继承边界（`side.boundary`，
    /// 封口式：`afterSeq` 记自身位置），登记父子关系并把侧聊挂到父会话名下（列表据此
    /// 隐藏，经父会话的子代理入口切回）。
    ///
    /// 父会话回合运行中也能派生：拿不到会话边界锁时按当前已持久化快照复制，
    /// 未闭合回合会在说明消息里标注，主会话回合不受影响。
    pub async fn fork_as_side(&self, id: &str) -> AppResult<SessionInfo> {
        if self.parent_of(id).is_some() {
            return Err(AppError::new(
                "AGENT_SCOPE",
                "当前会话已是子会话，不能再派生侧聊；请回到主会话操作",
            ));
        }
        // 回合运行中派生不阻塞：拿不到会话边界锁说明父会话正在执行回合，
        // 直接按当前已持久化快照复制（未结算的工具调用在下面补齐）。
        let _boundary = self.try_session_boundary(id);
        if self.parent_of(id).is_some() {
            return Err(AppError::new(
                "AGENT_SCOPE",
                "当前会话已是子会话，不能再派生侧聊；请回到主会话操作",
            ));
        }
        let original = self.store.session(id).await?;
        let events = self.store.events(id, 0).await?;
        // 快照可能截在回合中间（父会话正在运行）：未闭合回合要在说明消息里标注，
        // 未结算的工具调用要补保守结果——否则投影出的请求带着没有结果的 tool_calls。
        let unfinished = unfinished_turn(&events);
        let unsettled_calls = unsettled_tool_calls(&events);
        let title = self.next_side_title(&original).await?;
        let side = self
            .replay_into_new_session(&original, events, title)
            .await?;
        self.settle_inherited_tool_calls(&side.id, unsettled_calls)
            .await?;
        // 说明消息属于"继承包"，先落；边界事件随后封口，`afterSeq` 记自身位置，
        // 界面时间线按 `seq > afterSeq` 取段——继承历史、说明消息与边界一并隐藏。
        let notice = self
            .append(
                &side.id,
                "user.message",
                json!({
                    "content": inherited_notice(unfinished),
                    "source": "side_inherited",
                }),
            )
            .await?;
        let seal = notice.seq.parse::<i64>().map_err(internal)? + 1;
        self.append(
            &side.id,
            "side.boundary",
            json!({"afterSeq": seal.to_string()}),
        )
        .await?;
        self.adopt_child(id, &side.id)?;
        // 侧聊继承父会话的审批策略，避免策略在侧聊处失效。
        if let Some(policy) = self.approval_policy(id) {
            self.set_approval_policy(&side.id, Some(policy));
        }
        self.append(
            id,
            "subagent.created",
            json!({"sessionId": side.id, "source": "side"}),
        )
        .await?;
        Ok(side)
    }

    /// 侧聊继承包里的未结算工具调用补一条保守结果：父会话回合仍在进行中，本侧聊不等它，
    /// 与恢复路径的「执行中断」结果同形（`isError` + `status:"unknown"`，不伪造成功）。
    async fn settle_inherited_tool_calls(
        &self,
        session: &str,
        calls: Vec<(Value, bool)>,
    ) -> AppResult<()> {
        for (call, has_call_event) in calls {
            if !has_call_event {
                self.append(session, "tool.call", call.clone()).await?;
            }
            self.append(
                session,
                "tool.result",
                json!({
                    "callId": call["id"],
                    "name": call["name"],
                    "content": "父会话回合仍在进行中，本侧聊未等待该调用结算；外部操作是否完成未知，未自动重试。",
                    "isError": true,
                    "status": "unknown",
                }),
            )
            .await?;
        }
        Ok(())
    }

    /// 重复派生时按已占用标题递增编号：`· 侧聊`、`· 侧聊 2`、`· 侧聊 3`……
    async fn next_side_title(&self, original: &SessionInfo) -> AppResult<String> {
        let taken: Vec<String> = self
            .store
            .sessions(Some(&original.workspace_id))
            .await?
            .into_iter()
            .map(|info| info.title)
            .collect();
        let base = format!("{} · 侧聊", original.title);
        if !taken.contains(&base) {
            return Ok(base);
        }
        for n in 2.. {
            let candidate = format!("{} · 侧聊 {n}", original.title);
            if !taken.contains(&candidate) {
                return Ok(candidate);
            }
        }
        unreachable!("标题编号不可能无限占用")
    }

    /// 把 `events` 逐条重放进新建会话（继承原会话固化的执行位置）；复制出的
    /// `subagent.created` 打 historyOnly 标记，防止重启时把历史登记当成活跃父子关系重建。
    /// worktree 位置由新会话首个 turn 懒建自己的 worktree（不在命令内写工作区记录，
    /// 避免与回合租约冲突）。
    async fn replay_into_new_session(
        &self,
        original: &SessionInfo,
        events: Vec<SessionEvent>,
        title: String,
    ) -> AppResult<SessionInfo> {
        let mode = if original.workspace_id.is_empty() {
            original.execution_mode
        } else {
            Some(self.workspaces.resolved_mode(
                &original.workspace_id,
                &original.id,
                original.execution_mode,
            )?)
        };
        let fork = self
            .store
            .create_session_with_mode(&original.workspace_id, &title, mode)
            .await?;
        for e in events {
            let mut data = e.data;
            if e.kind == "subagent.created" {
                data["historyOnly"] = json!(true);
            }
            self.store.append(&fork.id, &e.kind, data).await?;
        }
        Ok(fork)
    }
}

fn arg<'a>(v: &'a Value, key: &str) -> AppResult<&'a str> {
    v.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| AppError::new("TOOL_ARGUMENTS", format!("缺少字符串字段 {key}")))
}
/// Diagnostics quiet window after the latest push or sync; hard cap for push storms.
const LSP_DIAGNOSTICS_IDLE: std::time::Duration = std::time::Duration::from_secs(3);
const LSP_DIAGNOSTICS_CAP: std::time::Duration = std::time::Duration::from_secs(120);
/// Model-facing positions are 1-based; LSP is 0-based. Zero passes through unchanged.
fn lsp_scope(workspace: &str, exec: &ExecContext) -> String {
    let key = format!(
        "{}\0{}\0{}\0{:?}",
        workspace,
        exec.root.display(),
        exec.capability_id,
        exec.mode
    );
    uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_OID, key.as_bytes()).to_string()
}

fn lsp_position(v: &Value, key: &str) -> AppResult<u32> {
    let value = v[key]
        .as_u64()
        .ok_or_else(|| AppError::new("TOOL_ARGUMENTS", format!("缺少数值字段 {key}")))?;
    u32::try_from(value.saturating_sub(1))
        .map_err(|_| AppError::new("TOOL_ARGUMENTS", format!("无效 {key}")))
}
fn lsp_normalize_positions(value: &mut Value) {
    match value {
        Value::Object(object) => {
            let is_range = ["start", "end"].iter().all(|key| {
                object
                    .get(*key)
                    .is_some_and(|pos| pos["line"].is_u64() && pos["character"].is_u64())
            });
            if is_range {
                for key in ["start", "end"] {
                    for coordinate in ["line", "character"] {
                        if let Some(number) = object[key][coordinate].as_u64() {
                            object[key][coordinate] = json!(number.saturating_add(1));
                        }
                    }
                }
            }
            for child in object.values_mut() {
                lsp_normalize_positions(child);
            }
        }
        Value::Array(items) => {
            for item in items {
                lsp_normalize_positions(item);
            }
        }
        _ => {}
    }
}
fn lsp_text(mut result: Value) -> AppResult<String> {
    if result.is_null() {
        Ok("无结果".into())
    } else {
        lsp_normalize_positions(&mut result);
        serde_json::to_string(&result).map_err(internal)
    }
}
fn internal(e: impl std::fmt::Display) -> AppError {
    AppError::new("RUNTIME", e.to_string())
}
/// 同步文件 IO 移入 tokio 阻塞线程池：并发段的磁盘读取/目录遍历真正多线程并行，
/// 且不挤占 async 工作线程（串行单工具路径同样受益）。
async fn blocking_io<T: Send + 'static>(
    f: impl FnOnce() -> AppResult<T> + Send + 'static,
) -> AppResult<T> {
    tokio::task::spawn_blocking(f).await.map_err(internal)?
}
/// 单个调用的准备结果：钩子/校验完成后的调用、审批需求与准备期失败。
struct PreparedCall {
    call: ToolCall,
    needs_approval: bool,
    force_approval: bool,
    failure: Option<AppError>,
}
/// 无法解析的工具参数在执行前生成的可恢复错误：预览模型实际发送的内容，
/// 帮助其在下一轮修正后重试。
fn unparsed_tool_arguments_error(tool: &str, raw: &str) -> AppError {
    const PREVIEW_CHARS: usize = 200;
    let total = raw.chars().count();
    let preview: String = raw.chars().take(PREVIEW_CHARS).collect();
    let range = if total > PREVIEW_CHARS {
        format!("前 {PREVIEW_CHARS} 字符，共 {total} 字符")
    } else {
        format!("共 {total} 字符")
    };
    AppError::new(
        "TOOL_ARGUMENTS",
        format!(
            "工具 {tool} 的参数无法解析为 JSON（{range}）：{preview}。常见原因：路径反斜杠未转义、控制字符未转义或输出被截断；请用合法 JSON 重新调用。"
        ),
    )
}
/// shell 前台转后台所需的最小元数据（input 移动进工具体前提取）。
struct HandoffMeta {
    session: String,
    workspace: String,
    command: String,
}
/// 工具执行守卫：子 token 取消、执行时限与工具体竞速；取消/超时先中断并等待收尾。
/// shell 到达时限不取消：解除回合取消链接并转为受管后台任务继续执行
///（见 handoff_shell_to_background）；其余工具超时取消并结算 TOOL_TIMEOUT。
async fn run_tool_guarded(runtime: Arc<Runtime>, input: ToolExecution) -> AppResult<ToolResult> {
    if !input.workspace.is_empty() && !runtime.session_plan_get(&input.session).await? {
        crate::hook_trust::HookTrustService::new(runtime.store.clone())
            .require_trust(&input.exec.root)
            .await?;
    }
    let is_ask = input.call.name == "ask_user";
    let is_shell = !is_ask && input.call.name == "shell";
    let turn_cancel = input.cancel.clone();
    // ask_user 挂起等待用户答复，与审批同享 600 秒等待上限；其余工具按配置时限执行
    //（KV 读取失败时回退缺省值，不让配置故障打断工具执行）。
    let tool_limit = if is_ask {
        ASK_WAIT_SECS
    } else {
        runtime
            .tool_timeout_secs()
            .await
            .unwrap_or(DEFAULT_TOOL_TIMEOUT_SECS)
    };
    let handoff_meta = is_shell.then(|| HandoffMeta {
        session: input.session.clone(),
        workspace: input.workspace.clone(),
        command: input
            .call
            .arguments
            .get("command")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
    });
    // shell 用独立执行令牌 + 链接任务：转后台前回合取消传播到执行；
    // 解除链接（unlink）后任务只受 background_cancel 与宿主停机管理。
    // 非 shell 沿用子令牌语义。工具体用 Box 装箱以便转后台时整体移入独立任务。
    let (exec_cancel, unlink) = if is_shell {
        let exec_cancel = CancellationToken::new();
        let unlink = CancellationToken::new();
        let tc = turn_cancel.clone();
        let ec = exec_cancel.clone();
        let ul = unlink.clone();
        tokio::spawn(async move {
            tokio::select! {
                _ = tc.cancelled() => ec.cancel(),
                _ = ul.cancelled() => {}
            }
        });
        (exec_cancel, unlink)
    } else {
        (turn_cancel.child_token(), CancellationToken::new())
    };
    let mut work = runtime.clone().execute_tool_owned(ToolExecution {
        cancel: exec_cancel.clone(),
        ..input
    });
    tokio::select! {
        _ = turn_cancel.cancelled() => {
            unlink.cancel(); exec_cancel.cancel();
            let _ = work.await;
            Err(cancelled())
        },
        _ = tokio::time::sleep(std::time::Duration::from_secs(tool_limit)), if !is_shell => {
            unlink.cancel(); exec_cancel.cancel();
            let _ = work.await;
            Err(AppError::new("TOOL_TIMEOUT", "工具超过执行时限"))
        },
        _ = tokio::time::sleep(std::time::Duration::from_secs(tool_limit)), if is_shell => {
            unlink.cancel();
            if turn_cancel.is_cancelled() {
                exec_cancel.cancel();
                let _ = work.await;
                return Err(cancelled());
            }
            // work 仍借用 runtime，转后台任务另持独立 Arc。
            handoff_shell_to_background(runtime.clone(), handoff_meta.unwrap(), work, exec_cancel, tool_limit).await
        },
        r = &mut work => {
            unlink.cancel();
            r
        },
    }
}
/// shell 前台到限转后台：不取消、不重跑——已在执行的工具体原样移入独立任务继续跑。
/// 登记后台注册表并落 job.started/job.finished 事件（与 background_run 同形），
/// 立即向模型返回任务 id；命令审批沿用本调用前已通过的裁决，无需新审批。
async fn handoff_shell_to_background(
    runtime: Arc<Runtime>,
    meta: HandoffMeta,
    work: std::pin::Pin<Box<dyn std::future::Future<Output = AppResult<ToolResult>> + Send>>,
    token: CancellationToken,
    limit_secs: u64,
) -> AppResult<ToolResult> {
    let id = harness_contracts::new_id();
    runtime
        .jobs
        .register(id.clone(), meta.session.clone(), token.clone());
    runtime
        .append(
            &meta.session,
            "job.started",
            json!({"id":id,"command":meta.command,"status":"running"}),
        )
        .await?;
    let sid = meta.session.clone();
    let job = id.clone();
    let wid = meta.workspace.clone();
    tokio::spawn(async move {
        // 工作区共享租约与回合租约（共享锁）共存；回合结束后仍保证与差异同步互斥。
        // 独占占用（同步进行中）短暂重试，仍失败则按失败结算，不放弃互斥保证。
        let mut lease = None;
        if !wid.is_empty() {
            let mut acquire_err = None;
            for _ in 0..20 {
                match runtime.workspaces.acquire(&wid) {
                    Ok(l) => {
                        lease = Some(l);
                        break;
                    }
                    Err(e) if e.code == "BUSY" => acquire_err = Some(e),
                    Err(e) => {
                        acquire_err = Some(e);
                        break;
                    }
                }
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
            if lease.is_none() {
                let error = acquire_err.unwrap_or_else(|| {
                    AppError::new("WORKSPACE_BUSY", "后台任务无法取得工作区运行租约")
                });
                let _ = runtime
                    .append(
                        &sid,
                        "job.finished",
                        json!({"id":job,"status":"failed","error":error}),
                    )
                    .await;
                runtime.jobs.remove(&job);
                return;
            }
        }
        let result = work.await;
        let status = if token.is_cancelled() {
            "cancelled"
        } else {
            match &result {
                Ok(r) if !r.is_error => "completed",
                _ => "failed",
            }
        };
        // shell 结果 content 即 ProcessOutput JSON；解析失败时按纯文本降级进 stdout。
        let payload = match result {
            Ok(r) => {
                let output = serde_json::from_str::<Value>(&r.content)
                    .unwrap_or_else(|_| json!({"stdout": r.content}));
                json!({"id":job,"status":status,"output":output})
            }
            Err(error) => json!({"id":job,"status":status,"error":error}),
        };
        let _ = runtime.append(&sid, "job.finished", payload).await;
        drop(lease);
        runtime.jobs.remove(&job);
    });
    Ok(ToolResult {
        structured_content: None,
        content: format!(
            "前台执行达到 {limit_secs} 秒上限，命令已转入后台任务 {id} 继续运行；用 background_status 查询进度与结果，background_cancel 可取消。"
        ),
        is_error: false,
        diff: None,
        escalated: false,
        images: Vec::new(),
    })
}
/// ask_user 挂起等待上限（秒）：与审批 600 秒兜底一致。
const ASK_WAIT_SECS: u64 = 600;
/// 无人在场/超时的统一自动结算答复：提问失败不摧毁回合。
fn unattended_answer() -> AskAnswer {
    AskAnswer::unattended()
}
/// ask.resolved 事件 data。
fn resolved_value(id: &str, answer: &AskAnswer) -> Value {
    json!({"id":id,"answer":answer.text,"source":answer.source})
}
/// 给模型的 tool result 文本：区分选项选择、自由输入与无人在场结算。
fn answer_text(answer: &AskAnswer, request: &AskRequest) -> String {
    match answer.source {
        AskSource::Selected => {
            let description = request
                .options
                .iter()
                .find(|o| o.label == answer.text)
                .and_then(|o| o.description.as_deref())
                .map(|d| format!("（{d}）"))
                .unwrap_or_default();
            format!("用户选择了「{}」{description}", answer.text)
        }
        AskSource::Text => format!("用户答复：{}", answer.text),
        AskSource::Unattended => "当前无用户在场（未答复），请基于现有信息自行决策并继续。".into(),
        AskSource::Timeout => "等待答复超时，请基于现有信息自行决策并继续。".into(),
    }
}
// This is intentionally independent of approval exemption. Unknown and third-party
// tools, even those declaring no approval, cannot execute in plan mode. The trusted
// read-only orchestration set below is the only extension exception (same-named
// registration by a third party follows the existing plugin trust model).
fn plan_safe_tool(name: &str) -> bool {
    matches!(
        name,
        "read"
            | "read_artifact"
            | "list_files"
            | "search"
            | "ask_user"
            | "plan_write"
            | "plan_exit"
            // 子代理调研闭环：spawn 仅创建会话记录并强制子会话只读；status/wait 纯只读；
            // interrupt 仅作用于本会话直属子代理。agent_send/agent_fork 不放行。
            | "agent_spawn"
            | "agent_status"
            | "agent_interrupt"
            | "agent_wait"
    )
}
/// 工具批次并发安全白名单：显式能力声明，不凭名称推断。
/// 逐项审计依据（纯只读、无外部副作用、无交互、不依赖批次内其他调用结果）：
/// - `read`：读副本文件并登记 read-before-edit 状态，登记为良性竞争（同文件并发读取内容一致）；
/// - `list_files` / `search`：只读目录遍历与内容搜索；
/// - `read_artifact`：分块读会话附件/溢出输出 blob。
///
/// LSP、MCP、插件、自定义、shell、web_fetch、写类与交互类工具均默认串行；
/// 外部工具需经 `ExternalTool::concurrency_safe` 显式声明才可进入并发段。
fn concurrency_safe_tool(name: &str) -> bool {
    matches!(name, "read" | "list_files" | "search" | "read_artifact")
}
/// 计划模式工具准入：内置只读白名单之外，shell 仅放行可静态证明只读的命令。
/// 提权请求（escalate）一律拒绝；这是独立于审批档位的硬边界。
fn plan_tool_allowed(name: &str, arguments: &Value) -> bool {
    if plan_safe_tool(name) {
        return true;
    }
    name == "shell"
        && arguments["escalate"].as_bool() != Some(true)
        && read_only_shell_command(arguments["command"].as_str().unwrap_or_default())
}
/// 拒绝文案按原因区分，帮助模型理解下一步可做什么。
fn plan_denial_reason(name: &str, arguments: &Value) -> &'static str {
    if name == "shell" && arguments["escalate"].as_bool() == Some(true) {
        "计划模式不允许提权执行 shell 命令"
    } else if name == "shell" {
        "计划模式 shell 仅允许只读命令（git 查询、文件查看与列表、搜索、系统信息），写文件、重定向、安装、构建均被拒绝"
    } else {
        "计划模式只允许安全读取和记录计划"
    }
}
fn requires_approval(name: &str) -> bool {
    !matches!(
        name,
        "read"
            | "read_artifact"
            | "list_files"
            | "search"
            | "LSP"
            | "lsp_diagnostics"
            | "lsp_hover"
            | "lsp_definition"
            | "lsp_references"
            | "lsp_symbols"
            | "todo_write"
            | "memory_write"
            | "plan_write"
            | "plan_exit"
            | "goal_write"
            | "agent_status"
            | "ask_user"
    )
}
fn workspace_context(
    workspace: &str,
    root: &Path,
    exec: &ExecContext,
    skills_catalog: &str,
    global_agents: &str,
    memory: &str,
) -> AppResult<String> {
    let mut context = match exec.mode {
        // 无项目会话（workspace_id 哨兵空串）：执行根为会话独立工作目录，无项目同步语义。
        ExecutionMode::Replica if workspace.is_empty() => format!(
            "你是本地开发助手。这是一个无项目会话：执行根为宿主创建的独立工作目录 {}，不关联任何项目，改动直接保留在该目录，没有同步审阅流程。文件工具只接受相对路径。先读取再编辑。",
            root.display()
        ),
        ExecutionMode::Replica => format!(
            "你是本地开发助手。执行根为隔离工作副本 {}。文件工具只接受相对路径。先读取再编辑，原项目变更需用户在差异界面单独确认。",
            root.display()
        ),
        ExecutionMode::Direct => format!(
            "你是本地开发助手。执行根为源项目目录 {}，你的文件编辑直接写入源项目，没有隔离副本或 worktree。文件工具只接受相对路径，先读取再编辑。shell 命令以宿主权限执行，受审批策略约束；git 命令会真实影响当前分支与工作区。",
            root.display()
        ),
        ExecutionMode::Worktree => format!(
            "你是本地开发助手。执行根为源项目的 worktree 分支 {}（路径 {}），你的编辑直接生效于该分支工作区。worktree 已由宿主创建，无需自行 git worktree add。主仓 .git 与 main 工作区不可直接写入，commit/push 等操作用 shell 执行 git 命令，被沙箱拦截时会触发提权审批。文件工具只接受相对路径。先读取再编辑。",
            exec.branch.as_deref().unwrap_or("?"),
            root.display()
        ),
    };
    // 全局指令：数据目录下的 AGENTS.md（调用点已渲染段落并截断），先于项目级注入。
    if !global_agents.is_empty() {
        context.push_str(global_agents);
    }
    for path in ["AGENTS.md", "CLAUDE.md"] {
        if let Ok(text) = harness_platform::read_file(root, path) {
            context.push_str(&format!(
                "\n\n{path}:\n{}",
                text.chars().take(32000).collect::<String>()
            ));
        }
    }
    // 工作区记忆：项目级指令之后、技能 catalog 之前。
    if !memory.is_empty() {
        context.push_str(memory);
    }
    if !skills_catalog.is_empty() {
        context.push_str("\n\n");
        context.push_str(skills_catalog);
    }
    Ok(context)
}
/// 侧聊继承说明消息：父会话回合仍在进行中时额外标注快照截断位置。
fn inherited_notice(unfinished_turn: bool) -> &'static str {
    if unfinished_turn {
        "以上对话继承自父会话，仅供你参考背景。父会话当前回合仍在进行中，其后续进展不在本历史中。请不要主动延续父会话的进行中工作，只回答我在本侧聊中提出的新问题；除非我在本侧聊中明确提出，不要修改工作区文件。"
    } else {
        "以上对话继承自父会话，仅供你参考背景。请不要主动延续父会话的进行中工作，只回答我在本侧聊中提出的新问题；除非我在本侧聊中明确提出，不要修改工作区文件。"
    }
}

/// 快照末尾是否存在未闭合回合：最后一个 `turn.start` 晚于最后一个 `turn.end`。
/// 父会话回合运行中派生侧聊时，快照正截在这样的位置。
fn unfinished_turn(events: &[SessionEvent]) -> bool {
    let start = events.iter().rposition(|e| e.kind == "turn.start");
    let end = events.iter().rposition(|e| e.kind == "turn.end");
    match (start, end) {
        (Some(start), Some(end)) => start > end,
        (Some(_), None) => true,
        (None, _) => false,
    }
}

/// 未结算的工具调用：`assistant.message.toolCalls` 中缺少 `tool.result` 的调用，
/// 并标注该调用是否已有独立的 `tool.call` 事件（与恢复路径一致，缺则补）。
fn unsettled_tool_calls(events: &[SessionEvent]) -> Vec<(Value, bool)> {
    let settled: HashSet<&str> = events
        .iter()
        .filter(|e| e.kind == "tool.result")
        .filter_map(|e| e.data["callId"].as_str())
        .collect();
    let announced: HashSet<&str> = events
        .iter()
        .filter(|e| e.kind == "tool.call")
        .filter_map(|e| e.data["id"].as_str())
        .collect();
    let mut seen = HashSet::new();
    let mut calls = Vec::new();
    for call in events
        .iter()
        .filter(|e| e.kind == "assistant.message")
        .flat_map(|e| e.data["toolCalls"].as_array().into_iter().flatten())
    {
        if let Some(id) = call["id"].as_str()
            && !settled.contains(id)
            && seen.insert(id.to_owned())
        {
            calls.push((call.clone(), announced.contains(id)));
        }
    }
    calls
}

pub fn project_messages(events: &[SessionEvent]) -> Vec<ModelMessage> {
    project_turn(events).0
}
/// 投影为消息序列，并返回用户消息附件的图片候选（消息下标, 附件元数据）；
/// 是否为图片由字节嗅探在结算时判断（旧附件 media_type 可能是 octet-stream）。
pub fn project_turn(
    events: &[SessionEvent],
) -> (Vec<ModelMessage>, Vec<(usize, ArtifactMetadata)>) {
    let mut system = String::new();
    let mut history = Vec::new();
    let mut image_sources = Vec::<(usize, ArtifactMetadata)>::new();
    let mut pending_tools = HashSet::<String>::new();
    let mut deferred_lsp = Vec::<String>::new();
    let mut lsp_events = Vec::<(u64, String)>::new();
    for e in events {
        let content = || e.data["content"].as_str().unwrap_or("").to_owned();
        match e.kind.as_str() {
            "context.snapshot" => system = content(),
            "user.message" => {
                let mut message = content();
                if let Some(attachments) = e.data["attachments"].as_array() {
                    for artifact in attachments {
                        if let Ok(meta) =
                            serde_json::from_value::<ArtifactMetadata>(artifact.clone())
                        {
                            message.push_str(&format!("\n附件：{} ({}，{}字节)，hash={}。使用 read_artifact(hash,offset,length) 读取；文本为UTF-8，二进制为base64。支持图片输入的模型会同时以原生图片收到图片附件。",meta.name,meta.media_type,meta.size,meta.hash));
                            image_sources.push((history.len() + 1, meta));
                        }
                    }
                }
                // 引用包成 quote 标签放在正文前：单条不带 index，多条全部从 1 编号。
                let quotes: Vec<&str> = e.data["quotes"]
                    .as_array()
                    .map(|a| a.iter().filter_map(|q| q.as_str()).collect())
                    .unwrap_or_default();
                if !quotes.is_empty() {
                    let mut quoted = String::new();
                    for (index, quote) in quotes.iter().enumerate() {
                        if quotes.len() > 1 {
                            quoted.push_str(&format!("<quote index=\"{}\">\n", index + 1));
                        } else {
                            quoted.push_str("<quote>\n");
                        }
                        quoted.push_str(quote);
                        quoted.push_str("\n</quote>\n");
                    }
                    quoted.push('\n');
                    quoted.push_str(&message);
                    message = quoted;
                }
                history.push(ModelMessage::user(message));
            }
            "turn.resume" => history.push(ModelMessage::user(content())),
            "skill.loaded" => history.push(ModelMessage::user(format!(
                "<skill name=\"{}\" path=\"{}\">\n{}\n</skill>",
                e.data["name"].as_str().unwrap_or(""),
                e.data["path"].as_str().unwrap_or(""),
                content()
            ))),
            "plugin.context" | "hook.context" => history.push(ModelMessage::user(content())),
            "lsp.diagnostic" => {
                if let Ok(seq) = e.seq.parse::<u64>() {
                    lsp_events.push((seq, content()));
                }
                if pending_tools.is_empty() {
                    history.push(ModelMessage::user(content()));
                } else {
                    deferred_lsp.push(content());
                }
            }
            "assistant.message" => {
                let tool_calls: Vec<ToolCall> =
                    serde_json::from_value(e.data["toolCalls"].clone()).unwrap_or_default();
                pending_tools.extend(tool_calls.iter().map(|call| call.id.clone()));
                history.push(ModelMessage {
                    role: MessageRole::Assistant,
                    content: content(),
                    reasoning: e.data["reasoning"].as_str().unwrap_or("").into(),
                    tool_calls,
                    replay: serde_json::from_value(e.data["replay"].clone()).unwrap_or(None),
                    ..Default::default()
                });
            }
            "tool.result" => {
                let call_id = e.data["callId"].as_str().unwrap_or("");
                history.push(ModelMessage::tool(
                    call_id,
                    content(),
                    e.data["isError"].as_bool().unwrap_or(false),
                ));
                pending_tools.remove(call_id);
                if pending_tools.is_empty() {
                    history.extend(deferred_lsp.drain(..).map(ModelMessage::user));
                }
            }
            "compaction.summary" => {
                history.clear();
                pending_tools.clear();
                deferred_lsp.clear();
                history.push(ModelMessage::user(content()));
                if let Some(through) = e.data["throughSeq"]
                    .as_str()
                    .and_then(|value| value.parse::<u64>().ok())
                {
                    lsp_events.retain(|(seq, _)| *seq > through);
                    history.extend(
                        lsp_events
                            .iter()
                            .map(|(_, text)| ModelMessage::user(text.clone())),
                    );
                } else {
                    lsp_events.clear();
                }
            }
            _ => {}
        }
    }
    let mut messages = vec![ModelMessage::system(system)];
    messages.extend(history);
    (messages, image_sources)
}
/// 单次请求携带图片的解码字节预算上限；保守默认，待实测后调整。
const IMAGE_BUDGET_BYTES: usize = 12 * 1024 * 1024;
/// 单张工具图片结算落库上限：与会话附件导入一致。
const IMAGE_SETTLE_MAX_BYTES: usize = 20 * 1024 * 1024;
/// 最新消息图片超预算的可恢复错误：提示压缩或单独发送，而不是静默丢弃。
fn image_budget_exceeded(name: &str, budget: usize) -> AppError {
    AppError::new(
        "IMAGE_BUDGET_EXCEEDED",
        format!(
            "图片「{name}」超过单请求图片预算（{} MiB），未随消息发送；请压缩图片或分条发送",
            (budget / (1024 * 1024)).max(1)
        ),
    )
}

impl Runtime {
    /// 把图片候选（[`project_turn`] 返回）水合为消息上的原生图片；预算内优先保留更新的图片。
    /// 作用域外、缺失或非图片的候选跳过（不阻断回合；文本附件说明仍在消息中）。
    pub async fn hydrate_images(
        &self,
        session: &str,
        messages: &mut [ModelMessage],
        sources: &[(usize, ArtifactMetadata)],
    ) -> AppResult<()> {
        self.hydrate_images_with_budget(session, messages, sources, IMAGE_BUDGET_BYTES)
            .await
    }
    /// 带显式预算的水合（测试与未来策略调整入口）。
    pub async fn hydrate_images_with_budget(
        &self,
        session: &str,
        messages: &mut [ModelMessage],
        sources: &[(usize, ArtifactMetadata)],
        budget: usize,
    ) -> AppResult<()> {
        let mut remaining = budget;
        let mut hydrated: HashMap<usize, Vec<MessageImage>> = HashMap::new();
        // 最新一条携带图片候选的用户消息受保护：其图片放不下预算时显式报错，
        // 避免用户刚发送的图片被静默丢弃而毫无感知；旧消息图片超预算仍按丢弃处理。
        let protected = sources.last().map(|(index, _)| *index);
        for (index, meta) in sources.iter().rev() {
            if remaining == 0 {
                if Some(*index) == protected {
                    return Err(image_budget_exceeded(&meta.name, budget));
                }
                break;
            }
            // 会话作用域校验：只接受本会话事件中登记过的附件。
            if self.artifact_metadata(session, &meta.hash).await.is_err() {
                continue;
            }
            let Ok(bytes) = self.store.blob(&meta.hash).await else {
                continue;
            };
            let Some(media_type) = sniff_image_media_type(&bytes) else {
                continue;
            };
            if bytes.len() > remaining {
                if Some(*index) == protected {
                    return Err(image_budget_exceeded(&meta.name, budget));
                }
                continue;
            }
            remaining -= bytes.len();
            hydrated.entry(*index).or_default().push(MessageImage {
                media_type: media_type.to_owned(),
                data: STANDARD.encode(&bytes),
            });
        }
        for (index, mut images) in hydrated {
            // 倒序收集后恢复附件原始顺序。
            images.reverse();
            if let Some(message) = messages.get_mut(index) {
                message.images = images;
            }
        }
        Ok(())
    }

    /// 请求前水合；失败（最新消息图片超预算）时先落 assistant.attempt 再返回，
    /// 时间线与调用方同时感知，而不是静默吞掉。
    async fn hydrate_or_report(
        &self,
        session: &str,
        request_id: &str,
        messages: &mut [ModelMessage],
        sources: &[(usize, ArtifactMetadata)],
    ) -> AppResult<()> {
        if let Err(error) = self.hydrate_images(session, messages, sources).await {
            self.append(
                session,
                "assistant.attempt",
                json!({"requestId":request_id,"content":"","reasoning":"","error":error}),
            )
            .await?;
            return Err(error);
        }
        Ok(())
    }

    /// 外部工具（MCP）返回图片的结算：解码、嗅探并落为内容寻址 blob。
    /// 返回（附件元数据, 附加到工具结果文本的说明行）；事件由结算方合并写入。
    pub async fn settle_tool_images(
        &self,
        tool: &str,
        images: &[ToolImage],
    ) -> AppResult<(Vec<ArtifactMetadata>, String)> {
        let mut metas = Vec::new();
        let mut note = String::new();
        for (ordinal, image) in images.iter().enumerate() {
            let Ok(bytes) = STANDARD.decode(image.data.as_bytes()) else {
                note.push_str("\n[MCP 图片保存失败：base64 数据无效]");
                continue;
            };
            if bytes.len() > IMAGE_SETTLE_MAX_BYTES {
                note.push_str("\n[MCP 图片保存失败：超过 20MiB 上限]");
                continue;
            }
            let hash = self.store.put_blob(&bytes).await?;
            let media_type = sniff_image_media_type(&bytes)
                .map(str::to_owned)
                .unwrap_or_else(|| {
                    if image.media_type.starts_with("image/") {
                        image.media_type.clone()
                    } else {
                        "application/octet-stream".to_owned()
                    }
                });
            let extension = match media_type.as_str() {
                "image/jpeg" => ".jpg",
                "image/png" => ".png",
                "image/gif" => ".gif",
                "image/webp" => ".webp",
                "image/bmp" => ".bmp",
                _ => ".bin",
            };
            metas.push(ArtifactMetadata {
                hash: hash.clone(),
                name: format!("{tool}-image-{}{extension}", ordinal + 1),
                media_type: media_type.clone(),
                size: bytes.len() as u32,
            });
            note.push_str(&format!(
                "\n[MCP 图片已保存为会话附件 artifact:{hash}（{media_type}，{}字节）；可用 read_artifact 读取]",
                bytes.len()
            ));
        }
        Ok((metas, note))
    }
}
/// 从事件流提取最近一次模型请求的总输入 token（压缩点后重置为 None）。
/// 请求前自动压缩的阈值检查使用：上下文占用 = 全部输入（含缓存读），口径见 [`total_input_tokens`]。
pub(crate) fn last_input_tokens(events: &[SessionEvent]) -> AppResult<Option<u64>> {
    for event in events.iter().rev() {
        match event.kind.as_str() {
            "compaction.summary" => return Ok(None),
            "assistant.message" => {
                let usage = &event.data["usage"];
                if usage.is_null() {
                    continue;
                }
                // 用量不可识别时无法估算上下文占用：跳过本次压缩估算，回合继续运行。
                return Ok(total_input_tokens(usage).ok());
            }
            _ => {}
        }
    }
    Ok(None)
}
/// 压缩触发来源：手动 `/compact`（宿主命令）或请求前自动压缩（阈值触发）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompactionTrigger {
    Manual,
    Auto,
}
impl CompactionTrigger {
    pub fn as_str(self) -> &'static str {
        match self {
            CompactionTrigger::Manual => "manual",
            CompactionTrigger::Auto => "auto",
        }
    }
}
/// todo_write 入参校验：每条待办必须提供非空 content、
/// 三态 status（pending | in_progress | completed）与非空 activeForm；空 items 合法（清空清单）。
fn validate_todo_arguments(args: &Value) -> AppResult<()> {
    let Some(items) = args.get("items").and_then(Value::as_array) else {
        return Err(AppError::new("TODO_INVALID", "缺少 items 待办清单数组"));
    };
    for item in items {
        let Some(item) = item.as_object() else {
            return Err(AppError::new("TODO_INVALID", "清单项必须是对象"));
        };
        let non_empty = |key: &str| {
            item.get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| AppError::new("TODO_INVALID", format!("清单项缺少非空 {key}")))
        };
        non_empty("content")?;
        let status = item
            .get("status")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::new("TODO_INVALID", "清单项缺少 status"))?;
        if !matches!(status, "pending" | "in_progress" | "completed") {
            return Err(AppError::new(
                "TODO_INVALID",
                "status 必须是 pending | in_progress | completed",
            ));
        }
        non_empty("activeForm")?;
    }
    Ok(())
}
pub fn builtin_tools() -> Vec<ToolDefinition> {
    fn def(name: &str, description: &str, properties: Value, required: &[&str]) -> ToolDefinition {
        ToolDefinition {
            name: name.into(),
            description: description.into(),
            parameters: json!({"type":"object","properties":properties,"required":required,"additionalProperties":false}),
        }
    }
    let s = json!({"type":"string"});
    vec![
        def(
            "read_artifact",
            "读取当前会话附件或完整工具输出，按字节偏移分块，单次最多32768字节；UTF-8文本或base64二进制",
            json!({"hash":s,"offset":{"type":"integer","minimum":0},"length":{"type":"integer","minimum":1,"maximum":32768}}),
            &["hash", "offset", "length"],
        ),
        def(
            "read",
            "读取隔离工作副本中的UTF-8文件",
            json!({"path":s}),
            &["path"],
        ),
        def(
            "write",
            "写入副本文件。已有文件必须先read，需用户审批",
            json!({"path":s,"content":s}),
            &["path", "content"],
        ),
        def(
            "edit",
            "唯一文本替换，必须先read，需用户审批",
            json!({"path":s,"oldText":s,"newText":s}),
            &["path", "oldText", "newText"],
        ),
        def("list_files", "列出副本文件，遵守ignore规则", json!({}), &[]),
        def(
            "search",
            "按字面字符串搜索文件",
            json!({"query":s}),
            &["query"],
        ),
        def(
            "shell",
            "在Windows系统写入沙箱内运行PowerShell命令，需审批；escalate为true时请求不带沙箱重跑（需审批）。前台达到时限（默认120秒）命令不中断，自动转为后台任务继续执行并以tool result返回任务id，用background_status查询结果、background_cancel取消",
            json!({"command":s,"escalate":{"type":"boolean"}}),
            &["command"],
        ),
        def(
            "web_fetch",
            "获取HTTP(S)文本，需审批",
            json!({"url":s}),
            &["url"],
        ),
        def(
            "todo_write",
            "记录待办清单。规则：一次只保留一条 in_progress，开工前先置为 in_progress，完成立即置为 completed；每次写入为全量快照，整体清空传空数组；避免重复或遗漏时先回顾现有清单。",
            json!({"items":{"type":"array","items":{"type":"object","properties":{"content":{"type":"string","minLength":1,"description":"任务描述（祈使句）"},"status":{"type":"string","enum":["pending","in_progress","completed"],"description":"任务状态"},"activeForm":{"type":"string","minLength":1,"description":"进行时标签（如「运行测试中」），in_progress 期间展示"}},"required":["content","status","activeForm"],"additionalProperties":false}}}),
            &["items"],
        ),
        def(
            "ask_user",
            "向用户提问并等待答复。options 提供候选项时用户可选择其中之一或自由输入；省略 options 为纯自由文本提问。仅在缺少用户决策无法继续时使用，无人在场环境下会自动以「无人在场」结算",
            json!({"question":s,"options":{"type":"array","items":{"type":"object","properties":{"label":s,"description":s},"required":["label"],"additionalProperties":false}}}),
            &["question"],
        ),
        def("plan_write", "记录计划", json!({"content":s}), &["content"]),
        def(
            "memory_write",
            "全量重写当前项目的工作区记忆索引（MEMORY.md）。只记录无法从代码推导的用户偏好、更正反馈与项目背景；条目一行一条；超过 64KiB 会被拒绝。无项目会话不可用",
            json!({"content":s}),
            &["content"],
        ),
        def(
            "plan_exit",
            "提交计划并请求用户明确批准；无人答复或拒绝时继续只读",
            json!({"content":s}),
            &["content"],
        ),
        def("goal_write", "记录目标", json!({"content":s}), &["content"]),
        def(
            "agent_spawn",
            "创建独立子代理并立即返回会话ID；可选modelId指定已配置模型，缺省继承当前模型",
            json!({"task":s,"title":s,"modelId":s}),
            &["task"],
        ),
        def(
            "agent_status",
            "列出当前会话创建的子代理状态",
            json!({}),
            &[],
        ),
        def(
            "agent_interrupt",
            "中断当前会话创建的子代理",
            json!({"sessionId":s}),
            &["sessionId"],
        ),
        def(
            "LSP",
            "使用语言服务器导航源码或查询诊断。operation 为 goToDefinition、findReferences、hover、documentSymbol、workspaceSymbol、goToImplementation、prepareCallHierarchy、incomingCalls、outgoingCalls 或 diagnostics；filePath 为项目相对路径，line 和 character 及返回位置均从 1 开始；workspaceSymbol 需要 query。",
            json!({"operation":{"type":"string","enum":["goToDefinition","findReferences","hover","documentSymbol","workspaceSymbol","goToImplementation","prepareCallHierarchy","incomingCalls","outgoingCalls","diagnostics"]},"filePath":s,"line":{"type":"integer","minimum":1},"character":{"type":"integer","minimum":1},"query":s,"includeDeclaration":{"type":"boolean"},"wait":{"type":"boolean"}}),
            &["operation"],
        ),
    ]
}
async fn fetch(url: &str, cancel: CancellationToken) -> AppResult<String> {
    let parsed = reqwest::Url::parse(url).map_err(internal)?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(AppError::new("URL_SCHEME", "仅支持HTTP(S)"));
    }
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .map_err(internal)?;
    let response = tokio::select! {_ =cancel.cancelled()=>return Err(cancelled()),r=client.get(parsed).send()=>r.map_err(internal)?.error_for_status().map_err(internal)?};
    let mut bytes = Vec::new();
    let mut stream = response.bytes_stream();
    use futures::StreamExt;
    while let Some(chunk) =
        tokio::select! {_=cancel.cancelled()=>return Err(cancelled()),c=stream.next()=>c}
    {
        bytes.extend_from_slice(&chunk.map_err(internal)?);
        if bytes.len() > 1024 * 1024 {
            return Err(AppError::new("FETCH_LIMIT", "响应超过1MiB"));
        }
    }
    Ok(String::from_utf8_lossy(&bytes).into())
}
struct ReplicaHost;
impl HostPolicy for ReplicaHost {
    fn http_get_cancelled(
        &self,
        _: &str,
        url: &str,
        cancel: CancellationToken,
    ) -> AppResult<String> {
        crate::plugin_ui::http_get(url, cancel)
    }
    fn read_file(&self, _: &str, root: &Path, path: &str) -> AppResult<String> {
        harness_platform::read_file(root, path)
    }
    fn write_file(&self, _: &str, root: &Path, path: &str, contents: &str) -> AppResult<()> {
        let _mutation = FILE_MUTATION.lock().unwrap();
        harness_platform::write_file(root, path, contents)
    }
}

#[cfg(test)]
mod lsp_scope_tests {
    use super::*;
    #[test]
    fn pending_edits_coalesce_and_new_changes_are_processed_before_removal() {
        let mut pending = LspPendingEdits::default();
        let key = (
            "scope".to_string(),
            "server".to_string(),
            "a.rs".to_string(),
        );
        let (first, _, _) = pending.enqueue(&key);
        assert!(first);
        let (first, revision, _) = pending.enqueue(&key);
        assert!(!first);
        let (first, _, _) = pending.enqueue(&key);
        assert!(!first);
        assert!(!pending.finish_if_current(&key, revision, Ok(None)));
        let latest = pending.revision(&key).unwrap();
        assert!(pending.finish_if_current(&key, latest, Ok(None)));
        assert!(pending.enqueue(&key).0);
    }
    #[test]
    fn replica_connections_are_separated_when_execution_roots_differ() {
        let first = ExecContext {
            root: PathBuf::from("C:/first"),
            mode: ExecutionMode::Replica,
            capability_id: "workspace".into(),
            branch: None,
        };
        let second = ExecContext {
            root: PathBuf::from("C:/second"),
            ..first.clone()
        };
        assert_ne!(
            lsp_scope("workspace", &first),
            lsp_scope("workspace", &second)
        );
    }
}

#[cfg(test)]
mod todo_write_tests {
    use super::*;

    fn todo_item_schema() -> Value {
        builtin_tools()
            .iter()
            .find(|tool| tool.name == "todo_write")
            .expect("todo_write 工具应存在")
            .parameters["properties"]["items"]["items"]
            .clone()
    }

    #[test]
    fn todo_write_schema_follows_claude_code_convention() {
        let item = todo_item_schema();
        assert_eq!(item["additionalProperties"], false);
        let required: Vec<&str> = item["required"]
            .as_array()
            .expect("条目应有 required")
            .iter()
            .map(|value| value.as_str().expect("required 应为字符串数组"))
            .collect();
        assert_eq!(required, ["content", "status", "activeForm"]);
        assert_eq!(
            item["properties"]["status"]["enum"],
            json!(["pending", "in_progress", "completed"])
        );
        assert_eq!(item["properties"]["content"]["type"], "string");
        assert_eq!(item["properties"]["activeForm"]["type"], "string");
    }

    #[test]
    fn validate_accepts_all_statuses_and_empty_list() {
        validate_todo_arguments(&json!({"items": [
            {"content": "写测试", "status": "completed", "activeForm": "编写测试中"},
            {"content": "跑构建", "status": "in_progress", "activeForm": "运行构建中"},
            {"content": "写文档", "status": "pending", "activeForm": "整理文档中"}
        ]}))
        .unwrap();
        // 空清单合法：用于整体清空。
        validate_todo_arguments(&json!({"items": []})).unwrap();
    }

    #[test]
    fn validate_rejects_missing_or_invalid_fields() {
        let rejected = |args: Value| {
            let error = validate_todo_arguments(&args).expect_err("非法输入应被拒绝");
            assert_eq!(error.code, "TODO_INVALID");
        };
        rejected(json!({}));
        rejected(json!({"items": {}}));
        rejected(json!({"items": ["x"]}));
        rejected(json!({"items": [{"status": "pending", "activeForm": "x"}]}));
        rejected(json!({"items": [{"content": "  ", "status": "pending", "activeForm": "x"}]}));
        rejected(json!({"items": [{"content": 1, "status": "pending", "activeForm": "x"}]}));
        rejected(json!({"items": [{"content": "a", "activeForm": "x"}]}));
        rejected(json!({"items": [{"content": "a", "status": "done", "activeForm": "x"}]}));
        rejected(json!({"items": [{"content": "a", "status": "pending"}]}));
        rejected(json!({"items": [{"content": "a", "status": "pending", "activeForm": ""}]}));
    }
}

/// 存档前置检查：会话树内仍在运行的活动原因判定（纯函数，便于单测）。
#[cfg(test)]
mod archive_busy_reasons_tests {
    use super::*;

    fn reasons(
        tree: &[&str],
        active: &[&str],
        pending: &[&str],
        jobs_running: usize,
    ) -> Vec<String> {
        let tree: Vec<String> = tree.iter().map(|id| (*id).to_string()).collect();
        let active: HashMap<String, CancellationToken> = active
            .iter()
            .map(|id| ((*id).to_string(), CancellationToken::new()))
            .collect();
        let pending: HashSet<String> = pending.iter().map(|id| (*id).to_string()).collect();
        tree_busy_reasons(&tree, &active, &pending, jobs_running)
    }

    #[test]
    fn idle_tree_reports_no_reasons() {
        assert!(reasons(&["s"], &[], &[], 0).is_empty());
    }

    #[test]
    fn running_turn_in_parent_or_child_reports_reason() {
        assert_eq!(reasons(&["s"], &["s"], &[], 0), ["回合仍在运行"]);
        // 子代理回合运行中：通过会话树命中
        assert_eq!(reasons(&["p", "c"], &["c"], &[], 0), ["回合仍在运行"]);
    }

    #[test]
    fn pending_child_and_background_jobs_report_reasons() {
        assert_eq!(reasons(&["p", "c"], &[], &["c"], 0), ["子代理创建中"]);
        assert_eq!(reasons(&["s"], &[], &[], 2), ["2 个后台任务仍在运行"]);
    }

    #[test]
    fn reasons_accumulate_in_report_order() {
        assert_eq!(
            reasons(&["s"], &["s"], &["s"], 1),
            ["回合仍在运行", "子代理创建中", "1 个后台任务仍在运行"]
        );
    }
}
