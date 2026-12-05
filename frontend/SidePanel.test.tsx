import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { SidePanel } from "./SidePanel";
import { useSidePanel } from "./sidePanelStore";
vi.mock("./PlansPanel", () => ({
  PlansPanel: () => <div>计划索引视图</div>,
  PlanDetailPanel: ({ sessionId }: { sessionId: string }) => <div>计划详情 {sessionId}</div>,
}));
vi.mock("./ChangesView", () => ({
  ChangesView: ({ workspaceId }: { workspaceId: string }) => <div>更改视图 {workspaceId}</div>,
}));
vi.mock("./PdfView", () => ({
  PdfView: ({ path, sessionId }: { path: string; sessionId: string }) => (
    <div>
      <div>PDF 视图 {path}</div>
      <div>PDF 会话 {sessionId}</div>
    </div>
  ),
}));
vi.mock("./PreviewView", () => ({
  PreviewView: ({ path }: { path: string | null }) => <div>预览视图 {path ?? "空"}</div>,
}));
vi.mock("./SideChatView", () => ({
  SideChatView: ({
    sessionId,
    parentSessionId,
  }: {
    sessionId: string;
    parentSessionId: string | null;
  }) => (
    <div data-testid="side-chat-view">
      <span>
        侧聊视图 {sessionId} / {parentSessionId ?? "无"}
      </span>
      <textarea aria-label="侧聊消息" />
    </div>
  ),
}));
const sideChatProps = {
  workspaceId: "w",
  modelId: "m",
  effort: null,
  sessions: [],
  activeIds: new Set<string>(),
  approvals: [],
  questions: [],
  onResolveApproval: () => {},
  onResolveQuestion: () => {},
  onOpenSession: () => {},
};
beforeEach(() => {
  act(() => {
    useSidePanel.getState().reset();
  });
  Element.prototype.setPointerCapture = Element.prototype.setPointerCapture ?? (() => {});
  Element.prototype.releasePointerCapture = Element.prototype.releasePointerCapture ?? (() => {});
  // jsdom 可能缺 PointerEvent：fireEvent.pointerMove 需要它携带 clientX。
  if (typeof window.PointerEvent !== "function") {
    const PE = class extends MouseEvent {
      pointerId: number;
      constructor(type: string, init: Record<string, unknown> = {}) {
        super(type, init as MouseEventInit);
        this.pointerId = Number(init.pointerId ?? 0);
      }
    };
    (window as unknown as { PointerEvent: unknown }).PointerEvent = PE;
    (globalThis as unknown as { PointerEvent: unknown }).PointerEvent = PE;
  }
});
afterEach(cleanup);

