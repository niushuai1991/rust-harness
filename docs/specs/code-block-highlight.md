# 会话代码块语法高亮

- 日期：2026-12-09
- 状态：设计及验收规范
- 范围：桌面会话 Markdown 围栏代码块的渲染；相关：[桌面端原生交互约定](desktop-native-feel.md)、[回合回复呈现](turn-reply-presentation.md)。

## 目标与行为

会话时间线、计划面板与审批弹窗中的 Markdown 围栏代码块（`SessionMarkdown` 一处渲染路径）对 bash、xml、json、toml、yaml 五种语言做词法高亮；行内代码、未支持语言与其他区域保持纯文本。语言按围栏信息行首个词识别，大小写与首尾空白不敏感，并接受常见别名：sh、shell、zsh 映射 bash；html、svg 映射 xml；jsonc 映射 json；yml 映射 yaml；toml 由 highlight.js 的 ini 语法承担（官方无独立 TOML grammar）。识别不出的语言（含 rust、js、空信息行）不高亮。

高亮不改变代码块既有行为：语言标签、复制按钮、复制围栏内代码正文（去掉语言信息行与前后围栏，正文内容原样保留）、未闭合围栏回退普通 `<pre>` 等均保持原样。渲染为同步调用，不引入异步初始化或加载态。

## 实现要点

- 依赖 highlight.js（`highlight.js/lib/core` + `lib/languages/{bash,xml,json,ini,yaml}` 按需注册），不引入其主题样式表；令牌配色由项目自定义的浅色 `.markdown-code-block .hljs-*` 规则承担，未覆盖的令牌类保持默认文本色。
- 高亮模块为纯函数：`resolveLanguage` 归一化语言名并返回注册 id 或 null；`highlightCode` 返回 highlight.js 输出的 HTML 片段（代码文本被转义，class 为固定令牌名），未支持语言、空代码或异常输入返回 null 并回退纯文本。
- react-markdown 的 `code` 组件按 `language-xxx` class 拦截：命中支持语言时以 `dangerouslySetInnerHTML` 注入高亮片段，否则原样渲染；复制正文从围栏原文提取（去掉前后围栏），不经过高亮输出。

## 验收

覆盖五种语言各自代表性令牌（bash 注释/字符串/变量/关键字、json 键与值字符串/数字/字面量、yaml 注释/键/布尔、toml 节名/键/字符串/数字、xml 标签名/属性/注释）、别名映射、大小写与空白容忍、未支持语言与行内代码回退、复制内容为去围栏正文、恶意输入的 HTML 转义、任意非法输入不抛异常，以及令牌配色的实际样式断言。按仓库要求运行前端检查。
