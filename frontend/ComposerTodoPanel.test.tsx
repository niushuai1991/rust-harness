import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ComposerTodoPanel } from "./ComposerTodoPanel";

afterEach(cleanup);

describe("ComposerTodoPanel", () => {
  it("渲染清单任务并区分完成状态", () => {
    const { container } = render(
      <ComposerTodoPanel
        items={[{ text: "已完成项", done: true }, { text: "待办项" }]}
        onClose={() => {}}
      />,
    );
    const done = container.querySelector(".todo-list li.done");
    expect(done?.textContent).toContain("已完成项");
    const pending = container.querySelector(".todo-list li:not(.done)");
    expect(pending?.textContent).toContain("待办项");
  });

  it("空清单显示空态提示", () => {
    render(<ComposerTodoPanel items={[]} onClose={() => {}} />);
    expect(screen.getByText("清单为空。")).toBeInTheDocument();
  });

  it("点外部与 Escape 收起，点面板内部与触发按钮不收起", () => {
    const onClose = vi.fn();
    // 触发按钮（aria-controls 指向本面板）由 App 的 toggle 负责，组件豁免它。
    render(
      <div>
        <button aria-controls="todo-popover" type="button">
          触发
        </button>
        <span>无关外部</span>
        <ComposerTodoPanel items={[{ text: "任务" }]} onClose={onClose} />
      </div>,
    );
    const panel = screen.getByRole("region", { name: "待办清单" });
    fireEvent.mouseDown(panel);
    fireEvent.mouseDown(screen.getByText("触发"));
    expect(onClose).not.toHaveBeenCalled();
    fireEvent.mouseDown(screen.getByText("无关外部"));
    expect(onClose).toHaveBeenCalledTimes(1);
    fireEvent.keyDown(document, { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(2);
  });
});
