# 手机远程控制（自有服务器中转）

- 日期：2026-12-15
- 状态：现行规范（一期已交付，二期为命令白名单、远程审计与 dist 推送缓存）
- 范围：手机浏览器远程操作桌面端——中转服务、桌面桥接、前端复用与响应式改造、配对与安全边界。

背景：桌面端已承载完整运行时（runtime、SQLite 事件源、广播事件通道），本设计引入手机浏览器作为第二个客户端，经用户自有服务器中转接入同一运行时。连接形态参考 zcode 的 Web 远控（桌面宿主 + 外部中转纯透传 + 手机 replayable），此处只在背景交代一次参考来源，正文均为本项目的落地方案。

## 总体架构

```text
手机浏览器（同一前端构建，浏览器模式）
  │  WSS
  中转服务 harness-relay（用户自有服务器：鉴权配对、心跳、透传、静态托管）
  │  WSS
  桌面桥接 harness-remote（出站连接；命令回环 + 事件转发）
  │
  桌面 WebView（前端执行真实 Tauri 命令）+ Runtime（事件广播与 SQLite）
```

- 手机不运行独立 Host 或 Agent；桌面端仍是唯一执行者与事实来源。
- 中转只负责配对鉴权、心跳与 `data` 帧透传，不解析业务负载，不落盘。
- 手机页面由桌面端推送的前端产物缓存托管：桌面每次连接把打包好的 `dist/` 归档推给中转（归档运行时由桌面壳从 Tauri 内嵌前端资产现打，与 WebView 服务同源），中转按房间缓存并托管；前端更新随桌面 exe 升级自动生效，中转无需随前端重新部署，多台桌面端各推各的版本、按房间隔离。
- 手机与桌面使用同一份前端构建产物（`dist/`）：Tauri 环境走 IPC，浏览器环境走 WS。
- 桌面前端同时保持原有交互不变；手机操作不改变桌面选中态。

## 中转服务 harness-relay

独立二进制（`crates/harness-relay`），部署在用户自有服务器，单进程、内存态。

### HTTP 端点

| 端点 | 行为 |
|---|---|
| `GET /ws` 升级 | WebSocket 接入，首帧 `hello` 决定角色与鉴权 |
| `GET /*` | 静态托管前端页面：显式 `--web-root` 磁盘目录优先；其次房间内桌面推送的前端产物缓存（凭据：`/connect/<token>`、`/pair/<code>` 路径或 `rh_room` Cookie）；再次编译期内嵌产物（`embed-dist` 特性）；都没有时返回内建提示/引导页。非文件路径一律回退 `index.html`（SPA 路由，含 `/pair/<code>`） |

页面定位链：显式磁盘目录 → 房间内桌面推送的前端产物缓存 → 编译期内嵌产物 → 内建提示/引导页。缓存凭据：`/connect/<token>`、`/pair/<code>`（只读解析，不消费配对码）或 Cookie `rh_room=<token>`（带凭据路径首次命中缓存时下发，HttpOnly、SameSite=Lax；后续 assets 等无路径凭据的请求靠同源 Cookie 定位房间）。缓存命中房间的资源缺失（带扩展名）直接 404、不回落内嵌产物（页面与缓存版本自洽）；index.html 响应 `Cache-Control: no-cache`，hash 文件名资源长缓存 `immutable`。无凭据且缓存与内嵌都不可用时返回引导页：尝试用 localStorage 的房间 token 跳转 `/connect/<token>`，失败则提示从桌面端获取连接地址。`/ws` 之外路径不做任何鉴权（静态资源公开）。

### WS 帧（`harness-remote-protocol` crate 定义，serde JSON）

