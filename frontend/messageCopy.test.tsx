import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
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
  vi.useRealTimers();
});
// jsdom 无 clipboard：与 App.test.tsx 链接复制用例同模式注入 mock。
function installClipboard() {
  const copy = vi.fn().mockResolvedValue(undefined);
  Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText: copy } });
  return copy;
}
async function openA() {
  render(<App />);
  fireEvent.click(await screen.findByRole("button", { name: /会话 A/ }));
  await screen.findByText("回复内容");
}
describe("消息复制按钮", () => {
  it("助手消息复制按钮位于消息体末尾（左下角），点击复制原文且不改变按钮状态", async () => {
    const copy = installClipboard();
    await openA();
    const button = await screen.findByRole("button", { name: "复制消息" });
    fireEvent.click(button);
    await waitFor(() => expect(copy).toHaveBeenCalledWith("回复内容"));
    expect(screen.getByRole("button", { name: "复制消息" })).toBe(button);
    // 按钮组（复制 + 右侧分叉）仍位于消息体末尾（左下角）。
    const body = button.closest(".message-body")!;
    const fork = body.querySelector(".message-fork")!;
    expect(body.lastElementChild).toBe(fork);
    expect(fork.previousElementSibling).toBe(button);
  });
  it("用户消息不渲染复制按钮，复制入口仅轮尾总结一处", async () => {
    const copy = installClipboard();
    const original = mocks.command.getMockImplementation()!;
    mocks.command.mockImplementation(async (name, args) =>
      name === "session_timeline"
        ? timeline(args.sessionId, [
            { id: "s", sessionId: "a", seq: "0", kind: "turn.start", data: {}, createdAt: "" },
            {
              id: "u",
              sessionId: "a",
              seq: "1",
              kind: "user.message",
              data: { content: "用户的问题" },
              createdAt: "",
            },
            event(`e-${args.sessionId}`, args.sessionId, "2", "回复内容"),
            {
              id: "end",
              sessionId: "a",
              seq: "3",
              kind: "turn.end",
              data: { status: "completed" },
              createdAt: "",
            },
          ])
        : original(name, args),
    );
    render(<App />);
    fireEvent.click(await screen.findByRole("button", { name: /会话 A/ }));
    await screen.findByText("用户的问题");
    const buttons = screen.getAllByRole("button", { name: "复制消息" });
    expect(buttons).toHaveLength(1);
    fireEvent.click(buttons[0]);
    await waitFor(() => expect(copy).toHaveBeenCalledWith("回复内容"));
  });
});

const turnEvent = (
  id: string,
  seq: string,
  kind: string,
  data: Record<string, unknown> = {},
): SessionEvent => ({ id, sessionId: "a", seq, kind, data, createdAt: "" });
const start = () => turnEvent("start", "1", "turn.start");
const user = () => turnEvent("user", "2", "user.message", { content: "用户提问" });
const middle = () =>
  turnEvent("middle", "3", "assistant.message", { content: "中间说明", reasoning: "秘密思考" });
