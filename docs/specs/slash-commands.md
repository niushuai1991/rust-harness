# 输入框斜杠快捷指令规范

- 日期：2026-11-06（计划批准）
- 状态：现行规范；计划模式升级及验证仍在进行
- 范围：桌面端 composer 斜杠命令菜单、加号添加菜单与 `session_compact`。`/plan` 的会话模式语义以[会话计划模式规范](plan-mode.md)为准。

## 背景与目标

桌面端输入框的 `/` 斜杠命令菜单提供会话操作的快捷入口：输入 `/` 实时弹出命令候选菜单（↑↓ 选择、Tab 补全、Esc 关闭），命令语义与桌面端执行映射在本规范约定。`$` 技能体系由 [Skills 规范](skills.md)承接，不做自定义命令，不做历史持久化。

## 命令语义

- `/clear`：重开会话；runtime 无会话删除 API，语义为"重开"，原会话保留。
- `/side`（别名 `/btw`，可选 `[文字]`）：从当前会话派生侧聊——`Runtime::fork_as_side` 复制父会话全部事件到新会话（复制出的 `subagent.created` 打 `historyOnly` 标记），随后追加一条 `source:"side_inherited"` 的合成 user 消息与封口式 `side.boundary{afterSeq}` 边界事件（`afterSeq` 记边界自身位置；告知模型：继承历史仅供参考、只回答侧聊新问题、未经明确要求不改工作区）；侧聊经 `adopt_child` 挂到父会话名下并在父会话落 `subagent.created{source:"side"}` 登记事件，继承审批策略与执行位置。标题为"{原标题} · 侧聊"，重复派生按已占用标题递增编号（`· 侧聊 2`）。继承历史对模型上下文、`session.events` 与导出全量可见，界面时间线（`session_timeline` 全量快照）按 `seq > afterSeq` 取段、一并隐藏继承区/说明消息/边界——侧聊从空白开始。子会话（含侧聊自身）不能再派生侧聊；父会话回合运行中也能直接派生：拿不到会话边界锁时按当前已持久化快照复制（不等待回合结束），未闭合回合的未结算工具调用补 `tool.result{isError:true,status:"unknown"}`，继承说明消息标注父会话回合仍在进行中，主会话回合不受影响。桌面端命令不进对话（也不作运行中转向）。JSON-RPC `session.fork` 与 Tauri `session_fork` 均支持可选 `asSide` 参数走同一路径。
- `/compact`：调用 `harness_orchestration::compact_session`（与 JSON-RPC `session.compact` 同路径），拿会话边界锁与回合串行。
- `/init`：以预置 `INIT_PROMPT` 发起回合，模型在会话执行根生成 AGENTS.md；完成后经更改视图审阅同步到原项目，遵守副本约束。
- `/plan`：切换会话计划模式；带任务时先进入模式，成功后提交任务，失败不发送。模式与权限档位独立，须遵守只读保护及在途、后台工作安全检查。计划须经用户明确批准才可转入执行；拒绝、取消、超时或无人值守均非批准，用户可提出修改意见。完整契约与验证范围见[会话计划模式规范](plan-mode.md)。
- `/goal`：继续使用预置 `GOAL_PROMPT`，带参数提交目标，无参数提示用法。计划、目标仍由模型经工具记录到事件流，[计划/目标抽屉](plan-goal-panel.md)只读，不新增直接修改通道。

## 桌面端设计

