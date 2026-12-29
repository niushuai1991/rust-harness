# 模型设置：厂商→模型两级选择与 effort 档位规范

- 日期：2026-11-06（计划批准）
- 状态：现行规范
- 范围：模型设置两级结构（供应商→模型）、内置供应商与内置模型目录、跨厂商模型规格目录与同步补全、reasoning effort 档位、按 API 自动检测模型列表、发送框级联选择、卸载"清理用户数据"勾选行为、模型输入模态元数据（图片与视频两种能力的三态记录：内置目录官方核实、自定义模型可配置、设置与选择器展示），图片能力并作为原生图片输入的运行时开关。

## 背景与目标

改造前发送框是全部已存模型的扁平下拉，不区分供应商、无 effort；设置弹窗中模型标识只能手填，供应商下没有模型列表；仓库内没有任何 reasoning effort 概念；卸载页"删除应用数据"勾选框因 `tauri.conf.json` 未设置 `deleteAppDataOnUninstall` 而从不出现（`nsis-hooks.nsh` 的清理逻辑永远不触发）。

参考 zcode（`D:\code\zcode`）的两层设计（内置只读目录 + 个人层覆盖），目标：

1. 先选厂商、再选模型：设置页按供应商维护模型列表；发送框改为 供应商 → 模型 → 档位 三级联下拉，选择跨重启保留。
2. 内置供应商（deepseek、bigmodel）名称/端点固定不可改删，新增启用/禁用开关，保留"复制后可编辑"。
3. 内置模型清单随程序分发，可启停、不可改删；内置模型固定走供应商的 Anthropic 协议端点（与 zcode 模板一致），需要其他协议时手动添加自定义模型。
4. 模型可 API 自动检测或手动录入；自定义供应商/模型支持增删改与启停。
5. effort 按模型声明档位，按协议映射请求参数。
6. 模型设置随升级保留；卸载时按"清理用户数据"勾选决定是否保留。

本规范替代[多协议接入规范](multi-protocol.md)中"模型标识手动录入"的单层模型形态。

## 设计：两层目录 + 个人覆盖

内置目录在代码中（`builtin_providers()`），用户的全部"修改"落为个人覆盖存储（SQLite settings 的 `providers`/`models` 键），升级更新内置目录不丢失用户意图。来源标记（`builtin` 字段 + 目录成员关系）控制"可启停、不可改删"。

### 内置目录

| 供应商 | 内置模型 | effort 档位 | 协议端点 |
|---|---|---|---|
| deepseek | deepseek-flash、deepseek-v4-pro | disabled/enabled | Anthropic（`https://api.deepseek.com/anthropic`） |
| bigmodel（智谱 Coding Plan） | glm-5.4、glm-5.3、glm-5.3-flash、glm-5.2、glm-5-turbo | low/high/max（默认模型 glm-5.3-flash）；disabled/high/max；disabled/enabled | Anthropic（`https://open.bigmodel.cn/api/anthropic`） |
| chatgpt（ChatGPT 账号，OAuth） | gpt-6.3-astra、gpt-6.2-sol、gpt-6.2-astra、gpt-6.1-terra、gpt-6.1-sol、gpt-6-astra、gpt-6-sol、gpt-6-luna、gpt-5.6-sol、gpt-5.6-terra、gpt-5.6-luna、gpt-5.5（照搬 codex `models-manager/models.json` 的 picker 可见条目，按其 priority 排序） | low/medium/high/xhigh/max 全系；sol/terra/astra 系含 ultra，gpt-6.3-astra 另有 persistent，luna 系至 max，gpt-5.5 至 xhigh | Responses（`https://chatgpt.com/backend-api/codex`） |

档位与成员对照 zcode 内置目录 `config/provider/zcode-builtin.json` 的 modelRules/模板 `builtinModelIds`。

### 跨厂商模型规格目录（同步补全）

自定义供应商（典型是聚合中转，如 EdgeCloud）同步到的模型 ID 与内置目录的品牌无关，只按内置目录匹配会漏掉大部分条目。`model_specs()` 按模型 ID 记录第三方厂商官方文档已核实的规格，仅在同步新增模型时补全能力；它不参与路由，也不作为供应商目录展示。

| 模型 ID | 上下文窗口 | 最大输出 | 图片输入 | 视频输入 | effort 档位 | 依据 |
|---|---|---|---|---|---|---|
| deepseek-v4-flash | 1,000,000 | 393,216 | 支持 | 不支持 | disabled/low/high/max | DeepSeek 官方 Models & Pricing：旧名仍可调用并路由到 V4.1-Flash-1214，1M 上下文、384K 输出、图像理解支持；输入模态只列文本与图像；思考档位 low/high/max，none 关闭 |
| deepseek-v4.1-flash-1017 | 1,000,000 | 393,216 | 支持 | 不支持 | disabled/low/high/max | DeepSeek 官方更新日志：V4.1-Flash 1017 快照，规格同上 |
| deepseek-v4-flash-0731 | 1,000,000 | 393,216 | 不支持 | 不支持 | disabled/low/high/max | DeepSeek 官方更新日志：V4-Flash-0731（2026-07-31 正式版，现已下线），1M 为 V4 系列标配，模型本身为文本模型（视觉实验版另行发布），思考档位 low/high/max |
| gpt-5.6-luna | 1,050,000 | 128,000 | 支持 | 不支持 | low/medium/high/xhigh/max | Microsoft Foundry 模型目录：textContextWindow 1,050,000、maxOutputTokens 128,000、输入模态文本+图像；OpenAI 官方模型页标注 Image 输入 |
| qwen3.8-max | 1,000,000 | 131,072 | 支持 | 支持 | 未核实，保持为空 | 阿里云百炼 qwen3.8-max 模型页：上下文 1,000,000、最大输出 131,072、输入模态 Image/Text/Video；档位取值官方页未列出 |

