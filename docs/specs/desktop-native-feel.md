# 桌面端原生交互约定（文本选择、光标、拖拽与拼写检查）

- 日期：2026-12-06（设计确认）
- 状态：现行规范；实现与验证状态见[能力状态矩阵](../capability-matrix.md)
- 范围：桌面端 WebView 内的文本选择、鼠标光标、拖拽行为与输入框拼写检查约定。只约定前端样式与组件属性，不改事件契约与后端行为。

## 背景与决策

WebView 默认允许选择页面上所有文字：界面文字能被拖选、双击选中、Ctrl+A 全选，鼠标移到文字上显示 I 形光标，整体呈现"网页"观感。宿主侧此前已关闭 WebView2 默认右键菜单与 F5/Ctrl+P 等浏览器快捷键（见 `src-tauri/src/lib.rs` 的 `disable_webview2_browser_chrome`），wry 默认关闭 Ctrl+滚轮缩放与前进后退滑动手势。本规范补齐前端侧约定：界面文字默认不可选，只有"内容"恢复可选，使桌面端交互贴近原生应用。

## 可选性判定标准

- 可选（内容）：模型产出（回复正文、中间说明、思考过程、计划/待办/目标卡、提问卡）、工具调用参数与结果（含 Shell 命令与输出、行级差异、诊断文本）、文件内容（预览与 diff）、用户消息、报错信息、设置页的路径/命令/版本等只读引用、会话 ID 等供反馈使用的标识文本。
- 不可选（界面）：导航与标签（侧栏会话标题、面包屑、分组头、状态徽章、过程标签）、按钮、折叠标题、菜单项、配置项名称、表单提示、欢迎页文案、通知条。
- 输入框（`input` / `textarea` / `contenteditable`）始终可选且可编辑，不受界面规则影响。
- 光标语义：界面文字上显示箭头；内容文字上显示 I 形光标（容器 `cursor: auto`，文字、空白与链接按 Chromium 默认分别呈现 I 形、箭头与手型）；输入框显示文本光标；按钮保留手型，宽度拖拽手柄保留 `col-resize` 等既有显式光标。

## 实现约定

实现集中在 `frontend/style.css` 的「原生文本选择策略」区块：

1. 全局默认不可选：`body { user-select: none; cursor: default }`。`cursor` 是继承属性，后代默认箭头；已有的显式光标（按钮手型、拖拽手柄）不受影响。
2. 输入控件恢复可选：`input, textarea, [contenteditable="true"] { user-select: text; cursor: text }`。
3. 控件兜底：`button, summary { user-select: none }`，夹在可选内容区里的按钮与折叠标题不参与拖选。
4. 不可拖出：`a, img, svg { -webkit-user-drag: none }`，Markdown 链接等不可被拖拽出窗口。
5. 内容白名单按组件容器类名列出（`.message-body`、`.user-bubble`、`.proc-note`、`.turn-status`、`.model-note`、`.inline-error`、`.tool-card pre`、`.tcard-body`、`.file-edit-log`、`.tool-diff`、`.shell-detail`、`.shell-command-text`、`.zc-body`、`.zc-plan-preview`、`.ask-options`、`.ask-popover`、`.approval-prompt`、`.plugin-cards`、`.markdown-code-block pre`、`.diff-body`、`.diff-note`、`.diff-file-heading`、`.preview-body`、`.preview-text`、`.preview-head`、`.plans-panel`、`.plan-entry`、`.plan-history`、`.side-chat-error`、`.composer-todo-panel`、`.composer-jobs-panel`、`.task-popover`、`.turn-nav-tooltip`、`code`、`.settings-path-note`、`.settings-key-note`、`.settings-local-note`、`.settings-example-copy`、`.memory-preview`、`.memory-editor-path`、`.memory-entry-row`），规则为 `user-select: text; cursor: auto`。新增内容区域直接加 `.selectable` 工具类，不必扩白名单选择器。
6. 内容区里的界面小块需显式关选，如代码块头部（`.markdown-code-header`，语言标签与复制按钮）。
7. 拼写检查：全部输入框设置 `spellCheck={false}`（主输入框、侧聊输入框、提问自由答复、自动化任务内容、LSP/MCP 的 JSON 配置编辑），避免英文拼写红波浪线干扰以中文为主的输入场景。
8. 不改滚动条样式、选区颜色、焦点环与字体；`user-select` 不影响无障碍树与屏幕阅读器朗读。

## 测试与验收

- jsdom 的 `getComputedStyle` 对 `user-select`/`cursor` 只返回规则命中的声明值（未命中返回空串，等价 Chromium 的 `auto`），不做继承解析。`frontend/App.style.test.tsx` 用「沿祖先链取最近非空声明」的辅助函数模拟 Chromium 的选择判定与光标继承。
- 样式断言：`body` 为 `none`/`default`；侧栏会话行文字沿祖先链不可选且按钮保留手型；组头文字不可选且箭头；助手正文与代码块可选、代码块头部不可选；输入框可选、文本光标、`spellcheck="false"`。
- 命令：`npm test`、`npm run build`；Rust 侧四命令照常执行（本约定无 Rust 改动）。
- 真机走查清单（`npm run tauri dev`）：划过侧栏、顶栏、设置页无选区，双击按钮文字不选中，Ctrl+A 无效；AI 回复、代码块、工具参数/结果、Shell 输出、diff、预览、计划面板可拖选并 Ctrl+C；输入框正常编辑与粘贴、无拼写波浪线；Markdown 链接不能拖出窗口且仍可点击；拖滑块与分栏宽度时不再出现意外选区。