describe("右侧面板容器", () => {
  it("每个计划独立标签页：只显示单会话计划，可切换与关闭", () => {
    render(<SidePanel workspaceId="w" />);
    act(() => useSidePanel.getState().openPlanDetail("s1", "会话一"));
    expect(screen.getByRole("tab", { name: "会话一" })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByText("计划详情 s1")).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: "计划" })).toHaveAttribute("aria-selected", "false");
    fireEvent.click(screen.getByRole("tab", { name: "计划" }));
    expect(screen.getByText("计划索引视图")).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: "会话一" })).toHaveAttribute("aria-selected", "false");
    act(() => useSidePanel.getState().openPlanDetail("s2", "会话二"));
    expect(screen.getByRole("tab", { name: "会话二" })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByText("计划详情 s2")).toBeInTheDocument();
    // 计划 tab 在其他视图保留，可随时切回
    fireEvent.click(screen.getByRole("tab", { name: "更改" }));
    expect(screen.getByRole("tab", { name: "会话一" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("tab", { name: "会话一" }));
    expect(screen.getByText("计划详情 s1")).toBeInTheDocument();
    act(() => useSidePanel.getState().closePlanTab("s1"));
    expect(screen.queryByRole("tab", { name: "会话一" })).not.toBeInTheDocument();
  });
  it("计划 tab 可切换且计划内容不再是弹窗", async () => {
    const onOpenSession = vi.fn();
    render(<SidePanel workspaceId="w" currentSessionId="s1" onOpenSession={onOpenSession} />);
    act(() => useSidePanel.getState().openChanges());
    fireEvent.click(screen.getByRole("tab", { name: "计划" }));
    expect(screen.getByRole("tab", { name: "计划" })).toHaveAttribute("aria-selected", "true");
    expect(await screen.findByText("计划索引视图")).toBeInTheDocument();
    expect(screen.queryByRole("dialog", { name: "计划与目标" })).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("tab", { name: "预览" }));
    expect(screen.getByText("预览视图 空")).toBeInTheDocument();
  });
  it("主页 tab 切回主页视图，输入框与其他 tab 共存", () => {
    render(<SidePanel workspaceId="w" />);
    act(() => {
      useSidePanel.getState().openChanges();
    });
    fireEvent.click(screen.getByRole("tab", { name: "主页" }));
    expect(screen.getByRole("tab", { name: "主页" })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByLabelText("搜索网页或输入 URL")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("tab", { name: "更改" }));
    expect(screen.getByText("更改视图 w")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("tab", { name: "主页" }));
    expect(screen.getByLabelText("搜索网页或输入 URL")).toBeInTheDocument();
  });
  it("默认不渲染，openChanges 后显示更改 tab", () => {
    render(<SidePanel workspaceId="w" />);
    expect(screen.queryByRole("complementary", { name: "文件面板" })).not.toBeInTheDocument();
    act(() => {
      useSidePanel.getState().openChanges();
    });
    const panel = screen.getByRole("complementary", { name: "文件面板" });
    expect(panel).toBeInTheDocument();
    expect(panel).toHaveTextContent("更改视图 w");
  });
  it("tab 切换更改与预览，预览携带当前文件路径", () => {
    render(<SidePanel workspaceId="w" />);
    act(() => {
      useSidePanel.getState().openPreview("src/app.ts");
    });
    expect(screen.getByText("预览视图 src/app.ts")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("tab", { name: "更改" }));
    expect(screen.getByText("更改视图 w")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("tab", { name: "预览" }));
    expect(screen.getByText("预览视图 src/app.ts")).toBeInTheDocument();
  });
  it("Escape 关闭面板且不丢视图状态，重开仍在原视图", () => {
    render(<SidePanel workspaceId="w" />);
    act(() => {
      useSidePanel.getState().openPreview("a.ts");
    });
    fireEvent.keyDown(document, { key: "Escape" });
    expect(screen.queryByRole("complementary", { name: "文件面板" })).not.toBeInTheDocument();
    act(() => {
      useSidePanel.getState().openChanges();
    });
    expect(screen.getByText("更改视图 w")).toBeInTheDocument();
  });
  it("关闭按钮关闭面板", () => {
    render(<SidePanel workspaceId="w" />);
    act(() => {
      useSidePanel.getState().openChanges();
    });
    fireEvent.click(screen.getByRole("button", { name: "关闭面板" }));
    expect(screen.queryByRole("complementary", { name: "文件面板" })).not.toBeInTheDocument();
  });
  it("拖拽左缘分隔条调宽并记忆，宽度限制在 280px 到 60% 之间", () => {
    render(<SidePanel workspaceId="w" />);
    act(() => {
      useSidePanel.getState().openChanges();
    });
    const panel = screen.getByRole("complementary", { name: "文件面板" });
    const resizer = screen.getByRole("separator", { name: "调整面板宽度" });
    fireEvent.pointerDown(resizer, { pointerId: 1 });
    fireEvent.pointerMove(resizer, { pointerId: 1, clientX: 500 });
    const innerWidth = window.innerWidth;
    expect(panel.style.width).toBe(`${Math.min(innerWidth - 500, Math.round(innerWidth * 0.6))}px`);
    fireEvent.pointerMove(resizer, { pointerId: 1, clientX: innerWidth - 100 });
    expect(panel.style.width).toBe("280px");
    fireEvent.pointerUp(resizer, { pointerId: 1 });
    expect(localStorage.getItem("side-panel-width")).toBe("280");
    localStorage.removeItem("side-panel-width");
  });
  it("已保存的宽度在重开时恢复", () => {
    localStorage.setItem("side-panel-width", "520");
    render(<SidePanel workspaceId="w" />);
    act(() => {
      useSidePanel.getState().openChanges();
    });
    expect(screen.getByRole("complementary", { name: "文件面板" }).style.width).toBe("520px");
    localStorage.removeItem("side-panel-width");
  });
});
it("网页面板显示当前地址并可切换回文件预览", () => {
  render(<SidePanel workspaceId="w" />);
  act(() => useSidePanel.getState().openWeb("https://example.com/"));
  expect(screen.getByRole("tab", { name: "网页" })).toHaveAttribute("aria-selected", "true");
  expect(screen.getByText("https://example.com/")).toBeInTheDocument();
  fireEvent.click(screen.getByRole("tab", { name: "预览" }));
  expect(screen.getByText("预览视图 空")).toBeInTheDocument();
});

it("本地 PDF 在右侧独立视图显示并可切换回来", async () => {
  render(<SidePanel workspaceId="" />);
  act(() => useSidePanel.getState().openPdf("D:/reports/a.pdf"));
  expect(screen.getByRole("tab", { name: "PDF" })).toHaveAttribute("aria-selected", "true");
  expect(await screen.findByText("PDF 视图 D:/reports/a.pdf")).toBeInTheDocument();
  fireEvent.click(screen.getByRole("tab", { name: "计划" }));
  fireEvent.click(screen.getByRole("tab", { name: "PDF" }));
  expect(await screen.findByText("PDF 视图 D:/reports/a.pdf")).toBeInTheDocument();
});