const attempt = () => turnEvent("attempt", "4", "assistant.attempt", { content: "失败半截" });
const tool = () => turnEvent("tool", "5", "tool.result", { name: "shell", content: "工具输出" });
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
describe("完整回合复制", () => {
  it("默认收起过程，仅最终助手按钮复制整轮正文", async () => {
    const copy = installClipboard();
    await openEvents([start(), user(), middle(), attempt(), tool(), final(), end()]);
    const summary = await screen.findByText("本轮已完成");
    const details = summary.closest("details")!;
    expect(details.open).toBe(false);
    expect(screen.getByText("最终总结")).toBeVisible();
    fireEvent.click(summary);
    expect(details.open).toBe(true);
    expect(within(details).queryByRole("button", { name: "复制消息" })).not.toBeInTheDocument();
    const userCard = within(screen.getByLabelText("聊天消息"))
      .getByText("用户提问")
      .closest("article")!;
    expect(within(userCard).queryByRole("button", { name: "复制消息" })).not.toBeInTheDocument();
    const finalCard = screen.getByText("最终总结").closest("article")!;
    fireEvent.click(within(finalCard).getByRole("button", { name: "复制消息" }));
    expect(copy).toHaveBeenLastCalledWith("中间说明\n\n最终总结");
  });
  it("最终助手按钮合并所有助手正文，不包含失败内容和工具输出", async () => {
    const copy = installClipboard();
    await openEvents([start(), user(), middle(), attempt(), tool(), final(), end()]);
    fireEvent.click(
      within((await screen.findByText("最终总结")).closest("article")!).getByRole("button", {
        name: "复制消息",
      }),
    );
    expect(copy).toHaveBeenCalledWith("中间说明\n\n最终总结");
  });
  it("单条助手消息仅复制自身，无助手消息不显示总结复制按钮", async () => {
    const copy = installClipboard();
    await openEvents([start(), user(), final(), end()]);
    fireEvent.click(
      within((await screen.findByText("最终总结")).closest("article")!).getByRole("button", {
        name: "复制消息",
      }),
    );
    expect(copy).toHaveBeenCalledWith("最终总结");
    // 快照重读后同一事件被工具结果覆盖：总结入口随之消失。
    act(() =>
      useChat
        .getState()
        .replaceTimeline(
          "a",
          timeline("a", [start(), user(), { ...tool(), id: "final", seq: "6" }, end()]),
        ),
    );
    expect(screen.queryByText("最终总结")).not.toBeInTheDocument();
    fireEvent.click(screen.getByText("本轮已完成"));
    expect(screen.queryByRole("button", { name: "复制消息" })).not.toBeInTheDocument();
  });
  it.each(["error", "cancelled"])("异常终态 %s 保持平铺但不显示复制按钮", async (status) => {
    await openEvents([start(), user(), middle(), attempt(), final(), end(status)]);
    expect(await screen.findByText("中间说明")).toBeVisible();
    expect(screen.queryByText("本轮已完成")).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "复制消息" })).not.toBeInTheDocument();
  });
  it("未继续的 TOKEN_USAGE_UNAVAILABLE 仍显示错误并保持异常回合平铺", () => {
    const error = { code: "TOKEN_USAGE_UNAVAILABLE", message: "模型未返回可识别的 token 用量" };
    render(
      <ConversationEvents
        turns={[]}
        events={[
          turnEvent("token-start", "1", "turn.start", { messageId: "message-1" }),
          user(),
          turnEvent("token-attempt", "3", "assistant.attempt", { error }),
          turnEvent("token-end", "4", "turn.end", {
            messageId: "message-1",
            status: "error",
            error,
          }),
        ]}
      />,
    );
    expect(screen.getByText(/TOKEN_USAGE_UNAVAILABLE/)).toBeVisible();
    expect(screen.getByText("本轮状态：error")).toBeVisible();
    expect(document.querySelector("details.process-group")).toBeNull();
  });
  it("继续 TOKEN_USAGE_UNAVAILABLE 回合后隐藏旧错误并折叠呈现整轮过程", async () => {
    const copy = installClipboard();
    const error = { code: "TOKEN_USAGE_UNAVAILABLE", message: "模型未返回可识别的 token 用量" };
    const events = [
      turnEvent("token-start", "1", "turn.start", { runId: "run-1", messageId: "message-1" }),
      user(),
      turnEvent("before-error", "3", "assistant.message", { content: "错误前说明" }),
      turnEvent("token-attempt", "4", "assistant.attempt", { error }),
      turnEvent("token-end", "5", "turn.end", {
        runId: "run-1",
        messageId: "message-1",
        status: "error",
        error,
      }),
      turnEvent("resume-start", "6", "turn.start", {
        runId: "run-2",
        messageId: "message-1",
        resumesEndSeq: "5",
      }),
      turnEvent("resume", "7", "turn.resume", { content: "请继续此前被中断的任务。" }),
      turnEvent("resumed-final", "8", "assistant.message", { content: "继续后的回答" }),
      turnEvent("resumed-end", "9", "turn.end", {
        runId: "run-2",
        messageId: "message-1",
        status: "completed",
      }),
    ];
    render(<ConversationEvents turns={[]} events={events} />);
    expect(screen.getByText("继续后的回答")).toBeVisible();
    expect(screen.queryByText(/TOKEN_USAGE_UNAVAILABLE/)).not.toBeInTheDocument();
    expect(screen.queryByText("本轮状态：error")).not.toBeInTheDocument();
    const summary = screen.getByText("本轮已完成");
    const group = summary.closest("details")!;
    expect(group.open).toBe(false);
    fireEvent.click(summary);
    expect(within(group).getByText("错误前说明")).toBeVisible();
    expect(group.querySelectorAll("[data-message-id]")).toHaveLength(0);
    expect(screen.getAllByText("用户提问")).toHaveLength(1);
    fireEvent.click(
      within(screen.getByText("继续后的回答").closest("article")!).getByRole("button", {
        name: "复制消息",
      }),
    );
    await waitFor(() => expect(copy).toHaveBeenCalledWith("错误前说明\n\n继续后的回答"));
    expect(mocks.command).not.toHaveBeenCalledWith(
      "session_turn_assistant_content",
      expect.anything(),
    );
  });
  it("继续任务运行中立即隐藏旧用量错误并展开合并过程", () => {
    const error = { code: "TOKEN_USAGE_UNAVAILABLE", message: "模型未返回可识别的 token 用量" };
    render(
      <ConversationEvents
        turns={[]}
        events={[
          turnEvent("running-token-start", "1", "turn.start", {
            runId: "run-1",
            messageId: "message-1",
          }),
          user(),
          turnEvent("running-token-attempt", "3", "assistant.attempt", { error }),
          turnEvent("running-token-end", "4", "turn.end", {
            runId: "run-1",
            messageId: "message-1",
            status: "error",
            error,
          }),
          turnEvent("running-resume-start", "5", "turn.start", {
            runId: "run-2",
            messageId: "message-1",
            resumesEndSeq: "4",
          }),
          turnEvent("running-resume", "6", "turn.resume", { content: "继续" }),
        ]}
      />,
    );
    expect(screen.queryByText(/TOKEN_USAGE_UNAVAILABLE/)).not.toBeInTheDocument();
    const process = document.querySelector<HTMLDetailsElement>("details.process-group")!;
    expect(process).toHaveClass("is-running");
    expect(process.open).toBe(true);
    expect(screen.getAllByText("用户提问")).toHaveLength(1);
  });
  it("只合并明确关联的继续回合，其他错误码仍维持原异常呈现", () => {
    const error = { code: "MODEL_TIMEOUT", message: "模型请求超时" };
    const events = [
      turnEvent("other-start", "1", "turn.start", { messageId: "message-1" }),
      user(),
      turnEvent("other-attempt", "3", "assistant.attempt", { error }),
      turnEvent("other-end", "4", "turn.end", {
        messageId: "message-1",
        status: "error",
        error,
      }),
      turnEvent("other-resume-start", "5", "turn.start", {
        messageId: "message-1",
        resumesEndSeq: "4",
      }),
      turnEvent("other-resume-end", "6", "turn.end", { status: "completed" }),
    ];
    render(<ConversationEvents turns={[]} events={events} />);
    expect(screen.getByText(/MODEL_TIMEOUT/)).toBeVisible();
    expect(screen.getByText("本轮状态：error")).toBeVisible();
    expect(document.querySelector("details.process-group")).toBeNull();
  });
  it("只匹配失败原因，较早的 token 错误不能覆盖其他终止错误", () => {
    const tokenError = {
      code: "TOKEN_USAGE_UNAVAILABLE",
      message: "模型未返回可识别的 token 用量",
    };
    const terminalError = { code: "MODEL_TIMEOUT", message: "模型请求超时" };
    const events = [
      turnEvent("mixed-start", "1", "turn.start", { messageId: "message-1" }),
      user(),
      turnEvent("mixed-attempt", "3", "assistant.attempt", { error: tokenError }),
      turnEvent("mixed-end", "4", "turn.end", {
        messageId: "message-1",
        status: "error",
        error: terminalError,
      }),
      turnEvent("mixed-resume-start", "5", "turn.start", {
        messageId: "message-1",
        resumesEndSeq: "4",
      }),
      turnEvent("mixed-resume-end", "6", "turn.end", { status: "completed" }),
    ];
    render(<ConversationEvents turns={[]} events={events} />);
    expect(screen.getByText(/TOKEN_USAGE_UNAVAILABLE/)).toBeVisible();
    expect(screen.getByText("本轮状态：error")).toBeVisible();
    expect(document.querySelector("details.process-group")).toBeNull();
  });
  it.each([
    ["resumesEndSeq", "99", "message-1"],
    ["messageId", "4", "other-message"],
  ])("%s 不匹配时不隐藏 TOKEN_USAGE_UNAVAILABLE", (_field, resumesEndSeq, messageId) => {
    const error = { code: "TOKEN_USAGE_UNAVAILABLE", message: "模型未返回可识别的 token 用量" };
    const events = [
      turnEvent("token-start-unmatched", "1", "turn.start", { messageId: "message-1" }),
      user(),
      turnEvent("token-attempt-unmatched", "3", "assistant.attempt", { error }),
      turnEvent("token-end-unmatched", "4", "turn.end", {
        messageId: "message-1",
        status: "error",
        error,
      }),
      turnEvent("resume-start-unmatched", "5", "turn.start", { messageId, resumesEndSeq }),
      turnEvent("resume-end-unmatched", "6", "turn.end", { status: "completed" }),
    ];
    render(<ConversationEvents turns={[]} events={events} />);
    expect(screen.getByText(/TOKEN_USAGE_UNAVAILABLE/)).toBeVisible();
    expect(screen.getByText("本轮状态：error")).toBeVisible();
    expect(document.querySelector("details.process-group")).toBeNull();
  });
  it("旧回合缺少 messageId 时按继续任务生成的标识关联并隐藏旧错误", () => {
    const error = { code: "TOKEN_USAGE_UNAVAILABLE", message: "模型未返回可识别的 token 用量" };
    const events = [
      turnEvent("legacy-token-start", "1", "turn.start"),
      user(),
      turnEvent("legacy-before-error", "3", "assistant.message", { content: "旧说明" }),
      turnEvent("legacy-token-attempt", "4", "assistant.attempt", { error }),
      turnEvent("legacy-token-end", "5", "turn.end", { status: "error", error }),
      turnEvent("legacy-resume-start", "6", "turn.start", {
        messageId: "legacy-resume:legacy-token-start",
        resumesEndSeq: "5",
      }),
      turnEvent("legacy-resume-final", "7", "assistant.message", { content: "已继续完成" }),
      turnEvent("legacy-resume-end", "8", "turn.end", { status: "completed" }),
    ];
    render(<ConversationEvents turns={[]} events={events} />);
    expect(screen.getByText("已继续完成")).toBeVisible();
    expect(screen.queryByText(/TOKEN_USAGE_UNAVAILABLE/)).not.toBeInTheDocument();
    expect(screen.getByText("本轮已完成").closest("details")!.open).toBe(false);
  });
  it("运行中平铺，收到完成事件后折叠并复制整轮", async () => {
    const copy = installClipboard();
    await openEvents([start(), user(), middle(), final()]);
    expect(await screen.findByText("中间说明")).toBeVisible();
    act(() => useChat.getState().receive({ type: "durable", event: end() }));
    expect(screen.getByText("本轮已完成").closest("details")!.open).toBe(false);
    fireEvent.click(
      within(screen.getByText("最终总结").closest("article")!).getByRole("button", {
        name: "复制消息",
      }),
    );
    expect(copy).toHaveBeenCalledWith("中间说明\n\n最终总结");
  });
  it("回合起点缺失时平铺展示，补齐后合并复制", async () => {
    const copy = installClipboard();
    await openEvents([middle(), final(), end()]);
    expect(await screen.findByText("中间说明")).toBeVisible();
    expect(screen.queryByText("本轮已完成")).not.toBeInTheDocument();
    act(() =>
      useChat
        .getState()
        .replaceTimeline("a", timeline("a", [start(), user(), middle(), final(), end()])),
    );
    expect(screen.getByText("本轮已完成").closest("details")!.open).toBe(false);
    fireEvent.click(
      within(screen.getByText("最终总结").closest("article")!).getByRole("button", {
        name: "复制消息",
      }),
    );
    expect(copy).toHaveBeenCalledWith("中间说明\n\n最终总结");
  });
});

