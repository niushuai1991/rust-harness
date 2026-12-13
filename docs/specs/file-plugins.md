# 文件插件系统规范

- 日期：2026-12-14（立项）
- 状态：现行规范
- 范围：目录形态的文件插件系统——市场分发、清单与约定目录、版本化安装缓存、启用状态、组件注入与桌面/CLI 两端接入。一期（内核、技能/MCP/斜杠命令注入、两端管理）已实施并合并；二期首批组件（LSP 服务器注入、bin/ PATH 追加、清单声明路径穿越校验）已实施，插件 Hook、子代理、后台安装队列与配置项 options 仍为二期实施范围。

## 背景

本项目已有面向代码执行的 WASM 插件体系（见[扩展实现报告](../extensions-report.md)），总体规范在 P3 阶段规划了市场与签名更新。文件插件承载声明式资产与文本组件（技能、斜杠命令、子代理、Hook、MCP 与 LSP 声明），宿主负责分发、启用与注入；两套体系分工：文件插件不进 WASM 沙箱，WASM 插件保留代码执行。

一期设计与机制来源为 2026-12-12 对本机一款成熟 Agent CLI 插件系统的静态调查（打包产物内嵌源码字符串，对照 npm 明文包交叉核对，并以本机已安装插件的缓存目录与市场清单实际数据验证）。当时产出的调研文档 `plugin-system-reference.md` 为机制沉淀、未立项；本文将其转正并替代，调研文档删除，文中路径与变量名一律使用通用占位符。

## 总体结构（已实施）

市场、插件、组件三层；运行时只消费缓存副本：

```
<数据目录>/plugins/
  known_marketplaces.json        # 市场登记：来源、本地位置、最近更新时间
  installed_plugins.json         # 安装登记 v2：插件名@市场名 → 条目数组
  marketplaces/<市场>/           # 市场仓库完整克隆
  cache/<市场>/<插件>/<版本或提交号>/   # 版本化安装缓存
```

安装与登记两端共用数据目录：桌面与 CLI 任一端的安装、启停、更新对另一端的下一个会话生效。

## 清单与市场（已实施）

- 市场清单 `.plugin/marketplace.json`：`name`、`owner`、`plugins[]`、`metadata.pluginRoot`（条目相对路径基准）。
- 条目字段：`name`、`description`、`author`、`category`、`source`、`homepage`、`strict`。
- 来源类型：相对市场仓库根的路径、git 地址、GitHub owner/repo、本地目录；`npm` 与 `git-subdir` 显式拒绝。
- 插件清单 `.plugin/plugin.json`：`name`（强制 kebab-case）、`description`、`version`、`author`、`homepage`/`repository`、`license`、`keywords` 与组件声明（`skills`/`commands`/`agents`/`hooks`/`mcpServers`/`lspServers`，路径为单值或数组）。`strict` 条目缺清单拒绝安装；非 strict 条目允许无清单（退化安装，按市场条目名取标识），组件仅从约定目录发现。

## 安装与启用（已实施）

- 登记以 `插件名@市场名` 为键，值为数组支持多 scope：`scope`（user/project）、`installPath`、`version`、`gitCommitSha`、`installedAt`、`lastUpdated`；文件带版本号与 V1→V2 迁移，无法识别的格式原样保留不同步。
- 安装复制插件内容到版本化缓存；同版本重复安装拒绝；卸载清登记与缓存。
- 占用与回收：版本目录 `.in_use/<pid>` 记存活进程占用，清扫清死进程标记，`.orphaned_at` 孤儿超过 30 天删除；Runtime 启动线程清扫一次。保证更新与运行中会话共存不丢内容。
- 启用状态：数据目录 `settings.json`（用户级）与执行根 `.rh/.settings.json`（项目级）的 `enabledPlugins` 分层合并，与登记核对剔除未安装项；`set_user_enabled_flag` 写回用户级表，桌面启停与 CLI 共用。

## 组件注入

