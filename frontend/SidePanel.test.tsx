import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { SidePanel } from "./SidePanel";
import { useSidePanel } from "./sidePanelStore";
const mocks = vi.hoisted(() => ({ command: vi.fn().mockResolvedValue(undefined) }));
vi.mock("./api", () => ({
  command: mocks.command,
  desktop: () => true,
  errorText: (error: unknown) => String(error),
}));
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
  mocks.command.mockClear();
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

describe("面板标签页生命周期", () => {
  it("打开面板只有新标签页标签，更改、预览、计划不预先出现", () => {
    render(<SidePanel workspaceId="w" />);
    act(() => useSidePanel.getState().openHome());
    expect(screen.getByRole("tab", { name: "新标签页" })).toHaveAttribute("aria-selected", "true");
    for (const label of ["更改", "预览", "计划", "网页", "PDF", "侧聊"])
      expect(screen.queryByRole("tab", { name: label })).not.toBeInTheDocument();
    expect(screen.getByLabelText("搜索网页或输入 URL")).toBeInTheDocument();
  });
  it("查看更改事件追加更改标签，每个标签都有独立关闭按钮", () => {
    render(<SidePanel workspaceId="w" />);
    act(() => {
      useSidePanel.getState().openHome();
      useSidePanel.getState().openChanges();
    });
    expect(screen.getByRole("tab", { name: "更改" })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByText("更改视图 w")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "关闭更改" }));
    expect(screen.queryByRole("tab", { name: "更改" })).not.toBeInTheDocument();
    expect(screen.getByRole("tab", { name: "新标签页" })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByLabelText("搜索网页或输入 URL")).toBeInTheDocument();
  });
  it("关闭最后一个标签时面板随之收起", () => {
    render(<SidePanel workspaceId="w" />);
    act(() => useSidePanel.getState().openHome());
    fireEvent.click(screen.getByRole("button", { name: "关闭新标签页" }));
    expect(screen.queryByRole("complementary", { name: "文件面板" })).not.toBeInTheDocument();
    expect(useSidePanel.getState()).toMatchObject({ open: false, tabs: [], activeTab: null });
  });
  it("关闭激活标签回到左侧相邻标签，其他标签保留", () => {
    render(<SidePanel workspaceId="w" />);
    act(() => {
      useSidePanel.getState().openHome();
      useSidePanel.getState().openChanges();
      useSidePanel.getState().openPreview("src/app.ts");
    });
    fireEvent.click(screen.getByRole("button", { name: "关闭预览" }));
    expect(screen.getByRole("tab", { name: "更改" })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByText("更改视图 w")).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: "新标签页" })).toBeInTheDocument();
  });
  it("关闭面板只隐藏，重开后标签仍在", () => {
    render(<SidePanel workspaceId="w" />);
    act(() => {
      useSidePanel.getState().openChanges();
      useSidePanel.getState().openPreview("a.ts");
    });
    act(() => useSidePanel.getState().close());
    expect(screen.queryByRole("complementary", { name: "文件面板" })).not.toBeInTheDocument();
    act(() => useSidePanel.getState().openHome());
    expect(screen.getByRole("tab", { name: "更改" })).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: "预览" })).toBeInTheDocument();
  });
  it("Escape 关闭面板且标签状态保留", () => {
    render(<SidePanel workspaceId="w" />);
    act(() => useSidePanel.getState().openPreview("a.ts"));
    fireEvent.keyDown(document, { key: "Escape" });
    expect(screen.queryByRole("complementary", { name: "文件面板" })).not.toBeInTheDocument();
    act(() => useSidePanel.getState().openChanges());
    expect(screen.getByText("更改视图 w")).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: "预览" })).toBeInTheDocument();
  });
  it("面板内关闭按钮收起面板并保留所有标签", () => {
    render(<SidePanel workspaceId="w" />);
    act(() => {
      useSidePanel.getState().openChanges();
      useSidePanel.getState().openPreview("a.ts");
    });
    fireEvent.click(screen.getByRole("button", { name: "关闭面板" }));
    expect(screen.queryByRole("complementary", { name: "文件面板" })).not.toBeInTheDocument();
    act(() => useSidePanel.getState().openHome());
    expect(screen.getByRole("tab", { name: "更改" })).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: "预览" })).toBeInTheDocument();
  });
  it("关闭网页标签销毁面板 webview 并调用 web_panel_close", async () => {
    render(<SidePanel workspaceId="w" />);
    act(() => useSidePanel.getState().openWeb("https://example.com/"));
    expect(screen.getByRole("tab", { name: "网页" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "关闭网页" }));
    expect(screen.queryByRole("tab", { name: "网页" })).not.toBeInTheDocument();
    await waitFor(() => expect(mocks.command).toHaveBeenCalledWith("web_panel_close"));
  });
  it("关闭其他标签不影响面板 webview：不调用 web_panel_close", () => {
    render(<SidePanel workspaceId="w" />);
    act(() => {
      useSidePanel.getState().openChanges();
      useSidePanel.getState().openWeb("https://example.com/");
    });
    fireEvent.click(screen.getByRole("button", { name: "关闭更改" }));
    expect(mocks.command).not.toHaveBeenCalledWith("web_panel_close");
  });
});