- **注册表**（`frontend/slashCommands.ts`）：桌面端可执行命令集（`/clear /side /compact /init /model /diff /status /help /plan /goal` 等），过滤函数（exact > prefix）；依赖已有会话的命令标记 `requiresSession`，草稿态过滤时跳过。
- **菜单**：`text` 以 `/` 开头且光标在首 token 内时，在 `form.composer` 上方渲染候选菜单（composer 加 `position:relative`）；↑↓ 选择、Tab 补全、Esc 关闭、Enter 执行选中，全部 `preventDefault` 且绕过 IME 组合；点击菜单项同样执行。
- **草稿态可用性**：输入框可用（已建会话或草稿态）即弹斜杠菜单，不要求先创建会话；草稿态只列不依赖会话的命令（`help/status/model/diff/plan/goal/clear`），`init/compact` 隐藏。`$` 技能补全同样在草稿态可用，技能名单按草稿目标项目加载，切换草稿目标项目时重新拉取。
- **加号添加菜单**：「添加附件」文本按钮改为 + 号图标按钮，弹出"添加内容"菜单：附件、计划（进入或切换会话计划模式）、目标（插入 `/goal `）。附件入口在草稿态同样可用：`artifact_import` 需要已存在的会话，草稿态选择文件只在内存暂存宿主路径（不立即导入、路径不进入模型上下文），发送首条消息创建会话后按暂存顺序统一导入并随消息发送；导入时才校验 20MiB 与可读性，任一失败则中止发送——保留输入文本、进入新会话并提示重新添加附件后再发送。草稿附件沿用 20 个上限，发送成功、切换会话或切换工作区后清空；首问标题生成带草稿附件文件名，纯附件消息沿用首个附件文件名作标题。带任务的 `/plan` 先进入模式再发送，切换失败不发送任务；应显示模式状态并提供退出方式。目标命令仍可展开为预置提示词。
- **执行映射**（复用现有动作）：`/clear`→`createSessionFor`；`/side`→Tauri `session_fork{asSide:true}` 派生后在右侧面板打开该侧聊的独立标签（命令不进对话，提交前经 `parseSideSlashCommand` 拦截，仅子会话内给出提示；带文字时在侧聊时间线就绪后作为首条消息发送；主会话不切换、不清附件与引用）；`/model`→打开模型选择浮层卡片（见[模型选择方式优化规范](model-selection.md)）；`/diff`→打开右侧面板更改视图（见[右侧面板规范](side-panel.md)）；`/init`→以预置 prompt 走 `send()`（文本为 `INIT_PROMPT`）；`/plan`→切换会话计划模式（带任务时成功切换后提交）；`/goal`→目标模式：斜杠菜单回车/点击或无参数回车激活（输入框下子代理左侧显示 Goal 图标，可点击取消，切换会话退出），下一条发送的消息经 GOAL_PROMPT 展开为目标并发送，发送后图标退出；光标在参数区直接回车 `/goal <描述>` 仍经 `expandSlashPrompt` 展开发送；`/status` `/help`→本地提示信息；`/compact`→Tauri 命令。
- **侧聊入口与切回**：侧聊作为父会话的子会话不出现在侧栏主列表（子会话过滤），经 `/side`、父会话时间线"已创建侧聊"登记卡片（`subagent.created{source:"side"}`，带"查看会话"按钮）、子代理面板中的侧聊行或输入框下方的侧聊列表图标在右侧抽屉打开；每个侧聊会话一个独立标签，多入口打开同一侧聊只激活已有标签，互不替换；主会话始终保留且不因侧聊派生/聊天而切换。抽屉内的审批与提问归属、常驻挂载与能力边界见[右侧面板规范](side-panel.md)「侧聊抽屉」。
- **`session_compact`**：`src-tauri/src/commands.rs` 新增（`sessionId` + `modelId` + `effort`），调用 `harness_orchestration::compact_session`，注册进 `collect_commands!` 并重新导出 specta bindings；前端完成后重拉 `session_events`。

## 风险与边界

- 桌面端 bindings 为 specta 生成物，不手改；`/init` 与 `/goal` 的提示词文本定义于 `frontend/slashCommands.ts`；`/plan` 以会话模式契约为准，不再以提示词展开替代模式。实现与验证仍在进行。
- **文件引用补全**：桌面主输入框在光标所在词输入 `@` 时列出项目文件，输入路径片段按模糊匹配筛选（大小写不敏感的子序列匹配：打 `mnrs` 能命中 `src/main.rs`），连续命中、命中文件名（而非目录段）与更短路径在排序中优先，↑↓ 选择，Enter、Tab 或点击插入反引号包围的相对路径，Esc 关闭。候选遵守项目忽略规则；已建会话按实际执行根列出，草稿按所选执行位置列出（worktree 尚未建立时使用源目录），无项目草稿没有候选。匹配、评分与截断（最多 20 条）在后端命令 `workspace_mention_files` 内完成，文件列表按执行根缓存（TTL 内连续按键免重扫）；模糊匹配与缓存放于 `harness-platform`。前端每次按键携带当前 `@` 后的查询词请求候选，过期响应按会话丢弃，不覆盖当前查询。引用只把路径放进消息，不导入文件内容；模型按会话执行根读取。