it("回合起点缺失的完成回合仅总结可复制并读取完整正文", async () => {
  const copy = installClipboard();
  const original = mocks.command.getMockImplementation()!;
  mocks.command.mockImplementation(async (name, args) => {
    if (name === "session_timeline")
      return {
        ...timeline(args.sessionId, [middle(), final(), end()]),
        turns: [{ startSeq: "1", endSeq: "7", status: "completed", finalMessageId: "final" }],
      };
    if (name === "session_turn_assistant_content") return ["更早说明", "中间说明", "最终总结"];
    return original(name, args);
  });
  render(<App />);
  fireEvent.click(await screen.findByRole("button", { name: /会话 A/ }));
  const summary = await screen.findByText("最终总结");
  expect(screen.getAllByRole("button", { name: "复制消息" })).toHaveLength(1);
  fireEvent.click(within(summary.closest("article")!).getByRole("button", { name: "复制消息" }));
  await waitFor(() => expect(copy).toHaveBeenCalledWith("更早说明\n\n中间说明\n\n最终总结"));
});

it("异常回合及无法确认归属的散消息不显示复制按钮", async () => {
  await openEvents([start(), user(), middle(), final(), end("error")]);
  expect(await screen.findByText("最终总结")).toBeVisible();
  expect(screen.queryByRole("button", { name: "复制消息" })).not.toBeInTheDocument();
  act(() => useChat.getState().replaceTimeline("a", timeline("a", [middle(), final()])));
  expect(screen.queryByRole("button", { name: "复制消息" })).not.toBeInTheDocument();
});