同步新增模型时按以下顺序逐字段取能力：

1. 跨厂商模型规格目录命中模型 ID：用其中已核实的字段；
2. 否则内置目录的唯一 ID 匹配：用该条目的字段；
3. 两者都没有：保持未知。

模型显示名仍优先取内置目录的唯一匹配（如 `gpt-5.6-luna` → `GPT-5.6-Luna`），无匹配时用模型 ID；同一 ID 在内置目录出现多次（冲突）时只用作名称来源，不复制能力。图像生成、视频生成等非对话模型（如 `doubao-seedream-4-5-251128`）不进入规格目录：它们的上下文窗口与输出上限不是 token 语义，同步时按未知处理，需要在设置页禁用或删除。

### 契约与存储

- `harness-contracts`：新增 `BuiltinModel`、`KNOWN_EFFORTS`（disabled/minimal/low/medium/high/max，有序）、`DefaultSelection`；`ProviderInfo` 增 `enabled`（默认 true）、`builtin_models`、`disabled_models`；`ModelConfig` 增 `efforts`、`effort`（None=跟随供应商默认）、`enabled`、`builtin`。全部 `#[serde(default)]`，旧 JSON 原样读入，SCHEMA_VERSION 保持 2，无需迁移。
- 内置供应商的个人覆盖只允许 `enabled`、`disabled_models`、`endpoint_priority` 变化；`builtin_models` 不落库，始终以程序内置为准。代理不属于供应商配置，由全局设置承担（见[网络代理规范](network-proxy.md)）。
- `ModelConfig.builtin=true` 的条目由服务层合成（id 形如 `builtin:bigmodel:glm-5.3`），拒绝经 `model.save` 修改。
- `BuiltinModel` 与 `ModelConfig` 增 `supports_vision: Option<bool>`（true=支持图片输入、false=不支持、None/缺省=未知）与 `supports_video: Option<bool>`（同上，视频输入），serde default，旧配置原样读入，无需迁移。条目 `enabled=false` 或所属供应商停用时，`build_model` 报 `MODEL_DISABLED`；内置供应商缺密钥仍报 `MODEL_CREDENTIAL`。

### effort 请求编码（对齐 zcode modelApiRules）

`config.effort=Some(v)` 时按协议注入；None 不发送任何字段：

- Anthropic：`disabled/none` → `{"thinking":{"type":"disabled"}}`；其余 → `{"thinking":{"type":"adaptive"},"output_config":{"effort":v}}`
- ChatCompletions：`thinking.type`=disabled/enabled、`enable_thinking`、`reasoning_effort` 与 `reasoning.effort`（disabled/none→"none"，enabled→"high"，其余原值）
- Responses：`{"reasoning":{"effort":v}}`（disabled/none 时省略）

`ModelRoute` 指纹不含 effort，同模型换档位可复用协议回放。

### 模型输入模态元数据

`BuiltinModel` 与 `ModelConfig` 均带 `supports_vision: Option<bool>` 与 `supports_video: Option<bool>`，两种模态各自三态：`true`=支持、`false`=不支持、`None`/缺省=未知；serde default，旧配置原样读入，SCHEMA_VERSION 保持 2。内置目录逐项对照供应商官方文档（图片 2026-11-13、视频 2026-12-30 核实）预填：

| 供应商 | 模型 | 图片输入 | 视频输入 | 依据 |
|---|---|---|---|---|
| deepseek | deepseek-flash | 支持 | 不支持 | 官方 Models & Pricing：Vision ✓，输入模态只列文本与图像 |
| deepseek | deepseek-v4-pro | 不支持 | 不支持 | 官方 Models & Pricing：Vision "Not supported" |
| bigmodel | glm-5.3 / glm-5.2 / glm-5-turbo | 不支持 | 未知 | 官方模型页：输入模态为文本；视频未核实 |
| bigmodel | glm-5.3-flash | 支持 | 未知 | 官方 VLM 页：输入含图像；视频未核实 |
| bigmodel | glm-5.4 | 支持 | 未知 | 参照 glm-5.3-flash 预填（2026-11-23 用户指定，待官方文档核实） |
| chatgpt | 全部 12 个目录模型 | 支持 | 仅 gpt-6.3-astra 支持，其余不支持 | OpenAI 官方模型页：Image（Input）徽标；视频理解指南明示仅 GPT-6.3-Astra 支持视频理解（video_read 工具），gpt-6.2-sol/6.2-astra/6.1-terra/6.1-sol 页面明示 Unsupported modalities: audio, video，其余页面输入模态只列文本+图像；Foundry 目录对 gpt-5.6-luna 明示输入模态为文本+图像 |