it("切换会话后上一个会话的 PDF tab 隐藏，切回恢复", async () => {
  const { rerender } = render(<SidePanel workspaceId="w" currentSessionId="a" />);
  act(() => {
    useSidePanel.getState().setActiveSession("a");
    useSidePanel.getState().openPdf("output/report.pdf");
  });
  expect(await screen.findByText("PDF 会话 a")).toBeInTheDocument();
  act(() => useSidePanel.getState().setActiveSession("b"));
  rerender(<SidePanel workspaceId="w" currentSessionId="b" />);
  expect(screen.queryByRole("tab", { name: "PDF" })).not.toBeInTheDocument();
  act(() => useSidePanel.getState().setActiveSession("a"));
  rerender(<SidePanel workspaceId="w" currentSessionId="a" />);
  expect(screen.getByRole("tab", { name: "PDF" })).toBeInTheDocument();
});

it("网页、PDF 与侧聊 tab 随会话隔离：切换隐藏、切回恢复", async () => {
  const { rerender } = render(
    <SidePanel workspaceId="w" currentSessionId="a" sideChat={sideChatProps} />,
  );
  act(() => {
    useSidePanel.getState().setActiveSession("a");
    useSidePanel.getState().openWeb("https://a.example.com/");
    useSidePanel.getState().openPdf("D:/a.pdf");
    useSidePanel.getState().openChat("side-a", "a");
  });
  expect(screen.getByRole("tab", { name: "网页" })).toBeInTheDocument();
  expect(screen.getByRole("tab", { name: "PDF" })).toBeInTheDocument();
  expect(screen.getByRole("tab", { name: "侧聊" })).toBeInTheDocument();
  // 切到会话 b：会话 a 的 tab 全部隐藏，视图回缺省更改。
  act(() => useSidePanel.getState().setActiveSession("b"));
  rerender(<SidePanel workspaceId="w" currentSessionId="b" sideChat={sideChatProps} />);
  expect(screen.queryByRole("tab", { name: "网页" })).not.toBeInTheDocument();
  expect(screen.queryByRole("tab", { name: "PDF" })).not.toBeInTheDocument();
  expect(screen.queryByRole("tab", { name: "侧聊" })).not.toBeInTheDocument();
  expect(screen.getByText("更改视图 w")).toBeInTheDocument();
  // 切回会话 a：tab 与视图整体恢复。
  act(() => useSidePanel.getState().setActiveSession("a"));
  rerender(<SidePanel workspaceId="w" currentSessionId="a" sideChat={sideChatProps} />);
  expect(screen.getByRole("tab", { name: "网页" })).toBeInTheDocument();
  expect(screen.getByRole("tab", { name: "PDF" })).toBeInTheDocument();
  expect(screen.getByRole("tab", { name: "侧聊" })).toHaveAttribute("aria-selected", "true");
  expect(screen.getByText("侧聊视图 side-a / a")).toBeVisible();
});

describe("侧聊抽屉", () => {
  it("openChat 显示侧聊 tab 与常驻聊天视图，切到其他视图隐藏但不卸载", () => {
    render(<SidePanel workspaceId="w" sideChat={sideChatProps} />);
    act(() => useSidePanel.getState().openChat("side-1", "a"));
    expect(screen.getByRole("complementary", { name: "侧聊面板" })).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: "侧聊" })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByText("侧聊视图 side-1 / a")).toBeVisible();
    fireEvent.click(screen.getByRole("tab", { name: "预览" }));
    expect(screen.getByRole("tab", { name: "侧聊" })).toHaveAttribute("aria-selected", "false");
    expect(screen.getByText("侧聊视图 side-1 / a")).not.toBeVisible();
    expect(screen.getByText("预览视图 空")).toBeVisible();
    fireEvent.click(screen.getByRole("tab", { name: "侧聊" }));
    expect(screen.getByText("侧聊视图 side-1 / a")).toBeVisible();
  });
  it("侧聊输入框中的 Escape 不关闭面板", () => {
    render(<SidePanel workspaceId="w" sideChat={sideChatProps} />);
    act(() => useSidePanel.getState().openChat("side-1", "a"));
    const input = screen.getByLabelText("侧聊消息");
    fireEvent.keyDown(input, { key: "Escape" });
    expect(screen.getByRole("complementary", { name: "侧聊面板" })).toBeInTheDocument();
    fireEvent.keyDown(document, { key: "Escape" });
    expect(screen.queryByRole("complementary", { name: "侧聊面板" })).not.toBeInTheDocument();
  });
  it("侧聊有待处理审批时 tab 显示提示点", () => {
    const approval = {
      id: "ap",
      sessionId: "side-1",
      tool: "shell",
      arguments: {},
      reason: "需要批准",
    };
    render(<SidePanel workspaceId="w" sideChat={{ ...sideChatProps, approvals: [approval] }} />);
    act(() => useSidePanel.getState().openChat("side-1", "a"));
    expect(screen.getByRole("img", { name: "侧聊有待处理事项" })).toBeInTheDocument();
  });
});