it("回合起点缺失的运行回合收到完成事件后显示总结复制入口", async () => {
  const original = mocks.command.getMockImplementation()!;
  mocks.command.mockImplementation(async (name, args) =>
    name === "session_timeline"
      ? {
          ...timeline(args.sessionId, [middle(), final()]),
          turns: [{ startSeq: "1", endSeq: null, status: null, finalMessageId: null }],
        }
      : original(name, args),
  );
  render(<App />);
  fireEvent.click(await screen.findByRole("button", { name: /会话 A/ }));
  await screen.findByText("最终总结");
  expect(screen.queryByRole("button", { name: "复制消息" })).not.toBeInTheDocument();
  act(() => useChat.getState().receive({ type: "durable", event: end() }));
  expect(screen.getAllByRole("button", { name: "复制消息" })).toHaveLength(1);
});

it("回合复制读取失败时提示并允许重试", async () => {
  const copy = installClipboard();
  let attempts = 0;
  const original = mocks.command.getMockImplementation()!;
  mocks.command.mockImplementation(async (name, args) => {
    if (name === "session_timeline")
      return {
        ...timeline(args.sessionId, [middle(), final(), end()]),
        turns: [{ startSeq: "1", endSeq: "7", status: "completed", finalMessageId: "final" }],
      };
    if (name === "session_turn_assistant_content") {
      if (++attempts === 1) throw new Error("read");
      return ["正文"];
    }
    return original(name, args);
  });
  render(<App />);
  fireEvent.click(await screen.findByRole("button", { name: /会话 A/ }));
  const button = await screen.findByRole("button", { name: "复制消息" });
  fireEvent.click(button);
  expect(await screen.findByRole("alert")).toHaveTextContent("复制失败");
  expect(copy).not.toHaveBeenCalled();
  fireEvent.click(button);
  await waitFor(() => expect(copy).toHaveBeenCalledWith("正文"));
  expect(screen.queryByRole("alert")).not.toBeInTheDocument();
});