describe("新建标签页", () => {
  it("加号打开或激活新标签页，提供更改与侧边聊天入口", () => {
    const onStartSideChat = vi.fn();
    render(<SidePanel workspaceId="w" currentSessionId="s1" onStartSideChat={onStartSideChat} />);
    act(() => useSidePanel.getState().openChanges());
    fireEvent.click(screen.getByRole("button", { name: "新建标签页" }));
    expect(screen.getByRole("tab", { name: "新标签页" })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByLabelText("搜索网页或输入 URL")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "查看更改" }));
    expect(screen.getByText("更改视图 w")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "新建标签页" }));
    fireEvent.click(screen.getByRole("button", { name: "侧边聊天" }));
    expect(onStartSideChat).toHaveBeenCalledTimes(1);
  });
  it("无项目会话禁用更改入口，无会话禁用侧边聊天入口", () => {
    render(<SidePanel workspaceId="" currentSessionId="" onStartSideChat={() => {}} />);
    act(() => useSidePanel.getState().openHome());
    expect(screen.getByRole("button", { name: "查看更改" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "侧边聊天" })).toBeDisabled();
  });
  it("新标签页只有一个，重复点加号只激活", () => {
    render(<SidePanel workspaceId="w" />);
    act(() => {
      useSidePanel.getState().openChanges();
      useSidePanel.getState().openPreview("a.ts");
    });
    fireEvent.click(screen.getByRole("button", { name: "新建标签页" }));
    expect(screen.getByRole("tab", { name: "新标签页" })).toHaveAttribute("aria-selected", "true");
    expect(screen.getAllByRole("tab").filter((tab) => tab.textContent === "新标签页")).toHaveLength(
      1,
    );
  });
});

describe("右侧面板容器", () => {
  it("每个计划独立标签页：只显示单会话计划，可切换与关闭", () => {
    render(<SidePanel workspaceId="w" />);
    act(() => useSidePanel.getState().openPlanDetail("s1", "会话一"));
    expect(screen.getByRole("tab", { name: "会话一" })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByText("计划详情 s1")).toBeInTheDocument();
    // 计划索引标签在打开索引后才出现。
    expect(screen.queryByRole("tab", { name: "计划" })).not.toBeInTheDocument();
    act(() => useSidePanel.getState().openPlans());
    expect(screen.getByText("计划索引视图")).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: "会话一" })).toHaveAttribute("aria-selected", "false");
    act(() => useSidePanel.getState().openPlanDetail("s2", "会话二"));
    expect(screen.getByRole("tab", { name: "会话二" })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByText("计划详情 s2")).toBeInTheDocument();
    act(() => useSidePanel.getState().openChanges());
    expect(screen.getByRole("tab", { name: "会话一" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("tab", { name: "会话一" }));
    expect(screen.getByText("计划详情 s1")).toBeInTheDocument();
    act(() => useSidePanel.getState().closePlanTab("s1"));
    expect(screen.queryByRole("tab", { name: "会话一" })).not.toBeInTheDocument();
  });
  it("计划内容不是弹窗，可从计划标签切回其他视图", async () => {
    const onOpenSession = vi.fn();
    render(<SidePanel workspaceId="w" currentSessionId="s1" onOpenSession={onOpenSession} />);
    act(() => {
      useSidePanel.getState().openChanges();
      useSidePanel.getState().openPlans();
    });
    expect(screen.getByRole("tab", { name: "计划" })).toHaveAttribute("aria-selected", "true");
    expect(await screen.findByText("计划索引视图")).toBeInTheDocument();
    expect(screen.queryByRole("dialog", { name: "计划与目标" })).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("tab", { name: "更改" }));
    expect(screen.getByText("更改视图 w")).toBeInTheDocument();
  });
  it("可切回新标签页视图，输入框与其他标签共存", () => {
    render(<SidePanel workspaceId="w" />);
    act(() => {
      useSidePanel.getState().openHome();
      useSidePanel.getState().openChanges();
    });
    fireEvent.click(screen.getByRole("tab", { name: "新标签页" }));
    expect(screen.getByRole("tab", { name: "新标签页" })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByLabelText("搜索网页或输入 URL")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("tab", { name: "更改" }));
    expect(screen.getByText("更改视图 w")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("tab", { name: "新标签页" }));
    expect(screen.getByLabelText("搜索网页或输入 URL")).toBeInTheDocument();
  });
  it("默认不渲染，打开事件后才出现面板与对应标签", () => {
    render(<SidePanel workspaceId="w" />);
    expect(screen.queryByRole("complementary", { name: "文件面板" })).not.toBeInTheDocument();
    act(() => useSidePanel.getState().openChanges());
    const panel = screen.getByRole("complementary", { name: "文件面板" });
    expect(panel).toHaveTextContent("更改视图 w");
    expect(within(panel).getByRole("tab", { name: "更改" })).toBeInTheDocument();
  });
  it("标签切换携带当前预览文件路径", () => {
    render(<SidePanel workspaceId="w" />);
    act(() => {
      useSidePanel.getState().openChanges();
      useSidePanel.getState().openPreview("src/app.ts");
    });
    expect(screen.getByText("预览视图 src/app.ts")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("tab", { name: "更改" }));
    expect(screen.getByText("更改视图 w")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("tab", { name: "预览" }));
    expect(screen.getByText("预览视图 src/app.ts")).toBeInTheDocument();
  });
  it("拖拽左缘分隔条调宽并记忆，宽度限制在 280px 到 60% 之间", () => {
    render(<SidePanel workspaceId="w" />);
    act(() => useSidePanel.getState().openChanges());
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
    act(() => useSidePanel.getState().openChanges());
    expect(screen.getByRole("complementary", { name: "文件面板" }).style.width).toBe("520px");
    localStorage.removeItem("side-panel-width");
  });
});

