import { afterEach, describe, expect, it } from "vitest";
import { cleanup, render, screen } from "@testing-library/react";
import { AboutPanel, formatBuildTime } from "./AboutPanel";

afterEach(cleanup);

describe("关于面板", () => {
  it("展示构建期注入的版本号、构建时间与提交信息", () => {
    // 手机浏览器等非 Tauri 环境拿不到运行时版本，版本号必须来自构建期注入。
    render(<AboutPanel />);
    expect(screen.getByText(__APP_VERSION__)).toBeInTheDocument();
    expect(screen.getByText("桌面端版本号")).toBeInTheDocument();
    expect(screen.getByText("当前版本")).toBeInTheDocument();
    // 测试环境属于开发构建，构建时间显示为「开发构建」而非真实时间。
    expect(screen.getByText("开发构建")).toBeInTheDocument();
    expect(screen.getByText("构建时间（本地时区）")).toBeInTheDocument();
    expect(screen.getByText("构建对应的提交 ID")).toBeInTheDocument();
  });
  it("构建时间按本地时区格式化", () => {
    expect(formatBuildTime("2026-11-16T03:57:00Z")).toMatch(/^2026-11-1[56] \d{2}:57$/);
    expect(formatBuildTime("不是时间")).toBe("不是时间");
    expect(formatBuildTime("")).toBe("未知");
  });
});
