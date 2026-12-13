// 手机连接面板：命令白名单的保存校验与远程活动列表渲染。
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { RemotePanel } from "./RemotePanel";
import type { AuditRecord, RemoteStatus } from "./types";

const mocks = vi.hoisted(() => ({
  command: vi.fn(),
  listeners: new Map<string, Set<(event: { payload: any }) => void>>(),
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
  desktop: () => true,
  command: mocks.command,
  errorText: (e: unknown) => (e instanceof Error ? e.message : String(e)),
}));

beforeEach(() => {
  mocks.listeners.clear();
  mocks.command.mockReset();
  mocks.command.mockImplementation(async (name: string) => {
    if (name === "remote_status") return { state: "disabled" } satisfies RemoteStatus;
    if (name === "remote_whitelist_get") return [];
    if (name === "remote_audit_list") return [] as AuditRecord[];
    if (name === "remote_pair_link_get") return "";
    return null;
  });
});

afterEach(() => {
  cleanup();
});

async function toggleWhitelist() {
  fireEvent.click(await screen.findByRole("switch", { name: "限制手机可执行的命令" }));
}

describe("手机连接面板：命令白名单", () => {
  it("开启限制时空列表不允许保存", async () => {
    render(<RemotePanel />);
    await toggleWhitelist();
    fireEvent.click(screen.getByRole("button", { name: "保存白名单" }));
    await screen.findByText("限制开启时至少填写一条命令名");
    expect(mocks.command.mock.calls.some(([name]) => name === "remote_whitelist_set")).toBe(false);
  });

  it("保存时把每行命令名去空格后发往 remote_whitelist_set", async () => {
    render(<RemotePanel />);
    await toggleWhitelist();
    fireEvent.change(screen.getByLabelText("白名单命令列表"), {
      target: { value: "session_list\n  approval_resolve \n\n,session_send," },
    });
    fireEvent.click(screen.getByRole("button", { name: "保存白名单" }));
    await waitFor(() =>
      expect(mocks.command).toHaveBeenCalledWith("remote_whitelist_set", {
        whitelist: ["session_list", "approval_resolve", "session_send"],
      }),
    );
    await screen.findByText("白名单已保存并生效。");
  });

  it("关闭开关立即下发空清单解除限制", async () => {
    // 初始已有白名单（开关为开），点击开关关闭后应立即保存空清单。
    mocks.command.mockImplementation(async (name: string) => {
      if (name === "remote_status") return { state: "paired", phoneOnline: false } as RemoteStatus;
      if (name === "remote_whitelist_get") return ["session_list"];
      if (name === "remote_audit_list") return [];
      return null;
    });
    render(<RemotePanel />);
    const toggle = await screen.findByRole("switch", { name: "限制手机可执行的命令" });
    expect(toggle).toHaveAttribute("aria-checked", "true");
    fireEvent.click(toggle);
    await waitFor(() =>
      expect(mocks.command).toHaveBeenCalledWith("remote_whitelist_set", { whitelist: [] }),
    );
    await screen.findByText("白名单已关闭，手机可执行全部命令。");
  });

  it("已有白名单时回填开关与命令列表", async () => {
    mocks.command.mockImplementation(async (name: string) => {
      if (name === "remote_status") return { state: "paired", phoneOnline: false } as RemoteStatus;
      if (name === "remote_whitelist_get") return ["session_list", "session_send"];
      if (name === "remote_audit_list") return [];
      return null;
    });
    render(<RemotePanel />);
    const toggle = await screen.findByRole("switch", { name: "限制手机可执行的命令" });
    expect(toggle).toHaveAttribute("aria-checked", "true");
    await waitFor(() =>
      expect((screen.getByLabelText("白名单命令列表") as HTMLTextAreaElement).value).toBe(
        "session_list\nsession_send",
      ),
    );
  });
});

