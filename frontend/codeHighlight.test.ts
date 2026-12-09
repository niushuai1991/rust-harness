import { describe, expect, it } from "vitest";
import { highlightCode, resolveLanguage } from "./codeHighlight";

describe("resolveLanguage 语言映射", () => {
  it("支持五种语言与常见别名", () => {
    expect(resolveLanguage("bash")).toBe("bash");
    expect(resolveLanguage("sh")).toBe("bash");
    expect(resolveLanguage("shell")).toBe("bash");
    expect(resolveLanguage("zsh")).toBe("bash");
    expect(resolveLanguage("xml")).toBe("xml");
    expect(resolveLanguage("html")).toBe("xml");
    expect(resolveLanguage("svg")).toBe("xml");
    expect(resolveLanguage("json")).toBe("json");
    expect(resolveLanguage("jsonc")).toBe("json");
    // highlight.js 无独立 TOML grammar，官方由 ini 语法承担。
    expect(resolveLanguage("toml")).toBe("ini");
    expect(resolveLanguage("yaml")).toBe("yaml");
    expect(resolveLanguage("yml")).toBe("yaml");
  });
  it("大小写与空白不敏感", () => {
    expect(resolveLanguage(" BASH ")).toBe("bash");
    expect(resolveLanguage("YML")).toBe("yaml");
    expect(resolveLanguage("Html")).toBe("xml");
  });
  it("未支持语言与空值返回 null", () => {
    expect(resolveLanguage("rust")).toBeNull();
    expect(resolveLanguage("js")).toBeNull();
    expect(resolveLanguage("")).toBeNull();
    expect(resolveLanguage(undefined)).toBeNull();
  });
});

describe("highlightCode 高亮", () => {
  it("bash：注释、字符串、变量与关键字", () => {
    const html = highlightCode("bash", '# 安装依赖\necho "$HOME"\nif test; then fi');
    expect(html).toContain('class="hljs-comment"');
    expect(html).toContain('class="hljs-string"');
    expect(html).toContain('class="hljs-variable"');
    expect(html).toContain('class="hljs-keyword"');
  });
  it("json：键、值字符串、数字与字面量", () => {
    const html = highlightCode(
      "json",
      '{"port": 8080, "debug": true, "name": null, "host": "127.0.0.1"}',
    );
    expect(html).toContain('class="hljs-attr"');
    expect(html).toContain('class="hljs-string"');
    expect(html).toContain('class="hljs-number"');
    expect(html).toContain('class="hljs-literal"');
  });
  it("yaml：注释、键与布尔", () => {
    const html = highlightCode("yaml", "# 配置\nname: harness\nenabled: true");
    expect(html).toContain('class="hljs-comment"');
    expect(html).toContain('class="hljs-attr"');
    expect(html).toContain('class="hljs-literal"');
  });
  it("toml：节名、键、字符串与数字", () => {
    const html = highlightCode("toml", '[server]\nhost = "127.0.0.1"\nport = 8080');
    expect(html).toContain('class="hljs-section"');
    expect(html).toContain('class="hljs-attr"');
    expect(html).toContain('class="hljs-string"');
    expect(html).toContain('class="hljs-number"');
  });
  it("xml：标签名、属性与注释", () => {
    const html = highlightCode("xml", '<div id="main"><!-- 内容 --></div>');
    expect(html).toContain('class="hljs-name"');
    expect(html).toContain('class="hljs-attr"');
    expect(html).toContain('class="hljs-comment"');
  });
  it("语言别名走同一实现", () => {
    const sh = highlightCode("sh", "# 注释");
    expect(sh).toContain('class="hljs-comment"');
    const yml = highlightCode("yml", "key: value");
    expect(yml).toContain('class="hljs-attr"');
  });
  it("代码文本被 HTML 转义，恶意输入不产生标签", () => {
    const html = highlightCode("json", '{"a": "<script>alert(1)</script>"}');
    expect(html).not.toContain("<script>");
    expect(html).toContain("&lt;script&gt;");
  });
  it("未支持语言与空代码返回 null", () => {
    expect(highlightCode("rust", "fn main() {}")).toBeNull();
    expect(highlightCode("bash", "")).toBeNull();
    expect(highlightCode("", "x")).toBeNull();
    expect(highlightCode(undefined, "x")).toBeNull();
  });
  it("任意输入不抛异常", () => {
    expect(() => highlightCode("bash", '"未闭合字符串 ${')).not.toThrow();
    expect(() => highlightCode("xml", "<a attr=")).not.toThrow();
    expect(() => highlightCode("yaml", "a: &锚 [未闭合")).not.toThrow();
  });
});
