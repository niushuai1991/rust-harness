import { beforeEach, describe, expect, it } from "vitest";
import { useChat } from "./store";
import type { SessionEvent, TimelineSnapshot } from "./types";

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
