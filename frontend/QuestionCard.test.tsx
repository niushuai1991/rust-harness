import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { QuestionCard } from "./QuestionCard";
import type { AskRequest } from "./types";

afterEach(cleanup);

const request = (overrides: Partial<AskRequest>): AskRequest => ({
  id: "q1",
  sessionId: "s1",
  question: "先改哪个文件？",
  options: [],
  ...overrides,
});

describe("QuestionCard", () => {
  it("携带 detail 时正文按 Markdown 渲染，引导句保持纯文本标题", () => {
    const { container } = render(
      <QuestionCard
        question={request({
          question: "是否批准以下计划并退出只读模式？",
          detail: "# 修复登录页\n\n- 先写失败测试\n- 再补实现",
          options: [{ label: "批准" }, { label: "拒绝" }],
        })}
        sessionTitle="示例会话"
        onSubmit={() => {}}
      />,
    );
    const detail = container.querySelector(".ask-detail");
    expect(detail?.querySelector("h1")?.textContent).toBe("修复登录页");
    expect(detail?.querySelectorAll("ul li").length).toBe(2);
    expect(screen.getByText("是否批准以下计划并退出只读模式？")).toBeTruthy();
  });

  it("无 detail 时行为不变：问题纯文本显示，选项提交不受影响", () => {
    const onSubmit = vi.fn();
    const { container } = render(
      <QuestionCard
        question={request({ options: [{ label: "批准" }] })}
        sessionTitle="示例会话"
        onSubmit={onSubmit}
      />,
    );
    expect(container.querySelector(".ask-detail")).toBeNull();
    fireEvent.click(screen.getByLabelText("选项 批准"));
    fireEvent.click(screen.getByRole("button", { name: "提交答复" }));
    expect(onSubmit).toHaveBeenCalledWith({ text: "批准", source: "selected" });
  });
});
