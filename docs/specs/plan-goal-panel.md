# 计划/目标管理面板规范

- 日期：2026-11-06（计划拟制）；2026-11-20（事件驱动刷新与消息流计划卡）修订；2026-12-03（活跃会话过滤与计划独立标签页）修订
- 状态：现行规范；能力与验证状态见[能力状态矩阵](../capability-matrix.md)
- 范围：桌面右侧「计划」只读抽屉：跨会话汇总、`plan_overview` 命令与状态演变历史；不提供计划、目标或待办的直接修改通道。会话计划模式及审批要求见[会话计划模式规范](plan-mode.md)，实现与验证仍在进行。

## 背景与目标

- Todo/Plan/Goal 状态以 `todo.state`/`plan.state`/`goal.state` 事件持久化于 events 表，无独立状态表；事件流是唯一事实来源。
- 会话流卡片只展示当前会话，且随回合折叠；用户没有跨会话纵览所有计划、待办与目标的入口。
- 目标：将桌面端「计划与目标」总览迁入[右侧面板](side-panel.md)的「计划」抽屉，只读汇总所有会话的最新状态，可查看单会话状态历史并跳转对应会话。抽屉不承担计划批准或反馈写入；审批与反馈遵循[会话计划模式规范](plan-mode.md)。

## 范围决策

1. **只读**：面板不提供勾选、编辑或删除。手动写入需要新增 UI 写入通道，且写入不进模型历史，模型无法感知用户侧修改，语义复杂，不做。
2. **活跃会话汇总**：不分工作区过滤，展示所有活跃（未归档）会话的最新状态；已归档会话不再出现，避免历史任务堆积淹没面板（2026-12-03 修订）。按会话分组展示，跨工作区跳转由宿主先切换工作区再定位会话。
3. **计划独立标签页**（2026-12-03 修订）：每个计划在右侧面板打开为独立标签页，标签页内只显示该会话的最新计划（`plan.state`）；「计划」索引标签按需打开（不再是常驻标签），索引条目与消息流计划卡均可打开独立标签页。
4. **历史演变**：单会话历史按需读取 `session_events` 全量事件并过滤 `*.state`，覆盖完整历史；状态事件为低频小条目，全量读取不构成载荷压力。
5. 契约演进最小化：仅新增一个派生视图 DTO `PlanStateOverview`，不改事件模型、不建新表。

## 设计

### 契约与存储（`harness-contracts`、`crates/harness-storage/src/lib.rs`）

- `PlanStateOverview`：`{sessionId, sessionTitle, workspaceId, kind, data, updatedAt}`，camelCase，`data` 用既有 `JsonValue` 递归定义。属于派生视图，不落库。
- `Store::latest_states()`：单条 SQL，`GROUP BY session_id,kind` 取 `MAX(seq)` 后 JOIN 回活跃会话行（`archived=0`，2026-12-03 修订），固定过滤三种 `*.state` kind（常量内嵌，无外部输入），按会话 `updated_at` 降序、kind 排序。子代理会话同样计入（其状态属于子任务上下文）。

### 桌面命令（`src-tauri/src/commands.rs`）

- 新增 `plan_overview` 命令：直接返回 `store.latest_states()`；注册进 `collect_commands!`。

### 前端（`frontend/`）

