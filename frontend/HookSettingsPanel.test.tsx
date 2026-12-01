import { afterEach, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { HookSettingsPanel } from "./HookSettingsPanel";
import type { WorkspaceInfo } from "./types";

const testWorkspaces: WorkspaceInfo[] = [
  {
    id: "project",
    name: "rust-harness",
    sourcePath: "C:/repo",
    replicaPath: "",
    createdAt: "",
    pinned: false,
    hidden: false,
    executionMode: "direct",
    worktrees: {},
  },
];
function openEmptyProject() {
  fireEvent.click(screen.getByRole("button", { name: "添加项目 Hook" }));
  fireEvent.click(
    within(screen.getByRole("dialog", { name: "选择项目" })).getByRole("button", {
      name: "rust-harness",
    }),
  );
}

const { command } = vi.hoisted(() => ({ command: vi.fn() }));
vi.mock("./api", () => ({ command, errorText: String }));
afterEach(() => {
  cleanup();
  command.mockReset();
});

it("无项目时也能查看用户 Hooks，并按 Rust Harness、Claude Code 顺序显示", async () => {
  command.mockImplementation(async (name) => {
    if (name === "hooks_compatibility_get") return "both";
    if (name === "hooks_user_list")
      return [
        {
          source: "C:/users/test/.claude/settings.json",
          sourceKind: "claude_code",
          event: "Stop",
          matcher: null,
          command: "claude-hook",
          args: null,
          disabled: false,
        },
        {
          source: "C:/data/settings.json",
          sourceKind: "rust_harness",
          event: "Stop",
          matcher: null,
          command: "rust-hook",
          args: null,
          disabled: false,
        },
      ];
  });
  render(<HookSettingsPanel workspaces={[]} />);
  fireEvent.click(await screen.findByRole("button", { name: /用户配置/ }));
  const dialog = await screen.findByRole("dialog", { name: "用户配置" });
  expect(within(dialog).getByText("rust-hook")).toBeInTheDocument();
  expect(within(dialog).getByText("claude-hook")).toBeInTheDocument();
  expect(dialog.textContent!.indexOf("rust-hook")).toBeLessThan(
    dialog.textContent!.indexOf("claude-hook"),
  );
  fireEvent.click(within(dialog).getByRole("button", { name: "关闭" }));
  expect(screen.queryByRole("dialog", { name: "用户配置" })).not.toBeInTheDocument();
  expect(screen.getByText(/没有配置 Hook 的项目/)).toBeInTheDocument();
});

it("用户 Hook 列表展示运行提示字段", async () => {
  command.mockImplementation(async (name) => {
    if (name === "hooks_compatibility_get") return "both";
    if (name === "hooks_user_list")
      return [
        {
          source: "C:/data/settings.json",
          sourceKind: "rust_harness",
          event: "PreToolUse",
          matcher: "Edit|Write",
          command: "check-worktree",
          args: null,
          statusMessage: "检查写操作是否位于 worktree...",
          disabled: false,
        },
      ];
  });
  render(<HookSettingsPanel workspaces={[]} />);
  fireEvent.click(await screen.findByRole("button", { name: /用户配置/ }));
  const dialog = await screen.findByRole("dialog", { name: "用户配置" });
  expect(within(dialog).getByText(/运行提示：检查写操作是否位于 worktree/)).toBeInTheDocument();
});

it("项目模态窗口显示停用项目 Hook，但不提供信任按钮", async () => {
  command.mockImplementation(async (name) => {
    if (name === "hooks_compatibility_get") return "both";
    if (name === "hooks_user_list") return [];
    if (name === "hooks_workspace_list")
      return [
        {
          digest: "d",
          source: "C:/repo/.claude/settings.json",
          sourceKind: "claude_code",
          event: "Stop",
          matcher: null,
          command: "disabled-command",
          args: null,
          executionMode: "bash",
          scriptPath: null,
          scriptBound: false,
          trusted: false,
          disabled: true,
        },
      ];
  });
  render(<HookSettingsPanel workspaces={testWorkspaces} />);
  fireEvent.click(await screen.findByRole("button", { name: /rust-harness/ }));
  const dialog = await screen.findByRole("dialog", { name: "rust-harness" });
  expect(await within(dialog).findByText("disabled-command")).toBeInTheDocument();
  expect(within(dialog).getByText("已停用")).toBeInTheDocument();
  expect(within(dialog).queryByRole("button", { name: "信任此 Hook" })).not.toBeInTheDocument();
});

it("项目读取失败时首页明确提示，不能误显示为零个 Hook", async () => {
  command.mockImplementation(async (name) => {
    if (name === "hooks_compatibility_get") return "both";
    if (name === "hooks_user_list") return [];
    if (name === "hooks_workspace_list") throw new Error("项目文件无法读取");
  });
  render(<HookSettingsPanel workspaces={testWorkspaces} />);
  expect(await screen.findByText(/项目文件无法读取/)).toBeInTheDocument();
  expect(
    within(screen.getByRole("button", { name: /rust-harness/ })).queryByText("0 个 Hooks"),
  ).not.toBeInTheDocument();
});

it("项目列表可审核并刷新状态", async () => {
  let trusted = false;
  command.mockImplementation(async (name) => {
    if (name === "hooks_compatibility_get") return "both";
    if (name === "hooks_user_list") return [];
    if (name === "hooks_workspace_trust") trusted = true;
    if (name === "hooks_workspace_list")
      return [
        {
          digest: "d",
          source: "C:/repo/.rh/.settings.json",
          sourceKind: "rust_harness",
          event: "Stop",
          matcher: null,
          command: "check",
          args: null,
          executionMode: "direct",
          scriptPath: null,
          scriptBound: false,
          trusted,
          disabled: false,
        },
      ];
  });
  render(<HookSettingsPanel workspaces={testWorkspaces} />);
  fireEvent.click(await screen.findByRole("button", { name: /rust-harness/ }));
  fireEvent.click(await screen.findByRole("button", { name: "信任此 Hook" }));
  await waitFor(() => expect(screen.getByRole("button", { name: "撤销信任" })).toBeInTheDocument());
});

it("刷新配置后展示外部新增的用户 Hook", async () => {
  let entries: unknown[] = [];
  command.mockImplementation(async (name) => {
    if (name === "hooks_compatibility_get") return "rust_harness";
    if (name === "hooks_user_list") return entries;
  });
  render(<HookSettingsPanel workspaces={[]} />);
  await screen.findByText("0 个 Hooks");
  entries = [
    {
      source: "C:/data/settings.json",
      sourceKind: "rust_harness",
      event: "Stop",
      matcher: null,
      command: "new-hook",
      args: null,
      disabled: false,
    },
  ];
  fireEvent.click(screen.getByRole("button", { name: "刷新 Hook 配置" }));
  await screen.findByText("1 个 Hooks");
  fireEvent.click(screen.getByRole("button", { name: /用户配置/ }));
  expect(await screen.findByText("new-hook")).toBeInTheDocument();
});

it("项目模态窗口的键盘焦点不会跳进折叠的添加表单", async () => {
  command.mockImplementation(async (name) => {
    if (name === "hooks_compatibility_get") return "both";
    if (name === "hooks_user_list" || name === "hooks_workspace_list") return [];
  });
  render(<HookSettingsPanel workspaces={testWorkspaces} />);
  await screen.findByText("没有配置 Hook 的项目。");
  openEmptyProject();
  const dialog = screen.getByRole("dialog", { name: "rust-harness" });
  const close = within(dialog).getByRole("button", { name: "关闭" });
  close.focus();
  fireEvent.keyDown(close, { key: "Tab", shiftKey: true });
  expect(within(dialog).getByText("添加项目 Hook")).toHaveFocus();
});

it("刷新时同步外部修改的兼容模式", async () => {
  let currentMode = "rust_harness";
  command.mockImplementation(async (name) => {
    if (name === "hooks_compatibility_get") return currentMode;
    if (name === "hooks_user_list") return [];
  });
  render(<HookSettingsPanel workspaces={[]} />);
  const select = await screen.findByLabelText("Hook 兼容模式");
  await waitFor(() => expect(select).toHaveValue("rust_harness"));
  currentMode = "both";
  fireEvent.click(screen.getByRole("button", { name: "刷新 Hook 配置" }));
  await waitFor(() => expect(select).toHaveValue("both"));
});

it("项目模态窗口可添加 Hook，双来源模式写入 Rust Harness 配置", async () => {
  command.mockImplementation(async (name) => {
    if (name === "hooks_compatibility_get") return "both";
    if (name === "hooks_user_list" || name === "hooks_workspace_list") return [];
  });
  render(<HookSettingsPanel workspaces={testWorkspaces} />);
  await waitFor(() => expect(screen.getByLabelText("Hook 兼容模式")).toHaveValue("both"));
  await screen.findByText("没有配置 Hook 的项目。");
  openEmptyProject();
  fireEvent.click(
    within(screen.getByRole("dialog", { name: "rust-harness" })).getByText("添加项目 Hook"),
  );
  expect(screen.getByText(".rh/.settings.json")).toBeInTheDocument();
  fireEvent.change(screen.getByLabelText("命令"), { target: { value: "echo check" } });
  fireEvent.click(screen.getByRole("button", { name: "添加 Hook" }));
  await waitFor(() =>
    expect(command).toHaveBeenCalledWith(
      "hooks_workspace_add",
      expect.objectContaining({
        workspaceId: "project",
        request: expect.objectContaining({ expectedMode: "both", command: "echo check" }),
      }),
    ),
  );
});

it("添加表单校验失败不会把已读取的项目列表标成读取失败", async () => {
  command.mockImplementation(async (name) => {
    if (name === "hooks_compatibility_get") return "both";
    if (name === "hooks_user_list" || name === "hooks_workspace_list") return [];
  });
  render(<HookSettingsPanel workspaces={testWorkspaces} />);
  await waitFor(() => expect(screen.getByLabelText("Hook 兼容模式")).toHaveValue("both"));
  await screen.findByText("没有配置 Hook 的项目。");
  openEmptyProject();
  fireEvent.click(
    within(screen.getByRole("dialog", { name: "rust-harness" })).getByText("添加项目 Hook"),
  );
  fireEvent.change(screen.getByLabelText("命令"), { target: { value: "echo check" } });
  fireEvent.change(screen.getByLabelText("参数"), { target: { value: "{}" } });
  fireEvent.click(screen.getByRole("button", { name: "添加 Hook" }));
  expect(await screen.findByText(/参数必须是 JSON 字符串数组/)).toBeInTheDocument();
  fireEvent.click(
    within(screen.getByRole("dialog", { name: "rust-harness" })).getByRole("button", {
      name: "关闭",
    }),
  );
  expect(screen.queryByRole("button", { name: /rust-harness/ })).not.toBeInTheDocument();
});

it("配置诊断不会计入 Hook 数量，也不会显示信任操作", async () => {
  command.mockImplementation(async (name) => {
    if (name === "hooks_compatibility_get") return "both";
    if (name === "hooks_user_list") return [];
    if (name === "hooks_workspace_list")
      return [
        {
          digest: "diagnostic",
          source: "C:/repo/.claude/settings.json",
          sourceKind: "claude_code",
          event: "Hook 配置诊断",
          matcher: null,
          command: "不支持的 Hook 事件：SessionEnd",
          args: null,
          executionMode: "diagnostic",
          scriptPath: null,
          scriptBound: false,
          trusted: false,
          disabled: true,
          diagnostic: true,
        },
      ];
  });
  render(<HookSettingsPanel workspaces={testWorkspaces} />);
  await waitFor(() =>
    expect(
      within(screen.getByRole("button", { name: /rust-harness/ })).getByText("0 个 Hooks"),
    ).toBeInTheDocument(),
  );
  expect(
    within(screen.getByRole("button", { name: /rust-harness/ })).getByText(/1 项配置有误/),
  ).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: /rust-harness/ }));
  const dialog = screen.getByRole("dialog", { name: "rust-harness" });
  expect(within(dialog).getByText("配置有误")).toBeInTheDocument();
  expect(within(dialog).getByText(/不支持的 Hook 事件：SessionEnd/)).toBeInTheDocument();
  expect(within(dialog).queryByRole("button", { name: "信任此 Hook" })).not.toBeInTheDocument();
});
