# 原生图片输入规范

- 日期：2026-12-04（计划与实现）；2026-12-04（粘贴入口与预算显式报错）修订
- 状态：现行规范；能力与验证状态见[能力状态矩阵](../capability-matrix.md)
- 范围：用户消息图片附件的原生多模态输入（按模型 `supports_vision` 开关）、MCP 工具图片结果的会话附件结算、三协议请求编码与单请求图片预算。

## 背景与目标

此前应用不支持原生图片输入：附件仅以文本元数据 + `read_artifact`（二进制按 base64 分块）提供，模型无法"看到"图片；MCP 工具返回的图片被整体替换为一句提示而丢失。模型目录已有 `supports_vision` 三态元数据但仅作展示（见[模型设置规范](model-settings.md)）。目标：

1. 支持图片输入的模型随用户消息原生收到图片。
2. 能力未知或明确不支持的模型保持纯文本，绝不把图片发给不支持的模型。
3. MCP 图片不再丢失：结算为会话附件（内容寻址 blob + 元数据），模型经 `read_artifact` 可取回，字节不直接进入模型上下文。
4. 每请求图片总量受预算约束，防止历史重放撑爆上下文。

## 设计

### 模型能力开关

- `ModelProvider::supports_vision()`：`HttpModel` 取自 `ModelConfig.supports_vision == Some(true)`；`None`/未知与 `Some(false)` 一律按不支持处理。trait 默认实现 false。
- 双重闸门：请求前水合仅在 `provider.supports_vision()` 为真时加载图片；编码层再次按 `config.supports_vision == Some(true)` 过滤，两层任一不满足都不会发出图片。

### 图片附件水合

- `project_turn` 在投影时收集用户消息附件为图片候选（消息下标, 附件元数据）；旧附件 `media_type` 可能是 `application/octet-stream`，是否为图片由字节嗅探在结算时判断（JPEG/PNG/GIF/WebP/BMP 魔数）。
- `Runtime::hydrate_images(_with_budget)`：逐候选做会话作用域校验（`artifact_metadata`）→ blob 读取 → 魔数嗅探 → base64 编码写入 `ModelMessage.images`。作用域外、缺失、损坏或非图片的候选跳过，不阻断回合（文本附件说明仍在消息中）。
- 预算：单请求图片解码字节总量 ≤ 12MiB（`IMAGE_BUDGET_BYTES`，保守默认，待实测后调整）。**最新一条携带图片候选的用户消息受保护**：其图片放不下预算时整回合显式失败（`IMAGE_BUDGET_EXCEEDED`，经 `assistant.attempt` 事件与命令返回双通道呈现，提示压缩或分条发送），不把请求打到供应商；旧消息的媒体按保留最新丢弃、整图不截断。
- 附件提示文本保留（含 hash 与 `read_artifact` 用法），图片原文与文本说明并存；子代理与主会话共用同一请求路径，行为一致。

### 粘贴入口

桌面发送框支持直接粘贴剪贴板图片（截图/复制的图片文件）：前端提取 clipboard 中的 `image/*` 项，以 base64 经 `artifact_import_data` 命令交给宿主 `artifact_import_bytes`——与路径导入共用 20MiB 上限、图片魔数嗅探、内容寻址 blob 缓存（持久化、重启可用）与 `attachment.imported` 事件语义；生成的附件随消息正常进入原生图片链路。草稿态（会话未创建）先把 base64 暂存为输入框附件标签，发送创建会话后统一导入。命名规则：`粘贴图片-HHmmss.png`（按剪贴板 MIME 定扩展名，同批多张带序号）。

### 协议编码

- ChatCompletions：用户消息 `content` 展开为 `[{type:"text"},{type:"image_url",image_url:{url:"data:<media>;base64,<data>"}}]`。
- Responses：`content` 展开为 `[{type:"input_text"},{type:"input_image",image_url:"data:..."}]`。
- Anthropic：用户消息块顺序为 `image`（base64 source）在前、`text` 在后（官方建议）。
- 仅 `MessageRole::User` 携带图片；assistant、tool、system 不发图片。压缩请求使用纯文本投影，不携带图片。

### MCP 图片结算

- 扩展层把 `ContentBlock::Image` 暂存为 `ToolResult.images`（base64 + media_type），正文替换为占位说明；base64 无效时仅提示、不暂存。
- 结算层 `Runtime::settle_tool_images`：解码（单张上限 20MiB，与会话附件导入一致）→ 魔数嗅探修正 media_type → 落 blob → 生成 `{tool}-image-N.<ext>` 元数据与说明行（含 `artifact:<hash>` 引用），合并进 `tool.result` 事件的 `images` 字段与结果文本。
- `artifact_metadata` 作用域扫描覆盖 `tool.result` 事件的 `images` 数组；模型可用 `read_artifact` 分块读取原始字节，跨会话不可读。
- 工具结果消息不携带原生图片内容（各供应商 tool 角色的多模态兼容性不一致），以附件引用代替。

### 契约

- `ModelMessage` 增 `images: Vec<MessageImage>`（serde default、空序列跳过序列化）；`ToolResult` 增 `images: Vec<ToolImage>`（serde default、空序列跳过）；旧 JSON 原样读入，无迁移。

## 边界与风险

- 能力标记为未知/不支持的模型不会收到图片；用户可在模型设置修正三态后生效。
- 12MiB 预算未经基准验证，多图长会话会按"保留最新"丢弃较旧图片。
- 供应商单图大小限制（如 Anthropic 5MiB）仍由服务端返回，客户端尚无降采样；单请求预算超限在本地即失败，不打到供应商。