| 帧 | 方向 | 字段 |
|---|---|---|
| `hello` | 端 → 中转 | `role`（`device`/`phone`）、`name`、`token?`、`pair?`、`version`、`dist_hash?`（桌面归档哈希，手机不带） |
| `hello-ok` | 中转 → 端 | `token`（房间令牌，重连凭据）、`paired: bool`、`pair_code?`（等待配对时下发给桌面）、`dist_needed?`（对比缓存哈希后告知桌面是否推送归档；旧中转不返回该字段时桌面不推送——旧中转会把未知帧当协议错误断连，缺省推送会造成断连死循环） |
| `error` | 中转 → 端 | `code`（`PAIR_INVALID`/`PAIR_EXPIRED`/`ROOM_GONE`/`PHONE_BUSY`/`PROTOCOL`）、`message` |
| `data` | 双向（房间内） | `payload`（不解析、原样透传） |
| `peer-state` | 中转 → 另一端 | `peer`（上线/下线的对端角色）、`online`；桌面据此显示「手机已连接」，手机据此显示「电脑离线」 |
| `ping`/`pong` | 双向 | 应用层心跳，45 秒无收到任一帧判定断开 |
| `dist-push` | 桌面 → 中转 | `version`、`hash`（归档 SHA-256）、`data`（tar.gz 的 base64）；仅桌面可发 |
| `dist-ack` | 中转 → 桌面 | `ok`、`message?`（解包失败原因） |

单帧（序列化后 JSON 字节）上限 **16 MiB**，超限直接拒绝、不做分片。上限同时覆盖前端归档推送（`dist-push` 单帧 base64 后约 2-3 MB）。取值由命令回环的最大负载决定：`session_timeline` 对大会话返回的全量快照实测可达数 MB（数千条事件），必须单帧承载；超过上限的更大快照发送失败并表现为手机端命令超时，属已知边界。`data.payload` 内为业务帧（手机 ↔ 桌面）：

| 帧 | 方向 | 字段 |
|---|---|---|
| `cmd` | 手机 → 桌面 | `id`、`name`（Tauri 命令名）、`params` |
| `cmd-res` | 桌面 → 手机 | `id`、`ok`、`result?`、`error?`（`{code, message}`；白名单拒绝时 `code` 为 `CMD_FORBIDDEN`） |
| `event` | 桌面 → 手机 | `live`（LiveEvent：durable/delta/status） |

### 配对与房间

1. 桌面连接：`hello{role:"device"}` 无 `token` 时，中转创建房间并生成 8 位配对码（5 分钟过期、一次性），回 `hello-ok{paired:false, pair_code, token}`——`token` 是房间令牌，桌面持久化到 KV；配对码由桌面渲染为二维码，内容为 `<server>/pair/<code>`。
2. 手机扫码打开页面（浏览器模式）→ 连接 `hello{role:"phone", pair:<code>}` → 中转校验配对码、确认桌面在线后绑定，向双方回 `hello-ok{paired:true, token}`（手机收到新 token，覆盖 localStorage）；此后房间进入透传。
3. 重连：任一端断开后携带 `token` 重新 `hello`，校验通过即回到房间继续透传；房间内手机连接存在时，第二个 `phone` 拒绝（`PHONE_BUSY`）。
4. 回收与重建：双方均离线超过 10 分钟房间删除（释放内存；中转进程重启等效于房间全失）。此后桌面带 `token` 重连时按原 token 重建房间——token 即房间主键，仅设备侧可触发重建，手机侧只能加入已存在的房间——桌面保持已配对态，手机旧 token 继续有效、自动重连，两端无需重新扫码；仅桌面端主动重置配对（清空本地 token 重新生成）后旧 token 才永久失效，此时手机端在 60 秒重试宽限后提示重新扫码。
5. 桌面在线期间手机可以反复断连重连（蜂窝网络切换、锁屏）；桌面断连时手机显示「电脑离线」并自动重试。
6. 前端产物缓存随房间存储：房间回收或中转重启时缓存随之释放（内存态），桌面重连（含按 token 重建房间）后自动重新推送，无需人工干预。

### 部署

- 进程参数：`--port`（默认 8787）、`--web-root`（可选）。
- 页面托管形态：桌面推送的房间缓存（生产主路径：桌面端握手后自动推送运行时打包的 `dist/` 归档，中转无需随前端更新重新部署）；`--features embed-dist` 内嵌产物（编译期内嵌仓库根 `dist/`，构建顺序先 `npm run build` 后编译 crate；`--all-features` 时 `dist/` 缺失由 build.rs 生成占位首页兜底）作兜底；外置 `--web-root` 目录（调试/热更新用）。过渡期（旧桌面 + 新中转）页面回落内嵌产物。
- HTTPS/WSS 由部署方反向代理提供（Caddy/Nginx 最小配置写入 crate README）；中转本身只监听 HTTP。
- 进程重启即房间全失（内存态），两端凭各自保存的 token 重连自动恢复（桌面重连时按原 token 重建房间，见「配对与房间」）；不做持久化。

