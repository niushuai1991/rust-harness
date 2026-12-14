// 手机浏览器模式（远程回环）的链接行为：点击 HTTP 链接在本机新标签打开、
// 长按唤出操作菜单、菜单两项均在手机本机执行（复制降级 execCommand、打开用
// window.open），不再转发远程命令到桌面。
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { LinkedText, SessionMarkdown } from "./SessionLinks";
import { useSidePanel } from "./sidePanelStore";

const { command } = vi.hoisted(() => ({ command: vi.fn() }));
vi.mock("./api", () => ({
  // 手机模式：desktop() 返回 false，command 委托远程回环（这里断言不被调用）。
  desktop: () => false,
  command,
  errorText: (e: unknown) => String(e),
}));

const LINK = "[站点](https://example.com/path?q=1)";

function defineClipboard(value: unknown) {
  Object.defineProperty(navigator, "clipboard", { configurable: true, value });
}
// 触屏长按：touchStart 后推进假计时器到长按时限，菜单同步弹出。
async function longPress(link: Element) {
  vi.useFakeTimers();
  fireEvent.touchStart(link, { touches: [{ clientX: 40, clientY: 60 }] });
  await act(async () => {
    vi.advanceTimersByTime(500);
  });
  vi.useRealTimers();
}

beforeEach(() => {
  command.mockReset();
  command.mockResolvedValue(undefined);
  // 手机远程页面经 http 访问，clipboard API 不存在。
  defineClipboard(undefined);
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  useSidePanel.getState().reset();
});

describe("手机端链接行为", () => {
  it("点击 HTTP 链接在本机新标签打开，不开网页视图也不转发远程命令", () => {
    const open = vi.spyOn(window, "open").mockReturnValue(null);
    render(<SessionMarkdown content={LINK} />);
    fireEvent.click(screen.getByRole("link", { name: "站点" }));
    expect(open).toHaveBeenCalledWith(
      "https://example.com/path?q=1",
      "_blank",
      "noopener,noreferrer",
    );
    expect(useSidePanel.getState().open).toBe(false);
    expect(command).not.toHaveBeenCalled();
  });

  it("长按链接唤出操作菜单", async () => {
    render(<SessionMarkdown content={LINK} />);
    await longPress(screen.getByRole("link", { name: "站点" }));
    expect(screen.getByRole("menu", { name: "链接操作" })).toBeInTheDocument();
  });

  it("长按唤出菜单后松手与点击都不触发链接打开", async () => {
    const open = vi.spyOn(window, "open").mockReturnValue(null);
    render(<SessionMarkdown content={LINK} />);
    const link = screen.getByRole("link", { name: "站点" });
    await longPress(link);
    fireEvent.touchEnd(link);
    fireEvent.click(link);
    expect(open).not.toHaveBeenCalled();
    expect(screen.getByRole("menu", { name: "链接操作" })).toBeInTheDocument();
  });

  it("长按途中移动视为滚动，不弹菜单", () => {
    render(<SessionMarkdown content={LINK} />);
    const link = screen.getByRole("link", { name: "站点" });
    vi.useFakeTimers();
    fireEvent.touchStart(link, { touches: [{ clientX: 40, clientY: 60 }] });
    fireEvent.touchMove(link, { touches: [{ clientX: 160, clientY: 260 }] });
    vi.advanceTimersByTime(600);
    vi.useRealTimers();
    expect(screen.queryByRole("menu", { name: "链接操作" })).not.toBeInTheDocument();
  });

  it("菜单「在默认浏览器中打开」在手机本机打开，不走远程命令", async () => {
    const open = vi.spyOn(window, "open").mockReturnValue(null);
    render(<SessionMarkdown content={LINK} />);
    await longPress(screen.getByRole("link", { name: "站点" }));
    fireEvent.click(screen.getByRole("menuitem", { name: "在默认浏览器中打开" }));
    expect(open).toHaveBeenCalledWith(
      "https://example.com/path?q=1",
      "_blank",
      "noopener,noreferrer",
    );
    expect(command).not.toHaveBeenCalled();
    expect(screen.queryByRole("menu", { name: "链接操作" })).not.toBeInTheDocument();
  });

  it("短按（未到长按时限）不弹菜单也不打开链接", () => {
    const open = vi.spyOn(window, "open").mockReturnValue(null);
    render(<SessionMarkdown content={LINK} />);
    const link = screen.getByRole("link", { name: "站点" });
    vi.useFakeTimers();
    fireEvent.touchStart(link, { touches: [{ clientX: 40, clientY: 60 }] });
    fireEvent.touchEnd(link);
    // 计时器已被 touchEnd 清掉，时间推进不应弹出菜单。
    vi.advanceTimersByTime(600);
    vi.useRealTimers();
    expect(screen.queryByRole("menu", { name: "链接操作" })).not.toBeInTheDocument();
    expect(open).not.toHaveBeenCalled();
  });

  it("长按菜单「复制链接」在无 clipboard 环境复制完整地址", async () => {
    // jsdom 未实现 execCommand：先补上再 spy。
    if (!document.execCommand) document.execCommand = () => false;
    const exec = vi.spyOn(document, "execCommand").mockReturnValue(true);
    render(<SessionMarkdown content={LINK} />);
    await longPress(screen.getByRole("link", { name: "站点" }));
    fireEvent.click(screen.getByRole("menuitem", { name: "复制链接" }));
    // 降级路径在点击手势栈内同步完成。
    expect(exec).toHaveBeenCalledWith("copy");
    expect(command).not.toHaveBeenCalled();
  });

  it("纯文本网址（LinkedText）点击同样在本机新标签打开", () => {
    const open = vi.spyOn(window, "open").mockReturnValue(null);
    render(<LinkedText content={"请看 https://example.org/page。"} />);
    fireEvent.click(screen.getByRole("link", { name: "https://example.org/page" }));
    expect(open).toHaveBeenCalledWith("https://example.org/page", "_blank", "noopener,noreferrer");
    expect(useSidePanel.getState().open).toBe(false);
  });
});