describe("手机连接面板：最近远程活动", () => {
  it("渲染审计条目的类型标签与命令结果", async () => {
    const rows: AuditRecord[] = [
      {
        time: Date.UTC(2026, 11, 16, 2, 30, 0),
        kind: "cmd",
        name: "workspace_open",
        ok: false,
        code: "CMD_FORBIDDEN",
        detail: "",
      },
      { time: Date.UTC(2026, 11, 16, 2, 0, 0), kind: "pair", detail: "配对成功" },
    ];
    mocks.command.mockImplementation(async (name: string) => {
      if (name === "remote_status") return { state: "disabled" } satisfies RemoteStatus;
      if (name === "remote_whitelist_get") return [];
      if (name === "remote_audit_list") return rows;
      return null;
    });
    render(<RemotePanel />);
    await screen.findByText("workspace_open · 失败（CMD_FORBIDDEN）");
    expect(screen.getByText("配对")).toBeInTheDocument();
    expect(screen.getByText("配对成功")).toBeInTheDocument();
    // 刷新按钮重新拉取审计。
    const before = mocks.command.mock.calls.filter(([name]) => name === "remote_audit_list").length;
    fireEvent.click(screen.getByRole("button", { name: "刷新" }));
    await waitFor(() =>
      expect(mocks.command.mock.calls.filter(([name]) => name === "remote_audit_list").length).toBe(
        before + 1,
      ),
    );
    expect(mocks.command).toHaveBeenCalledWith("remote_audit_list", { limit: 20 });
  });

  it("没有记录时显示空态文案", async () => {
    render(<RemotePanel />);
    await screen.findByText("暂无记录；手机发起的操作会记入本地审计日志。");
  });
});

describe("手机连接面板：配对链接复制", () => {
  it("等待扫码时点击复制按钮把配对链接写入剪贴板并短暂反馈", async () => {
    const writeText = vi.fn(async () => {});
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: { writeText },
    });
    mocks.command.mockImplementation(async (name: string) => {
      if (name === "remote_status")
        return {
          state: "waitingPair",
          server: "http://60.205.247.227:8787",
          pairCode: "40039743",
          qr: "http://60.205.247.227:8787/pair/40039743",
        } satisfies RemoteStatus;
      if (name === "remote_whitelist_get") return [];
      if (name === "remote_audit_list") return [];
      return null;
    });
    render(<RemotePanel />);
    fireEvent.click(await screen.findByRole("button", { name: "复制" }));
    await waitFor(() =>
      expect(writeText).toHaveBeenCalledWith("http://60.205.247.227:8787/pair/40039743"),
    );
    expect(screen.getByRole("button", { name: "已复制" })).toBeInTheDocument();
    await waitFor(() => expect(screen.queryByRole("button", { name: "已复制" })).toBeNull());
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: undefined });
  });
});

describe("手机连接面板：常驻手机连接地址", () => {
  const LINK = "http://60.205.247.227:8787/connect/abc123";

  function mockPaired(link: string) {
    mocks.command.mockImplementation(async (name: string) => {
      if (name === "remote_status") return { state: "paired", phoneOnline: false } as RemoteStatus;
      if (name === "remote_whitelist_get") return [];
      if (name === "remote_audit_list") return [];
      if (name === "remote_pair_link_get") return link;
      return null;
    });
  }

  function mockClipboard() {
    const writeText = vi.fn(async () => {});
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: { writeText },
    });
    return writeText;
  }

  it("已配对时常驻显示手机连接地址并可复制", async () => {
    const writeText = mockClipboard();
    mockPaired(LINK);
    render(<RemotePanel />);
    await screen.findByText(LINK);
    expect(screen.getByText(/手机浏览器打开此地址即可连接本机/)).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "复制" }));
    await waitFor(() => expect(writeText).toHaveBeenCalledWith(LINK));
    expect(screen.getByRole("button", { name: "已复制" })).toBeInTheDocument();
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: undefined });
  });

  it("未配对（地址为空）时不显示常驻地址卡片", async () => {
    mockPaired("");
    render(<RemotePanel />);
    await screen.findByText("手机未连接");
    expect(screen.queryByText(/手机浏览器打开此地址即可连接本机/)).toBeNull();
    expect(screen.queryByRole("button", { name: "复制" })).toBeNull();
  });

  it("等待扫码时不显示常驻地址卡片（二维码卡片已含一次性链接）", async () => {
    mockClipboard();
    mocks.command.mockImplementation(async (name: string) => {
      if (name === "remote_status")
        return {
          state: "waitingPair",
          server: "http://60.205.247.227:8787",
          pairCode: "40039743",
          qr: "http://60.205.247.227:8787/pair/40039743",
        } satisfies RemoteStatus;
      if (name === "remote_whitelist_get") return [];
      if (name === "remote_audit_list") return [];
      if (name === "remote_pair_link_get") return LINK;
      return null;
    });
    render(<RemotePanel />);
    await screen.findByRole("button", { name: "复制" });
    expect(screen.queryByText(/手机浏览器打开此地址即可连接本机/)).toBeNull();
  });
});
