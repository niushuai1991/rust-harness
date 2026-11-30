import { afterEach, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { HookSettingsPanel } from "./HookSettingsPanel";
import type { WorkspaceInfo } from "./types";

const { command } = vi.hoisted(() => ({ command: vi.fn() }));
vi.mock("./api", () => ({ command, errorText: String }));
afterEach(() => {
  cleanup();
  command.mockReset();
});

const projects: WorkspaceInfo[] = [
  {
    id: "a",
    name: "项目甲",
    sourcePath: "C:/a",
    replicaPath: "",
    createdAt: "",
    pinned: false,
    hidden: false,
    executionMode: "direct",
    worktrees: {},
  },
  {
    id: "b",
    name: "项目乙",
    sourcePath: "C:/b",
    replicaPath: "",
    createdAt: "",
    pinned: false,
    hidden: false,
    executionMode: "direct",
    worktrees: {},
  },
  {
    id: "c",
    name: "隐藏项目",
    sourcePath: "C:/c",
    replicaPath: "",
    createdAt: "",
    pinned: false,
    hidden: true,
    executionMode: "direct",
    worktrees: {},
  },
  {
    id: "d",
    name: "空项目",
    sourcePath: "C:/d",
    replicaPath: "",
    createdAt: "",
    pinned: false,
    hidden: false,
    executionMode: "direct",
    worktrees: {},
  },
  {
    id: "e",
    name: "仅关闭声明",
    sourcePath: "C:/e",
    replicaPath: "",
    createdAt: "",
    pinned: false,
    hidden: false,
    executionMode: "direct",
    worktrees: {},
  },
];
const hook = (name: string) => ({
  digest: name,
  source: `C:/${name}/.rh/.settings.json`,
  sourceKind: "rust_harness",
  event: "Stop",
  matcher: null,
  command: name,
  args: null,
  executionMode: "direct",
  scriptPath: null,
  scriptBound: false,
  trusted: false,
  disabled: false,
});

it("没有选中会话时分别显示各项目数量并查看对应列表", async () => {
  command.mockImplementation(async (name, args) => {
    if (name === "hooks_compatibility_get") return "both";
    if (name === "hooks_user_list") return [];
    if (name === "hooks_workspace_list")
      return args.workspaceId === "a"
        ? [hook("甲命令")]
        : args.workspaceId === "b"
          ? [hook("乙命令1"), hook("乙命令2")]
          : args.workspaceId === "e"
            ? [{ ...hook("disable"), event: "DisableClaudeHooks" }]
            : [];
  });
  render(<HookSettingsPanel workspaces={projects} />);
  const first = await screen.findByRole("button", { name: /项目甲/ });
  const second = await screen.findByRole("button", { name: /项目乙/ });
  await waitFor(() => expect(within(first).getByText("1 个 Hooks")).toBeInTheDocument());
  expect(within(second).getByText("2 个 Hooks")).toBeInTheDocument();
  expect(screen.queryByText("隐藏项目")).not.toBeInTheDocument();
  await waitFor(() =>
    expect(screen.queryByRole("button", { name: /空项目/ })).not.toBeInTheDocument(),
  );
  expect(screen.queryByRole("button", { name: /仅关闭声明/ })).not.toBeInTheDocument();
  fireEvent.click(second);
  const dialog = screen.getByRole("dialog", { name: "项目乙" });
  expect(within(dialog).getByText("乙命令1")).toBeInTheDocument();
  expect(within(dialog).getByText("乙命令2")).toBeInTheDocument();
  expect(within(dialog).queryByText("甲命令")).not.toBeInTheDocument();
});

it("某个项目读取失败时不影响其他项目", async () => {
  command.mockImplementation(async (name, args) => {
    if (name === "hooks_compatibility_get") return "both";
    if (name === "hooks_user_list") return [];
    if (name === "hooks_workspace_list") {
      if (args.workspaceId === "a") throw new Error("目录不可用");
      return args.workspaceId === "b" ? [hook("乙命令")] : [];
    }
  });
  render(<HookSettingsPanel workspaces={projects} />);
  expect(await screen.findByText(/目录不可用/)).toBeInTheDocument();
  await waitFor(() =>
    expect(
      within(screen.getByRole("button", { name: /项目乙/ })).getByText("1 个 Hooks"),
    ).toBeInTheDocument(),
  );
});

it("没有 Hook 的项目不出现在列表中，但仍可以为它新增 Hook", async () => {
  command.mockImplementation(async (name) => {
    if (name === "hooks_compatibility_get") return "both";
    if (name === "hooks_user_list" || name === "hooks_workspace_list") return [];
  });
  render(<HookSettingsPanel workspaces={projects} />);
  await screen.findByText("没有配置 Hook 的项目。");
  expect(screen.queryByRole("button", { name: /空项目/ })).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "添加项目 Hook" }));
  const chooser = screen.getByRole("dialog", { name: "选择项目" });
  fireEvent.click(within(chooser).getByRole("button", { name: "空项目" }));
  const dialog = screen.getByRole("dialog", { name: "空项目" });
  expect(within(dialog).getByRole("button", { name: "关闭" })).toHaveFocus();
  fireEvent.click(within(dialog).getByText("添加项目 Hook"));
  fireEvent.change(within(dialog).getByLabelText("命令"), { target: { value: "echo hello" } });
  fireEvent.click(within(dialog).getByRole("button", { name: "添加 Hook" }));
  await waitFor(() =>
    expect(command).toHaveBeenCalledWith(
      "hooks_workspace_add",
      expect.objectContaining({
        workspaceId: "d",
        request: expect.objectContaining({ command: "echo hello" }),
      }),
    ),
  );
});

