import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { FilePluginsPanel } from "./FilePluginsPanel";
import type { FilePluginInfo, FilePluginMarketEntry, FilePluginMarketplaceInfo } from "./types";
const mocks = vi.hoisted(() => ({ command: vi.fn() }));
vi.mock("./api", () => ({
  desktop: () => true,
  command: mocks.command,
  errorText: (e: unknown) => (e instanceof Error ? e.message : String(e)),
}));

let plugins: FilePluginInfo[] = [];
let markets: FilePluginMarketplaceInfo[] = [];
const entries: FilePluginMarketEntry[] = [
  {
    name: "local-one",
    description: "相对路径插件",
    sourceLabel: "market:./plugins/local-one",
    strict: false,
    installed: false,
    installedVersion: null,
  },
  {
    name: "installed-one",
    description: null,
    sourceLabel: "git:https://example.com/x.git@abc123",
    strict: false,
    installed: true,
    installedVersion: "1.0.0",
  },
];
beforeEach(() => {
  plugins = [
    {
      id: "demo@m1",
      version: "1.0.0",
      enabled: true,
      installPath: "cache/m1/demo/1.0.0",
      description: "演示插件",
    },
    {
      id: "bare@m1",
      version: "0",
      enabled: null,
      installPath: "cache/m1/bare/0",
      description: null,
    },
  ];
  markets = [
    {
      name: "demo-market",
      sourceLabel: "local:D:/repos/m",
      location: "D:/repos/m",
      lastUpdated: "t",
    },
  ];
  mocks.command.mockReset();
  mocks.command.mockImplementation(async (name: string, args: any) => {
    if (name === "file_plugin_list") return structuredClone(plugins);
    if (name === "file_plugin_market_list") return structuredClone(markets);
    if (name === "file_plugin_market_entries") return structuredClone(entries);
    if (name === "file_plugin_set_enabled") {
      plugins = plugins.map((p) => (p.id === args.spec ? { ...p, enabled: args.enabled } : p));
      return null;
    }
    if (name === "file_plugin_uninstall") {
      plugins = plugins.filter((p) => p.id !== args.spec);
      return null;
    }
    if (name === "file_plugin_install") {
      entries.forEach((entry) => {
        if (`${entry.name}@demo-market` === args.spec) {
          entry.installed = true;
          entry.installedVersion = "1.0.0";
        }
      });
      plugins = [
        ...plugins,
        {
          id: args.spec,
          version: "1.0.0",
          enabled: true,
          installPath: "cache/x",
          description: null,
        },
      ];
      return null;
    }
    return null;
  });
});
afterEach(cleanup);

it("渲染已安装列表：版本、描述与启用三态标记", async () => {
  render(<FilePluginsPanel />);
  expect(await screen.findByText("demo@m1")).toBeInTheDocument();
  expect(screen.getByText("v1.0.0 · 演示插件")).toBeInTheDocument();
  const demoRow = screen.getByText("demo@m1").closest("article")!;
  expect(demoRow.textContent).toContain("已启用");
  const bareRow = screen.getByText("bare@m1").closest("article")!;
  expect(bareRow.textContent).toContain("未启用");
});

it("启停开关调用 file_plugin_set_enabled 并刷新", async () => {
  render(<FilePluginsPanel />);
  await screen.findByText("demo@m1");
  const demoRow = screen.getByText("demo@m1").closest("article")!;
  fireEvent.click(demoRow.querySelector("input[type=checkbox]")!);
  await waitFor(() =>
    expect(mocks.command).toHaveBeenCalledWith("file_plugin_set_enabled", {
      spec: "demo@m1",
      enabled: false,
    }),
  );
  expect(screen.getByText("已禁用 demo@m1。")).toBeInTheDocument();
});

it("卸载调用 file_plugin_uninstall", async () => {
  render(<FilePluginsPanel />);
  await screen.findByText("demo@m1");
  fireEvent.click(screen.getAllByRole("button", { name: "卸载" })[0]);
  await waitFor(() =>
    expect(mocks.command).toHaveBeenCalledWith("file_plugin_uninstall", { spec: "demo@m1" }),
  );
  expect(screen.getByText("已卸载 demo@m1。")).toBeInTheDocument();
});

it("添加市场后刷新市场列表", async () => {
  render(<FilePluginsPanel />);
  await screen.findByText("demo-market");
  fireEvent.change(screen.getByPlaceholderText("本地目录、git 地址或 owner/repo"), {
    target: { value: "org/new-market" },
  });
  fireEvent.click(screen.getByRole("button", { name: "添加市场" }));
  await waitFor(() =>
    expect(mocks.command).toHaveBeenCalledWith("file_plugin_market_add", {
      source: "org/new-market",
    }),
  );
});

it("市场浏览展示条目并支持安装未安装项", async () => {
  render(<FilePluginsPanel />);
  await screen.findByText("demo-market");
  fireEvent.click(screen.getByRole("button", { name: "浏览" }));
  expect(await screen.findByText("local-one")).toBeInTheDocument();
  expect(screen.getByText(/已安装 v1\.0\.0/)).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "安装" }));
  await waitFor(() =>
    expect(mocks.command).toHaveBeenCalledWith("file_plugin_install", {
      spec: "local-one@demo-market",
    }),
  );
  expect(screen.getByText("已安装 local-one@demo-market 并启用。")).toBeInTheDocument();
});
