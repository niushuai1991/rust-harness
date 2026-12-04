import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { MemoryPanel } from "./MemoryPanel";

const mocks = vi.hoisted(() => ({ command: vi.fn() }));
vi.mock("./api", () => ({
  command: mocks.command,
  errorText: (e: unknown) => (e instanceof Error ? e.message : String(e)),
}));

const MEMORY = {
  enabled: true,
  path: "C:\\Users\\demo\\.RustHarness\\workspaces\\w1\\memory\\MEMORY.md",
  content: "# Memory Index\n\n- [用户偏好](user.md) — 回答使用中文\n",
};

beforeEach(() => {
  mocks.command.mockReset();
  mocks.command.mockResolvedValue(undefined);
});
afterEach(() => {
  cleanup();
});

it("加载后展示开关、路径与记忆内容", async () => {
  mocks.command.mockImplementation((name: string) => {
    if (name === "workspace_memory_get") return Promise.resolve(MEMORY);
    return Promise.resolve(undefined);
  });
  render(<MemoryPanel workspaceId="w1" />);
  expect(await screen.findByRole("switch", { name: "自动记忆" })).toBeChecked();
  expect(screen.getByText(/MEMORY\.md/)).toBeInTheDocument();
  const preview = document.querySelector("pre.memory-preview");
  expect(preview?.textContent).toContain("用户偏好");
});

it("无项目时提示且不发起请求", async () => {
  render(<MemoryPanel workspaceId="" />);
  expect(await screen.findByText(/工作区记忆按项目维护/)).toBeInTheDocument();
  const calls = mocks.command.mock.calls.filter(([name]) => name === "workspace_memory_get");
  expect(calls.length).toBe(0);
});

it("切换开关立即保存", async () => {
  mocks.command.mockImplementation((name: string) => {
    if (name === "workspace_memory_get") return Promise.resolve(MEMORY);
    return Promise.resolve(undefined);
  });
  render(<MemoryPanel workspaceId="w1" />);
  await screen.findByRole("switch", { name: "自动记忆" });
  await act(async () => {
    fireEvent.click(screen.getByRole("switch", { name: "自动记忆" }));
  });
  await waitFor(() => {
    const calls = mocks.command.mock.calls.filter(
      ([name]) => name === "workspace_memory_set_enabled",
    );
    expect(calls.length).toBe(1);
    expect(calls[0][1]).toEqual({ enabled: false });
  });
  expect(screen.getByRole("switch", { name: "自动记忆" })).not.toBeChecked();
});

it("保存失败时回退开关状态并提示", async () => {
  mocks.command.mockImplementation((name: string, body?: unknown) => {
    if (name === "workspace_memory_get") return Promise.resolve(MEMORY);
    if (name === "workspace_memory_set_enabled") return Promise.reject(new Error("IPC 断开"));
    return Promise.resolve(undefined);
  });
  render(<MemoryPanel workspaceId="w1" />);
  await screen.findByRole("switch", { name: "自动记忆" });
  await act(async () => {
    fireEvent.click(screen.getByRole("switch", { name: "自动记忆" }));
  });
  expect(await screen.findByText("IPC 断开")).toBeInTheDocument();
  expect(screen.getByRole("switch", { name: "自动记忆" })).toBeChecked();
});

it("没有记忆内容时给出空态提示", async () => {
  mocks.command.mockImplementation((name: string) => {
    if (name === "workspace_memory_get")
      return Promise.resolve({ enabled: true, path: MEMORY.path, content: "" });
    return Promise.resolve(undefined);
  });
  render(<MemoryPanel workspaceId="w1" />);
  expect(await screen.findByText(/暂无记忆/)).toBeInTheDocument();
});