it("回合起点缺失时过程提示更早步骤尚未加载", async () => {
  const original = mocks.command.getMockImplementation()!;
  mocks.command.mockImplementation(async (name, args) =>
    name === "session_timeline"
      ? {
          ...timeline(args.sessionId, [middle(), final(), end()]),
          turns: [{ startSeq: "1", endSeq: "7", status: "completed", finalMessageId: "final" }],
        }
      : original(name, args),
  );
  render(<App />);
  fireEvent.click(await screen.findByRole("button", { name: /会话 A/ }));
  expect(await screen.findByText("更早步骤尚未加载")).toBeInTheDocument();
});

it("空的轮尾助手消息不显示复制按钮", async () => {
  await openEvents([
    start(),
    user(),
    middle(),
    turnEvent("empty", "6", "assistant.message", { content: "" }),
    end(),
  ]);
  await screen.findByText("本轮已完成");
  expect(screen.queryByRole("button", { name: "复制消息" })).not.toBeInTheDocument();
});

it("模型切换提示不会遮蔽回合起点", () => {
  const note = turnEvent("note", "0", "ui.model_note", { text: "切换模型" });
  render(
    <ConversationEvents
      turns={[{ startSeq: "1", endSeq: "7", status: "completed", finalMessageId: "final" }]}
      events={[note, middle(), final(), end()]}
    />,
  );
  expect(screen.getAllByRole("button", { name: "复制消息" })).toHaveLength(1);
  expect(screen.getByText("最终总结")).toBeVisible();
});