## 桌面桥接 harness-remote

`crates/harness-remote`，不含 tauri 依赖（便于独立测试）；宿主注入：KV 存储（`runtime.store`）、事件源（`runtime.subscribe()`）、命令执行回调、审计落盘回调。

### 生命周期与状态机

`disabled → connecting → waiting_pair（二维码有效）→ paired（透传中）→ reconnecting → …`

- 配置存 KV：`remote.server_url`、`remote.enabled`、`remote.room_token`、`remote.cmd_whitelist`（命令白名单，字符串数组）、`remote.device_name`。
- `enabled` 时随应用启动自动连接；断线按 1s/2s/4s/…（上限 30s）指数退避重连；带 token 重连且房间不在（回收/中转重启）时由中转按原 token 重建房间，桌面直接回到 `paired` 态，不清 token、不重新出配对码；`ROOM_GONE` 清空本地 token 回到 `waiting_pair` 仅作为协议兜底（当前中转对设备侧不再返回该错误）。
- 重连绑定后若手机不在线（`paired:false` 且无 `pair_code`），同样上报 `paired` 态（`phone_online:false`），徽标不阻塞在「重连中」。
- 状态变化以 Tauri 事件 `remote-state` 推送前端（设置页徽标与二维码弹窗消费）。

### 命令回环（零逻辑复制）

手机 `cmd` 的执行路径：桥接先按白名单过滤（空清单 = 不限制；非空清单逐条匹配命令名，拒绝时直接回 `cmd-res{ok:false, error:{code:"CMD_FORBIDDEN"}}`，不进前端回环）→ 桥接 emit Tauri 事件 `remote-cmd-request`（含 `reqId/name/params`）→ 桌面前端监听并调用真实 `command(name, params)`（会话发送/继续类命令补哑 Channel）→ 结果经命令 `remote_cmd_result(reqId, ok, result|error)` 回到桥接 → `cmd-res` 发给手机。

- 优点：桌面能执行的命令手机全部可用（白名单内的），命令演化零维护成本；桌面前端未打开时命令报 `DESKTOP_FRONTEND_GONE`。
- 边界：远程操作等同于桌面操作（含打开项目、读取会话内容）；授权锚点是用户主动扫码配对，命令级白名单由用户在设置页显式开启。
- 配置经 watch 通道下发桥接，`remote_whitelist_set` 保存后对后续命令立即生效（进行中的连接会因配置变更重连后取到新清单）。

### 前端归档推送

- 归档来源：桌面壳运行时从 Tauri 内嵌前端产物打包 tar.gz——`AssetResolver::iter()` 枚举编译期内嵌资产，brotli 解出固化字节（刻意不走 `AssetResolver::get()`：该路径面向 WebView 服务，会给 HTML 注入每次随机的 CSP nonce，字节不稳定会破坏哈希去重）；归档条目剥前导 `/`、按名字排序，GNU 头 mtime 固定为 0、mode 0644，同内容构建产出相同字节，哈希跨平台跨机器稳定（Tauri 的资产键规范化与编译期内容变换均与编译平台无关）。dev/test 构建（devUrl 模式）无内嵌资产表，宿主返回 None 跳过推送，由中转兜底托管。
- 握手：hello 携带归档 SHA-256（`dist_hash`）；中转对比房间缓存哈希，经 hello-ok 的 `dist_needed` 告知是否需要推送（哈希一致 `false`，缓存缺失或不同 `true`；旧中转不返回该字段时桌面不推送，避免旧中转把未知帧当协议错误断连造成死循环）。
- 推送：握手成功后按需发送单帧 `dist-push`（tar.gz base64，约 2-3 MB），经下行泵写出、不阻塞命令透传泵；失败不重试，下次连接自然重推。
- 校验：中转仅受理桌面角色的 `dist-push`（手机侧一律忽略）；解包拒绝绝对路径、`..` 组件与非常规条目，归档必须含 `index.html`；哈希与现缓存一致时跳过解压直接确认。

### 远程审计

桥接产生的可追溯事件经 `RemoteHost::audit` 注入宿主落盘：