未核实的条目必须保持未知，不按模型名称或协议推断；自动检测仅返回模型 ID，不推断能力。自定义模型在添加/编辑弹窗为图片与视频各提供「未知 / 支持 / 不支持」三态并随配置持久化，缺省未知；内置模型只读展示。

展示规则：发送框模型列表用方框标记「图片」「视频」，只显示已确认支持的模态——未知与不支持都不显示，避免把未知当成不支持；模型设置列表行与内置模型只读弹窗用同一组方框标记，只读弹窗另附一行完整文案（如「支持图片、视频输入」「不支持图片与视频输入」「图片与视频能力未知」）。方框标记只承载模态信息，停用状态另用文字标注。

图片能力同时是原生图片输入的运行时开关：仅「支持图片输入」的模型随用户消息原生携带图片附件，未知与不支持保持文本附件 + `read_artifact`，详见[原生图片输入规范](native-image-input.md)。视频能力目前只作为记录与展示元数据，不改变附件与请求行为。


`model_fetch_available`（桌面）/`model.fetchAvailable`（JSON-RPC）：按供应商已存密钥请求模型列表——ChatCompletions/Responses 用 `GET {base}/models`（Bearer），Anthropic 用 `GET {base}/v1/models`（`x-api-key` + `anthropic-version`），解析 `data[].id` 去重排序；走全局代理设置（见[网络代理规范](network-proxy.md)）。端点不支持时错误透传，设置页保留手动录入。

### 供应商端点与模型同步

供应商连接设置在 API 密钥之后展示 Chat Completions、Responses、Anthropic 三个地址；自定义供应商至少填写一个有效地址，无需预先填写默认模型，内置供应商地址只读。模型弹窗仅选择已保存的协议，不编辑地址；供应商有未保存更改时须先保存。被已有模型引用的协议不可删除。

API Key 供应商保存地址及密钥后可在模型列表同步。系统凭据管理器确认密钥存在；按 Chat Completions、Responses、Anthropic 顺序选首个已配置端点，沿用现有模型发现请求。按供应商和模型 ID 去重，只新增、不修改或删除已有模型。新增模型先按 ID 查跨厂商模型规格目录取已核实能力，再按 ID 精确匹配全部内置目录的唯一条目补名称与其余字段；两者都无匹配时使用 ID 命名，能力未知。同步失败不写入模型，成功返回新增数量；ChatGPT OAuth 保留内置目录。模型运行仍以供应商端点为准，旧模型地址字段保留以兼容接口。

### 桌面与 CLI

- 桌面命令：`session_send` 增 `effort` 参数（`build_model_with` 覆盖档位；后台任务/计划仍用 `build_model` 走模型默认档位）；新增 `model_fetch_available`、`default_selection_get/save`（KV `app.default_selection`）。
- CLI：`run` 增 `--effort`（校验 ∈ 模型 efforts）；`models list` 输出追加 efforts 列与来源/停用标记；JSON-RPC `session.send` 支持可选 `effort`，新增 `model.setBuiltinEnabled`。
- 发送框：供应商（enabled 且有可用模型）→ 该供应商下启用模型 → effort（首项"默认"=不发送；无档位隐藏）。启动从 `app.default_selection` 恢复，失效回退第一个可用模型。

### 卸载行为

Tauri 2.12 的 NSIS 卸载确认页**无条件提供**"Delete app data"复选框（模板变量 `$DeleteAppDataCheckboxState`，与升级模式变量 `$UpdateMode` 一并由模板定义），无需任何配置字段——`deleteAppDataOnUninstall` 是 Tauri 3 的字段，在本项目锁定的 tauri-build 2.7.4 与 @tauri-apps/cli 2.12.4 双侧 schema 中均不存在，写入会导致构建失败。勾选且非升级模式时，模板先删除 `$APPDATA\BUNDLEID`/`$LOCALAPPDATA\BUNDLEID`，既有 `nsis-hooks.nsh` 借用同一勾选状态执行 `--purge-local-data`（删除 `%USERPROFILE%\.RustHarness`、历史 `%LOCALAPPDATA%\RustHarness` 与系统凭据）并跳过模板的递归删除；不勾选则全部保留。模型/供应商设置存于 SQLite 与系统凭据管理器，升级天然保留。

## 边界与风险

- 自动检测依赖供应商支持 `/models` 端点；Coding Plan 代理端点如不支持则手动录入兜底。
- effort 字段对严格校验的自定义端点可能返回 400；用户可在模型设置清空档位规避（不发 effort 字段）。
- 内置模型固定 Anthropic 协议；需要其他协议时用"添加模型"手动录入同标识模型。
