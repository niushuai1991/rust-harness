# CLI 服务模式（`harness serve`）

- 日期：2026-12-24（计划拟制并实施）
- 状态：现行规范
- 范围：`harness serve` 服务模式——CLI 进程常驻、复用远程链路接入手机浏览器、命令在 CLI 侧直接执行。手机远程控制的总体架构、配对与协议见[手机远程控制规范](remote-mobile-control.md)，本文只写 CLI 侧的落地方案。

## 目标形态

终端运行 `harness serve` 后进程常驻：手机浏览器打开既有连接地址即可操作会话（列表、时间线浏览、发送、审批裁决、提问回答、取消回合、项目改动查看），与桌面端一致的界面。手机前端与中转服务零改动。

- relay 地址缺省读已配置的 KV（与桌面共享）；`--relay` 仅作覆盖。
- 配对 token、命令白名单与桌面同键共享：桌面与 CLI 服务之间切换运行时，手机凭同一房间 token 自动重连，无需重新配对。
- 模型凭据复用桌面配置（Windows 凭据管理器键名不绑数据目录；Linux 凭据按数据目录隔离，`--data-dir` 不同则需重新配置）。

## 总体架构

```text
手机浏览器（同一前端构建，浏览器模式，零改动）
  │  WSS
中转服务 harness-relay（既有服务器，零改动）
  │  WSS
harness serve 进程（CLI 服务模式）
  ├─ Runtime + orchestration（既有装配：自动化、定时任务照常运行）
  ├─ harness-remote 桥接（复用，CliHost 注入）
  │     ├─ KV：remote.server_url / remote.room_token / remote.cmd_whitelist（与桌面同键）
  │     ├─ 状态上报：终端状态行（等待配对时打印配对链接）
  │     ├─ 审计：harness-remote 公共函数落数据目录 remote-audit.jsonl
  │     └─ dist_bundle：构建期打包的 dist 归档（握手后按需推送）
  └─ 手机命令适配器 remote_exec：Tauri 命令名 → runtime 方法
```

- 命令执行不走桌面前端回环（无 WebView 可用）：适配器把手机端 Tauri 命令名与参数直接转为 runtime 方法调用，业务零复制——桌面命令层与 CLI 适配器是同一批 runtime 语义的两个宿主入口。
- 事件流沿用既有设计：runtime `subscribe()` 的 `LiveEvent` 经桥接作为 `event` 帧流回手机；手机端审批卡、时间线渲染与桌面回环路径完全一致。

## 命令行接口

```text
harness serve
  --relay <URL>       # 可选；覆盖 KV 中的中转地址并写回，下次 serve 沿用
  --name <NAME>       # 可选；设备显示名（hello 上报），缺省「主机名 · CLI 服务」
  --whitelist <CMD,CMD>  # 可选；逗号分隔命令白名单，缺省沿用已保存配置（未配置不限制）
  --data-dir <PATH>   # 全局参数，同既有 CLI
```

- 启动时 KV 与 `--relay` 都没有地址则报 `REMOTE_UNCONFIGURED`，提示先在桌面端配置或用 `--relay` 指定。
- 启动即连接：serve 的意图就是接入远程，不受 KV `remote.enabled` 约束。
- 退出方式 Ctrl+C：停止运行中的会话任务（`cancel_all`）后退出；服务进程随终端窗口存活，开机自启与后台化不在本期范围。

## 与桌面命令层的语义差异

| 项 | 桌面前端回环 | CLI 服务适配器 |
|---|---|---|
| `session_send` / `session_resume` | 走 `run_session_with_attachments_interactive`（审批挂起等人） | 同 interactive 路径——手机端是交互端，审批卡在手机裁决；CLI `session.send` 是无人值守路径（审批立即报错），不适配远程场景 |
| 事件回放 | 补哑 Channel，事件走广播与流事件 | 无 Channel：手机端事件由桥接 `event` 帧承担，`onEvent` 参数忽略 |
| 模型解析 | 前端传选中的 modelId | `modelId` 缺省时按 CLI 解析链兜底（显式 > `cli.default_model` > 可用模型） |
| 标题生成 | 会话操作登记（取消协同） | 30 秒超时兜底，不做操作登记 |

## 命令适配范围

启动必需与核心操作经 `remote_exec` 直接执行；清单外的命令返回 `UNSUPPORTED`（手机端 UI 已有错误提示路径），按需逐步扩清单。

