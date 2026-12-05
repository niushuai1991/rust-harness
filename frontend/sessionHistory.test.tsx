import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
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
const snapshot = (sessionId: string, events: SessionEvent[]) => ({
  sessionId,
  events,
  throughSeq: events[events.length - 1]?.seq ?? "0",
});
beforeEach(() => {
  useChat.setState({
    events: {},
    streams: {},
    statuses: {},
    timelines: {},
    timelineLru: [],
    pinnedTimelineIds: [],
  });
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
      return snapshot("a", [
        event("history-1", "a", "1", "更早消息"),
        event("latest-4", "a", "4", "最新消息"),
      ]);
    if (name === "approval_list" || name === "question_list") return [];
    if (name === "approval_mode_get") return "ask";
    if (name === "session_plan_get") return false;
    return [];
  });
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
});
async function openA() {
  render(<App />);
  fireEvent.click(await screen.findByRole("button", { name: /会话 A/ }));
  await screen.findByText("最新消息");
}
describe("会话历史全量加载", () => {
  it("打开会话即显示全部历史，没有分页加载入口", async () => {
    await openA();

    expect(screen.getByText("更早消息")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "加载更早消息" })).toBeNull();
    expect(screen.queryByText("已到会话开头")).toBeNull();
    expect(screen.queryByText(/为控制内存/)).toBeNull();
    expect(screen.queryByText("返回最新消息")).toBeNull();
  });
  it("滚动到顶部不再触发额外的时间线请求", async () => {
    await openA();
    const calls = () =>
      mocks.command.mock.calls.filter(([name]) => name === "session_timeline").length;
    const before = calls();
    const conversation = screen.getByLabelText("聊天消息");
    conversation.scrollTop = 0;
    fireEvent.scroll(conversation);

    expect(calls()).toBe(before);
  });
  it("实时事件追加后仍是单一完整时间线", async () => {
    const many = Array.from({ length: 200 }, (_, index) =>
      event(`e-${index + 1}`, "a", String(index + 1), `消息 ${index + 1}`),
    );
    const original = mocks.command.getMockImplementation()!;
    mocks.command.mockImplementation(async (name, args) =>
      name === "session_timeline"
        ? snapshot("a", many)
        : original(name, args),
    );
    render(<App />);
    fireEvent.click(await screen.findByRole("button", { name: /会话 A/ }));
    await screen.findByText("消息 1");
    await act(async () => {
      useChat.getState().receive({ type: "durable", event: event("e-201", "a", "201", "新消息") });
    });

    expect(useChat.getState().events.a).toHaveLength(201);
    expect(screen.queryByText("已到会话开头")).toBeNull();
    expect(screen.queryByRole("button", { name: "加载更早消息" })).toBeNull();
  });
});

describe("回合导航跳转", () => {
  it("目录来自已加载的时间线，跳转本地定位用户消息", async () => {
    const original = mocks.command.getMockImplementation()!;
    mocks.command.mockImplementation(async (name, args) => {
      if (name === "session_timeline")
        return snapshot("a", [
          { ...event("u1", "a", "1", "早先的问题"), kind: "user.message" },
          event("latest-4", "a", "4", "最新消息"),
        ]);
      return original(name, args);
    });
    await openA();
    fireEvent.click(await screen.findByRole("button", { name: "跳转到：早先的问题" }));
    expect((await screen.findAllByText("早先的问题")).length).toBeGreaterThan(0);
    expect(
      mocks.command.mock.calls.some(([name]) => name === "session_turn_navigator_page"),
    ).toBe(false);
  });
});

it("同一回合内的每条用户消息均可作为导航锚点", () => {
  const events: SessionEvent[] = [
    { ...event("start", "a", "1", ""), kind: "turn.start" },
    { ...event("u1", "a", "2", "第一条"), kind: "user.message" },
    { ...event("u2", "a", "3", "第二条"), kind: "user.message" },
    { ...event("end", "a", "4", ""), kind: "turn.end", data: { status: "completed" } },
  ];
  render(<ConversationEvents events={events} turns={[]} />);
  expect(document.querySelector('[data-message-id="u1"]')).toBeTruthy();
  expect(document.querySelector('[data-message-id="u2"]')).toBeTruthy();
});

it("回复完成刷新最新快照时保留正在阅读的历史", async () => {
  const original = mocks.command.getMockImplementation()!;
  let finish!: () => void;
  mocks.send.mockImplementation(
    () =>
      new Promise<void>((resolve) => {
        finish = resolve;
      }),
  );
  let calls = 0;
  mocks.command.mockImplementation(async (name, args) => {
    if (name === "session_timeline") {
      calls += 1;
      if (calls === 1)
        return snapshot("a", [
          { ...event("u1", "a", "1", "旧问题"), kind: "user.message" },
          event("latest-4", "a", "4", "最新消息"),
        ]);
      return snapshot("a", [
        { ...event("u1", "a", "1", "旧问题"), kind: "user.message" },
        event("latest-4", "a", "4", "最新消息"),
        event("new-8", "a", "8", "新的回复"),
      ]);
    }
    return original(name, args);
  });
  await openA();
  fireEvent.change(screen.getByLabelText("消息"), { target: { value: "继续任务" } });
  await waitFor(() => expect(screen.getByRole("button", { name: "发送消息" })).toBeEnabled());
  fireEvent.click(screen.getByRole("button", { name: "发送消息" }));
  await waitFor(() => expect(finish).toBeTypeOf("function"));
  fireEvent.click(await screen.findByRole("button", { name: "跳转到：旧问题" }));
  await waitFor(() => expect(document.querySelector('[data-message-id="u1"]')).toBeTruthy());
  await act(async () => finish());
  await screen.findByText("新的回复");
  expect(document.querySelector('[data-message-id="u1"]')).toBeTruthy();
});