| 事件 | 记录内容 |
|---|---|
| `cmd` | 命令名、成功/失败、错误码（含白名单拒绝） |
| `pair` | 配对成功（等待扫码后的首次手机上线）与重连绑定 |
| `phone-online` / `phone-offline` | 手机接入/断开房间 |
| `room-gone` | 中转拒绝 token 重连（协议兜底；正常情况下房间按需重建，不触发） |
| `dist-push` | 前端归档推送失败（`ok:false`，错误码 `DIST_PUSH`）；成功为常态不记，避免断线重连噪声刷屏 |

- 宿主以 JSONL 追加写数据目录 `remote-audit.jsonl`（每行一条，含 Unix 毫秒时间戳）；断线重连的退避噪声不记。
- 设置页经 `remote_audit_list(limit)` 读取尾部条目（最近 20 条）；损坏行跳过，不做轮转。

### 事件转发

桥接订阅 `runtime.subscribe()`，把全部 `LiveEvent`（durable/delta/status）作为 `event` 帧转发手机，不做过滤与缓存；手机端按 `mergeEvents`（按事件 id 去重）与 delta `seen` 键去重，广播与回环通道的重复投递安全。

桌面端补齐：`lib.rs` 常驻转发循环在现有 `session-steering-event`（durable）之外，将 Delta/Status 以新事件 `session-stream-event` 推给前端，使远程发起的回合在桌面也有流式增量显示；前端监听并入同一 `receive()`，重复安全。

## 前端复用改造

### 双通道 api.ts

- `desktop()`（`isTauri()`）分流：桌面环境保持现有 `invoke` 路径不动；浏览器环境 `command()` 经 WS 发 `cmd` 帧（请求表 + 超时）。
- `send`/`resume` 浏览器模式不构造 Tauri Channel，`onEvent` 由桌面回环侧补哑通道；事件一律经 `event` 帧流回。
- 全局事件流：浏览器模式注册单一 WS 事件监听，路由到 `useChat.receive()`，并复用 `session-steering-event` 监听器的回合结束重载与自动化侧栏刷新逻辑（合并为一个共享处理器，桌面监听与手机事件流共用）。
- WS 断开自动重连（指数退避）；页面回前台立即重连；连接期间 `command()` 请求排队，连接建立后发出。

### 配对页与启动门

- `main.tsx` 浏览器模式下先经启动门：路径匹配 `/pair/<code>` 用配对码连接；路径匹配 `/connect/<token>` 时把房间令牌写入 localStorage 并清掉 URL（长期直连地址）；否则用 localStorage token 重连；`hello-ok` 后挂载 `<App/>`。
- 未配对/电脑离线时显示启动门页面（提示扫码与重试状态），不挂载 App；token 重连遇 `ROOM_GONE` 先进入等待重试（电脑端上线重建房间后自动恢复，宽限 60 秒），超时才判定凭据失效并提示重新扫码。
- 桌面模式跳过启动门，行为不变。

### 桌面能力降级（浏览器模式）

| 能力 | 行为 |
|---|---|
| 文件选择/保存对话框（附件导入、导出、文件链接） | 按钮隐藏或点击提示「桌面端可用」 |
| 右侧「网页」面板（WebView2） | 隐藏入口；正文 HTTP/HTTPS 链接点击与链接菜单「在默认浏览器中打开」改为在手机本机新标签页打开，长按链接唤出复制/打开菜单，复制带 `execCommand` 降级 |
| 窗口状态、托盘等宿主能力 | 不触碰（现有 `isTauri` 守卫已覆盖） |

时间线渲染、Markdown/代码高亮、审批卡、提问卡、输入框、会话列表等直接复用现有组件，不做阉割。

### 响应式改造

- `≤700px`：侧栏改为覆盖式抽屉（topbar 汉堡按钮开关，路由点击后自动收起）；右侧面板改为全屏覆盖，面板顶栏提供收起按钮，收起时保留已打开的标签；输入框与顶栏压缩留白，触控目标不小于 36px。
- `701–1100px`：沿用现有 1100px 断点（侧栏 225px）。
- 桌面布局（>1100px）完全不变。

### 设置页「手机连接」（仅桌面模式显示）

