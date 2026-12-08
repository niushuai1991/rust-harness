import { cleanup, render } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { ApprovalPrompt } from "./ApprovalPrompt";
import type { ApprovalRequest } from "./types";

afterEach(cleanup);

const approval = (tool: string, args: unknown): ApprovalRequest => ({
  id: "approval-1",
  sessionId: "session-1",
  tool,
  arguments: args,
  reason: "需要你的批准",
});

describe("ApprovalPrompt", () => {
  it("plan_exit 的计划正文按 markdown 渲染", () => {
    const { container } = render(
      <ApprovalPrompt
        approval={approval("plan_exit", {
          content: "# 修复登录页\n\n- 先写失败测试\n- 再补实现\n\n```rust\nassert!(true);\n```",
        })}
        sessionTitle="示例会话"
        onResolve={() => {}}
      />,
    );
    expect(container.querySelector(".plan-approval-content h1")?.textContent).toBe("修复登录页");
    expect(container.querySelectorAll(".plan-approval-content ul li").length).toBe(2);
    expect(container.querySelector(".plan-approval-content .markdown-code-block")).toBeTruthy();
    // 不再以原始 JSON 形式展示计划参数。
    expect(container.querySelector(".plan-approval-content pre.code-block")).toBeNull();
  });

  it("plan_exit 计划正文缺省或类型异常时回退参数展示", () => {
    const { container } = render(
      <ApprovalPrompt
        approval={approval("plan_exit", {})}
        sessionTitle="示例会话"
        onResolve={() => {}}
      />,
    );
    expect(container.querySelector("pre.code-block")).toBeTruthy();
  });

  it("其他工具保持参数原样展示", () => {
    const { container } = render(
      <ApprovalPrompt
        approval={approval("shell", { command: "cargo test" })}
        sessionTitle="示例会话"
        onResolve={() => {}}
      />,
    );
    const pre = container.querySelector("pre.code-block");
    expect(pre).toBeTruthy();
    expect(pre?.textContent).toContain("cargo test");
    expect(container.querySelector(".plan-approval-content")).toBeNull();
  });
});
