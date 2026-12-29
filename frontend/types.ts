// Handwritten mirror of harness-contracts. Rust/Specta is the contract authority.
// 已知推理档位，语义强度从低到高（与 harness-contracts KNOWN_EFFORTS 对齐）。
export const KNOWN_EFFORTS = ["disabled", "minimal", "low", "medium", "high", "max"] as const;
export type Effort = (typeof KNOWN_EFFORTS)[number];
export type ExecutionMode = "direct" | "replica" | "worktree";
export interface SessionWorktree {
  path: string;
  branch: string;
  capabilityId?: string;
  createdAt: string;
}
export interface WorkspaceInfo {
  id: string;
  sourcePath: string;
  replicaPath: string;
  createdAt: string;
  name: string;
  pinned: boolean;
  hidden: boolean;
  executionMode: ExecutionMode;
  worktrees: { [sessionId: string]: SessionWorktree };
}
// 项目移除（隐藏）汇总（workspace_remove）与重开重新显示（workspace_reveal_hidden）。
export interface WorkspaceRemovalSummary {
  workspaceId: string;
  stoppedSessions: number;
}
export interface WorkspaceRevealSummary {
  workspaceId: string;
  revealed: number;
}
// 项目合并（workspace_merge）：同源重复项目的会话/自动化改挂与被并入方记录删除。
export interface WorkspaceMergeSummary {
  fromWorkspaceId: string;
  toWorkspaceId: string;
  movedSessions: number;
  movedAutomations: number;
  movedSchedules: number;
  leftoverWorktrees: string[];
}
export interface SessionInfo {
  id: string;
  workspaceId: string;
  title: string;
  createdAt: string;
  updatedAt: string;
  parentId?: string | null;
  archivedAt?: string | null;
  executionMode?: ExecutionMode | null;
  // 会话最后一次实际执行所用的模型与档位；只在执行回合时由后端写入，
  // 选择器切换但未发送消息不改变它（null 表示从未执行）。
  modelId?: string | null;
  modelEffort?: string | null;
}
export interface SessionEvent {
  id: string;
  sessionId: string;
  seq: string;
  kind: string;
  data: Record<string, unknown>;
  createdAt: string;
}
export interface TurnNavigatorEntry {
  eventId: string;
  seq: string;
  preview: string;
  previewTruncated: boolean;
}
export interface TimelineTurn {
  startSeq: string;
  runId?: string | null;
  endSeq: string | null;
  status: string | null;
  finalMessageId: string | null;
}
// 会话时间线的全量快照（harness-contracts TimelineSnapshot）：一次返回全部事件与回合元数据。
export interface TimelineSnapshot {
  sessionId: string;
  events: SessionEvent[];
  throughSeq: string;
  turns?: TimelineTurn[];
}
export type LiveEvent =
  | { type: "durable"; event: SessionEvent }
  | {
      type: "delta";
      sessionId: string;
      requestId: string;
      index: number;
      text: string;
      reasoning: boolean;
    }
  | { type: "status"; sessionId: string; status: string };
