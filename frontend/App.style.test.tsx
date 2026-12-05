import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import App from "./App";
import "./style.css";
import { useChat } from "./store";
import { useSidePanel } from "./sidePanelStore";

const mocks = vi.hoisted(() => ({ command: vi.fn(), send: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
vi.mock("./api", () => ({
  desktop: () => true,
  command: mocks.command,
  send: mocks.send,
  resume: vi.fn(),
  errorText: (error: unknown) => String(error),
}));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn(), save: vi.fn() }));
vi.mock("@tauri-apps/api/app", () => ({ getVersion: vi.fn(async () => "0.1.6") }));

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
    if (name === "session_list")
      return [
        {
          id: "a",
          workspaceId: "w",
          title: "会话 A",
          createdAt: "",
          updatedAt: "2026-11-24T00:00:00Z",
        },
      ];
    if (name === "session_timeline_page")
      return {
        sessionId: args.sessionId,
        events: [
          {
            id: "e",
            sessionId: args.sessionId,
            seq: "1",
            kind: "assistant.message",
            data: { content: "内容 a" },
            createdAt: "",
          },
        ],
        olderCursor: null,
        throughSeq: "1",
        hasOlder: false,
      };
    if (name === "approval_mode_get") return "ask";
    if (name === "session_plan_get") return false;
    return name === "default_selection_get" ? null : [];
  });
});
afterEach(cleanup);

it("实际样式下会话行在两种视图中左对齐，归档图标默认隐藏", async () => {
  render(<App />);
  const initial = (await screen.findByText("会话 A")).closest("button")!;
  fireEvent.click(initial);
  await screen.findByText("内容 a");
  expect(initial).toBeVisible();
  expect(screen.getByText("内容 a")).toBeVisible();
  expect(screen.getByLabelText("消息")).toBeVisible();
  expect(screen.getByRole("button", { name: "发送消息" })).toBeVisible();
  expect(getComputedStyle(initial).textAlign).toBe("left");
  expect(getComputedStyle(within(initial).getByLabelText("存档会话")).opacity).toBe("0");
  fireEvent.click(screen.getByRole("switch", { name: "切换视图：项目 / 最近" }));
  const projectRow = within(screen.getByRole("navigation", { name: "会话列表" }))
    .getByText("会话 A")
    .closest("button")!;
  expect(projectRow).toBeVisible();
  expect(getComputedStyle(projectRow).textAlign).toBe("left");
  expect(getComputedStyle(within(projectRow).getByLabelText("存档会话")).opacity).toBe("0");
});

it("实际样式下提问与答复入口可见", async () => {
  const original = mocks.command.getMockImplementation()!;
  mocks.command.mockImplementation(async (name, args) =>
    name === "question_list"
      ? [{ id: "q", sessionId: "a", question: "请选择", options: [] }]
      : original(name, args),
  );
  render(<App />);
  fireEvent.click((await screen.findByText("会话 A")).closest("button")!);
  const question = await screen.findByRole("dialog", { name: "Agent 需要你的输入" });
  expect(question).toBeVisible();
  expect(within(question).getByLabelText("自定义答复")).toBeVisible();
  expect(within(question).getByRole("button", { name: "提交答复" })).toBeVisible();
});

it("实际样式下审批和拒绝入口可见", async () => {
  const original = mocks.command.getMockImplementation()!;
  mocks.command.mockImplementation(async (name, args) =>
    name === "approval_list"
      ? [{ id: "approval", sessionId: "a", tool: "shell", arguments: {}, reason: "执行命令" }]
      : original(name, args),
  );
  render(<App />);
  const approval = await screen.findByRole("dialog", { name: "操作需要你的批准" });
  expect(approval).toBeVisible();
  expect(within(approval).getByRole("button", { name: "批准此次操作" })).toBeVisible();
  expect(within(approval).getByRole("button", { name: "拒绝" })).toBeVisible();
});

