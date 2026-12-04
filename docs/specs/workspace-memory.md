# 工作区记忆（自动记忆）规范

- 日期：2026-12-04
- 状态：现行规范；能力与验证状态见[能力状态矩阵](../capability-matrix.md)
- 范围：按项目的工作区记忆（自动记忆）——存储布局、启用/禁用开关、系统提示注入、`memory_write` 内置工具与桌面端/CLI 接入；runtime 层实现，CLI/桌面端/ACP/子代理共用同一注入链路。

## 背景与范围

参考 Claude Code 记忆机制（[memory 文档](https://code.claude.com/docs/zh-CN/memory)）：CLAUDE.md/AGENTS.md 指令文件由用户编写，自动记忆（auto memory）由 Claude 自行维护——记录用户偏好、更正反馈与无法从代码推导的项目背景，跨会话积累。项目已有指令文件注入链路（工作区级 `AGENTS.md`/`CLAUDE.md`、数据目录全局 `AGENTS.md`，见 `workspace_context` 与[全局指令文件规范](global-agents-md.md)），本规范补齐自动记忆：模型在会话中自主读写、按项目隔离的记忆索引。

不在范围：MEMORY.md 索引 + 主题文件两级布局（Claude Code 的 `user_role.md` 等按需加载文件）、`@path` 导入语法、目录级指令文件、`paths` 路径作用域规则、子代理专属记忆目录。以上留作后续扩展。

## 设计约定

- **存储**：`<数据目录>/workspaces/<workspace_id>/memory/MEMORY.md`（`WorkspaceManager::memory_file`）。与 Claude Code 的 `~/.claude/projects/<project>/memory/` 同构（宿主配置目录按项目分目录），v1 为单文件索引。与 Claude Code 的偏差及理由：不放源项目目录——本项目有隔离副本/worktree 执行模式，模型写执行根会进入差异审阅流或会话分支，宿主托管使三种执行模式行为一致且不触碰用户源项目；记忆不随 git 共享（机器本地，与 Claude Code 一致）。无项目会话（workspace_id 空串哨兵）不启用记忆。
- **开关**：settings KV `app.auto_memory`（SQLite settings 表），**缺省开启**。Runtime 提供 `auto_memory_enabled()`/`set_auto_memory()`；桌面端设置页「记忆」项开关、CLI `/memory on|off` 切换；关闭后下一回合起不再注入，已写记忆文件保留。
- **注入**：`steps()` 每回合组装系统提示时读取——主对话会话注入，`agent_spawn` 派生的子代理不注入（主对话自动记忆不加载到子代理；fork 侧聊复制父会话历史自然保留上下文）。注入位置：项目级 `AGENTS.md`/`CLAUDE.md` 之后、技能 catalog 之前；段落标题「工作区记忆（自动记忆）」并附维护指引（只记录无法从代码推导的用户偏好、更正反馈与项目背景；条目一行一条；用 `memory_write` 全量更新）。截断 32000 字符（与项目级指令一致；Claude Code 为 200 行/25KB，本项目沿用既有截断风格）。文件缺失或空白静默跳过。`workspace_context` 保持纯函数契约：新参数 `memory` 接收调用点已渲染的段落，文件 IO 只发生在 `steps()` 调用点（普通 `tokio::fs` 读取，风格同全局 AGENTS.md）。
- **工具**：内置 `memory_write(content)`——全量重写当前工作区 MEMORY.md。免审批（加入 `requires_approval` 豁免清单，同 `todo_write` 模式；用户经开关显式启用即视为授权维护）；不进入并发白名单（写文件，串行执行）；计划模式拒绝（不加入只读白名单，保持只读语义）；无项目会话拒绝（`MEMORY_NO_PROJECT`）；内容超 64KiB 拒绝（`MEMORY_TOO_LARGE`，`MEMORY_WRITE_LIMIT_BYTES`）；超过 32000 字符写入成功但在结果中返回截断提醒。
- **事件**：不改既有事件结构。工具调用经既有 `tool.call`/`tool.result` 事件结算；`context.snapshot` 事件的 `data.content` 随每回合重算包含记忆段落。
- **各端**：注入与工具在 runtime 层，CLI/桌面/ACP/子代理自动生效。桌面端：设置页新增「记忆」项（工作方式组）——全局开关 + 当前项目记忆路径与内容预览，命令 `workspace_memory_get`/`workspace_memory_set_enabled`；项目列表右键菜单新增「查看记忆」模态——条目级查看/编辑/删除/添加（解析 `- ` 前缀条目行，非条目行不参与编辑），保存经 `workspace_memory_save` 全量写回（`validate_memory_content` 同 64KiB 上限）并规范化为「标题 + 每条一行」格式。CLI：`chat` 新增宿主命令 `/memory [on|off]`——无参显示开关状态、记忆文件路径与索引内容（截断 4000 字符），`on|off` 切换全局开关。

## 验证

- `crates/harness-runtime/tests/agent_flow.rs`（先红后绿）：默认开启且注入索引内容、关闭后不注入、`memory_write` 落盘且免审批（无 `approval.request` 事件）、无项目会话拒绝、超限写入拒绝且不落盘、子代理系统提示不含主对话记忆（父会话注入）。
- `crates/harness-cli/src/slash.rs`：`/memory` 注册顺序与解析；`frontend/MemoryPanel.test.tsx`：加载展示、无项目提示、开关保存、失败回退、空态提示。
- 桌面「查看记忆」模态（先红后绿）：`frontend/memoryEntries.test.ts` 条目解析与规范化重组；`frontend/WorkspaceMemoryModal.test.tsx` 加载展示、编辑/删除/添加后保存内容、空态、加载与保存失败；`frontend/App.test.tsx` 右键菜单接线与保存调用；`src-tauri` `memory_content_tests` 保存内容长度校验。
- 交付前按仓库约定执行 `cargo fmt --check`、`cargo clippy`、`cargo test`、`cargo build`（均 `--all-features`）、`npm run format:check` 与前端测试。
