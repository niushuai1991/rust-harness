import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useChat } from "./store";
import type { LiveEvent, SessionEvent, TimelineSnapshot } from "./types";

function event(sessionId: string, seq: number): SessionEvent {
  return {
    id: `${sessionId}-${seq}`,
    sessionId,
    seq: String(seq),
    kind: "assistant.message",
    data: { content: `${sessionId}-${seq}` },
    createdAt: "",
  };
}

function snapshot(sessionId: string, to: number): TimelineSnapshot {
  return {
    sessionId,
    events: Array.from({ length: to }, (_, index) => event(sessionId, index + 1)),
    throughSeq: String(to),
  };
}

beforeEach(() =>
  useChat.setState({
    events: {},
    timelines: {},
    timelineLru: [],
    pinnedTimelineIds: [],
    streams: {},
    statuses: {},
  }),
);

describe("timeline snapshot cache", () => {
  it("stores the full snapshot and exposes its turn metadata", () => {
    const state = useChat.getState();
    state.replaceTimeline("a", {
      ...snapshot("a", 205),
      turns: [{ startSeq: "1", endSeq: "205", status: "completed", finalMessageId: null }],
    });

    expect(useChat.getState().events.a.map((item) => item.seq)).toEqual(
      Array.from({ length: 205 }, (_, index) => String(index + 1)),
    );
    expect(useChat.getState().timelines.a?.turns).toHaveLength(1);
    expect(useChat.getState().timelines.a?.throughSeq).toBe("205");
  });

  it("keeps newer realtime events when an older snapshot is reloaded", () => {
    const state = useChat.getState(),
      stale = snapshot("a", 200);
    state.replaceTimeline("a", stale);
    state.receive({ type: "durable", event: event("a", 201) });
    state.receive({ type: "durable", event: event("a", 202) });
    state.replaceTimeline("a", stale);

    expect(useChat.getState().events.a.map((item) => item.seq)).toEqual(
      Array.from({ length: 202 }, (_, index) => String(index + 1)),
    );
    expect(useChat.getState().timelines.a?.throughSeq).toBe("202");
  });

  it("releases the least recently used inactive session after a fifth timeline is opened", () => {
    for (const sessionId of ["a", "b", "c", "d", "e"])
      useChat.getState().replaceTimeline(sessionId, snapshot(sessionId, 1));

    expect(useChat.getState().events.a).toBeUndefined();
    expect(useChat.getState().timelines.a).toBeUndefined();
    expect(useChat.getState().events.e.map((item) => item.id)).toEqual(["e-1"]);
  });

  it("pinned sessions survive LRU eviction while the oldest unpinned is released", () => {
    const state = useChat.getState();
    state.pinTimeline("a");
    for (const sessionId of ["a", "b", "c", "d", "e", "f"])
      state.replaceTimeline(sessionId, snapshot(sessionId, 1));

    expect(useChat.getState().events.a.map((item) => item.id)).toEqual(["a-1"]);
    expect(useChat.getState().timelines.a).toBeDefined();
    expect(useChat.getState().timelines.b).toBeUndefined();
    expect(useChat.getState().timelines.f).toBeDefined();
    useChat.getState().unpinTimeline("a");
  });

  it("does not recreate an event cache for an LRU-evicted session", () => {
    for (const sessionId of ["a", "b", "c", "d", "e"])
      useChat.getState().replaceTimeline(sessionId, snapshot(sessionId, 1));

    useChat.getState().receive({ type: "durable", event: event("a", 2) });

    expect(useChat.getState().events.a).toBeUndefined();
    expect(useChat.getState().timelines.a).toBeUndefined();
  });

  it("dedupes durable events that arrive after the snapshot begins", () => {
    const state = useChat.getState(),
      full = snapshot("a", 1);
    state.replaceTimeline("a", full);
    state.receive({ type: "durable", event: event("a", 2) });
    state.replaceTimeline("a", full);
    state.receive({ type: "durable", event: event("a", 2) });

    expect(useChat.getState().events.a.map((item) => item.seq)).toEqual(["1", "2"]);
    expect(useChat.getState().timelines.a?.throughSeq).toBe("2");
  });
});

describe("隐藏窗口的流式增量合批", () => {
  // jsdom 默认页面可见：用 getter spy 模拟最小化；afterEach 还原并借可见事件清空缓冲。
  const setHidden = (hidden: boolean) =>
    vi.spyOn(Document.prototype, "hidden", "get").mockReturnValue(hidden);
  const delta = (sessionId: string, requestId: string, index: number, text: string): LiveEvent => ({
    type: "delta",
    sessionId,
    requestId,
    index,
    text,
    reasoning: false,
  });

  afterEach(() => {
    vi.restoreAllMocks();
    document.dispatchEvent(new Event("visibilitychange"));
  });

  it("页面隐藏时增量只进缓冲，还原后一次性写入流", () => {
    useChat.getState().receive(delta("a", "r1", 0, "你"));
    setHidden(true);
    useChat.getState().receive(delta("a", "r1", 1, "好"));
    useChat.getState().receive(delta("a", "r1", 2, "，世界"));
    expect(useChat.getState().streams.a?.text).toBe("你");

    setHidden(false);
    document.dispatchEvent(new Event("visibilitychange"));
    expect(useChat.getState().streams.a?.text).toBe("你好，世界");
  });

  it("隐藏期间回合结束清流后，缓冲中的过期增量按丢弃处理", () => {
    useChat.getState().receive(delta("a", "r1", 0, "你"));
    setHidden(true);
    useChat.getState().receive(delta("a", "r1", 1, "好"));
    useChat.getState().clearStream("a");

    setHidden(false);
    document.dispatchEvent(new Event("visibilitychange"));
    expect(useChat.getState().streams.a).toBeUndefined();
  });

  it("隐藏期间切换到新请求时旧增量作废，新请求增量保留", () => {
    useChat.getState().receive(delta("a", "r1", 0, "旧"));
    setHidden(true);
    useChat.getState().receive(delta("a", "r1", 1, "流"));
    useChat.getState().receive(delta("a", "r2", 0, "新"));
    useChat.getState().receive(delta("a", "r2", 1, "流"));

    setHidden(false);
    document.dispatchEvent(new Event("visibilitychange"));
    expect(useChat.getState().streams.a?.requestId).toBe("r2");
    expect(useChat.getState().streams.a?.text).toBe("新流");
  });

  it("缓冲达到上限时即便仍在隐藏中也强制落库，防止内存无限增长", () => {
    setHidden(true);
    for (let index = 0; index < 450; index++)
      useChat.getState().receive(delta("a", "r1", index, "字"));
    expect(useChat.getState().streams.a?.text.length).toBeGreaterThanOrEqual(400);

    setHidden(false);
    document.dispatchEvent(new Event("visibilitychange"));
    expect(useChat.getState().streams.a?.text.length).toBe(450);
  });
});
