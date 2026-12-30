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
    if (name === "session_timeline")
      return {
        sessionId: args.sessionId,
        events: [
          {
            id: "e",
            sessionId: args.sessionId,
            seq: "1",
            kind: "assistant.message",
            data: { content: "内容 a\n\n```js\nconst answer = 42;\n```" },
            createdAt: "",
          },
        ],
        throughSeq: "1",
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

it("实际样式下项目组头新建按钮默认隐藏", async () => {
  render(<App />);
  await screen.findByText("会话 A");
  fireEvent.click(screen.getByRole("switch", { name: "切换视图：项目 / 最近" }));
  const add = within(screen.getByRole("navigation", { name: "会话列表" })).getByRole("button", {
    name: "在 project 新建聊天",
  });
  // 默认透明，悬停组头或键盘聚焦时浮现（jsdom 不触发 :hover / :focus-visible，断言默认态）。
  expect(getComputedStyle(add).opacity).toBe("0");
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

it("实际样式下无活跃后台任务与子代理时隐藏图标入口，其余控件靠右", async () => {
  render(<App />);
  await screen.findByText("会话 A");
  // 草稿态：没有活跃后台任务与运行中子代理，两个入口都不渲染。
  const draftTools = screen
    .getByRole("button", { name: "添加内容" })
    .closest<HTMLElement>(".composer-tools");
  expect(draftTools).not.toBeNull();
  expect(draftTools!.querySelector(".composer-subagent")).toBeNull();
  expect(screen.queryByRole("button", { name: "运行中后台任务" })).not.toBeInTheDocument();
  fireEvent.click(screen.getByText("会话 A").closest("button")!);
  await screen.findByText("内容 a");
  const bottom = document.querySelector<HTMLElement>(".composer-bottom")!;
  const tools = screen
    .getByRole("button", { name: "添加内容" })
    .closest<HTMLElement>(".composer-tools")!;
  expect(tools.parentElement).toBe(bottom);
  expect(bottom.firstElementChild).toBe(tools);
  // 无活跃后台任务与运行中子代理时，后台任务与子代理图标都不渲染。
  const plus = within(tools).getByRole("button", { name: "添加内容" });
  expect(plus).toBeInTheDocument();
  expect(tools.querySelector(".composer-jobs")).toBeNull();
  expect(tools.querySelector(".composer-subagent")).toBeNull();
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

it("实际样式下提示为悬浮气泡：fixed 定位、portal 挂在 body", async () => {
  mocks.send.mockResolvedValue(undefined);
  render(<App />);
  fireEvent.click((await screen.findByText("会话 A")).closest("button")!);
  const input = screen.getByLabelText("消息");
  fireEvent.change(input, { target: { value: "/goal" } });
  fireEvent.keyDown(input, { key: "Enter" });
  const text = await screen.findByText("目标模式已开启：下一条发送的消息将作为本会话目标。");
  const bubble = text.closest(".notice-bubble")!;
  // portal 到 body 且 fixed 定位：悬浮不占布局，不再像旧通栏那样插在顶栏与聊天区之间。
  expect(bubble.parentElement).toBe(document.body);
  expect(getComputedStyle(bubble).position).toBe("fixed");
  // 底部倒计时进度线随 5 秒自动消失同步走完。
  expect(bubble.querySelector(".notice-bubble-progress")).not.toBeNull();
});

// jsdom 的 getComputedStyle 不解析 auto 继承（user-select）与继承属性（cursor）：
// 元素未被规则命中时返回空串，等价于 Chromium 的 auto 语义。这里沿祖先链取最近的
// 非空声明来模拟真实判定：user-select 最近声明为 text/all 则可选，none 则不可选；
// cursor 最近声明即显示的光标。
function nearestComputedStyle(element: Element, property: "userSelect" | "cursor"): string {
  let node: Element | null = element;
  while (node) {
    const value = getComputedStyle(node)[property];
    if (value) return value;
    node = node.parentElement;
  }
  return "";
}
const selectable = (element: Element) =>
  ["text", "all"].includes(nearestComputedStyle(element, "userSelect"));

it("实际样式下界面文字默认不可选且显示箭头光标", async () => {
  render(<App />);
  const row = (await screen.findByText("会话 A")).closest("button")!;
  const label = row.querySelector("span")!;
  // 全局默认：body 不可选、箭头光标，侧栏会话标题与按钮文字沿祖先链保持不可选。
  expect(getComputedStyle(document.body).userSelect).toBe("none");
  expect(getComputedStyle(document.body).cursor).toBe("default");
  expect(selectable(label)).toBe(false);
  // 会话行是按钮，保留手型光标这一既有交互语义；纯文字组头显示箭头。
  expect(nearestComputedStyle(label, "cursor")).toBe("pointer");
  const sectionHead = document.querySelector(".section-label span")!;
  expect(sectionHead).not.toBeNull();
  expect(selectable(sectionHead)).toBe(false);
  expect(nearestComputedStyle(sectionHead, "cursor")).toBe("default");
  expect(selectable(screen.getByRole("button", { name: "新建聊天" }))).toBe(false);
});

it("实际样式下正文、代码块与输入框可选中", async () => {
  render(<App />);
  fireEvent.click((await screen.findByText("会话 A")).closest("button")!);
  await screen.findByText("内容 a");
  // 助手正文与代码块是内容：可拖选；代码块头部语言标签保持不可选。
  const prose = screen.getByText("内容 a").closest(".prose")!;
  expect(selectable(prose)).toBe(true);
  const code = document.querySelector(".markdown-code-block pre");
  expect(code).not.toBeNull();
  expect(selectable(code!)).toBe(true);
  expect(selectable(document.querySelector(".markdown-code-header span")!)).toBe(false);
  // 输入框始终可选且显示文本光标，并关闭拼写检查红波浪线。
  const textarea = screen.getByLabelText("消息") as HTMLTextAreaElement;
  // jsdom 不反射 spellcheck IDL 属性，断言渲染出的 DOM 属性。
  expect(textarea.getAttribute("spellcheck")).toBe("false");
  expect(getComputedStyle(textarea).userSelect).toBe("text");
  expect(getComputedStyle(textarea).cursor).toBe("text");
});

it("实际样式下 Markdown 预览正文自动换行且不出现横向滚动", async () => {
  const original = mocks.command.getMockImplementation()!;
  mocks.command.mockImplementation(async (name: string, args: any) =>
    name === "workspace_file_preview"
      ? {
          path: "story/note.md",
          content: `# 标题\n${"很长的段落".repeat(40)}`,
          truncated: false,
          binary: false,
          sizeBytes: 300,
        }
      : original(name, args),
  );
  render(<App />);
  fireEvent.click((await screen.findByText("会话 A")).closest("button")!);
  await screen.findByText("内容 a");
  act(() => useSidePanel.getState().openPreview("story/note.md"));
  const row = (await screen.findByText(/很长的段落/)).closest<HTMLElement>(".preview-row-text")!;
  expect(row).not.toBeNull();
  // 正文按面板宽度折行，横向溢出交给折行而不是滚动条。
  expect(getComputedStyle(row).whiteSpace).toBe("pre-wrap");
  expect(getComputedStyle(document.querySelector(".preview-body")!).overflowX).toBe("hidden");
});

it("实际样式下代码块高亮令牌使用浅色配色", () => {
  const holder = document.createElement("div");
  holder.innerHTML =
    '<div class="markdown-code-block"><pre><code>' +
    '<span class="hljs-comment"># 注释</span>' +
    '<span class="hljs-string">"文本"</span>' +
    '<span class="hljs-keyword">if</span>' +
    '<span class="hljs-number">42</span>' +
    '<span class="hljs-attr">键</span>' +
    '<span class="hljs-variable">$HOME</span>' +
    "</code></pre></div>";
  document.body.append(holder);
  try {
    const color = (selector: string) => getComputedStyle(holder.querySelector(selector)!).color;
    expect(color(".hljs-comment")).toBe("rgb(106, 115, 125)");
    expect(color(".hljs-string")).toBe("rgb(52, 112, 74)");
    expect(color(".hljs-keyword")).toBe("rgb(163, 53, 43)");
    expect(color(".hljs-number")).toBe("rgb(28, 93, 153)");
    expect(color(".hljs-attr")).toBe("rgb(130, 80, 223)");
    expect(color(".hljs-variable")).toBe("rgb(179, 89, 0)");
  } finally {
    holder.remove();
  }
});
