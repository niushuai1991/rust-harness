import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { WorkspaceMemoryModal } from "./WorkspaceMemoryModal";

const mocks = vi.hoisted(() => ({ command: vi.fn() }));
vi.mock("./api", () => ({
  command: mocks.command,
  errorText: (e: unknown) => (e instanceof Error ? e.message : String(e)),
}));

const MEMORY = {
  enabled: true,
  path: "C:\\Users\\demo\\.RustHarness\\workspaces\\w1\\memory\\MEMORY.md",
  content: "# Memory Index\n\n- [用户偏好](user.md) — 回答使用中文\n- 编译前先跑 clippy\n",
};

beforeEach(() => {
  mocks.command.mockReset();
  mocks.command.mockResolvedValue(undefined);
});
afterEach(() => {
  cleanup();
});

it("加载后逐条展示记忆条目", async () => {
  mocks.command.mockImplementation((name: string) => {
    if (name === "workspace_memory_get") return Promise.resolve(MEMORY);
    return Promise.resolve(undefined);
  });
  render(<WorkspaceMemoryModal workspaceId="w1" workspaceName="项目B" onClose={() => {}} />);
  const first = await screen.findByDisplayValue("[用户偏好](user.md) — 回答使用中文");
  expect(first).toBeInTheDocument();
  expect(screen.getByDisplayValue("编译前先跑 clippy")).toBeInTheDocument();
  expect(screen.getByText(/MEMORY\.md/)).toBeInTheDocument();
});

it("编辑条目后保存发送规范化内容", async () => {
  mocks.command.mockImplementation((name: string) => {
    if (name === "workspace_memory_get") return Promise.resolve(MEMORY);
    if (name === "workspace_memory_save") return Promise.resolve(MEMORY);
    return Promise.resolve(undefined);
  });
  render(<WorkspaceMemoryModal workspaceId="w1" workspaceName="项目B" onClose={() => {}} />);
  const input = await screen.findByDisplayValue("编译前先跑 clippy");
  await act(async () => {
    fireEvent.change(input, { target: { value: "编译前先跑 clippy 与 fmt" } });
  });
  await act(async () => {
    fireEvent.click(screen.getByRole("button", { name: "保存" }));
  });
  await waitFor(() => {
    const calls = mocks.command.mock.calls.filter(([name]) => name === "workspace_memory_save");
    expect(calls.length).toBe(1);
    expect(calls[0][1]).toEqual({
      workspaceId: "w1",
      content:
        "# Memory Index\n\n- [用户偏好](user.md) — 回答使用中文\n- 编译前先跑 clippy 与 fmt\n",
    });
  });
});

it("删除条目后保存的内容不含该条目", async () => {
  mocks.command.mockImplementation((name: string) => {
    if (name === "workspace_memory_get") return Promise.resolve(MEMORY);
    if (name === "workspace_memory_save") return Promise.resolve(MEMORY);
    return Promise.resolve(undefined);
  });
  render(<WorkspaceMemoryModal workspaceId="w1" workspaceName="项目B" onClose={() => {}} />);
  await screen.findByDisplayValue("编译前先跑 clippy");
  await act(async () => {
    fireEvent.click(screen.getAllByRole("button", { name: "删除记忆条目" })[1]);
  });
  expect(screen.queryByDisplayValue("编译前先跑 clippy")).not.toBeInTheDocument();
  await act(async () => {
    fireEvent.click(screen.getByRole("button", { name: "保存" }));
  });
  await waitFor(() => {
    const calls = mocks.command.mock.calls.filter(([name]) => name === "workspace_memory_save");
    expect(calls[0][1].content).toBe("# Memory Index\n\n- [用户偏好](user.md) — 回答使用中文\n");
  });
});

it("添加条目后保存的内容包含新条目", async () => {
  mocks.command.mockImplementation((name: string) => {
    if (name === "workspace_memory_get") return Promise.resolve(MEMORY);
    if (name === "workspace_memory_save") return Promise.resolve(MEMORY);
    return Promise.resolve(undefined);
  });
  render(<WorkspaceMemoryModal workspaceId="w1" workspaceName="项目B" onClose={() => {}} />);
  await screen.findByDisplayValue("编译前先跑 clippy");
  await act(async () => {
    fireEvent.click(screen.getByRole("button", { name: "添加记忆" }));
  });
  const added = screen.getByLabelText("记忆条目 3");
  await act(async () => {
    fireEvent.change(added, { target: { value: "发布前更新交付记录" } });
  });
  await act(async () => {
    fireEvent.click(screen.getByRole("button", { name: "保存" }));
  });
  await waitFor(() => {
    const calls = mocks.command.mock.calls.filter(([name]) => name === "workspace_memory_save");
    expect(calls[0][1].content).toContain("- 发布前更新交付记录");
  });
});

it("无记忆时展示空态并可添加首条", async () => {
  mocks.command.mockImplementation((name: string) => {
    if (name === "workspace_memory_get")
      return Promise.resolve({ enabled: true, path: MEMORY.path, content: "" });
    if (name === "workspace_memory_save") return Promise.resolve(MEMORY);
    return Promise.resolve(undefined);
  });
  render(<WorkspaceMemoryModal workspaceId="w1" workspaceName="项目B" onClose={() => {}} />);
  expect(await screen.findByText(/暂无记忆/)).toBeInTheDocument();
  await act(async () => {
    fireEvent.click(screen.getByRole("button", { name: "添加记忆" }));
  });
  const added = screen.getByLabelText("记忆条目 1");
  await act(async () => {
    fireEvent.change(added, { target: { value: "首条记忆" } });
  });
  await act(async () => {
    fireEvent.click(screen.getByRole("button", { name: "保存" }));
  });
  await waitFor(() => {
    const calls = mocks.command.mock.calls.filter(([name]) => name === "workspace_memory_save");
    expect(calls[0][1].content).toBe("# Memory Index\n\n- 首条记忆\n");
  });
});

it("加载失败时提示原因", async () => {
  mocks.command.mockImplementation((name: string) => {
    if (name === "workspace_memory_get") return Promise.reject(new Error("IPC 断开"));
    return Promise.resolve(undefined);
  });
  render(<WorkspaceMemoryModal workspaceId="w1" workspaceName="项目B" onClose={() => {}} />);
  expect(await screen.findByText("IPC 断开")).toBeInTheDocument();
});

it("保存失败时提示原因且保留编辑内容", async () => {
  mocks.command.mockImplementation((name: string) => {
    if (name === "workspace_memory_get") return Promise.resolve(MEMORY);
    if (name === "workspace_memory_save") return Promise.reject(new Error("写入失败"));
    return Promise.resolve(undefined);
  });
  render(<WorkspaceMemoryModal workspaceId="w1" workspaceName="项目B" onClose={() => {}} />);
  await screen.findByDisplayValue("编译前先跑 clippy");
  await act(async () => {
    fireEvent.click(screen.getByRole("button", { name: "保存" }));
  });
  expect(await screen.findByText("写入失败")).toBeInTheDocument();
  expect(screen.getByDisplayValue("编译前先跑 clippy")).toBeInTheDocument();
});
