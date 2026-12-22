// 手机浏览器模式（远程回环）的启动加载：项目、模型与审批轮询命令不再被
// desktop() 守卫挡住——回环执行器已在桌面端就绪，手机端挂载后应立即拉取数据。
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import App from "./App";
import { assertNoAppGlobalStyle } from "./test-style-guard";
import { useChat } from "./store";
import { useSidePanel } from "./sidePanelStore";

const mocks = vi.hoisted(() => ({
  command: vi.fn(),
  listeners: new Map<string, Set<(event: { payload: any }) => void>>(),
  remoteEventSubs: new Set<(event: unknown) => void>(),
}));

vi.mock("@tauri-apps/api/event", () => ({
  listen: async (name: string, handler: (event: { payload: any }) => void) => {
    const set = mocks.listeners.get(name) ?? new Set();
    set.add(handler);
    mocks.listeners.set(name, set);
    return () => {
      set.delete(handler);
      if (!set.size) mocks.listeners.delete(name);
    };
  },
}));
vi.mock("./api", () => ({
  // 手机模式：desktop() 返回 false，command 委托远程回环（测试里直接 mock）。
  desktop: () => false,
  command: mocks.command,
  send: vi.fn(),
  resume: vi.fn(),
  errorText: (e: unknown) => (e instanceof Error ? e.message : String(e)),
}));
vi.mock("./remoteTransport", () => ({
  subscribeRemoteEvent: (cb: (event: unknown) => void) => {
    mocks.remoteEventSubs.add(cb);
    return () => mocks.remoteEventSubs.delete(cb);
  },
  subscribeDesktopOnline: () => () => {},
  isDesktopOnline: () => true,
  rpcCommand: vi.fn(async () => null),
}));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn(), save: vi.fn() }));

const workspace = {
  id: "w1",
  sourcePath: "D:/project",
  replicaPath: "D:/copy",
  createdAt: "",
  name: "测试项目",
  pinned: false,
  hidden: false,
  executionMode: "direct",
  worktrees: {},
};
const model = {
  id: "m1",
  name: "测试模型",
  baseUrl: "https://example.test",
  model: "m",
  credentialRef: "",
  providerId: "p1",
  compatibility: "standard",
  apiMode: "chatCompletions",
  maxOutputTokens: null,
  contextWindow: null,
  efforts: ["low", "high"],
  effort: null,
  enabled: true,
  builtin: false,
  supportsVision: null,
};
const provider = {
  id: "p1",
  name: "测试供应商",
  builtin: false,
  compatibility: "standard",
  auth: "apiKey",
  endpoints: [{ apiMode: "chatCompletions", baseUrl: "https://example.test" }],
  defaultModel: "m1",
  credentialRef: "",
  enabled: true,
  builtinModels: [],
  disabledModels: [],
};

const timelineSnapshot = {
  sessionId: "s1",
  throughSeq: "2",
  turns: [{ startSeq: "1", endSeq: null, status: null, finalMessageId: null }],
  events: [
    {
      id: "e1",
      sessionId: "s1",
      seq: "1",
      kind: "user.message",
      data: { content: "帮我看下登录状态" },
      createdAt: "",
    },
  ],
};

beforeEach(() => {
  mocks.listeners.clear();
  mocks.remoteEventSubs.clear();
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
  mocks.command.mockImplementation(async (name: string, args: any) => {
    if (name === "workspace_list") return [workspace];
    if (name === "model_list") return [model];
    if (name === "provider_list") return [provider];
    if (name === "default_selection_get") return null;
    if (name === "approval_mode_get") return "ask";
    if (name === "session_list") return [{ id: "s1", workspaceId: "w1", title: "会话 甲" }];
    if (name === "session_timeline") return timelineSnapshot;
    if (name === "approval_list") return [];
    if (name === "question_list") return [];
    if (name === "session_active_list") return [];
    if (name === "chatgpt_account_status") return null;
    return [];
  });
});

afterEach(() => {
  try {
    assertNoAppGlobalStyle();
  } finally {
    cleanup();
    vi.useRealTimers();
  }
});