- `todo_write` 工具入参采用三态待办约定（harness-runtime `builtin_tools`）：`items` 数组条目必填 `content`/`status`/`activeForm`，`status` 枚举 `pending`/`in_progress`/`completed`，`additionalProperties: false`；执行层 `validate_todo_arguments` 复核（错误码 `TODO_INVALID`，非法入参返回 is_error 结果且不落 `todo.state`，JSON Schema 校验层先行拦截）；空 `items` 合法（整体清空）。工具描述约定一次仅一条 `in_progress`、每次写入为全量快照。
- `types.ts` 增加 `PlanStateOverview` 手写镜像。
- `frontend/PlansPanel.tsx` 作为右侧「计划」视图内容，迁移及验证仍在进行：
  - 打开时 `command('plan_overview')` 加载，按会话分组渲染（复用 `.plugin-list`/`.section-label` 等样式）；每会话块显示标题与更新时间。
  - `todo.state` 清单渲染采用三态待办约定：条目字段为 `content`（必填描述）、`status`（`pending`/`in_progress`/`completed` 三态）、`activeForm`（进行时标签，进行中行优先展示）；状态判定优先三态 `status`，旧事件回落 `done`/`completed` 布尔与 `text`/`title` 文本以保证历史回放兼容。清单渲染收敛为共享组件 `TodoList`（`todoStatus` 判定随组件导出），消息流折叠卡、右侧计划抽屉与输入框待办浮层共用。
  - `plan.state`/`goal.state` 复用 Markdown 渲染规则。
  - 每会话「查看演变历史」按钮：懒加载 `session_events` 全量事件并过滤三种 kind，逐条显示时间、类型与摘要。
  - 「查看会话」按钮回调 `onOpenSession(sessionId, workspaceId)`；同工作区走既有 `openSession`，跨工作区由 App 先切换工作区并在会话列表加载完成后定位目标会话（`pendingJump` ref）。
  - 刷新通道（2026-11-20 修订）：保留手动刷新按钮；新增事件驱动自动刷新——App 层 `receiveEvent` 收到 `todo.state`/`plan.state`/`goal.state` 实时事件时递增 `planPanelRevision`，经 `SidePanel` 以 `revision` prop 传入，`revision>0` 变化即重拉 `plan_overview`。无轮询（状态变化低频，与后台任务面板的 2 秒轮询不同）。
  - 实时联动仅覆盖当前交互会话（`session_send` 通道按会话过滤）；子代理/自动化会话的写入在抽屉打开时经重拉获得，不做实时推送（详见[右侧面板规范](side-panel.md) 2026-11-20 修订）。
  - 计划独立标签页（2026-12-03 修订）：`sidePanelStore` 增加 `planTabs`/`planTabId` 与按会话的标签集合；`openPlanDetail(sessionId, title?)` 追加并激活该会话的计划详情标签（重复打开只激活，不重复追加），`closePlanTab` 关闭标签（激活标签被关闭时回退到最近的在位标签），详情加载后 `setPlanTabTitle` 回填真实会话标题。`PlanDetailPanel` 只渲染该会话最新 `plan.state` 内容，与索引面板共用 `revision` 事件驱动重拉通道。`SidePanel` 按当前会话桶的标签集合渲染标签栏；索引 `plan.state` 条目提供「标签页打开」按钮。
- `App.tsx` 的「计划与目标」入口打开右侧「计划」视图；视图集成与容器行为见[右侧面板规范](side-panel.md)。
- 输入框待办浮层（`frontend/ComposerTodoPanel.tsx`）：左侧图标组在目标模式之后新增待办清单图标（ListTodo），当前会话存在非空待办时显示、清单为空或无记录时隐藏；点击向上弹出只读浮层卡片，复用 `TodoList` 渲染（完成项划线），外点/Esc/收起按钮关闭。数据取 `plan_overview` 过滤当前会话 `todo.state`；刷新通道与「计划」抽屉同源——`receiveEvent` 收到当前会话 `todo.state` 时递增独立 revision 重拉，切换会话时随 `sessionId` 重拉，无轮询。图标语义约定：计划模式=Target、待办清单=ListTodo。
- 消息流事件卡（2026-11-20 修订；2026-12-03 调整跳转目标）：`plan.state`/`goal.state` 渲染为 zcode 式计划 Markdown 卡（白卡预览渐隐 + 复制 + 悬浮「查看完整计划」）；`plan.state` 卡整卡点击打开该会话的独立计划标签页，`goal.state` 卡仍打开「计划」索引；`todo.state` 渲染为折叠待办卡（当前项 + `完成/总数` 折叠头 + 状态行），实时新卡默认展开。形态定义见[右侧面板规范](side-panel.md)。

## 边界

- 面板为桌面端专属；CLI/headless/ACP 不透传该视图（事件原样可得）。
- 面板只读，无 UI 写入通道；跨工作区跳转依赖既有工作区切换 effect，目标会话缺失时回落列表首个会话。
- 演变历史读取全量 `session_events` 并在前端过滤 `*.state`，覆盖完整历史；事件流本身不做服务端过滤。
- `parent_id` 不参与面板展示（子代理会话以普通会话条目出现，标题区分）。
- 计划标签页随用户打开行为增长，不做自动全量展开；关闭面板不清除已打开的计划标签页，切换工作区（`reset()`）时清除。
