import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { cleanup, render, screen } from "@testing-library/react";
import { SettingsPage } from "./SettingsPage";
const mocks = vi.hoisted(() => ({ command: vi.fn() }));
vi.mock("./api", () => ({
  desktop: () => true,
  command: mocks.command,
  errorText: (e: unknown) => (e instanceof Error ? e.message : String(e)),
}));

afterEach(cleanup);
beforeEach(() => {
  mocks.command.mockReset();
  mocks.command.mockImplementation(async (name: string) => {
    if (name === "plugin_list") return [];
    if (name === "plugin_contributions") return [];
    if (name === "file_plugin_list") return [];
    if (name === "file_plugin_market_list") return [];
    return [];
  });
});

function renderPluginsSection() {
  return render(
    <SettingsPage
      onClose={() => {}}
      onOpenPanel={() => {}}
      archivedSessions={[]}
      projectName={() => ""}
      onRestore={() => {}}
      models={[]}
      onModelsSaved={async () => {}}
      initialSection="plugins"
      workspaceId="w"
      sessionId=""
      workspaces={[]}
    />,
  );
}

it("插件与权限分类直接内嵌 WASM 与文件插件面板，无弹层入口", async () => {
  renderPluginsSection();
  expect(
    await screen.findByText("从本地导入 WASM 插件。插件仅获得声明、授权与工作区策略的交集权限。"),
  ).toBeInTheDocument();
  expect(screen.getByText("还没有安装的文件插件。")).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "打开现有面板" })).not.toBeInTheDocument();
});

it("导航不再有独立的文件插件分类，插件与权限收纳两类插件", () => {
  renderPluginsSection();
  const navigation = screen.getByRole("navigation", { name: "设置导航" });
  expect(navigation.textContent).toContain("插件与权限");
  expect(navigation.textContent).not.toContain("文件插件");
});
