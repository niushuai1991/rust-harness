import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { TodoList, todoStatus } from "./TodoList";

afterEach(cleanup);

describe("TodoList", () => {
  it("渲染约定字段并区分三种状态", () => {
    const { container } = render(
      <TodoList
        items={[
          { content: "梳理结构", status: "completed", activeForm: "梳理结构中" },
          { content: "补充测试", status: "in_progress", activeForm: "补充测试中" },
          { content: "写文档", status: "pending", activeForm: "整理文档中" },
        ]}
      />,
    );
    expect(container.querySelector("li.done")?.textContent).toContain("梳理结构");
    // in_progress 优先展示 activeForm（正在进行的动作）。
    const current = container.querySelector("li.current");
    expect(current?.textContent).toContain("补充测试中");
    expect(container.querySelector("li:not(.done):not(.current)")?.textContent).toContain("写文档");
  });

  it("兼容旧事件字段 text/done 与布尔完成标记", () => {
    const { container } = render(
      <TodoList
        items={[
          { text: "旧完成项", done: true },
          { text: "旧待办项" },
          { content: "布尔完成", completed: true },
        ]}
      />,
    );
    const doneItems = container.querySelectorAll("li.done");
    expect(doneItems.length).toBe(2);
    expect(doneItems[0]?.textContent).toContain("旧完成项");
    expect(doneItems[1]?.textContent).toContain("布尔完成");
    expect(container.querySelector("li:not(.done)")?.textContent).toContain("旧待办项");
  });

  it("空清单显示空态", () => {
    render(<TodoList items={[]} />);
    expect(screen.getByText("清单为空。")).toBeInTheDocument();
  });

  it("todoStatus 判定：三态 status 优先，缺省回落布尔完成标记", () => {
    expect(todoStatus({ status: "in_progress" })).toBe("in_progress");
    expect(todoStatus({ status: "completed" })).toBe("completed");
    expect(todoStatus({ status: "pending" })).toBe("pending");
    expect(todoStatus({ done: true })).toBe("completed");
    expect(todoStatus({ completed: true })).toBe("completed");
    expect(todoStatus({})).toBe("pending");
    // 非法 status 值视为未提供，回落布尔判定。
    expect(todoStatus({ status: "done", done: true })).toBe("completed");
    expect(todoStatus({ status: "done" })).toBe("pending");
  });
});