- 服务器地址输入 + 启用开关 + 状态徽标（未启用/连接中/等待配对/已连接/重连中）。
- 「生成配对二维码」：`waiting_pair` 态展示二维码（npm `qrcode` 生成 SVG）与链接文本、过期倒计时；重置按钮清空 KV token 重新配对。
- 「手机连接地址」：已配对（`paired`/`reconnecting` 等）时常驻展示 `<server>/connect/<token>`（房间令牌直连，长期有效），一键复制；手机浏览器打开即连接并记住令牌，无需扫码。命令 `remote_pair_link_get` 返回，未配对或未配置服务器时为空（面板隐藏）。
- 「限制手机可执行的命令」：开关 + 每行一个命令名的列表（`remote_whitelist_get` 回填、`remote_whitelist_set` 保存）+「填入常用命令」预设；开关关闭 = 不限制，开启时空列表不允许保存。开关关闭立即生效（下发空清单）。
- 「最近远程活动」：尾部 20 条审计条目（时间、类型、命令结果），随 `remote-state` 状态变化与手动刷新按钮更新。

## 安全边界

- 配对码：8 位、5 分钟、一次性；房间 token：32 字节随机十六进制，仅存两端本地（KV/localStorage）与中转内存。持有 token 即为房间成员：设备侧重连可按 token 重建房间，手机侧只能加入已存在的房间；token 泄露等同于房间控制权泄露，与连接凭据本身的暴露面一致。桌面「手机连接地址」（`<server>/connect/<token>`）内含 token，等同房间控制权，仅自用，UI 明示请勿外发。
- 中转不解析、不落盘 `data.payload`；部署文档要求 HTTPS（反向代理终结 TLS）。
- Cookie `rh_room` 只承载房间 token，暴露面与两端本地存储的 token 一致（HttpOnly，站点内自动携带）。
- 前端产物缓存仅受理桌面角色的推送，内容为桌面构建内嵌产物；缓存随房间回收释放，不落盘。
- 手机端命令能力 = 桌面前端能力经白名单过滤后的子集（默认不限制，用户显式开启后逐条匹配）；Agent 副作用仍受权限模式约束，审批卡在两端同步出现，`approval_resolve` 先到先得（现有命令语义）。
- 手机发起的命令、配对与手机上下线均记入桌面端本地审计日志（`remote-audit.jsonl`），设置页可查看。
- 二期不做：端到端加密（中转只见密文）、多手机连接、手机推送通知。列入后续。

## 一期范围与验收

| 项 | 要求 |
|---|---|
| 配对 | 桌面扫码 → 手机浏览器进入会话界面；配对码过期/重放被拒 |
| 浏览 | 会话列表、时间线（含 Markdown/代码块）、审批/提问卡与桌面一致 |
| 操作 | 发送输入、审批裁决、提问回答、取消回合均生效且两端同步 |
| 同步 | 手机刷新/断网恢复后自动重连并补齐事件；桌面选中态不被手机改变 |
| 降级 | 浏览器模式下桌面专属入口隐藏，无控制台报错；桌面模式行为与现状完全一致 |
| 测试 | 协议 serde 往返、中转配对/透传/回收、桥接状态机与 cmd 回环、api 双通道均有自动化测试 |
| 验证 | `cargo fmt/clippy/test/build` 全绿（含桌面 crate），前端 `format:check`/`vitest` 通过 |

## 二期范围与验收

| 项 | 要求 |
|---|---|
| 白名单 | 默认不限制；开启后白名单外命令被拒（`CMD_FORBIDDEN`）且不进前端回环，保存立即生效 |
| 审计 | 手机命令（含拒绝）、配对、手机上下线与房间回收全部落盘 JSONL，设置页可查最近 20 条；断连重试噪声不记 |
| 内嵌 | `--features embed-dist` 构建的单二进制可直接托管手机页面；显式 `--web-root` 优先；`dist/` 缺失时 all-features 构建不失败（占位首页兜底） |
| 测试 | 桥接白名单与审计集成测试、审计 JSONL 读写单元测试、内嵌回落（feature 双态）测试、面板白名单/审计 UI 测试 |
| 验证 | `cargo fmt/clippy/test/build` 全绿（含桌面 crate 与 `embed-dist` 特性），前端 `format:check`/`vitest` 通过 |

后续预留：端到端加密、多手机与设备管理面板、手机推送通知。