| 分组 | 命令 |
|---|---|
| 启动必需 | `workspace_list`、`workspace_open`、`session_list`、`session_get`、`session_active_list`、`model_list`、`provider_list`、`approval_mode_get`、`default_selection_get`、`default_selection_save`、`plan_overview`、`skill_list`、`token_budget_limit_get` |
| 会话操作 | `session_create`、`session_send`、`session_resume`、`session_cancel`、`session_steer`、`session_timeline`、`session_events`、`session_turn_assistant_content`、`session_search`、`session_rename`、`session_archive`、`session_delete`、`session_restore`、`session_title_generate`、`session_fork`、`session_compact`、`session_plan_get`、`session_plan_set` |
| 审批与提问 | `approval_list`、`approval_resolve`、`question_list`、`question_resolve` |
| 项目改动 | `workspace_diff`、`workspace_file_diff`（含 worktree 参数）、`workspace_file_preview`、`workspace_mention_files` |

- 文件预览的相对路径按会话执行根解析（直接模式=源目录、副本=隔离副本、worktree=会话 worktree、无项目=数据目录独立 root），与桌面命令层同源。
- 设置页多数写操作（自动化、MCP、Hook、供应商凭据管理等）暂不支持；侧聊复用既有 `session_steer`/`session_cancel`，无新增命令。

## 前端归档推送（dist）

- CLI 构建期由 `crates/harness-cli/build.rs` 把仓库根 `dist/` 打包为 tar.gz 写入 OUT_DIR 并 `include_bytes!` 嵌入；归档条目按完整路径字典序排序、mtime 固定 0、mode 0644（与桌面壳 `pack_dist_archive` 约定一致，同内容 → 同字节）。
- 打包逻辑在 `harness-dist-pack` 小 crate（build-dependency），归档在内存组装后落盘并跳过输出文件自身，输出路径位于打包根内不会污染归档。
- dist 缺失（未跑 `npm run build` 的纯 cargo 构建）时为空归档，`dist_bundle` 返回 None 跳过推送，中转按磁盘目录/内嵌产物兜底托管手机页面。
- Linux musl 发布资产如需自带页面，CI 需先跑前端构建再编译 CLI；当前发布通道不打包（页面由中转兜底）。

## 配置共享与互斥

- CLI 与桌面共用默认数据目录 `~/.RustHarness`；同一数据目录只允许一个宿主进程（既有 `host.lock` 独占），服务模式与桌面端二选一运行。
- 共享 KV 键：`remote.server_url`、`remote.room_token`、`remote.cmd_whitelist`、`app.default_selection`、`app.default_approval_mode`。
- 中转侧房间以 token 为主键：桌面下线、`harness serve` 接管同一 token 时房间按需重建，手机无感知。

## 远程审计

- 桥接事件（命令执行、配对、手机上下线、房间回收、dist 推送失败）经 `harness-remote` 公共函数追加写数据目录 `remote-audit.jsonl`，格式与桌面端一致（两端实现同源，`src-tauri` 的审计读写已收敛至该 crate）。
- CLI 服务无设置页，审计日志供本地排查与后续命令查看；损坏行读取时跳过。

## 测试与验收

| 项 | 要求 |
|---|---|
| 适配器 | 手机命令 → runtime 的行为契约（会话全生命周期、审批/提问列表、权限模式与默认选择往返、interactive 发送至回合完成、标题生成取模型首行）有集成测试 |
| 兜底 | 清单外命令返回 `UNSUPPORTED` 且错误消息含命令名 |
| 配置 | relay 地址参数覆盖并写回 KV、缺省读 KV、两侧缺失报 `REMOTE_UNCONFIGURED`；白名单逗号分隔解析 |
| 归档 | dist 打包排序与字节稳定、缺 index.html 写空归档、输出文件不进归档 |
| 端到端 | CliHost 真连本地 relay：房间 token 持久化、手机凭 token 重连、命令回环成功、UNSUPPORTED 错误码原样回传、审计落盘 |
| 回归 | 桌面审计读写切换公共函数后桌面 crate 测试全绿；`cargo fmt/clippy/test/build --all-features` 全绿，桌面 crate 以 `-p rust-harness-desktop` 单独验证 |

## 风险与边界

- 设置页多数写操作暂不支持（UNSUPPORTED 报错提示），手机端对应入口表现为明确错误而非静默失败。
- 会话发送阻塞到回合结束，命令回环超时 30 分钟（与桌面回环一致的既有边界）；事件流不受影响。
- 服务进程随终端存活；终端关闭即退出。Windows 下终端最小化或锁定不影响服务运行。
- 长时间无人值守常驻的稳定性（连接退避、审计日志增长无轮转）与桌面端同等既有边界。

## 后续预留

- `automation_*` / `job_*` / `schedule_*` 等管理命令接入适配器。
- Windows 开机自启与后台化（服务安装器/计划任务）。
- 手机端连接地址二维码在终端直接渲染（当前打印链接）。
