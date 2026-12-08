# 能力状态（2026-12-04）

状态说明：已实现表示存在实际执行代码；已验证另需对应测试或实际构建证据。不以计划或接口占位替代功能。

|能力|实际状态|验证|
|---|---|---|
|Agent Hooks（命令处理器）|阶段性实现|支持 Claude Code、Rust Harness 和双来源模式，默认 Claude Code；桌面可添加和审核项目命令 Hook。支持部分事件、工具名映射和 Rust 正则匹配；会话配置快照、onFailure、异步处理及完整 Claude Code 契约尚未完成，见[设计草稿](specs/agent-hooks-draft.md)|
|运行中插话|已实现（桌面端待真实模型验收）|模拟模型覆盖同回合输入、去重和取消；模拟持久化受理后内存登记未完成的场景；存储覆盖恢复与插话状态结算；前端覆盖发送、重试、后台事件和工具配对。真实桌面与模型端到端待验收，见[运行中插话规范](specs/turn-steering.md)|
|无项目会话与无项目自动化|已实现（待验证）|storage 哨兵创建/过滤、platform scratch root 幂等与非法 id 拒绝、runtime 无项目回合独立执行根与上下文标注、orchestration 无项目自动化创建/列表/手动执行、前端 chip「无项目」落点/侧栏分组/面包屑/组头入口收敛等用例已编写；开发会话为嵌套沙箱，依赖 Windows 沙箱 ACL 授权（SetNamedSecurityInfoW）的集成用例本环境不可执行（未改动代码同样失败，已复现确认），待 CI/正常环境全量验证，见[无项目会话规范](specs/no-project-sessions.md)|
|Rust/Tauri桌面、中文聊天与设置|已实现并验证|0.1.4前端34项测试与生产构建通过；Windows 11 guest 中完成输入、审批、同步、托盘、单实例与重启继续会话|
|DeepSeek/智谱双供应商与Chat/Responses/Anthropic|已实现并接线|六条固定路由、三协议本地HTTP/SSE工具审批及重启回放、复制兼容与凭据隔离；两供应商六条真实连接及 Agent 工具链路已通过；模型设置两级结构、智谱 Coding Plan 额度卡、模型选择交互的桌面 UI 与真实模型/额度抽查待用户，见[模型设置规范](specs/model-settings.md)、[Coding Plan 额度规范](specs/coding-plan-usage.md)、[模型选择规范](specs/model-selection.md)|
|ChatGPT 账号供应商（浏览器 OAuth 登录、token 自动刷新与吊销、ChatGPT 后端 Responses 变体、CLI login/logout 与桌面登录卡片）|已实现并接线|OAuth 模块 16 项单测与 6 项 mock issuer e2e（回调保存/state 校验/取消/刷新轮换/永久失败）通过；真实抽查通过：Chrome 授权登录、`login status`、gpt-5.6-luna 真实流式回合、effort 档位、工具闭环（write→审批→read）、桌面已登录状态两端共享。已知缺口：内置模型目录为 codex 全量列表，free 套餐仅部分模型可用（其余 400），待按账号从 /models 过滤；国内访问需代理（CLI 走 HTTPS_PROXY 环境变量，桌面走供应商代理字段）|
|SQLite WAL、游标、恢复、FTS、JSONL、附件/spill|已实现并验证|持久顺序、未知结果结算、导入事务；schema2备份迁移、回滚和重试；附件导入、会话隔离、分块读取、下载与重启回归|
|回合回复呈现|已实现并验证|完成回合过程默认折叠，轮尾复制按顺序合并助手正文；用户消息、异常回合和回合外事件不显示复制按钮；`TOKEN_USAGE_UNAVAILABLE` 异常回合经 `resumesEndSeq` 与 `messageId` 关联继续后合并呈现，只隐藏已被继续的旧错误，事件日志保留不变；前端回归覆盖未继续、运行中、继续完成、关联不匹配、旧回合标识兼容和整轮复制；前端 746 项测试与生产构建、改动文件格式检查通过；桌面 UI 抽查待用户，见[回合回复呈现规范](specs/turn-reply-presentation.md)|
|会话时间线全量加载|已实现并验证|桌面时间线改为 `session_timeline` 全量快照：打开会话或侧聊时一次性返回侧聊边界后的全部事件与回合元数据，无游标、无页大小限制，聊天区直接显示完整历史；回合导航目录由已加载事件派生，不再有独立目录接口；计划面板「演变历史」改读 `session_events` 全量事件并过滤状态记录，取消 3 页上限。非活动会话仍按最多 4 个会话的 LRU 释放，主会话与抽屉中打开的侧聊固定不淘汰。storage 全量快照/侧聊边界/回合元数据/插话状态结算、Zustand 快照合并与实时追加、App/SideChat 全量加载竞态均有回归覆盖；超长会话一次性载入的内存与首屏耗时随历史线性增长（用户取舍），虚拟列表与摘要化未实现|
|原项目/执行副本分离与人工同步|已实现|冲突、预览hash、ignore、链接、Git独立副本回归；桌面右侧面板行级diff审阅与文件预览已实现（见[右侧面板规范](specs/side-panel.md)），UI抽查待用户|
|消息本地文件链接（Markdown 预览、其他文件系统打开）|已实现并接线|点击一律阻止 WebView2 默认导航（相对路径导航会命中 Tauri 资源回退并重载整个前端）；`.md`/`.markdown` 打开右侧预览，其他类型经 `open_local_file` 交给系统关联程序并拒绝可执行脚本与重解析点；预览按会话执行根解析相对路径（直接模式源目录、副本、worktree、无项目独立根）；前端 6 项点击行为测试与后端 3 项解析/校验测试先红后绿，前端全量 785 项与格式检查通过；桌面 UI 抽查待用户，见[右侧面板规范](specs/side-panel.md)|
|Windows受限token/Low IL/ACL/Job/stdio|已实现|真实Windows内部允许、外部拒绝、取消子树和split生命周期测试|
|WASM/WIT、权限、ZIP、hook、KV、声明式界面|已实现并接线|真实component超限/取消/停用与安装攻击；设置、审批命令、受控HTTP、主题和安全卡片回归|
|MCP 客户端配置、stdio/HTTP、会话隔离与取消|已实现，桌面真实模型待验收|配置持久化与信任、同名隔离、取消/不重放、配置竞争、计划模式及 direct/replica/worktree/scratch 的受控测试；文件系统服务器 2025.8.21 本地互操作与 SDK 1.32.2 的 HTTP 受控服务通过。OAuth、资源模板、会话资源工具和 ACP 传入配置尚未实现；图片与音频暂以说明替代，见[MCP 规范](specs/mcp.md)|
|后台Shell、子代理spawn/fork/send/wait/interrupt|已实现并接线|协作与后台任务测试；`background_run` 按会话执行位置执行（直接/worktree/副本/scratch，直接会话下不再报 INVALID_WORKSPACE），shell 前台到限（`app.tool_timeout_secs` 可配置）自动转受管后台任务继续运行；桌面端事件卡片、会话级任务面板与输入框终端图标浮层（运行中任务+时长）见[P2后台任务规范](specs/p2-background-tasks.md)，桌面 UI 抽查待用户|
|子代理可视化与spawn模型选择|已实现并接线|父子关系重建与modelId校验3项测试、前端3项测试通过；会话列表子任务徽标、事件卡片跳转、运行状态live-dot；ACP透传与管理面板未实现|
|会话列表「最近 / 项目」视图与项目置顶|已实现并接线|storage 置顶 KV 3 项、sessionList 纯函数 8 项、App 视图/置顶/搜索 3 项新增测试通过；fmt/clippy/build 与 npm test（161 项）全量通过，cargo test 仅 `chatgpt_models_require_login_before_build` 失败（main 既有，与本能力无关）；2026-11-09 侧栏会话入口重整（移除工作区下拉框与标题行 +，新增「新建聊天」按钮与项目组头新建，App 测试 51 项全通过）；2026-11-13 启动默认进入新会话草稿态（不自动打开最近会话），前端全量 274 项测试与生产构建通过；见[会话列表视图规范](specs/session-list.md)；桌面 UI 抽查待用户|
|Todo/Plan/Goal|事件与模型工具已实现，会话流渲染清单/计划/目标卡片；桌面「计划与目标」面板已实现并接线（跨会话只读汇总、演变历史、跳转会话，见[面板规范](specs/plan-goal-panel.md)）|storage 派生查询 2 项与前端 6 项新增测试通过；面板为只读派生视图，UI 手动写入不在范围，桌面 UI 抽查待用户|
|调度、会话压缩|应用存活期间单次调度、显式压缩服务已实现；桌面端周期自动化任务（五类周期、绑定会话投递、管理面板）已实现并接线，见[自动化任务规范](specs/automation.md)|missed不补跑、缺模型failed和原日志保留测试；自动化任务桌面 UI 抽查待用户|
|headless/stdio JSON-RPC|已实现|真实子进程协议错误恢复和请求测试通过|
|CLI 命令行 run/chat/diff/apply/models/sessions|已实现并接线|真实模型端到端验证通过（run 流式/JSONL 契约/diff-apply 闭环/host.lock 互斥/子代理作用域）；chat 交互与 ask 审批 y/n 抽查待用户（依赖 TTY），见[CLI 命令行规范](specs/cli.md)|
|ACP v1 agent 端（harness acp）|已实现并接线|官方SDK 5.0.0；16项映射/fixture单测与11项duplex集成测试（initialize门禁、审批ask双路径、取消、load回放、子进程冒烟）通过；真实模型端到端流式chunk、end_turn与重启load回放通过；mcpServers参数忽略，Zed实测待用户|
|Python/TypeScript SDK|源码已实现|Python SDK真实子进程2项通过；TypeScript SDK独立类型检查通过，尚未独立发布|
|NSIS安装包|0.1.4单包11.17MiB，使用系统已有WebView2|Windows 11 guest 中完成 0.1.2 安装、0.1.4 覆盖升级、默认卸载保留数据及显式清理三固定根；外部目标保留|
|NSIS离线包|仅保留0.1.2及以前的历史产物，后续不再提供|后续仅构建系统已有WebView2的单一NSIS包（skip模式）|
|发布签名与自动更新|Tauri插件接入，信任配置未启用|没有签名证书、更新公钥或发布端点，未发布|
|LSP 语义导航与编辑后诊断|已实现并接线|统一只读工具、执行位置隔离、设置和自动诊断均有模拟服务器及前端测试；真实 rust-analyzer 在 Windows 直接、副本、worktree 模式的诊断与悬停冒烟通过，TypeScript 服务器在直接模式诊断与悬停冒烟通过（真实测试均为 `#[ignore]`，按需显式运行）；桌面真实交互及真实模型端到端尚待验证，见[LSP规范](specs/lsp.md)|
|内置浏览器（browser_navigate/snapshot/click/type/press/screenshot/evaluate/configure/close）|已实现并接线|11项Rust测试（白名单/stub解析/命令契约/审批链路，含真实Edge headless全链路）通过；真实模型端到端（glm-5.3-flash）navigate→snapshot→type→click→evaluate读到预期文本，turn completed，见[浏览器规范](specs/browser.md)。2026-11-16 契约新增 forward（action=forward，真实浏览器后退→前进用例通过）并落地桌面 WebView2 可视后端：「网页」面板与 browser_* 工具人机共用同一实例、后退/前进/刷新工具栏、模型操作自动弹出面板；后端单测与前端 vitest 全过，真实桌面 UI 抽查待用户。2026-11-30 契约新增 browser_configure 与「忽略证书错误」开关：面板「...」设置菜单（用户偏好 KV 持久化，默认关闭）、agent 修改会话级；WebView2 走 `ServerCertificateErrorDetected`（运行时 ≥ 1.0.2210.55，旧运行时降级记日志）、headless 走 CDP `Security.setIgnoreCertificateErrors`（连接建立后重新应用，真实 Edge 往返用例通过），契约解析与前端设置菜单 6 项测试通过；真实自签名证书站点与桌面 UI 抽查待用户。2026-12-03 真实站点（禅道登录页，自签名证书）抽查发现 WebView2 面板路径开关无效：面板事件监听依赖的桥状态从未注册，整条监听链路静默失效；修复为面板监听经已注册的 `Arc<WebView2Backend>` 显式取桥，面板创建改为 about:blank 起步、监听就位后再导航目标，headless 路径经真实 CDP 复刻验证有效；修复后真实站点复验：面板创建路径的首航可被放行，但工具导航走 CDP `Page.navigate`，其证书错误不经 `ServerCertificateErrorDetected`（DevTools 通道处理）仍被中止；2026-12-03 二次修复：工具导航动作改走 WebView2 普通导航层（navigate/reload/GoBack/GoForward），导航成败经 `NavigationCompleted` 判定，CDP 保留给评估/输入/截图。2026-12-03 部署复验通过：开关开启，禅道登录页（自签名证书）与本机双端口自签名服务均放行（快照读到登录表单与服务响应）；开关关闭，未被放行过的新站点被拦截并返回中文失败描述。边缘行为记录：①WebView2 的 ALWAYS_ALLOW 会记忆证书例外——放行过的站点即使关闭开关仍可访问（对齐浏览器手动「继续访问」语义）；②Chromium 证书验证失败缓存——被拒绝过的站点在开关开启后立即重试仍失败，再次重试即成功；③已知小缺陷：上述失败立即重试场景的导航结果被误报为成功（完成事件未按失败上报，待修复）；④NavOutcome.url 字段未读取的 dead_code 警告待清理|
|PTY 本地交互终端（terminal_open/write/read/close）|已实现并接线|ANSI 过滤/有界缓冲单测、orchestration stub 全流程与前端测试通过；2026-11-22 终端扩展到全部执行位置（worktree/scratch 沙箱内、直接模式宿主令牌+每条输入审批，弃用 sandbox_lease 路径反推并删除 ShellService::run 死代码），真实 ConPTY 集成测试（往返/杀树/租约/worktree/scratch/direct/退出码探测）本开发机 6 项通过（此前 0xC0000142 预检跳过，本次预检通过），CI windows runner 亦真实运行；2026-11-22 真实桌面抽查暴露并修复 terminal_write 阻塞（try_exit_code 非阻塞探测），GUI 桌面宿主 ConPTY 附着在 Insider 26300 上全面失效（矩阵探针消元：两令牌路径皆坏，24H2 conhost 回归；CREATE_NO_WINDOW 已防弹窗）；2026-11-22 根治落地：优先侧载官方 ConPTY NuGet 的 conpty.dll/OpenConsole.exe 配对（缺失回退 inbox），开发机 OpenConsole 路径真实 PTY 集成 6/6 附着成功，详见 PTY 规范边界节；真实模型端到端待用户抽查；SSH 远端执行世界未实现，不能计为 P3 完成，见[PTY规范](specs/pty-execution-world.md)|
|配置预设（模型/effort/审批策略命名组合）|已实现并接线|契约 3 项、PresetService 6 项、审批分层 6 项单测与 CLI 链路/ACP 2 项集成测试先红后绿；真实 `harness run --preset` 回合完成；桌面 3 项面板测试通过；解析为显式参数>预设>宿主缺省三层，桌面审批保持交互式；2026-11-21 移除桌面发送框预设下拉（预设经设置页面板管理与三端引用，发送框级联填充测试随之移除），见[配置预设规范](specs/config-presets.md)，桌面 UI 抽查待用户|
|Skills 技能（.agents/skills 目录、catalog 注入、$name 提及、启停）|已实现并接线|skills 模块 17 项单测与 agent_flow 2 项集成（catalog 进 system、$ 注入与 $PATH 排除、禁用生效）先红后绿；CLI skills 子命令//skills 与 $ 补全 6 项测试、前端 13 项（skills 纯函数+SkillsPanel/EventCard）通过；真实模型端到端与桌面 UI 抽查待用户，见[Skills 支持规范](specs/skills.md)|
|全局指令文件（数据目录 AGENTS.md 注入系统提示）|已实现并接线|agent_flow 3 项集成（全局注入且先于项目级、32000 字符截断、空白内容静默跳过）先红后绿；runtime 层注入，CLI/桌面/ACP/子代理自动生效；真实模型端到端抽查待用户，见[全局指令文件规范](specs/global-agents-md.md)|
|输入框斜杠快捷指令（/ 命令注册表、补全弹窗、加号添加菜单）|已实现并接线|CLI 弹窗/过滤/补全/命令与真实模型回合、桌面菜单交互真实抽查通过（2026-11-06）；2026-11-07 扩展的 /plan /goal 命令与加号添加菜单 UI 抽查待用户，见[斜杠快捷指令规范](specs/slash-commands.md)|
|每回合 Token 预算（父子代理共享、UsageRing 可调）|已实现并接线|三协议用量归一化、上限工具跳过、缺失 usage 失败关闭、子代理共享预算与设置持久化集成覆盖；Rust 全工作区 all-features 测试、clippy、build、fmt 检查通过；前端全量 223 项测试与生产构建通过；自动标题一次性请求不计入回合预算，桌面 UI 抽查待用户，见[每回合 Token 预算规范](specs/token-usage-budget.md)|
|权限模式（五档审批策略 ask/edit/auto/never/guarded）|已实现并接线|contracts 决策矩阵与危险命令规则单测（Guarded 闸门 2026-11-22 扩展到命令承载类工具：shell/background_run 同守危险规则、terminal_open 一律询问）、runtime 会话策略/默认档/子代理继承与 Guarded 后台命令点名规则集成、CLI approval 与 ACP modes 测试、前端模式选择器测试通过；审批理由按直接模式区分文案；只读档复用只读 shell 白名单（2026-12-06：contracts 审批矩阵单测与 runtime 集成用例先红后绿）；四端接入接线完成；真实会话各档行为与桌面 UI 抽查待用户，见[权限模式规范](specs/permission-modes.md)|
|原生图片输入（用户附件按能力开关随消息携带、MCP 图片结算为会话附件）|已实现并接线|三协议编码 4 项、图片导入 MIME 嗅探、水合（预算/作用域/ghost 跳过）与最新消息超预算显式报错（IMAGE_BUDGET_EXCEEDED）共 7 项、MCP 图片提取集成测试先红后绿；2026-12-04 新增粘贴入口（artifact_import_data 字节导入 + 草稿态 base64 暂存，前端纯函数 3 项测试）；真实模型端到端待验收，见[原生图片输入规范](specs/native-image-input.md)|
|ask_user 提问工具（Agent 向用户提问）|已实现并接线|contracts serde 3 项、runtime 挂起/无人在场/子代理路由 3 项集成、CLI 输入解析 3 项与 console 渲染 4 项、前端提问 Modal/回放配对/隐藏思考 8 项测试通过；CLI chat 交互渲染、run 非 TTY unattended 结算、JSON-RPC ask.list/resolve、桌面 question_list/resolve 与时间线回放卡接线完成；ACP v1 以 unattended 自动结算（elicitation 转发未实现）；真实模型端到端与桌面 UI 抽查待用户，见[ask_user 提问工具规范](specs/ask-user.md)|
|项目移除（隐藏入口）与重新显示|已实现并接线|storage 隐藏 KV 往返/去重/跨重启与隐藏不影响会话恢复 2 项测试先红后绿；`workspace_remove` 仅置隐藏标记（运行中确认停止）、`workspace_reveal_hidden` 重开同路径重新显示、`WorkspaceInfo.hidden` KV 派生注入；前端右键菜单/隐藏确认/停止运行参数/重新显示提示/存档管理隐藏项目可查看可恢复 4 项测试，npm test 272 项与生产构建通过；cargo fmt/clippy/build 通过，cargo test 仅既有环境性失败（真实浏览器导航、git 子进程 ×2，主工作区复验同失败）；真实桌面 UI 抽查待用户，见[项目移除规范](specs/project-removal.md)|
|搜索provider/Office预览|未实现|不能计为P2/P3完成|
|脚本工作流/签名插件市场|未实现|不能计为P3完成|
|Agent 执行性能优化（工具批次并发调度、请求前自动压缩、HTTP 连接复用）|已实现并接线|并发段重叠/上限/屏障/取消 unknown 结算/read-before-edit（6 项）、自动压缩阈值触发/投影重置/失败语义/预算记账（4 项）、连接 keep-alive 复用与传输配置隔离（3 项）集成测试通过；桌面设置「性能」选项卡 5 项前端测试通过；真实模型收益基准对照待用户；流式提前执行未实施（待预算规范修订），见[Agent 执行性能优化规范](specs/agent-execution-performance.md)|
|直接执行模式与会话级执行位置|已实现并接线|新建项目默认直接模式（不复制、不 prepare、不建 worktree），worktree 改为会话级 opt-in；会话固化执行位置、子代理复用父 worktree；直接模式 shell 走宿主令牌与五档审批。平台/存储/运行时/前端用例见[直接执行规范](specs/direct-execution.md)；桌面真实会话抽查待用户|
|会话计划模式（只读探索、只读 shell 放行、子代理调研放行）|已实现并接线|持久化/重启恢复/worktree 拒绝/未验证历史/同会话完整回合后重入及未结算后台活动拒绝/无人值守 plan_exit 等会话计划 17 项测试、只读 shell 免审批放行/写命令与重定向拒绝/提权拒绝/沙箱不提权重跑测试、子代理调研放行 6 项测试（spawn 免审批放行与子会话强制只读、受信 agent_wait 按名暴露且未受信扩展不可执行、真实 agent_wait 报告回流、运行中调研子代理拒绝重进、结束后放行重进、非计划模式审批不变）通过；fmt/clippy/test/build 全量通过；真实模型与桌面 UI 抽查待用户，见[会话计划模式规范](specs/plan-mode.md)|
|桌面端原生交互（文本选择、光标、拖拽与拼写检查）|已实现并接线|`style.css` 集中「原生文本选择策略」区块：界面文字默认不可选（箭头光标）、输入控件恢复可选、按钮与折叠标题兜底、链接/图标不可拖出、内容白名单（消息正文、代码块、工具参数/结果、Shell 输出、diff、预览、计划面板等）恢复可选并附 `.selectable` 工具类；全部输入框 `spellCheck={false}`；前端样式测试（body 默认、会话行/组头不可选、正文与代码块可选、输入框属性）先红后绿，`npm test` 741 项与格式检查、生产构建通过，Rust 四命令通过（无 Rust 改动）；真机 UI 抽查待用户，见[桌面端原生交互约定](specs/desktop-native-feel.md)|

数据目录为宿主独占，桌面打开时headless需使用独立数据目录，避免另一个进程执行恢复时破坏活动会话。WASM采用每次调用独立Store，activate→execute/hook→deactivate，KV成功后提交；不承诺长期驻留实例状态。

0.1.2 完整验证：75 项 Rust、23 项前端、2 项 Python SDK；详见[三协议交付说明](multi-protocol-delivery.md)。

0.1.3修复首次选择空工作区时输入框禁用，新增5项回归并通过前端全部28项测试；单安装包及边界见[交付记录](delivery.md)。
