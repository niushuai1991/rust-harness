import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { NoticeBubble } from "./NoticeBubble";

// 提示气泡行为：3 秒自动消失（含 200ms 退场动画）、序号变化重新计时、
// 悬停暂停倒计时（移出后重新计满）、点 × 立即关闭、空消息不渲染。
beforeEach(() => {
  vi.useFakeTimers();
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

it("空消息不渲染气泡", () => {
  render(<NoticeBubble message="" sequence={1} onClose={() => {}} />);
  expect(screen.queryByRole("status")).not.toBeInTheDocument();
});

it("显示 3 秒后进入退场，退场结束后回调 onClose", () => {
  const onClose = vi.fn();
  render(<NoticeBubble message="已存档会话「会话 A」。" sequence={1} onClose={onClose} />);
  const bubble = screen.getByRole("status");
  expect(bubble).toHaveTextContent("已存档会话「会话 A」。");
  expect(bubble).not.toHaveClass("notice-bubble-out");
  act(() => {
    vi.advanceTimersByTime(3000);
  });
  expect(bubble).toHaveClass("notice-bubble-out");
  expect(onClose).not.toHaveBeenCalled();
  act(() => {
    vi.advanceTimersByTime(200);
  });
  expect(onClose).toHaveBeenCalledTimes(1);
});

it("序号变化重新计时：重复提示重新计满 3 秒", () => {
  const onClose = vi.fn();
  const { rerender } = render(
    <NoticeBubble message="会话已导出。" sequence={1} onClose={onClose} />,
  );
  act(() => {
    vi.advanceTimersByTime(2000);
  });
  rerender(<NoticeBubble message="会话已导出。" sequence={2} onClose={onClose} />);
  act(() => {
    vi.advanceTimersByTime(2000);
  });
  expect(onClose).not.toHaveBeenCalled();
  act(() => {
    vi.advanceTimersByTime(1000);
  });
  act(() => {
    vi.advanceTimersByTime(200);
  });
  expect(onClose).toHaveBeenCalledTimes(1);
});

it("悬停暂停倒计时并标记暂停态，移出后重新计满 3 秒", () => {
  const onClose = vi.fn();
  render(<NoticeBubble message="提示" sequence={1} onClose={onClose} />);
  const bubble = screen.getByRole("status");
  act(() => {
    vi.advanceTimersByTime(1000);
  });
  fireEvent.mouseEnter(bubble);
  expect(bubble).toHaveClass("notice-bubble-paused");
  act(() => {
    vi.advanceTimersByTime(10000);
  });
  expect(onClose).not.toHaveBeenCalled();
  fireEvent.mouseLeave(bubble);
  expect(bubble).not.toHaveClass("notice-bubble-paused");
  act(() => {
    vi.advanceTimersByTime(2999);
  });
  expect(onClose).not.toHaveBeenCalled();
  act(() => {
    vi.advanceTimersByTime(1); // 重新计满到点，进入退场
  });
  expect(onClose).not.toHaveBeenCalled();
  act(() => {
    vi.advanceTimersByTime(200); // 退场动画结束，回调 onClose
  });
  expect(onClose).toHaveBeenCalledTimes(1);
});

it("点击关闭立即进入退场并回调 onClose", () => {
  const onClose = vi.fn();
  render(<NoticeBubble message="提示" sequence={1} onClose={onClose} />);
  const bubble = screen.getByRole("status");
  fireEvent.click(within(bubble).getByRole("button", { name: "关闭提示" }));
  expect(bubble).toHaveClass("notice-bubble-out");
  act(() => {
    vi.advanceTimersByTime(200);
  });
  expect(onClose).toHaveBeenCalledTimes(1);
});