describe("手机远程：启动数据加载", () => {
  it("挂载后拉取项目与模型列表（不再被 desktop() 守卫挡住）", async () => {
    render(<App />);
    await waitFor(() => expect(mocks.command).toHaveBeenCalledWith("workspace_list"));
    await waitFor(() => expect(mocks.command).toHaveBeenCalledWith("model_list"));
    await waitFor(() => expect(mocks.command).toHaveBeenCalledWith("provider_list"));
    expect(mocks.command).toHaveBeenCalledWith("default_selection_get");
    expect(mocks.command).toHaveBeenCalledWith("approval_mode_get");
  });

  it("审批与提问列表轮询在手机端运行（首跑立即拉取）", async () => {
    render(<App />);
    await waitFor(() => expect(mocks.command).toHaveBeenCalledWith("approval_list"));
    await waitFor(() => expect(mocks.command).toHaveBeenCalledWith("question_list"));
    await waitFor(() => expect(mocks.command).toHaveBeenCalledWith("session_active_list"));
  });

  it("选定项目后拉取该项目的会话列表", async () => {
    render(<App />);
    await waitFor(() =>
      expect(mocks.command).toHaveBeenCalledWith("session_list", {
        workspaceId: "w1",
        allWorkspaces: true,
      }),
    );
  });

  it("打开会话后回合导航条在手机端渲染（目录派生不被 desktop() 守卫挡住）", async () => {
    const { fireEvent } = await import("@testing-library/react");
    render(<App />);
    // 初始装载进入草稿态，点开侧栏会话后加载时间线
    fireEvent.click(await screen.findByRole("button", { name: /会话 甲/ }));
    await screen.findByText("帮我看下登录状态");
    expect(screen.getByLabelText("会话回合导航")).toBeInTheDocument();
  });
});

describe("手机远程：侧栏随回合刷新", () => {
  it("远程事件流收到 turn.start 后拉取会话，「最近」列表自动上浮", async () => {
    const { act, fireEvent } = await import("@testing-library/react");
    const now = new Date();
    const dayAgo = new Date(now.getTime() - 86400000).toISOString();
    const threeDaysAgo = new Date(now.getTime() - 3 * 86400000).toISOString();
    // 后端按 updated_at 倒序返回：昨天的乙在前，3 天前的甲在后。
    mocks.command.mockImplementation(async (name: string, args: any) => {
      if (name === "workspace_list") return [workspace];
      if (name === "model_list") return [model];
      if (name === "provider_list") return [provider];
      if (name === "default_selection_get") return null;
      if (name === "approval_mode_get") return "ask";
      if (name === "session_list")
        return [
          {
            id: "s2",
            workspaceId: "w1",
            title: "会话 乙",
            createdAt: "",
            updatedAt: dayAgo,
            parentId: null,
          },
          {
            id: "s1",
            workspaceId: "w1",
            title: "会话 甲",
            createdAt: "",
            updatedAt: threeDaysAgo,
            parentId: null,
          },
        ];
      if (name === "session_get")
        return {
          id: "s1",
          workspaceId: "w1",
          title: "会话 甲",
          createdAt: "",
          updatedAt: now.toISOString(),
          parentId: null,
        };
      if (name === "session_timeline") return timelineSnapshot;
      if (name === "approval_list") return [];
      if (name === "question_list") return [];
      if (name === "session_active_list") return [];
      if (name === "chatgpt_account_status") return null;
      return [];
    });
    render(<App />);
    fireEvent.click(await screen.findByRole("button", { name: /会话 甲/ }));
    await screen.findByText("帮我看下登录状态");
    const sessionList = screen.getByRole("navigation", { name: "会话列表" });
    const layout = () =>
      [...sessionList.children].map((el) =>
        el.classList.contains("group-head")
          ? `#${el.textContent}`
          : `@${el.querySelector(".session-title")?.textContent}`,
      );
    expect(layout()).toEqual(["#今天", "#昨天", "@会话 乙", "#近 7 天", "@会话 甲"]);
    // 桌面桥接转发远程事件流：甲触发新一轮对话（durable turn.start）。
    await act(async () => {
      for (const cb of [...mocks.remoteEventSubs])
        cb({
          type: "durable",
          event: {
            id: "t1",
            sessionId: "s1",
            seq: "3",
            kind: "turn.start",
            data: {},
            createdAt: "",
          },
        });
    });
    await waitFor(() => expect(layout()).toEqual(["#今天", "@会话 甲", "#昨天", "@会话 乙"]));
  });
});
