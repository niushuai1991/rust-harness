import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { SidePanelHome, resolveOpenQuery } from "./SidePanelHome";
import { useSidePanel } from "./sidePanelStore";

beforeEach(() => {
  act(() => {
    useSidePanel.getState().reset();
  });
});
afterEach(cleanup);

describe("resolveOpenQuery", () => {
  it("带协议的网址原样返回", () => {
    expect(resolveOpenQuery("https://example.com/a?b=1")).toBe("https://example.com/a?b=1");
    expect(resolveOpenQuery("http://localhost:8080/app")).toBe("http://localhost:8080/app");
  });
  it("无协议的域名补 https:// 前缀", () => {
    expect(resolveOpenQuery("example.com")).toBe("https://example.com");
    expect(resolveOpenQuery("example.com/path#top")).toBe("https://example.com/path#top");
  });
  it("普通文字拼接必应搜索地址", () => {
    expect(resolveOpenQuery("rust 宏 教程")).toBe(
      `https://www.bing.com/search?q=${encodeURIComponent("rust 宏 教程")}`,
    );
  });
  it("空输入返回 null", () => {
    expect(resolveOpenQuery("   ")).toBeNull();
  });
});

describe("面板主页视图", () => {
  it("输入网址提交后打开网页视图", () => {
    render(<SidePanelHome workspaceId="w" />);
    const input = screen.getByLabelText("搜索网页或输入 URL");
    fireEvent.change(input, { target: { value: "https://example.com" } });
    fireEvent.submit(input.closest("form")!);
    expect(useSidePanel.getState()).toMatchObject({
      open: true,
      view: "web",
      webUrl: "https://example.com",
    });
  });
  it("输入普通文字提交后走必应搜索", () => {
    render(<SidePanelHome workspaceId="w" />);
    const input = screen.getByLabelText("搜索网页或输入 URL");
    fireEvent.change(input, { target: { value: "rust 宏" } });
    fireEvent.submit(input.closest("form")!);
    expect(useSidePanel.getState()).toMatchObject({
      open: true,
      view: "web",
      webUrl: `https://www.bing.com/search?q=${encodeURIComponent("rust 宏")}`,
    });
  });
  it("查看更改按钮打开更改视图", () => {
    render(<SidePanelHome workspaceId="w" />);
    fireEvent.click(screen.getByRole("button", { name: "查看更改" }));
    expect(useSidePanel.getState()).toMatchObject({ open: true, view: "changes" });
  });
  it("无项目会话禁用查看更改按钮且点击无效", () => {
    render(<SidePanelHome workspaceId="" />);
    const button = screen.getByRole("button", { name: "查看更改" });
    expect(button).toBeDisabled();
    fireEvent.click(button);
    expect(useSidePanel.getState().open).toBe(false);
  });
  it("计划按钮打开计划视图", () => {
    render(<SidePanelHome workspaceId="w" />);
    fireEvent.click(screen.getByRole("button", { name: "计划" }));
    expect(useSidePanel.getState()).toMatchObject({ open: true, view: "plans", planTabId: null });
  });
  it("主页不提供预览按钮", () => {
    render(<SidePanelHome workspaceId="w" />);
    expect(screen.queryByText("预览")).toBeNull();
  });
});
