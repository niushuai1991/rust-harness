import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { PlanDetailPanel, PlansPanel } from "./PlansPanel";
import { useSidePanel } from "./sidePanelStore";
const mocks = vi.hoisted(() => ({ command: vi.fn() }));
vi.mock("./api", () => ({
  desktop: () => true,
  command: mocks.command,
  errorText: (e: unknown) => (e instanceof Error ? e.message : String(e)),
}));
beforeEach(() => {
  mocks.command.mockReset();
  useSidePanel.getState().reset();
});
afterEach(cleanup);
const entry = (over: Partial<Record<string, unknown>> = {}) =>
  ({
    sessionId: "s1",
    sessionTitle: "会话一",
    workspaceId: "w1",
    kind: "plan.state",
    data: { content: "最新计划" },
    updatedAt: "2026-11-06T10:00:00Z",
    ...over,
  }) as never;

describe("计划与目标面板", () => {
  it("按会话分组展示最新状态并渲染 todo 完成态", async () => {
    mocks.command.mockResolvedValue([
      entry({
        kind: "todo.state",
        data: { items: [{ text: "已完成项", done: true }, { text: "进行中项" }] },
      }),
      entry({ kind: "goal.state", data: { content: "本周目标" } }),
    ]);
    const { container } = render(<PlansPanel currentSessionId="s1" onOpenSession={vi.fn()} />);
    expect(await screen.findByText("会话一")).toBeInTheDocument();
    expect(container.querySelector(".todo-list li.done")?.textContent).toContain("已完成项");
    expect(container.querySelector(".todo-list li:not(.done)")?.textContent).toContain("进行中项");
    expect(screen.getByText("本周目标")).toBeInTheDocument();
  });
  it("查看会话回调携带会话与工作区标识", async () => {
    mocks.command.mockResolvedValue([entry({ sessionTitle: "跨工作区会话", workspaceId: "w2" })]);
    const onOpenSession = vi.fn();
    render(<PlansPanel currentSessionId="s9" onOpenSession={onOpenSession} />);
    await screen.findByText("跨工作区会话");
    fireEvent.click(screen.getByRole("button", { name: "查看会话" }));
    expect(onOpenSession).toHaveBeenCalledWith("s1", "w2");
  });
  it("演变历史懒加载并只保留状态事件", async () => {
    mocks.command.mockImplementation(async (name: string, args: any) => {
      if (name === "plan_overview") return [entry()];
      if (name === "session_timeline_page" && args.sessionId === "s1")
        return {
          sessionId: "s1",
          events: [
            {
              id: "e1",
              sessionId: "s1",
              seq: "1",
              kind: "user.message",
              data: { content: "你好" },
              createdAt: "2026-11-06T09:00:00Z",
            },
            {
              id: "e2",
              sessionId: "s1",
              seq: "2",
              kind: "plan.state",
              data: { content: "旧计划" },
              createdAt: "2026-11-06T09:05:00Z",
            },
            {
              id: "e3",
              sessionId: "s1",
              seq: "3",
              kind: "plan.state",
              data: { content: "最新计划" },
              createdAt: "2026-11-06T10:00:00Z",
            },
          ],
          olderCursor: null,
          throughSeq: "3",
          hasOlder: false,
        };
      return [];
    });
    render(<PlansPanel currentSessionId="s1" onOpenSession={vi.fn()} />);
    await screen.findByText("会话一");
    expect(screen.queryByText("旧计划")).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "演变历史" }));
    await screen.findByText("旧计划");
    expect(mocks.command).toHaveBeenCalledWith("session_timeline_page", { sessionId: "s1" });
    expect(mocks.command.mock.calls.some(([name]) => name === "session_events")).toBe(false);
    expect(screen.queryByText("你好")).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "收起历史" }));
    expect(screen.queryByText("旧计划")).not.toBeInTheDocument();
  });
  it("历史最多加载三页，手动刷新重新读取汇总", async () => {
    mocks.command.mockImplementation(async (name: string, args: any) => {
      if (name === "plan_overview") return [entry()];
      if (name === "session_timeline_page")
        return { events: [], olderCursor: args.beforeSeq === "2" ? "1" : "2", hasOlder: true };
      return [];
    });
    render(<PlansPanel currentSessionId="s1" onOpenSession={vi.fn()} />);
    await screen.findByText("会话一");
    fireEvent.click(screen.getByRole("button", { name: "演变历史" }));
    await screen.findByText("该会话暂无状态记录。");
    expect(
      mocks.command.mock.calls.filter(([name]) => name === "session_timeline_page"),
    ).toHaveLength(3);
    fireEvent.click(screen.getByRole("button", { name: "刷新" }));
    expect(mocks.command.mock.calls.filter(([name]) => name === "plan_overview")).toHaveLength(2);
  });
  it("无任何状态时显示空态", async () => {
    mocks.command.mockResolvedValue([]);
    render(<PlansPanel currentSessionId="" onOpenSession={vi.fn()} />);
    expect(await screen.findByText("还没有任何计划或目标")).toBeInTheDocument();
  });
  it("加载失败显示错误且不假装成功", async () => {
    mocks.command.mockRejectedValue(new Error("查询失败"));
    render(<PlansPanel currentSessionId="" onOpenSession={vi.fn()} />);
    expect(await screen.findByText("查询失败")).toBeInTheDocument();
  });
  it("revision 变化时重新读取汇总（事件驱动自动刷新）", async () => {
    mocks.command.mockResolvedValue([entry({ data: { content: "第一版" } })]);
    const { rerender } = render(
      <PlansPanel currentSessionId="s1" onOpenSession={vi.fn()} revision={0} />,
    );
    await screen.findByText("第一版");
    expect(mocks.command.mock.calls.filter(([name]) => name === "plan_overview")).toHaveLength(1);
    mocks.command.mockResolvedValue([entry({ data: { content: "第二版" } })]);
    rerender(<PlansPanel currentSessionId="s1" onOpenSession={vi.fn()} revision={1} />);
    expect(await screen.findByText("第二版")).toBeInTheDocument();
    expect(mocks.command.mock.calls.filter(([name]) => name === "plan_overview")).toHaveLength(2);
  });
  it("计划条目可在独立标签页打开", async () => {
    mocks.command.mockResolvedValue([entry()]);
    render(<PlansPanel currentSessionId="s1" onOpenSession={vi.fn()} />);
    await screen.findByText("会话一");
    fireEvent.click(screen.getByRole("button", { name: "标签页打开" }));
    expect(useSidePanel.getState()).toMatchObject({ open: true, view: "plans", planTabId: "s1" });
    expect(useSidePanel.getState().planTabs).toEqual([{ sessionId: "s1", title: "会话一" }]);
  });
  it("todo 与 goal 条目不提供标签页打开按钮", async () => {
    mocks.command.mockResolvedValue([
      entry({ kind: "todo.state", data: { items: [] } }),
      entry({ kind: "goal.state", data: { content: "目标" } }),
    ]);
    render(<PlansPanel currentSessionId="" onOpenSession={vi.fn()} />);
    await screen.findByText("会话一");
    expect(screen.queryByRole("button", { name: "标签页打开" })).not.toBeInTheDocument();
  });
});

describe("计划详情标签页", () => {
  it("只显示该会话的最新计划并回填 tab 标题", async () => {
    mocks.command.mockResolvedValue([
      entry({ sessionId: "s1", sessionTitle: "会话一" }),
      entry({ sessionId: "s2", data: { content: "别的计划" } }),
    ]);
    useSidePanel.getState().openPlanDetail("s1");
    render(<PlanDetailPanel sessionId="s1" />);
    expect(await screen.findByText("最新计划")).toBeInTheDocument();
    expect(screen.queryByText("别的计划")).not.toBeInTheDocument();
    expect(useSidePanel.getState().planTabs).toEqual([{ sessionId: "s1", title: "会话一" }]);
  });
  it("会话没有计划时显示空态", async () => {
    mocks.command.mockResolvedValue([]);
    render(<PlanDetailPanel sessionId="s1" />);
    expect(await screen.findByText("该会话还没有计划")).toBeInTheDocument();
  });
});
