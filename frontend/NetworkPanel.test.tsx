import { afterEach, expect, it, vi } from "vitest";

import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";

import { NetworkPanel } from "./NetworkPanel";

const mocks = vi.hoisted(() => ({ command: vi.fn() }));

vi.mock("./api", () => ({
  desktop: () => true,
  command: mocks.command,
  errorText: (e: unknown) => (e instanceof Error ? e.message : String(e)),
}));

afterEach(() => {
  cleanup();
  mocks.command.mockReset();
});

function mockGet(settings: unknown) {
  mocks.command.mockImplementation((name: string) => {
    if (name === "proxy_settings_get") return Promise.resolve(settings);
    return Promise.resolve(undefined);
  });
}

it("加载后显示当前模式，默认跟随系统", async () => {
  mockGet({ mode: "system", url: "" });
  render(<NetworkPanel />);
  await waitFor(() =>
    expect(screen.getByRole("radio", { name: "跟随系统" })).toHaveAttribute("aria-checked", "true"),
  );
  expect(screen.getByRole("radio", { name: "不使用代理" })).toHaveAttribute(
    "aria-checked",
    "false",
  );
  expect(mocks.command).toHaveBeenCalledWith("proxy_settings_get");
});

it("选择不使用代理时保存 direct 设置", async () => {
  mockGet({ mode: "system", url: "" });
  render(<NetworkPanel />);
  await screen.findByRole("radio", { name: "跟随系统" });
  fireEvent.click(screen.getByRole("radio", { name: "不使用代理" }));
  await waitFor(() =>
    expect(mocks.command).toHaveBeenCalledWith("proxy_settings_set", {
      settings: { mode: "direct", url: "" },
    }),
  );
  expect(screen.getByRole("status")).toHaveTextContent("代理设置已保存，下一回合起生效。");
});

it("切换自定义且已有地址时按原地址保存", async () => {
  mockGet({ mode: "direct", url: "http://127.0.0.1:7890" });
  render(<NetworkPanel />);
  await screen.findByRole("radio", { name: "不使用代理" });
  fireEvent.click(screen.getByRole("radio", { name: "自定义" }));
  await waitFor(() =>
    expect(mocks.command).toHaveBeenCalledWith("proxy_settings_set", {
      settings: { mode: "custom", url: "http://127.0.0.1:7890" },
    }),
  );
});

it("切换自定义且地址为空时提示填写而不保存", async () => {
  mockGet({ mode: "direct", url: "" });
  render(<NetworkPanel />);
  await screen.findByRole("radio", { name: "不使用代理" });
  fireEvent.click(screen.getByRole("radio", { name: "自定义" }));
  expect(screen.getByRole("status").textContent).toContain("请填写代理地址");
  expect(mocks.command).not.toHaveBeenCalledWith("proxy_settings_set", expect.anything());
  fireEvent.change(screen.getByLabelText("自定义代理地址"), {
    target: { value: "socks5://127.0.0.1:1080" },
  });
  fireEvent.keyDown(screen.getByLabelText("自定义代理地址"), { key: "Enter" });
  await waitFor(() =>
    expect(mocks.command).toHaveBeenCalledWith("proxy_settings_set", {
      settings: { mode: "custom", url: "socks5://127.0.0.1:1080" },
    }),
  );
});

it("保存失败时显示错误并回滚选择", async () => {
  mocks.command.mockImplementation((name: string) => {
    if (name === "proxy_settings_get") return Promise.resolve({ mode: "system", url: "" });
    return Promise.reject(new Error("代理地址无效，请填写 http(s):// 或 socks5:// 地址"));
  });
  render(<NetworkPanel />);
  await screen.findByRole("radio", { name: "跟随系统" });
  fireEvent.click(screen.getByRole("radio", { name: "自定义" }));
  fireEvent.change(screen.getByLabelText("自定义代理地址"), {
    target: { value: "bogus://x" },
  });
  fireEvent.keyDown(screen.getByLabelText("自定义代理地址"), { key: "Enter" });
  await waitFor(() => expect(screen.getByRole("alert").textContent).toContain("代理地址无效"));
  expect(screen.getByRole("radio", { name: "跟随系统" })).toHaveAttribute("aria-checked", "true");
});
