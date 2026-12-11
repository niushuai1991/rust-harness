import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { SessionMarkdown } from "./SessionLinks";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});
describe("Markdown 代码块复制", () => {
  it("分别复制围栏内代码正文，不带语言行与前后围栏，保留空白与换行", async () => {
    const copy = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: { writeText: copy },
    });
    render(
      <SessionMarkdown
        content={
          "前文\r\n\r\n```rust title=test\r\nfn main() {  \r\n}\r\n```\r\n\r\n```\n  text\n```"
        }
      />,
    );
    const buttons = screen.getAllByRole("button", { name: "复制代码块" });
    expect(buttons).toHaveLength(2);
    expect(buttons[0].textContent).toBe("");
    fireEvent.click(buttons[0]);
    await waitFor(() => expect(copy).toHaveBeenLastCalledWith("fn main() {  \r\n}"));
    fireEvent.click(buttons[1]);
    await waitFor(() => expect(copy).toHaveBeenLastCalledWith("  text"));
  });
  it("行内代码、缩进代码和未闭合围栏没有复制按钮", () => {
    render(<SessionMarkdown content={"`inline`\n\n    indented\n\n```rust\nunfinished"} />);
    expect(screen.queryByRole("button", { name: "复制代码块" })).not.toBeInTheDocument();
  });
  it("正文保留仅使用回车的原始换行", async () => {
    const copy = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: { writeText: copy },
    });
    render(<SessionMarkdown content={"```js\rconst x = 1;\rlet y = 2;\r```"} />);
    fireEvent.click(screen.getByRole("button", { name: "复制代码块" }));
    await waitFor(() => expect(copy).toHaveBeenCalledWith("const x = 1;\rlet y = 2;"));
  });
  it("引用块和列表中的围栏复制正文原样（保留引用与缩进前缀）", async () => {
    const copy = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: { writeText: copy },
    });
    render(
      <SessionMarkdown
        content={" > ```js\n > const x = 1;\n > ```\n\n- 内容\n\n  ```sh\n  echo hi\n  ```"}
      />,
    );
    const buttons = screen.getAllByRole("button", { name: "复制代码块" });
    expect(buttons).toHaveLength(2);
    fireEvent.click(buttons[0]);
    await waitFor(() => expect(copy).toHaveBeenLastCalledWith(" > const x = 1;"));
    fireEvent.click(buttons[1]);
    await waitFor(() => expect(copy).toHaveBeenLastCalledWith("  echo hi"));
  });
  it("复制失败时给出反馈并可重试", async () => {
    const copy = vi
      .fn()
      .mockRejectedValueOnce(new Error("denied"))
      .mockResolvedValueOnce(undefined);
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: { writeText: copy },
    });
    render(<SessionMarkdown content={"```js\nx\n```"} />);
    fireEvent.click(screen.getByRole("button", { name: "复制代码块" }));
    expect(await screen.findByRole("status")).toHaveTextContent("复制失败");
    fireEvent.click(screen.getByRole("button", { name: "复制代码块" }));
    await waitFor(() => expect(screen.getByRole("status")).toHaveTextContent("已复制"));
  });
});

describe("Markdown 代码块语法高亮", () => {
  it("支持语言（bash）渲染高亮令牌，复制为去围栏正文", async () => {
    const copy = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: { writeText: copy },
    });
    const { container } = render(
      <SessionMarkdown content={'```bash\n# 注释\necho "$HOME"\n```'} />,
    );
    const code = container.querySelector(".markdown-code-block code");
    expect(code?.querySelector("span.hljs-comment")).toBeTruthy();
    expect(code?.querySelector("span.hljs-variable")).toBeTruthy();
    expect(code?.textContent).toContain("echo");
    fireEvent.click(screen.getByRole("button", { name: "复制代码块" }));
    await waitFor(() => expect(copy).toHaveBeenCalledWith('# 注释\necho "$HOME"'));
  });
  it("未支持语言保持纯文本，没有高亮令牌", () => {
    const { container } = render(<SessionMarkdown content={"```rust\nfn main() {}\n```"} />);
    const code = container.querySelector(".markdown-code-block code");
    expect(code?.querySelector("[class]")).toBeNull();
    expect(code?.textContent).toBe("fn main() {}\n");
  });
  it("行内代码不做语法高亮", () => {
    const { container } = render(<SessionMarkdown content={"行内 `const x = 1;` 代码"} />);
    const inline = container.querySelector("p code");
    expect(inline).toBeTruthy();
    expect(inline?.querySelector("span[class]")).toBeNull();
    expect(inline?.textContent).toBe("const x = 1;");
  });
});
