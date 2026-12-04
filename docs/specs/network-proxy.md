# 网络代理：模型与账号流量的全局三档代理设置规范

- 日期：2026-12-05（计划批准）
- 状态：现行规范；能力与验证状态见[能力状态矩阵](../capability-matrix.md)
- 范围：模型请求、ChatGPT 账号 OAuth（登录、刷新、登出）、模型列表拉取与供应商额度请求的全局代理设置（不使用代理 / 跟随系统 / 自定义），桌面「设置 → 网络」入口与 CLI 同源行为；`ProviderInfo`/`ModelConfig` 上原代理字段的移除与兼容。

## 背景与目标

改造前代理挂在供应商与模型配置上（`ProviderInfo.proxy`/`ModelConfig.proxy`，供应商级配置、模型经 `resolve` 跟随供应商），存在三个问题：每个供应商单独配置，多供应商无法共享；只覆盖 HTTP(S) 代理 URL 一种形态，无法表达"跟随系统"或"彻底禁用"；模型设置界面承载网络配置，职责混杂。此外 reqwest 以 `default-features=false` 构建且客户端未显式装配代理之外的策略，行为依赖隐式默认（读环境变量），系统代理设置从不参与。

目标：

1. 代理成为全局设置：三档语义明确（不使用代理、跟随系统、自定义地址），一处配置覆盖模型请求、ChatGPT OAuth、模型列表与额度请求。
2. 「跟随系统」真实生效：reqwest 启用 `system-proxy` 能力，Windows 读 Internet 设置、macOS 读系统配置，环境变量继续参与。
3. 「不使用代理」彻底禁用：即使环境变量或系统代理存在也直连。
4. 模型设置移除代理字段；旧数据原样兼容，不做自动迁移。

## 设计

### 契约与存储

- `harness-contracts` 新增 `ProxyMode`（`direct`/`system`/`custom`，缺省 `direct` 的 serde 语义仅用于字段缺省，整体缺省值见下）与 `ProxySettings { mode, url }`；`url` 仅 `custom` 时消费。
- 全局设置存 SQLite settings KV `app.proxy`；键缺失、值损坏或字段非法时回退缺省 `{ mode: system, url: "" }`。
- `ProviderInfo.proxy` 与 `ModelConfig.proxy` 从契约删除；serde 默认忽略未知字段，旧记录原样读入，`SCHEMA_VERSION` 不变，无需迁移。旧数据里配置过的供应商级代理升级后不再生效，需在新设置里重新配置。

### 三档语义与客户端装配

唯一装配点 `apply_proxy(builder, &ProxySettings)`（`harness-runtime::model`），模型流式请求（`HttpModel` 两条客户端构建路径）、模型列表拉取、供应商额度请求与 OAuth 客户端（`oauth_client`）共用：

| 档位 | reqwest 行为 |
|---|---|
| `direct` | `ClientBuilder::no_proxy()`：显式禁用一切代理，环境变量与系统设置均被忽略。 |
| `system` | 不干预 builder：读环境变量（`HTTP_PROXY`/`HTTPS_PROXY`/`ALL_PROXY`/`NO_PROXY`），Windows/macOS 再由系统设置按 scheme 补充覆盖（系统代理开关关闭时不覆盖环境变量值）。 |
| `custom` | `Proxy::all(url)` 显式挂载；仅接受 `http(s)://` 与 `socks5`/`socks5h` scheme 且带主机的地址。 |

- 地址校验不依赖 `reqwest::Proxy::all`（它对任意可解析 URL 都返回 Ok，未知 scheme 要到连接期才失败），由 `valid_proxy_url` 做 scheme 白名单校验；`set_proxy_settings` 保存时与 `apply_proxy` 构建时双重校验，构建失败报 `MODEL_PROXY`。
- workspace 的 reqwest features 新增 `system-proxy`；该能力同时使 `web_fetch`、MCP、插件 UI 等其余 reqwest 出网点在 `system` 语义下跟随系统设置（这些出网点不消费 `custom`/`direct` 档，保持 reqwest 默认行为）。
- 进程级连接复用缓存的 key 含 `ProxySettings`；修改设置后新配置生成新客户端，进行中的请求按旧快照完成，下一回合起生效。
- `HttpModel` 携带解析后的 `ProxySettings`，由 `build_model_with`/`test_model` 在构建时从 KV 读取注入；`ProviderInfo`/`ModelConfig` 不再携带代理。

### 作用范围

| 流量 | 是否受代理设置控制 |
|---|---|
| 模型流式请求（三协议） | 是 |
| ChatGPT OAuth 登录 / token 刷新 / 登出吊销 | 是 |
| 模型列表拉取（`/models`） | 是 |
| 供应商额度请求（智谱 quota、ChatGPT usage） | 是 |
| `web_fetch`、MCP、插件 UI 等工具网络 | 仅 `system` 档下随 reqwest 默认行为，不受 `custom`/`direct` 控制 |

## 桌面与 CLI

- 桌面命令：新增 `proxy_settings_get` / `proxy_settings_set`（保存时校验 custom 地址）；设置页新增「网络」分类（分组「扩展与安全」），三档单选 + custom 地址输入，保存成功/失败即时反馈，失败回滚到最近确认值。
- 模型设置面板移除供应商代理输入；ChatGPT 登录卡片与 CLI `harness login`/`logout` 改用全局设置。

## 测试与验证

- 单元：缺省回退（键缺失/值损坏/字段非法）、KV 往返、custom 非法地址拒绝且保持原值、wire 格式稳定（缺 `url` 字段可读）、`apply_proxy` 三档构建与非法地址拒绝。
- 集成（`tests/proxy_modes.rs`，环境变量操作限定单测试避免并行污染）：custom 模式把 base_url 指向不可路由地址并挂本地 mock 代理，请求成功只能来自代理；direct 模式在设置了 `HTTP_PROXY`（死端口）的环境下仍直连成功；system 模式断言可连通上游（转发路径取决于本机环境变量与系统代理状态，不在此断言具体路径）。
- 前端：`NetworkPanel.test.tsx` 覆盖加载默认、三档切换保存、custom 空地址提示、保存失败回滚。

## 边界与风险

- 升级行为变更：旧供应商级代理不再生效（不做自动迁移：多供应商代理值无法唯一映射到全局单值）。
- `system` 档的实际转发路径由环境决定（环境变量与系统设置组合），故障排查时先确认两者。
- `custom` 档不支持带认证参数解析差异较大的 scheme（仅接受 http/https/socks5/socks5h）；需要 PAC 或按域名分流代理时暂不支持。
- CLI 无桌面设置入口，代理与桌面同源（同一 KV）；容器/无系统代理环境下 `system` 档表现为读环境变量。