it("网页面板显示当前地址并可切换回文件预览", () => {
  render(<SidePanel workspaceId="w" />);
  act(() => {
    useSidePanel.getState().openPreview("a.ts");
    useSidePanel.getState().openWeb("https://example.com/");
  });
  expect(screen.getByRole("tab", { name: "网页" })).toHaveAttribute("aria-selected", "true");
  expect(screen.getByText("https://example.com/")).toBeInTheDocument();
  fireEvent.click(screen.getByRole("tab", { name: "预览" }));
  expect(screen.getByText("预览视图 a.ts")).toBeInTheDocument();
});

it("本地 PDF 在右侧独立视图显示并可切换回来", async () => {
  render(<SidePanel workspaceId="" />);
  act(() => {
    useSidePanel.getState().openHome();
    useSidePanel.getState().openPdf("D:/reports/a.pdf");
  });
  expect(screen.getByRole("tab", { name: "PDF" })).toHaveAttribute("aria-selected", "true");
  expect(await screen.findByText("PDF 视图 D:/reports/a.pdf")).toBeInTheDocument();
  fireEvent.click(screen.getByRole("tab", { name: "新标签页" }));
  fireEvent.click(screen.getByRole("tab", { name: "PDF" }));
  expect(await screen.findByText("PDF 视图 D:/reports/a.pdf")).toBeInTheDocument();
});