it("实际样式下输入框加号、后台任务、子代理图标同组靠左，其余控件靠右", async () => {
  render(<App />);
  await screen.findByText("会话 A");
  // 草稿态：加号与子代理已在同一图标组，后台任务入口不渲染。
  const draftTools = screen
    .getByRole("button", { name: "添加内容" })
    .closest<HTMLElement>(".composer-tools");
  expect(draftTools).not.toBeNull();
  expect(within(draftTools!).getByRole("button", { name: "子代理" })).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "运行中后台任务" })).not.toBeInTheDocument();
  fireEvent.click(screen.getByText("会话 A").closest("button")!);
  await screen.findByText("内容 a");
  const bottom = document.querySelector<HTMLElement>(".composer-bottom")!;
  const tools = screen
    .getByRole("button", { name: "添加内容" })
    .closest<HTMLElement>(".composer-tools")!;
  expect(tools.parentElement).toBe(bottom);
  expect(bottom.firstElementChild).toBe(tools);
  // 组内从左到右：加号、后台任务、子代理。
  const plus = within(tools).getByRole("button", { name: "添加内容" });
  const jobs = within(tools).getByRole("button", { name: "运行中后台任务" });
  const subagent = within(tools).getByRole("button", { name: "子代理" });
  expect(plus.compareDocumentPosition(jobs) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  expect(jobs.compareDocumentPosition(subagent) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  expect(getComputedStyle(tools).display).toBe("flex");
  // 模型选择、用量环与发送按钮归入右侧控件组，以自动左外边距靠右；窄到放不下时整组换行，不溢出输入框。
  const right = within(bottom)
    .getByLabelText("权限模式")
    .closest<HTMLElement>(".composer-bottom-right");
  expect(right).not.toBeNull();
  expect(right!.parentElement).toBe(bottom);
  expect(bottom.lastElementChild).toBe(right);
  expect(within(right!).getByRole("button", { name: "发送消息" })).toBeInTheDocument();
  expect(right!.querySelector(".usage-ring-wrap")).not.toBeNull();
  expect(getComputedStyle(right!).marginLeft).toBe("auto");
  expect(getComputedStyle(bottom).flexWrap).toBe("wrap");
});

it("实际样式下运行中空输入发送按钮折叠隐藏，输入后展开", async () => {
  let release!: () => void;
  mocks.send.mockImplementation(async () => new Promise<void>((resolve) => (release = resolve)));
  const original = mocks.command.getMockImplementation()!;
  mocks.command.mockImplementation(async (name: string, args: any) => {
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
    return original(name, args);
  });
  render(<App />);
  fireEvent.click((await screen.findByText("会话 A")).closest("button")!);
  await screen.findByText("内容 a");
  fireEvent.change(screen.getByLabelText("消息"), { target: { value: "开始" } });
  fireEvent.click(screen.getByRole("button", { name: "发送消息" }));
  const cancel = await screen.findByRole("button", { name: "取消生成" });
  const controls = cancel.closest<HTMLElement>(".send-controls")!;
  const sendButton = controls.querySelector<HTMLElement>("button[aria-label='发送消息']")!;
  expect(sendButton).not.toBeNull();
  // 空输入时折叠隐藏：宽度收为 0（类与 transition 生效）、透明、不可交互，并退出无障碍树。
  expect(sendButton).toHaveClass("send-collapsed");
  expect(getComputedStyle(sendButton).opacity).toBe("0");
  expect(sendButton.getAttribute("aria-hidden")).toBe("true");
  expect(sendButton.getAttribute("tabindex")).toBe("-1");
  // 输入内容后展开：恢复按钮形态并重新进入无障碍树。
  fireEvent.change(screen.getByLabelText("消息"), { target: { value: "补充要求" } });
  expect(sendButton).not.toHaveClass("send-collapsed");
  expect(sendButton.getAttribute("aria-hidden")).toBeNull();
  await act(async () => release());
});
