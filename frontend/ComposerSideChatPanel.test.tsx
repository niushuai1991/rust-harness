import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { ComposerSideChatPanel } from "./ComposerSideChatPanel";
import type { SessionInfo } from "./types";

afterEach(cleanup);
const base = { workspaceId: "w", createdAt: "2026-11-10T08:00:00Z", parentId: "p" };
const side = (id: string, overrides: Partial<SessionInfo> = {}): SessionInfo => ({
  id,
  title: `侧聊 ${id}`,
  updatedAt: "2026-11-10T09:00:00Z",
  ...base,
  ...overrides,
});

describe("侧聊列表面板", () => {
  it("运行中的排前面，行带侧聊标记与运行中圆点", () => {
    const sessions = [
      side("old", { updatedAt: "2026-11-10T08:00:00Z" }),
      side("run", { updatedAt: "2026-11-10T10:00:00Z" }),
      side("new", { updatedAt: "2026-11-10T09:00:00Z" }),
    ];
    render(
      <ComposerSideChatPanel
        sessions={sessions}
        activeIds={new Set(["run"])}
        onOpen={() => {}}
        onStart={() => {}}
        onClose={() => {}}
      />,
    );
    const rows = screen.getAllByRole("button", { name: /侧聊 / });
    expect(rows.map((row) => row.textContent)).toEqual([
      "侧聊 run侧聊",
      "侧聊 new侧聊",
      "侧聊 old侧聊",
    ]);
    expect(screen.getByLabelText("侧聊运行中")).toBeInTheDocument();
  });
  it("点击行打开对应侧聊并收起面板", () => {
    const onOpen = vi.fn(),
      onClose = vi.fn();
    const sessions = [side("side-1"), side("side-2")];
    render(
      <ComposerSideChatPanel
        sessions={sessions}
        activeIds={new Set()}
        onOpen={onOpen}
        onStart={() => {}}
        onClose={onClose}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: /^侧聊 side-1/ }));
    expect(onOpen).toHaveBeenCalledWith(sessions[0]);
    expect(onClose).toHaveBeenCalledTimes(1);
  });
  it("「新建侧聊」触发派生入口并收起面板", () => {
    const onStart = vi.fn(),
      onClose = vi.fn();
    render(
      <ComposerSideChatPanel
        sessions={[side("side-1")]}
        activeIds={new Set()}
        onOpen={() => {}}
        onStart={onStart}
        onClose={onClose}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: "新建侧聊" }));
    expect(onStart).toHaveBeenCalledTimes(1);
    expect(onClose).toHaveBeenCalledTimes(1);
  });
  it("无侧聊时显示空态并保留新建入口", () => {
    render(
      <ComposerSideChatPanel
        sessions={[]}
        activeIds={new Set()}
        onOpen={() => {}}
        onStart={() => {}}
        onClose={() => {}}
      />,
    );
    expect(screen.getByText(/暂无侧聊会话/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "新建侧聊" })).toBeInTheDocument();
  });
  it("Escape 与点击外部收起面板，面板内点击不收起", () => {
    const onClose = vi.fn();
    const { container } = render(
      <div>
        <span data-testid="outside" />{" "}
        <ComposerSideChatPanel
          sessions={[side("c")]}
          activeIds={new Set()}
          onOpen={() => {}}
          onStart={() => {}}
          onClose={onClose}
        />
      </div>,
    );
    fireEvent.keyDown(document, { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(1);
    fireEvent.mouseDown(screen.getByRole("region", { name: "侧聊列表" }));
    expect(onClose).toHaveBeenCalledTimes(1);
    fireEvent.mouseDown(container.querySelector('[data-testid="outside"]')!);
    expect(onClose).toHaveBeenCalledTimes(2);
  });
});