export type ApiMode = "chatCompletions" | "responses" | "anthropic";
export type ProviderCompatibility = "standard" | "deepSeek" | "bigModel";
export type ProviderAuth = "apiKey" | "chatGptOAuth";
export interface ProtocolEndpoint {
  apiMode: ApiMode;
  baseUrl: string;
}
export interface BuiltinModel {
  id: string;
  name: string;
  efforts: string[];
  contextWindow?: number | null;
  supportsVision?: boolean | null;
  supportsVideo?: boolean | null;
}
export interface ProviderInfo {
  id: string;
  name: string;
  builtin: boolean;
  compatibility: ProviderCompatibility;
  auth: ProviderAuth;
  endpoints: ProtocolEndpoint[];
  defaultModel: string;
  credentialRef: string;
  enabled: boolean;
  builtinModels: BuiltinModel[];
  disabledModels: string[];
  endpointPriority: ApiMode | null;
}
export interface ModelConfig {
  id: string;
  name: string;
  baseUrl: string;
  model: string;
  credentialRef: string;
  providerId: string;
  compatibility: ProviderCompatibility;
  auth: ProviderAuth;
  apiMode: ApiMode;
  maxOutputTokens: number | null;
  contextWindow?: number | null;
  efforts: string[];
  effort: string | null;
  enabled: boolean;
  builtin: boolean;
  supportsVision?: boolean | null;
  supportsVideo?: boolean | null;
}
// 全局代理设置（proxy_settings_get/set；harness-contracts ProxyMode/ProxySettings）。
export type ProxyMode = "direct" | "system" | "custom";
export interface ProxySettings {
  mode: ProxyMode;
  url: string;
}
export interface DefaultSelection {
  modelId: string;
  effort: string | null;
  workspaceId: string | null;
}
export type UsageCardKind = "fiveHour" | "weekly" | "tools";
export interface ProviderUsageCard {
  kind: UsageCardKind;
  remainingPercent: number | null;
  resetAt: number | null;
}
export interface ProviderUsageSnapshot {
  planName: string | null;
  cards: ProviderUsageCard[];
}
// ChatGPT 账号 OAuth（harness-contracts ChatGptLoginState/ChatGptAccountInfo）。
export type ChatGptLoginStatus = "idle" | "pending" | "completed" | "failed" | "cancelled";
export interface ChatGptLoginState {
  status: ChatGptLoginStatus;
  email: string | null;
  planType: string | null;
  error: string | null;
}
export interface ChatGptAccountInfo {
  loggedIn: boolean;
  email: string | null;
  planType: string | null;
  expiresAt: number | null;
}
export interface ApprovalRequest {
  id: string;
  sessionId: string;
  tool: string;
  arguments: unknown;
  reason: string;
}
// ask_user 提问（harness-contracts AskOption/AskRequest/AskSource/AskAnswer）。
export interface AskOption {
  label: string;
  description?: string | null;
}
export interface AskRequest {
  id: string;
  sessionId: string;
  question: string;
  detail?: string | null;
  options: AskOption[];
}
export type AskSource = "selected" | "text" | "unattended" | "timeout";
export interface AskAnswer {
  text: string;
  source: AskSource;
}
export interface PluginInfo {
  id: string;
  name: string;
  version: string;
  kind: string;
  enabled: boolean;
  permissions: string[];
  status: string;
  description: string;
}
export interface FileChange {
  path: string;
  kind: string;
  beforeHash: string | null;
  afterHash: string | null;
  sourceHash: string | null;
  conflict: boolean;
  beforeText: string | null;
  afterText: string | null;
  // 改动来源 worktree 的分支名：扫描源项目下 git worktree（含手动创建）时填写；
  // 隔离副本模式为空。
  worktree?: string | null;
}
export interface WorkspaceFileDiff {
  path: string;
  unified: string | null;
}
export interface WorkspaceFilePreview {
  path: string;
  content: string;
  truncated: boolean;
  binary: boolean;
  sizeBytes: number;
}

export interface ArtifactMetadata {
  hash: string;
  name: string;
  mediaType: string;
  size: number;
}
export interface ArtifactChunk {
  encoding: "utf8" | "base64";
  content: string;
  nextOffset: number | null;
  totalSize: number;
}

// Orchestration payloads (serde JSON from harness-orchestration JobInfo/Schedule).
export interface JobInfo {
  id: string;
  command: string;
  status: string;
  cancelRequested: boolean;
  output: { stdout: string; stderr: string; exit_code: number } | null;
  error: unknown | null;
  createdAt: string;
}
export interface ScheduleInfo {
  id: string;
  sessionId: string;
  workspaceId: string;
  at: string;
  task: string;
  modelId: string;
  status: string;
}
export type AutomationKind = "once" | "daily" | "weekly" | "monthly" | "yearly";
export interface AutomationRunInfo {
  id: string;
  scheduledAt: string | null;
  triggeredAt: string;
  trigger: "schedule" | "manual";
  status: "running" | "succeeded" | "failed";
  sessionId: string;
  error: string | null;
}
export interface AutomationInfo {
  id: string;
  title: string;
  prompt: string;
  sessionId: string | null;
  workspaceId: string;
  kind: AutomationKind;
  at: string | null;
  time: string | null;
  weekdays: number[] | null;
  monthDay: number | null;
  month: number | null;
  enabled: boolean;
  status: string;
  nextRunAt: string | null;
  lastRunAt: string | null;
  runCount: number;
  runs: AutomationRunInfo[];
  createdAt: string;
  updatedAt: string;
}