it("审核项目乙时只修改项目乙，并刷新它的状态", async () => {
  let trustedB = false;
  command.mockImplementation(async (name, args) => {
    if (name === "hooks_compatibility_get") return "both";
    if (name === "hooks_user_list") return [];
    if (name === "hooks_workspace_trust") {
      if (args.workspaceId === "b" && args.digest === "乙") trustedB = true;
      return;
    }
    if (name === "hooks_workspace_list")
      return args.workspaceId === "a"
        ? [hook("甲")]
        : args.workspaceId === "b"
          ? [{ ...hook("乙"), trusted: trustedB }]
          : [];
  });
  render(<HookSettingsPanel workspaces={projects} />);
  const second = await screen.findByRole("button", { name: /项目乙/ });
  await waitFor(() => expect(within(second).getByText("1 个 Hooks")).toBeInTheDocument());
  fireEvent.click(second);
  const dialog = screen.getByRole("dialog", { name: "项目乙" });
  fireEvent.click(within(dialog).getByRole("button", { name: "信任此 Hook" }));
  expect(await within(dialog).findByRole("button", { name: "撤销信任" })).toBeInTheDocument();
  expect(command).toHaveBeenCalledWith("hooks_workspace_trust", { workspaceId: "b", digest: "乙" });
  expect(
    within(screen.getByRole("button", { name: /项目甲/ })).getByText(/1 项待审核/),
  ).toBeInTheDocument();
});

it("从选择项目进入项目窗口后，Escape 只关闭项目窗口", async () => {
  command.mockImplementation(async (name) => {
    if (name === "hooks_compatibility_get") return "both";
    if (name === "hooks_user_list" || name === "hooks_workspace_list") return [];
  });
  const outerHandler = vi.fn();
  document.addEventListener("keydown", outerHandler);
  try {
    render(<HookSettingsPanel workspaces={projects} />);
    await screen.findByText("没有配置 Hook 的项目。");
    fireEvent.click(screen.getByRole("button", { name: "添加项目 Hook" }));
    fireEvent.click(
      within(screen.getByRole("dialog", { name: "选择项目" })).getByRole("button", {
        name: "空项目",
      }),
    );
    const dialog = screen.getByRole("dialog", { name: "空项目" });
    const close = within(dialog).getByRole("button", { name: "关闭" });
    expect(close).toHaveFocus();
    fireEvent.keyDown(close, { key: "Escape" });
    expect(screen.queryByRole("dialog", { name: "空项目" })).not.toBeInTheDocument();
    expect(outerHandler).not.toHaveBeenCalled();
  } finally {
    document.removeEventListener("keydown", outerHandler);
  }
});

it("源目录没有 Hook 时仍可独立管理当前 worktree 会话的 Hook", async () => {
  command.mockImplementation(async (name) => {
    if (name === "hooks_compatibility_get") return "both";
    if (name === "hooks_user_list" || name === "hooks_workspace_list") return [];
    if (name === "hooks_project_review") return [{ ...hook("worktree命令"), trusted: true }];
  });
  render(
    <HookSettingsPanel workspaces={projects} sessionId="session-worktree" sessionMode="worktree" />,
  );
  await screen.findByText("没有配置 Hook 的项目。");
  expect(screen.queryByRole("button", { name: /项目甲/ })).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "管理当前会话执行目录 Hook" }));
  const dialog = screen.getByRole("dialog", { name: "当前会话执行目录" });
  expect(await within(dialog).findByText("worktree命令")).toBeInTheDocument();
  fireEvent.click(within(dialog).getByRole("button", { name: "撤销信任" }));
  await waitFor(() =>
    expect(command).toHaveBeenCalledWith("hooks_project_revoke", {
      sessionId: "session-worktree",
      digest: "worktree命令",
    }),
  );
});

it("同名项目显示目录，以便选中正确项目", async () => {
  const sameNames: WorkspaceInfo[] = projects.slice(0, 2).map((p) => ({ ...p, name: "同名" }));
  command.mockImplementation(async (name) => {
    if (name === "hooks_compatibility_get") return "both";
    if (name === "hooks_user_list") return [];
    if (name === "hooks_workspace_list") return [hook("check")];
  });
  render(<HookSettingsPanel workspaces={sameNames} />);
  await screen.findByRole("button", { name: /同名.*C:\/a/ });
  expect(screen.getByRole("button", { name: /同名.*C:\/b/ })).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "添加项目 Hook" }));
  const chooser = screen.getByRole("dialog", { name: "选择项目" });
  expect(within(chooser).getByRole("button", { name: /同名.*C:\/a/ })).toBeInTheDocument();
  expect(within(chooser).getByRole("button", { name: /同名.*C:\/b/ })).toBeInTheDocument();
});

it("项目数量加载期间不会短暂显示实际上没有 Hook 的项目", async () => {
  let finish!: (value: unknown[]) => void;
  const delayed = new Promise<unknown[]>((resolve) => {
    finish = resolve;
  });
  command.mockImplementation(async (name) => {
    if (name === "hooks_compatibility_get") return "both";
    if (name === "hooks_user_list") return [];
    if (name === "hooks_workspace_list") return delayed;
  });
  render(<HookSettingsPanel workspaces={[projects[3]]} />);
  expect(await screen.findByText("正在加载项目 Hook…")).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: /空项目/ })).not.toBeInTheDocument();
  finish([]);
  expect(await screen.findByText("没有配置 Hook 的项目。")).toBeInTheDocument();
});
