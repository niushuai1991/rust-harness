import { afterEach, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { SettingsPage } from "./SettingsPage";

const mocks = vi.hoisted(() => ({ command: vi.fn() }));
vi.mock("./api", () => ({ command: mocks.command, errorText: (e: unknown) => String(e) }));
afterEach(() => {
  cleanup();
  mocks.command.mockReset();
});

it("设置中可启用 LSP 并保存配置", async () => {
  mocks.command.mockImplementation((name: string) => {
    if (name === "lsp_settings_get")
      return Promise.resolve({
        enabled: false,
        servers: [
          {
            id: "rust-analyzer",
            command: "rust-analyzer",
            args: [],
            extensions: ["rs"],
            initializationOptions: null,
          },
        ],
      });
    if (name === "lsp_status") return Promise.resolve([]);
    return Promise.resolve(undefined);
  });
  render(
    <SettingsPage
      onClose={() => {}}
      onOpenPanel={() => {}}
      archivedSessions={[]}
      projectName={(x) => x}
      onRestore={() => {}}
      models={[]}
      onModelsSaved={async () => {}}
      workspaceId=""
      sessionId=""
      workspaces={[]}
    />,
  );
  fireEvent.click(screen.getByRole("button", { name: "LSP 配置" }));
  const toggle = await screen.findByRole("switch", { name: "启用 LSP" });
  expect(toggle).not.toBeChecked();
  fireEvent.click(toggle);
  await waitFor(() =>
    expect(mocks.command).toHaveBeenCalledWith(
      "lsp_settings_set",
      expect.objectContaining({ enabled: true }),
    ),
  );
  expect(screen.getByDisplayValue("rust-analyzer")).toBeInTheDocument();
});

it("显示当前执行目录的服务器错误并允许重启", async () => {
  mocks.command.mockImplementation((name: string) => {
    if (name === "lsp_settings_get")
      return Promise.resolve({
        enabled: true,
        servers: [
          {
            id: "rust-analyzer",
            command: "rust-analyzer",
            args: [],
            extensions: ["rs"],
            initializationOptions: null,
          },
        ],
      });
    if (name === "lsp_status")
      return Promise.resolve([
        {
          workspaceId: "ws",
          scopeId: "scope1",
          executionRoot: "D:/project",
          serverId: "rust-analyzer",
          running: false,
          documents: 0,
          diagnostics: 0,
          error: "PROCESS_NOT_FOUND",
        },
      ]);
    return Promise.resolve(undefined);
  });
  render(
    <SettingsPage
      onClose={() => {}}
      onOpenPanel={() => {}}
      archivedSessions={[]}
      projectName={(x) => x}
      onRestore={() => {}}
      models={[]}
      onModelsSaved={async () => {}}
      workspaceId="ws"
      sessionId=""
      workspaces={[]}
    />,
  );
  fireEvent.click(screen.getByRole("button", { name: "LSP 配置" }));
  expect(await screen.findByText(/PROCESS_NOT_FOUND/)).toBeInTheDocument();
  expect(screen.getByText(/D:\/project/)).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "重启 rust-analyzer" }));
  await waitFor(() =>
    expect(mocks.command).toHaveBeenCalledWith("lsp_restart_at", {
      workspaceId: "ws",
      scopeId: "scope1",
      serverId: "rust-analyzer",
    }),
  );
});

it("可以用表单添加语言服务器", async () => {
  mocks.command.mockImplementation((name: string) => {
    if (name === "lsp_settings_get") return Promise.resolve({ enabled: true, servers: [] });
    if (name === "lsp_status") return Promise.resolve([]);
    return Promise.resolve(undefined);
  });
  render(
    <SettingsPage
      onClose={() => {}}
      onOpenPanel={() => {}}
      archivedSessions={[]}
      projectName={(x) => x}
      onRestore={() => {}}
      models={[]}
      onModelsSaved={async () => {}}
      workspaceId=""
      sessionId=""
      workspaces={[]}
    />,
  );
  fireEvent.click(screen.getByRole("button", { name: "LSP 配置" }));
  fireEvent.click(await screen.findByRole("button", { name: "添加服务器" }));
  fireEvent.change(screen.getByLabelText("服务器标识"), { target: { value: "typescript" } });
  fireEvent.change(screen.getByLabelText("启动命令"), { target: { value: "node" } });
  fireEvent.change(screen.getByLabelText("文件扩展名"), { target: { value: "ts,tsx" } });
  fireEvent.click(screen.getByRole("button", { name: "保存服务器" }));
  await waitFor(() =>
    expect(mocks.command).toHaveBeenCalledWith(
      "lsp_settings_set",
      expect.objectContaining({
        enabled: true,
        servers: [
          expect.objectContaining({ id: "typescript", command: "node", extensions: ["ts", "tsx"] }),
        ],
      }),
    ),
  );
});

it("JSON 省略可选字段后仍能打开表单编辑", async () => {
  mocks.command.mockImplementation((name: string) => {
    if (name === "lsp_settings_get") return Promise.resolve({ enabled: true, servers: [] });
    if (name === "lsp_status") return Promise.resolve([]);
    return Promise.resolve(undefined);
  });
  render(
    <SettingsPage
      onClose={() => {}}
      onOpenPanel={() => {}}
      archivedSessions={[]}
      projectName={(x) => x}
      onRestore={() => {}}
      models={[]}
      onModelsSaved={async () => {}}
      workspaceId=""
      sessionId=""
      workspaces={[]}
    />,
  );
  fireEvent.click(screen.getByRole("button", { name: "LSP 配置" }));
  const jsonInput = await screen.findByLabelText("服务器配置");
  fireEvent.change(jsonInput, { target: { value: '[{"id":"test","command":"test"}]' } });
  fireEvent.click(screen.getByRole("button", { name: "保存服务器配置" }));
  fireEvent.click(await screen.findByRole("button", { name: "编辑 test" }));
  expect(screen.getByLabelText("文件扩展名")).toHaveValue("");
  expect(screen.getByLabelText("启动参数")).toHaveValue("[]");
});

it("打开设置时自动刷新正在启动的服务器状态", async () => {
  let calls = 0;
  mocks.command.mockImplementation((name: string) => {
    if (name === "lsp_settings_get")
      return Promise.resolve({
        enabled: true,
        servers: [
          {
            id: "rust-analyzer",
            command: "rust-analyzer",
            args: [],
            extensions: ["rs"],
            initializationOptions: null,
          },
        ],
      });
    if (name === "lsp_status") {
      calls += 1;
      return Promise.resolve([
        {
          workspaceId: "ws",
          scopeId: "scope1",
          executionRoot: "D:/project",
          serverId: "rust-analyzer",
          running: calls > 1,
          state: calls > 1 ? "running" : "starting",
          documents: 0,
          diagnostics: 0,
        },
      ]);
    }
    return Promise.resolve(undefined);
  });
  render(
    <SettingsPage
      onClose={() => {}}
      onOpenPanel={() => {}}
      archivedSessions={[]}
      projectName={(x) => x}
      onRestore={() => {}}
      models={[]}
      onModelsSaved={async () => {}}
      workspaceId="ws"
      sessionId=""
      workspaces={[]}
    />,
  );
  fireEvent.click(screen.getByRole("button", { name: "LSP 配置" }));
  expect(await screen.findByText(/rust-analyzer: 启动中/)).toBeInTheDocument();
  expect(
    await screen.findByText(/rust-analyzer: 运行中/, {}, { timeout: 4000 }),
  ).toBeInTheDocument();
});