// Derived view for the plans/goals panel (harness-contracts PlanStateOverview); event log stays authoritative.
export interface PlanStateOverview {
  sessionId: string;
  sessionTitle: string;
  workspaceId: string;
  kind: string;
  data: Record<string, unknown>;
  updatedAt: string;
}

// 能力预设（harness-contracts PresetConfig/PresetInfo）：命名的会话能力配置包。
export const BUILTIN_PRESET_ID = "builtin:default";
export const KNOWN_APPROVALS = ["ask", "edit", "auto", "never", "guarded"] as const;
export type ApprovalPolicy = (typeof KNOWN_APPROVALS)[number];
export interface PresetConfig {
  id: string;
  name: string;
  description: string | null;
  modelId: string | null;
  effort: string | null;
  approval: string | null;
}
export type PresetInfo = PresetConfig & { broken: string | null };

// 技能（harness-contracts SkillInfo/SkillScope）：SKILL.md 目录行附启停标记。
export type SkillScope = "project" | "user";
export interface SkillInfo {
  name: string;
  description: string | null;
  path: string;
  scope: SkillScope;
  enabled: boolean;
  brokenReason: string | null;
}

// Hook 运行期状态提示（hook.started / hook.completed 事件的界面文案）。
const HOOK_EVENT_LABELS: Record<string, string> = {
  SessionStart: "会话启动",
  UserPromptSubmit: "提交提示",
  PreToolUse: "工具调用前",
  PermissionRequest: "权限审批",
  PostToolUse: "工具调用后",
  PostToolUseFailure: "工具调用失败后",
  Stop: "停止",
  Notification: "通知",
  PostToolBatch: "工具批次后",
};
export function hookStatusText(event: string, statusMessage: string | null | undefined): string {
  const trimmed = statusMessage?.trim();
  if (trimmed) return trimmed;
  const label = HOOK_EVENT_LABELS[event];
  return label ? `正在执行${label}钩子` : `正在执行 ${event} 钩子`;
}
export interface HookStatusEntry {
  // 形如 `事件:callId:序号`，与 hook.completed 的配对键。
  key: string;
  text: string;
}

// 文件插件管理（file_plugin_* 命令；harness-runtime file_plugins 的 JSON 行镜像）。
// enabled 为三态：true/false 为用户层启用表声明，null 表示未声明（安装后未启用）。
export interface FilePluginInfo {
  id: string;
  version: string;
  enabled: boolean | null;
  installPath: string;
  description: string | null;
}
export interface FilePluginMarketplaceInfo {
  name: string;
  sourceLabel: string;
  location: string;
  lastUpdated: string;
}
export interface FilePluginMarketEntry {
  name: string;
  description: string | null;
  sourceLabel: string;
  strict: boolean;
  installed: boolean;
  installedVersion: string | null;
}
export interface FilePluginCommand {
  plugin: string;
  name: string;
  fullName: string;
  description: string | null;
}
// 桌面端「手机连接」桥接状态（remote_status 命令与 remote-state 事件的负载）。
export type RemoteStatus =
  | { state: "disabled" }
  | { state: "connecting"; server: string }
  | { state: "waitingPair"; server: string; pairCode: string; qr: string }
  | { state: "paired"; server: string; phoneOnline: boolean; qr: string }
  | { state: "reconnecting"; server: string; attempt: number }
  | { state: "error"; server: string; message: string };

// 远程审计记录（remote_audit_list 命令，桌面端 remote-audit.jsonl 的尾部条目）。
export type AuditRecord = {
  // Unix 毫秒时间戳。
  time: number;
  kind: "cmd" | "pair" | "phone-online" | "phone-offline" | "room-gone";
  name?: string | null;
  ok?: boolean | null;
  code?: string | null;
  detail: string;
};