it("切换会话后上一个会话的 PDF 标签隐藏，切回恢复", async () => {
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

it("网页、PDF 与侧聊标签随会话隔离：切换隐藏、切回恢复", async () => {
  const { rerender } = render(
    <SidePanel workspaceId="w" currentSessionId="a" sideChat={sideChatProps} />,
  );
  act(() => {
    useSidePanel.getState().setActiveSession("a");
    useSidePanel.getState().openWeb("https://a.example.com/");
    useSidePanel.getState().openPdf("D:/a.pdf");
    useSidePanel.getState().openChat("side-a", "a", "会话 A · 侧聊");
  });
  expect(screen.getByRole("tab", { name: "网页" })).toBeInTheDocument();
  expect(screen.getByRole("tab", { name: "PDF" })).toBeInTheDocument();
  expect(screen.getByRole("tab", { name: "会话 A · 侧聊" })).toBeInTheDocument();
  // 切到会话 b：会话 a 的标签全部隐藏，只剩缺省新标签页。
  act(() => useSidePanel.getState().setActiveSession("b"));
  rerender(<SidePanel workspaceId="w" currentSessionId="b" sideChat={sideChatProps} />);
  expect(screen.queryByRole("tab", { name: "网页" })).not.toBeInTheDocument();
  expect(screen.queryByRole("tab", { name: "PDF" })).not.toBeInTheDocument();
  expect(screen.queryByRole("tab", { name: "会话 A · 侧聊" })).not.toBeInTheDocument();
  expect(screen.getByRole("tab", { name: "新标签页" })).toHaveAttribute("aria-selected", "true");
  // 切回会话 a：标签与激活项整体恢复。
  act(() => useSidePanel.getState().setActiveSession("a"));
  rerender(<SidePanel workspaceId="w" currentSessionId="a" sideChat={sideChatProps} />);
  expect(screen.getByRole("tab", { name: "网页" })).toBeInTheDocument();
  expect(screen.getByRole("tab", { name: "PDF" })).toBeInTheDocument();
  expect(screen.getByRole("tab", { name: "会话 A · 侧聊" })).toHaveAttribute(
    "aria-selected",
    "true",
  );
  expect(screen.getByText("侧聊视图 side-a / a")).toBeVisible();
});

describe("侧聊抽屉", () => {
  it("openChat 显示侧聊标签与常驻聊天视图，切到其他标签隐藏但不卸载", () => {
    render(<SidePanel workspaceId="w" sideChat={sideChatProps} />);
    act(() => {
      useSidePanel.getState().openPreview("a.ts");
      useSidePanel.getState().openChat("side-1", "a");
    });
    expect(screen.getByRole("complementary", { name: "侧聊面板" })).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: "侧聊" })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByText("侧聊视图 side-1 / a")).toBeVisible();
    fireEvent.click(screen.getByRole("tab", { name: "预览" }));
    expect(screen.getByRole("tab", { name: "侧聊" })).toHaveAttribute("aria-selected", "false");
    expect(screen.getByText("侧聊视图 side-1 / a")).not.toBeVisible();
    expect(screen.getByText("预览视图 a.ts")).toBeVisible();
    fireEvent.click(screen.getByRole("tab", { name: "侧聊" }));
    expect(screen.getByText("侧聊视图 side-1 / a")).toBeVisible();
  });
  it("每个侧聊独立一个标签并显示各自标题，切换互不替换", () => {
    render(<SidePanel workspaceId="w" sideChat={sideChatProps} />);
    act(() => {
      useSidePanel.getState().openChat("side-1", "a", "侧聊一");
      useSidePanel.getState().openChat("side-2", "a", "侧聊二");
    });
    expect(screen.getByRole("complementary", { name: "侧聊面板" })).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: "侧聊二" })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByRole("tab", { name: "侧聊一" })).toBeInTheDocument();
    expect(screen.getByText("侧聊视图 side-2 / a")).toBeVisible();
    expect(screen.getByText("侧聊视图 side-1 / a")).not.toBeVisible();
    fireEvent.click(screen.getByRole("tab", { name: "侧聊一" }));
    expect(screen.getByText("侧聊视图 side-1 / a")).toBeVisible();
    expect(screen.getByText("侧聊视图 side-2 / a")).not.toBeVisible();
  });
  it("关闭一个侧聊标签不影响另一个侧聊", () => {
    render(<SidePanel workspaceId="w" sideChat={sideChatProps} />);
    act(() => {
      useSidePanel.getState().openChat("side-1", "a", "侧聊一");
      useSidePanel.getState().openChat("side-2", "a", "侧聊二");
    });
    fireEvent.click(screen.getByRole("button", { name: "关闭侧聊一" }));
    expect(screen.queryByRole("tab", { name: "侧聊一" })).not.toBeInTheDocument();
    expect(screen.getByRole("tab", { name: "侧聊二" })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByText("侧聊视图 side-2 / a")).toBeVisible();
    expect(useSidePanel.getState().chatTabs.map((t) => t.sessionId)).toEqual(["side-2"]);
  });
  it("关闭侧聊标签回到相邻标签并清除登记", () => {
    render(<SidePanel workspaceId="w" sideChat={sideChatProps} />);
    act(() => {
      useSidePanel.getState().openHome();
      useSidePanel.getState().openChat("side-1", "a");
    });
    fireEvent.click(screen.getByRole("button", { name: "关闭侧聊" }));
    expect(screen.queryByRole("tab", { name: "侧聊" })).not.toBeInTheDocument();
    expect(screen.getByRole("tab", { name: "新标签页" })).toHaveAttribute("aria-selected", "true");
    expect(useSidePanel.getState().chatTabs).toEqual([]);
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
  it("侧聊有待处理审批时对应标签显示提示点，其他侧聊标签不显示", () => {
    const approval = {
      id: "ap",
      sessionId: "side-1",
      tool: "shell",
      arguments: {},
      reason: "需要批准",
    };
    render(<SidePanel workspaceId="w" sideChat={{ ...sideChatProps, approvals: [approval] }} />);
    act(() => {
      useSidePanel.getState().openChat("side-1", "a", "侧聊一");
      useSidePanel.getState().openChat("side-2", "a", "侧聊二");
    });
    expect(screen.getAllByRole("img", { name: "侧聊有待处理事项" })).toHaveLength(1);
    // 提示点挂在侧聊一的标签上，侧聊二的标签没有。
    const tab1 = screen.getByRole("tab", { name: /侧聊一/ });
    expect(within(tab1).getByRole("img", { name: "侧聊有待处理事项" })).toBeInTheDocument();
    const tab2 = screen.getByRole("tab", { name: /侧聊二/ });
    expect(within(tab2).queryByRole("img", { name: "侧聊有待处理事项" })).not.toBeInTheDocument();
  });
});
