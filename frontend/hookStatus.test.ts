import { beforeEach, describe, expect, it } from "vitest";
import { useChat } from "./store";
import { hookStatusText, type SessionEvent } from "./types";

const session = "s1";
let seq = 0;
function event(kind: string, data: Record<string, unknown>): SessionEvent {
  seq += 1;
  return {
    id: `e${seq}`,
    sessionId: session,
    seq: String(seq).padStart(6, "0"),
    kind,
    data,
    createdAt: "2026-12-01T00:00:00Z",
  };
}
const receive = (kind: string, data: Record<string, unknown>) =>
  useChat.getState().receive({ type: "durable", event: event(kind, data) });

describe("Hook 运行期状态提示", () => {
  beforeEach(() => {
    seq = 0;
    useChat.setState({ hookStatus: {} });
    useChat.getState().replace(session, []);
  });

  it("hook.started 记录提示，hook.completed 按事件与序号配对清除", () => {
    receive("hook.started", {
      event: "UserPromptSubmit",
      index: 0,
      statusMessage: "正在检查提交内容...",
    });
    receive("hook.started", { event: "UserPromptSubmit", index: 1 });
    expect(useChat.getState().hookStatus[session]).toEqual([
      { key: "UserPromptSubmit::0", text: "正在检查提交内容..." },
      { key: "UserPromptSubmit::1", text: "正在执行提交提示钩子" },
    ]);
    receive("hook.completed", { event: "UserPromptSubmit", index: 0, status: "completed" });
    expect(useChat.getState().hookStatus[session]).toEqual([
      { key: "UserPromptSubmit::1", text: "正在执行提交提示钩子" },
    ]);
    receive("hook.completed", { event: "UserPromptSubmit", index: 1, status: "completed" });
    expect(useChat.getState().hookStatus[session]).toBeUndefined();
  });

  it("工具类事件用 callId 区分不同调用的钩子", () => {
    receive("hook.started", {
      event: "PreToolUse",
      callId: "c1",
      index: 0,
      statusMessage: "检查写操作",
    });
    receive("hook.started", {
      event: "PreToolUse",
      callId: "c2",
      index: 0,
      statusMessage: "检查写操作",
    });
    receive("hook.completed", { event: "PreToolUse", callId: "c2", index: 0, status: "completed" });
    expect(useChat.getState().hookStatus[session]).toEqual([
      { key: "PreToolUse:c1:0", text: "检查写操作" },
    ]);
    receive("hook.completed", { event: "PreToolUse", callId: "c1", index: 0, status: "completed" });
    expect(useChat.getState().hookStatus[session]).toBeUndefined();
  });

  it("SessionStart 部分执行失败的 completed 清掉该事件全部提示", () => {
    receive("hook.started", { event: "SessionStart", index: 0, statusMessage: "初始化" });
    receive("hook.started", { event: "SessionStart", index: 1 });
    receive("hook.completed", {
      event: "SessionStart",
      status: "error",
      error: "x",
      partial: true,
    });
    expect(useChat.getState().hookStatus[session]).toBeUndefined();
  });

  it("回合结束时兜底清空，避免残留卡住状态行", () => {
    receive("hook.started", { event: "Stop", index: 0, statusMessage: "收尾检查" });
    expect(useChat.getState().hookStatus[session]).toHaveLength(1);
    receive("turn.end", {});
    expect(useChat.getState().hookStatus[session]).toBeUndefined();
  });

  it("不同会话的状态互不影响", () => {
    receive("hook.started", { event: "Stop", index: 0, statusMessage: "收尾检查" });
    useChat.getState().receive({
      type: "durable",
      event: { ...event("hook.started", { event: "Stop", index: 0 }), sessionId: "s2" },
    });
    expect(useChat.getState().hookStatus.s2).toEqual([
      { key: "Stop::0", text: "正在执行停止钩子" },
    ]);
    receive("turn.end", {});
    expect(useChat.getState().hookStatus[session]).toBeUndefined();
    expect(useChat.getState().hookStatus.s2).toHaveLength(1);
  });

  it("文案：配置了 statusMessage 用原值，空白值回退到默认文案", () => {
    expect(hookStatusText("PreToolUse", "检查写操作是否位于 worktree...")).toBe(
      "检查写操作是否位于 worktree...",
    );
    expect(hookStatusText("PreToolUse", "   ")).toBe("正在执行工具调用前钩子");
    expect(hookStatusText("PostToolUseFailure", undefined)).toBe("正在执行工具调用失败后钩子");
    expect(hookStatusText("SomethingNew", undefined)).toBe("正在执行 SomethingNew 钩子");
  });
});
