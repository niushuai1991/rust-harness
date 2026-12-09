/// highlight.js 按需注册：只引入会话代码块支持的五种语言，控制打包体积。
import hljs from "highlight.js/lib/core";
import bash from "highlight.js/lib/languages/bash";
import xml from "highlight.js/lib/languages/xml";
import json from "highlight.js/lib/languages/json";
import ini from "highlight.js/lib/languages/ini";
import yaml from "highlight.js/lib/languages/yaml";

hljs.registerLanguage("bash", bash);
hljs.registerLanguage("xml", xml);
hljs.registerLanguage("json", json);
// highlight.js 无独立 TOML grammar，官方由 ini 语法承担（TOML, also INI）。
hljs.registerLanguage("ini", ini);
hljs.registerLanguage("yaml", yaml);

/// 围栏语言名到注册语言 id 的映射；未列出的语言不高亮，保持纯文本。
const LANGUAGE_ALIASES: Readonly<Record<string, string>> = {
  bash: "bash",
  sh: "bash",
  shell: "bash",
  zsh: "bash",
  xml: "xml",
  html: "xml",
  svg: "xml",
  json: "json",
  jsonc: "json",
  toml: "ini",
  yaml: "yaml",
  yml: "yaml",
};
/// 归一化围栏语言名：大小写与首尾空白不敏感；未支持返回 null。
export function resolveLanguage(language: string | undefined | null): string | null {
  return LANGUAGE_ALIASES[language?.trim().toLowerCase() ?? ""] ?? null;
}
/// 同步高亮代码文本，返回可安全注入的 HTML 片段（highlight.js 对文本转义，
/// class 值为固定令牌名）；未支持语言或空代码返回 null，异常输入回退 null。
export function highlightCode(language: string | undefined | null, code: string): string | null {
  const id = resolveLanguage(language);
  if (!id || !code) return null;
  try {
    return hljs.highlight(code, { language: id, ignoreIllegals: true }).value;
  } catch {
    return null;
  }
}