约定目录优先，清单字段补充；清单声明路径缺失记警告不阻塞其余组件（fail-open）。

### 技能（已实施）

- 发现：版本目录 `skills/<name>/SKILL.md` + 清单 `skills` 路径合并去重；`SkillScope::Plugin` 携带 `plugin_root`。
- 注入：`discover_all` 并入插件技能根，回合 catalog 与 `$name` 提及全文注入全链路生效；排序上插件技能在项目约定、项目兜底与用户级之后，同名取靠前者。

### MCP 服务器（已实施）

- 发现：`.mcp.json` 的 `mcpServers` + 清单 `mcpServers` 内联。
- 注入：服务器 id 空间化为 `plugin_<插件>_<服务器>`；命令、参数与 env 中 `${RH_PLUGIN_ROOT}` 替换为版本目录；接入会话有效配置、工具权限校验等全部生效点。

### 斜杠命令（已实施）

- 发现：`commands/*.md` + 清单 `commands` 路径；frontmatter `name`/描述，非法名跳过。
- 展开：正文 `$ARGUMENTS` 模板替换并追加参数；命令名空间化为 `插件名:命令名`。
- 端面：CLI REPL `/plugins` 列表与 `/插件名:命令 参数` 展开为消息；桌面 composer 菜单合并插件命令，发送前经后端同一展开语义（未命中原样放行）。
- `harness run` 非交互模式不展开斜杠命令，原样传递：单次执行无补全语境，命令展开会隐式改写输入语义。

### 插件 Hook（二期）

- 发现：`hooks/hooks.json` + 清单 `hooks` 路径，结构与设置文件的 `hooks` 字段一致（事件 → 匹配组 → 处理器）。
- 准入：文件插件经显式安装并启用，启用动作即 Hook 授权，不引入独立的首次运行确认；授权绑定启用时的配置与入口脚本内容摘要，派发前复核——插件更新产生新版本目录后，摘要随之变化，须重新启用（即重新授权）后 Hook 才恢复执行。复用 [Agent Hooks 设计草稿](agent-hooks-draft.md)的摘要、复核与展示机制；`${RH_PLUGIN_ROOT}` 为运行时值不参与摘要，可识别入口脚本在展开后绑定内容摘要。
- 派发：合并进现有 Hook 来源顺序末位（用户、项目共享、项目本地之后），插件之间按插件标识排序；命令与参数中 `${RH_PLUGIN_ROOT}` 替换为版本目录；执行、标准输入、超时、输出限制与 `hook.started`/`hook.completed` 事件展示复用现有命令 Hook 管线。计划模式跳过插件 Hook，工作区策略约束同样生效。

### 子代理（二期）

- 发现：`agents/*.md` + 清单 `agents` 路径；frontmatter `name`（kebab-case，空间化为 `插件名:代理名`）与 `description`，正文为子代理系统提示的附加段。
- 注入：`agent_spawn` 新增可选 `agent` 参数，按名字对启用插件代理表解析，未命中报未知代理；代理表以名称与描述进 `agent_spawn` 工具描述，正文按创建时注入（懒加载）。子代理仍为普通会话派生，继承发起会话的审批策略与执行位置。

### LSP 服务器（已实施）

- 发现：清单 `lspServers`：`[{command, args, extensions}]`，形状同 [LSP 语言服务集成](lsp.md)的 `LspServerConfig`，`extensions` 为服务扩展名列表；市场条目内联声明与清单其他内联定义同属后续阶段。
- 注入：合并进会话有效服务器列表（LSP 工具与编辑后诊断共用该列表），服务器 id 空间化为 `plugin-<插件>-<服务器名>`（LSP 连接层标识校验只允许小写字母数字与连字符，与 MCP 的下划线形态不同），服务器名由命令可执行文件名派生；命令与参数中 `${RH_PLUGIN_ROOT}` 替换为版本目录。同一扩展名用户配置优先，插件服务器只增不覆盖（冲突扩展名逐个过滤，过滤后无扩展名的插件服务器丢弃）；插件之间按插件标识顺序先到先得。LSP 总开关关闭时插件服务器同样不启动。

