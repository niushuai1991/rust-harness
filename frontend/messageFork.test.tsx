import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import App, { ConversationEvents } from "./App";
import { useChat } from "./store";
import { useSidePanel } from "./sidePanelStore";
import type { SessionEvent } from "./types";
const mocks = vi.hoisted(() => ({ command: vi.fn(), send: vi.fn() }));
vi.mock("./api", () => ({
  desktop: () => true,
  command: mocks.command,
  send: mocks.send,
  errorText: (e: unknown) => (e instanceof Error ? e.message : String(e)),
}));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn(), save: vi.fn() }));
const event = (id: string, sessionId: string, seq: string, content: string): SessionEvent => ({
  id,
  sessionId,
  seq,
  kind: "assistant.message",
  data: { content },
  createdAt: "",
});
const timeline = (sessionId: string, events: SessionEvent[]) => ({
  sessionId,
  events,
  throughSeq: events[events.length - 1]?.seq ?? "0",
});
beforeEach(() => {
  useChat.setState({ events: {}, streams: {}, statuses: {}, timelines: {}, timelineLru: [] });
  useSidePanel.getState().reset();
  mocks.command.mockReset();
  mocks.send.mockReset();
  mocks.command.mockImplementation(async (name: string, args: any) => {
    if (name === "workspace_list")
      return [
        {
          id: "w",
          sourcePath: "D:/project",
          replicaPath: "D:/copy",
          createdAt: "",
          name: "project",
        },
      ];
    if (name === "model_list")
      return [
        {
          id: "m",
          name: "测试模型",
          compatibility: "standard",
          providerId: "custom",
          apiMode: "chatCompletions",
          maxOutputTokens: null,
          baseUrl: "https://example.test",
          model: "m",
          credentialRef: "",
          efforts: ["low", "high"],
          effort: null,
          enabled: true,
          builtin: false,
        },
      ];
    if (name === "provider_list")
      return [
        {
          id: "custom",
          name: "自定义供应商",
          builtin: false,
          compatibility: "standard",
          endpoints: [{ apiMode: "chatCompletions", baseUrl: "https://example.test" }],
          defaultModel: "m",
          credentialRef: "",
          enabled: true,
          builtinModels: [],
          disabledModels: [],
        },
      ];
    if (name === "default_selection_get") return null;
    if (name === "session_list") return [{ id: "a", workspaceId: "w", title: "会话 A" }];
    if (name === "session_timeline")
      return timeline(args.sessionId, [
        {
          id: "s",
          sessionId: args.sessionId,
          seq: "1",
          kind: "turn.start",
          data: {},
          createdAt: "",
        },
        event(`e-${args.sessionId}`, args.sessionId, "2", "回复内容"),
        {
          id: "end",
          sessionId: args.sessionId,
          seq: "3",
          kind: "turn.end",
          data: { status: "completed" },
          createdAt: "",
        },
      ]);
    if (name === "approval_list" || name === "question_list") return [];
    if (name === "approval_mode_get") return "ask";
    if (name === "session_plan_get") return false;
    return [];
  });
});
afterEach(() => {
  cleanup();
});

const turnEvent = (
  id: string,
  seq: string,
  kind: string,
  data: Record<string, unknown> = {},
): SessionEvent => ({ id, sessionId: "a", seq, kind, data, createdAt: "" });
const start = () => turnEvent("start", "1", "turn.start");
const user = () => turnEvent("user", "2", "user.message", { content: "用户提问" });
const final = () => turnEvent("final", "6", "assistant.message", { content: "最终总结" });
const end = (status = "completed") => turnEvent("end", "7", "turn.end", { status });
async function openEvents(events: SessionEvent[]) {
  const original = mocks.command.getMockImplementation()!;
  mocks.command.mockImplementation(async (name, args) =>
    name === "session_timeline" ? timeline(args.sessionId, events) : original(name, args),
  );
  render(<App />);
  fireEvent.click(await screen.findByRole("button", { name: /会话 A/ }));
}
function finalCard() {
  return screen.getByText("最终总结").closest("article")!;
}