it("历史空正文不显示 null，也不生成总结复制按钮", () => {
  const empty = turnEvent("empty", "6", "assistant.message", {
    content: null,
    reasoning: "thought",
  });
  render(<ConversationEvents turns={[]} events={[start(), user(), empty, end()]} />);
  expect(screen.queryByText("null")).not.toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "复制消息" })).not.toBeInTheDocument();
});
it("跨页复制将历史空正文视为空文本", async () => {
  const copy = installClipboard();
  const original = mocks.command.getMockImplementation()!;
  mocks.command.mockImplementation(async (name, args) =>
    name === "session_turn_assistant_content" ? [null, "最终总结"] : original(name, args),
  );
  render(
    <ConversationEvents
      turns={[{ startSeq: "1", endSeq: "7", status: "completed", finalMessageId: "final" }]}
      events={[middle(), final(), end()]}
    />,
  );
  fireEvent.click(screen.getByRole("button", { name: "复制消息" }));
  await waitFor(() => expect(copy).toHaveBeenCalledWith("\n\n最终总结"));
});

it("切换会话后尚未完成的复制不会写入剪贴板", async () => {
  const copy = installClipboard();
  let finish!: (value: string[]) => void;
  const original = mocks.command.getMockImplementation()!;
  mocks.command.mockImplementation(async (name, args) =>
    name === "session_turn_assistant_content"
      ? new Promise<string[]>((resolve) => {
          finish = resolve;
        })
      : original(name, args),
  );
  const view = render(
    <ConversationEvents
      turns={[{ startSeq: "1", endSeq: "7", status: "completed", finalMessageId: "final" }]}
      events={[middle(), final(), end()]}
    />,
  );
  fireEvent.click(screen.getByRole("button", { name: "复制消息" }));
  view.unmount();
  await act(async () => {
    finish(["完成"]);
    await Promise.resolve();
  });
  expect(copy).not.toHaveBeenCalled();
});
