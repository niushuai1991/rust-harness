import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { SessionMarkdown } from "./SessionLinks";
import { useSidePanel } from "./sidePanelStore";

const { command } = vi.hoisted(() => ({ command: vi.fn() }));
vi.mock("./api", () => ({
  desktop: () => true,
  command,
  errorText: (e: unknown) => String(e),
}));

beforeEach(() => {
  command.mockReset();
  command.mockResolvedValue(undefined);
});
afterEach(() => {
  cleanup();
  useSidePanel.getState().reset();
});

describe("会话消息里的本地文件链接", () => {
  it("相对路径 Markdown 链接打开右侧预览而不是导航", () => {
    render(<SessionMarkdown content={"文件：[故事](story/20261204-rensheng-fuben-henan.md)"} />);
    // fireEvent.click 返回 false 表示默认行为已被阻止（页面不会被导航重载）。
    expect(fireEvent.click(screen.getByRole("link", { name: "故事" }))).toBe(false);
    expect(useSidePanel.getState()).toMatchObject({
      open: true,
      view: "preview",
      previewPath: "story/20261204-rensheng-fuben-henan.md",
    });
    expect(command).not.toHaveBeenCalled();
  });

  it("Windows 绝对路径 Markdown 链接保留 href 并打开预览", () => {
    render(<SessionMarkdown content={"[笔记](D:/notes/a.md)"} />);
    const link = screen.getByRole("link", { name: "笔记" });
    expect(link.getAttribute("href")).toBe("D:/notes/a.md");
    fireEvent.click(link);
    expect(useSidePanel.getState()).toMatchObject({
      view: "preview",
      previewPath: "D:/notes/a.md",
    });
  });

  it("无法预览的文件类型交给系统关联程序打开", () => {
    render(<SessionMarkdown content={"[附件](story/report.docx)"} />);
    expect(fireEvent.click(screen.getByRole("link", { name: "附件" }))).toBe(false);
    expect(command).toHaveBeenCalledWith("open_local_file", {
      path: "story/report.docx",
      sessionId: null,
    });
  });

  it("锚点链接不导航也不调用宿主命令", () => {
    render(<SessionMarkdown content={"[跳转](#section)"} />);
    expect(fireEvent.click(screen.getByRole("link", { name: "跳转" }))).toBe(false);
    expect(command).not.toHaveBeenCalled();
  });

  it("HTTP 链接仍打开右侧网页视图", () => {
    render(<SessionMarkdown content={"[官网](https://example.com/x)"} />);
    fireEvent.click(screen.getByRole("link", { name: "官网" }));
    expect(useSidePanel.getState()).toMatchObject({
      view: "web",
      webUrl: "https://example.com/x",
    });
  });

  it("系统打开失败时显示错误提示", async () => {
    command.mockRejectedValue("找不到文件");
    render(<SessionMarkdown content={"[附件](story/missing.bin)"} />);
    fireEvent.click(screen.getByRole("link", { name: "附件" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("找不到文件");
  });
});