### bin/（已实施）

- 版本目录 `bin/` 下的可执行文件在 shell 命令执行时追加进子进程 PATH（位于系统 PATH 之后），覆盖 shell 工具与后台任务。执行环境每次命令都是新进程，插件启停或更新后下一命令即生效，无需快照失效语义；PTY 交互终端不追加插件 PATH。
- bin 目录在发现时幂等授予 World 只读+执行：沙箱受限令牌的 restricting SID 不含用户 SID，数据目录默认 ACL 不放行沙箱进程；受限令牌保留旁路遍历特权，祖先目录无需授权。

### 后台安装队列（二期）

- 设置文件 `enabledPlugins` 中声明了未安装的条目时，后台队列按市场清单解析、安装并写回登记；失败逐条记录诊断，不阻塞会话；队列在 Runtime 启动及设置变化时触发。

### 插件配置项 options（二期）

- 清单 `options` 声明用户可配置项，键限合法标识符；值存数据目录 `plugins/data/<插件名>/config.json`。
- 注入：插件 Hook 子进程环境变量 `PLUGIN_OPTION_<键>`（非标识符字符替换为下划线后转大写）；MCP 命令与参数中 `${user_config.<键>}` 占位符插值。
- 管理：CLI `harness plugin configure` 以标准输入批量写值；桌面插件详情面板编辑。

## 各端接入

运行时单实现：`file_plugins` 模块挂 `Runtime`，CLI 与桌面消费同一层，UI 不独立决定是否执行。

- CLI：`harness plugin list/install/enable/disable/uninstall/configure` 与 `harness plugin marketplace add/list/update/remove`；REPL `/plugins`。
- 桌面：设置页「插件与权限」内嵌文件插件管理面板（市场添加/更新/移除、条目浏览与一键安装、已装启停/卸载）；composer 斜杠菜单合并插件命令。
- 与 WASM 插件并存：命名空间天然区分（WASM 工具 `plugin__<id>__<tool>`，文件插件 MCP 工具前缀 `mcp__plugin_<插件>_<服务器>_<工具>`）；启用状态、信任准入与工作区策略各自独立，互不影响。

## 信任与边界

- 安装与启用均为用户显式动作：市场条目浏览确认后安装，启用须已登记；无静默拉取。
- 清单声明的组件路径必须解析后落在版本目录内，拒绝目录穿越；技能与命令的清单声明路径已在校验中覆盖（拒绝绝对路径、空路径与含 `..` 组件，含符号链接解析），其余组件随各自接入实现。
- 成本模型：系统提示只常驻组件目录（名称与描述），技能正文、代理正文按调用注入；不提供按组件的 token 预算报告工具（列非目标）。

## 非目标

- `npm`/注册表来源、`git-subdir` 来源。
- 组织策略（指定市场白名单、必装 pin、插件 MCP 单独白名单）、市场替换与被顶替插件恢复。
- 账号同步分发通道（zip 下载 + 哨兵校验）。
- 呈现类组件（themes、output styles、workflows、monitors）。
- 按组件的 token 预算报告。

## 边界与风险

- 桌面插件命令清单与展开按项目源目录读项目层启用表，回合流程按执行副本读；worktree 模式下副本内 `.rh/.settings.json` 与源目录不同步时两端表现不一致。二期随组件接入将清单与展开统一为按会话执行根读取（桌面传执行根），先行实现端维持现状并在 PR 中记录。
- composer 命令展开对形如 `/x:y` 的输入有一次后端往返；未命中返回空原样发送，不拦截普通文本。
- git 来源的市场添加与更新依赖网络；命令层已用阻塞隔离执行，不阻塞桌面事件循环，超时与失败提示由命令层返回。
- 无清单退化安装只保证安装与约定目录组件可用，清单字段（版本号、声明组件）缺失不影响运行；`strict` 条目用于强制清单完整。
