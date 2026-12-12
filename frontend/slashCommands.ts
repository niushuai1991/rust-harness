// 斜杠命令注册表：桌面端可执行子集，与 CLI docs/specs/slash-commands.md 保持镜像。
export interface SlashSpec {
  name: string;
  description: string;
  requiresSession?: boolean;
}

export const SLASH_COMMANDS: SlashSpec[] = [
  { name: "clear", description: "重开新会话" },
  { name: "side", description: "从当前会话派生侧聊", requiresSession: true },
  { name: "compact", description: "压缩历史为摘要", requiresSession: true },
  { name: "init", description: "在项目根生成 AGENTS.md", requiresSession: true },
  { name: "plan", description: "切换计划模式" },
  { name: "goal", description: "设定会话目标" },
  { name: "model", description: "查看或切换模型" },
  { name: "diff", description: "查看副本改动" },
  { name: "status", description: "显示会话与运行状态" },
  { name: "help", description: "显示可用命令" },
];

// /init 注入的预置提示词；文本以 crates/harness-cli/src/chat.rs 的 INIT_PROMPT 为单一事实源。
export const INIT_PROMPT =
  "请分析当前项目并在执行根目录生成 AGENTS.md：\n1. 项目概述（用途、技术栈、构建/测试/运行命令）\n2. 目录结构与关键模块说明\n3. 协作约定（代码风格、提交与验证要求）\n要求内容精炼并全部使用中文；若已存在 AGENTS.md 则读取后在原基础上修订补全。完成后简述你做了什么。";

// /goal 注入的预置提示词。

export const GOAL_PROMPT =
  "请把下面的内容设定为本会话的目标：用 goal_write 工具记录目标，并简要说明你打算如何推进；未经我确认前不要修改任何文件。";

// 将 /goal 展开为提示词；其余输入原样放行（null）。
export type SlashPromptExpansion =
  | { kind: "prompt"; text: string }
  | { kind: "usage"; name: "goal" }
  | null;
export function expandSlashPrompt(input: string): SlashPromptExpansion {
  const match = /^\/(goal)(?:\s+([\s\S]+))?$/.exec(input.trim());
  if (!match) return null;
  const name = "goal" as const,
    body = match[2]?.trim();
  if (!body) return { kind: "usage", name };
  return { kind: "prompt", text: `${GOAL_PROMPT}\n\n目标：${body}` };
}

// 过滤候选：exact 命中优先于 prefix 命中，各自保持注册顺序；容忍前导 '/'；空查询返回全量。
// 草稿态（尚未创建会话）跳过依赖会话的命令，与 CLI/TUI 参考实现的命令级可用性过滤一致。
// extra 为插件提供的命令（`插件名:命令名`），排在内置命令之后，不参与 requiresSession 过滤。
export function filterSlashCommands(
  query: string,
  options: { draft?: boolean; extra?: SlashSpec[] } = {},
): SlashSpec[] {
  const q = query.replace(/^\//, "").toLowerCase();
  const exact: SlashSpec[] = [],
    prefix: SlashSpec[] = [];
  const all = options.extra?.length ? [...SLASH_COMMANDS, ...options.extra] : SLASH_COMMANDS;
  for (const spec of all) {
    if (options.draft && spec.requiresSession) continue;
    if (spec.name === q) exact.push(spec);
    else if (spec.name.startsWith(q)) prefix.push(spec);
  }
  return [...exact, ...prefix];
}

// 输入是否可能命中插件命令（`/插件名:命令名 …`）：以 '/' 开头且首段含 ':'。
// 发送前用它决定是否调用后端展开；真正的匹配由后端按启用插件命令表完成。
export function looksLikePluginCommand(input: string): boolean {
  const token = input.trimStart().split(/\s/, 1)[0] ?? "";
  return token.startsWith("/") && token.includes(":");
}

// 光标仍在首命令 token 内时返回该 token（以 '/' 开头），否则 null。
export function commandTokenUnderCursor(text: string, cursor: number): string | null {
  if (!text.startsWith("/")) return null;
  const match = /\s/.exec(text);
  const end = match ? match.index : text.length;
  if (cursor > end) return null;
  return text.slice(0, end);
}

// /side（别名 /btw）：命中即派生侧聊——父会话历史仅供模型参考，界面从空白开始；
// 带文字时作为侧聊首条消息发送。与 CLI chat.rs 的分发语义镜像。
export type SideSlashMatch = { kind: "side"; text?: string } | null;
export function parseSideSlashCommand(input: string): SideSlashMatch {
  const match = /^\/(side|btw)(?:\s+([\s\S]+))?$/.exec(input.trim());
  if (!match) return null;
  const body = match[2]?.trim();
  return { kind: "side", ...(body ? { text: body } : {}) };
}