describe("轮尾分叉按钮", () => {
  it("完成回合轮尾提供分叉按钮，位于复制按钮右边，点击以回合结束序号分叉并切换到新会话", async () => {
    const original = mocks.command.getMockImplementation()!;
    mocks.command.mockImplementation(async (name: string, args: any) => {
      if (name === "session_fork")
        return {
          id: "fork-1",
          workspaceId: "w",
          title: "会话 A · 副本",
          createdAt: "",
          updatedAt: "",
        };
      if (name === "session_timeline" && args.sessionId === "fork-1")
        return timeline("fork-1", [
          {
            id: "fs",
            sessionId: "fork-1",
            seq: "1",
            kind: "turn.start",
            data: {},
            createdAt: "",
          },
          event("fe", "fork-1", "2", "副本回复"),
          {
            id: "fend",
            sessionId: "fork-1",
            seq: "3",
            kind: "turn.end",
            data: { status: "completed" },
            createdAt: "",
          },
        ]);
      if (name === "session_timeline")
        return timeline(args.sessionId, [start(), user(), final(), end()]);
      return original(name, args);
    });
    render(<App />);
    fireEvent.click(await screen.findByRole("button", { name: /会话 A/ }));
    await screen.findByText("最终总结");
    const card = finalCard();
    const forkButton = within(card).getByRole("button", { name: "分叉会话" });
    const copyButton = within(card).getByRole("button", { name: "复制消息" });
    // 分叉按钮位于复制按钮右边：同一父容器内按 DOM 顺序排列。
    expect(
      copyButton.compareDocumentPosition(forkButton) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
    fireEvent.click(forkButton);
    await waitFor(() =>
      expect(mocks.command).toHaveBeenCalledWith("session_fork", { sessionId: "a", untilSeq: "7" }),
    );
    // 切换到新会话：加载副本时间线并显示其内容。
    await waitFor(() =>
      expect(
        mocks.command.mock.calls.some(
          ([name, args]) => name === "session_timeline" && args.sessionId === "fork-1",
        ),
      ).toBe(true),
    );
    expect(await screen.findByText("副本回复")).toBeVisible();
    // 副本会话进入侧栏列表。
    expect(screen.getByRole("button", { name: /会话 A · 副本/ })).toBeVisible();
    // 通知说明原会话保留。
    expect(await screen.findByText(/已分叉出新会话/)).toBeVisible();
  });

  it("分叉失败时显示错误且不切换会话", async () => {
    await openEvents([start(), user(), final(), end()]);
    await screen.findByText("最终总结");
    const original = mocks.command.getMockImplementation()!;
    mocks.command.mockImplementation(async (name: string, args: any) => {
      if (name === "session_fork") throw new Error("分叉失败");
      return original(name, args);
    });
    fireEvent.click(within(finalCard()).getByRole("button", { name: "分叉会话" }));
    expect(await screen.findByText("分叉失败")).toBeVisible();
    expect(screen.getByText("最终总结")).toBeVisible();
  });

  it("分叉请求进行中按钮禁用，防重复点击", async () => {
    await openEvents([start(), user(), final(), end()]);
    await screen.findByText("最终总结");
    let release!: (value: unknown) => void;
    const original = mocks.command.getMockImplementation()!;
    mocks.command.mockImplementation(async (name: string, args: any) => {
      if (name === "session_fork")
        return new Promise((resolve) => {
          release = resolve;
        });
      return original(name, args);
    });
    const button = within(finalCard()).getByRole("button", { name: "分叉会话" });
    fireEvent.click(button);
    await waitFor(() => expect(button).toBeDisabled());
    // busy 期间重复点击不触发第二次分叉。
    fireEvent.click(button);
    release({ id: "fork-1", workspaceId: "w", title: "副本", createdAt: "", updatedAt: "" });
    await waitFor(() =>
      expect(mocks.command.mock.calls.filter(([name]) => name === "session_fork")).toHaveLength(1),
    );
    expect(await screen.findByText(/已分叉出新会话/)).toBeVisible();
  });

  it("异常终态回合与散事件不显示分叉按钮", async () => {
    await openEvents([start(), user(), final(), end("error")]);
    expect(await screen.findByText("本轮状态：error")).toBeVisible();
    expect(screen.queryByRole("button", { name: "分叉会话" })).not.toBeInTheDocument();
    cleanup();
    // 回合外散事件平铺：无分叉入口。
    render(<ConversationEvents turns={[]} events={[final()]} />);
    expect(screen.getByText("最终总结")).toBeVisible();
    expect(screen.queryByRole("button", { name: "分叉会话" })).not.toBeInTheDocument();
  });

  it("未提供分叉回调时不渲染分叉按钮（侧聊抽屉形态）", async () => {
    render(<ConversationEvents turns={[]} events={[start(), user(), final(), end()]} />);
    await screen.findByText("最终总结");
    expect(screen.getByRole("button", { name: "复制消息" })).toBeVisible();
    expect(screen.queryByRole("button", { name: "分叉会话" })).not.toBeInTheDocument();
  });
});
