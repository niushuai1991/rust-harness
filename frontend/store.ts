import { create } from "zustand";
import type {
  SessionEvent,
  LiveEvent,
  TimelineSnapshot,
  TimelineTurn,
  HookStatusEntry,
} from "./types";
import { hookStatusText } from "./types";

const MAX_TIMELINE_SESSIONS = 4;
export interface Stream {
  requestId: string;
  text: string;
  reasoning: string;
  seen: string[];
}
// 会话时间线的客户端缓存：全量快照 + 实时追加；事件正文存 events，元数据存 timelines。
export interface TimelineState {
  throughSeq: string;
  turns: TimelineTurn[];
}
interface State {
  events: Record<string, SessionEvent[]>;
  timelines: Record<string, TimelineState>;
  timelineLru: string[];
  pinnedTimelineIds: string[];
  streams: Record<string, Stream>;
  statuses: Record<string, string>;
  // 会话内运行中的 Hook 状态提示（hook.started 进、hook.completed 出）。
  hookStatus: Record<string, HookStatusEntry[]>;
  replace: (id: string, events: SessionEvent[]) => void;
  replaceTimeline: (id: string, snapshot: TimelineSnapshot) => void;
  activateTimeline: (id: string) => void;
  pinTimeline: (id: string) => void;
  unpinTimeline: (id: string) => void;
  receive: (event: LiveEvent) => void;
  clearStream: (id: string) => void;
}
export const useChat = create<State>((set) => ({
  events: {},
  timelines: {},
  timelineLru: [],
  pinnedTimelineIds: [],
  streams: {},
  statuses: {},
  hookStatus: {},
  replace: (id, events) =>
    set((state) => ({
      events: { ...state.events, [id]: mergeEvents(events, state.events[id] ?? []) },
    })),
  // 全量快照落地：合并既有实时事件（快照发出后到达的不丢），回合元数据以快照为准。
  replaceTimeline: (id, snapshot) =>
    set((state) => {
      const current = state.timelines[id];
      return storeTimeline(
        state,
        id,
        {
          throughSeq: maxSeq(current?.throughSeq ?? "0", snapshot.throughSeq),
          turns: snapshot.turns ?? [],
        },
        mergeEvents(state.events[id] ?? [], snapshot.events),
      );
    }),
  activateTimeline: (id) =>
    set((state) =>
      storeTimeline(state, id, state.timelines[id] ?? emptyTimeline(), state.events[id] ?? []),
    ),
  // 固定会话不参与 LRU 淘汰：主会话与打开中的侧聊并行时不能被其他会话挤出。
  pinTimeline: (id) =>
    set((state) =>
      state.pinnedTimelineIds.includes(id)
        ? {}
        : { pinnedTimelineIds: [...state.pinnedTimelineIds, id] },
    ),
  unpinTimeline: (id) =>
    set((state) =>
      state.pinnedTimelineIds.includes(id)
        ? { pinnedTimelineIds: state.pinnedTimelineIds.filter((item) => item !== id) }
        : {},
    ),
  clearStream: (id) =>
    set((state) => {
      const streams = { ...state.streams };
      delete streams[id];
      return { streams };
    }),
  receive: (event) => {
    if (event.type === "delta") {
      // 新流首条增量立即落库以建立归属；后续增量在页面隐藏（最小化）时先进缓冲，
      // 还原后一次性应用，避免每条 delta 都触发一次整树重渲染并在还原瞬间集中回放。
      const startsStream =
        useChat.getState().streams[event.sessionId]?.requestId !== event.requestId;
      if (!startsStream && document.hidden) {
        pendingDeltas.push(event);
        if (pendingDeltas.length >= MAX_PENDING_DELTAS) flushPendingDeltas();
        return;
      }
      applyDelta(event);
      return;
    }
    set((state) => {
      if (event.type === "durable") {
        // Hook 开始/结束与回合结束同步维护运行期状态提示，事件本身继续正常入库。
        const hookStatus =
          event.event.kind.startsWith("hook.") || event.event.kind === "turn.end"
            ? applyHookStatus(state, event.event)
            : state.hookStatus;
        const id = event.event.sessionId,
          streams = { ...state.streams };
        if (event.event.kind === "assistant.message" || event.event.kind === "message.assistant")
          delete streams[id];
        const current = state.timelines[id];
        if (!current) return { streams, hookStatus };
        return {
          ...storeTimeline(
            state,
            id,
            { ...current, throughSeq: maxSeq(current.throughSeq, event.event.seq) },
            mergeEvents(state.events[id] ?? [], [event.event]),
          ),
          streams,
          hookStatus,
        };
      }
      if (event.type === "status")
        return { statuses: { ...state.statuses, [event.sessionId]: event.status } };
      return state; // delta 已在 receive 入口处理（立即落库或进缓冲），不会走到这里。
    });
  },
}));

const MAX_PENDING_DELTAS = 400;
// 页面隐藏期间的流式增量缓冲（见 receive）：还原时借 visibilitychange 一次性落库。
let pendingDeltas: Extract<LiveEvent, { type: "delta" }>[] = [];
if (typeof document !== "undefined")
  document.addEventListener("visibilitychange", () => {
    if (!document.hidden) flushPendingDeltas();
  });

function applyDelta(event: Extract<LiveEvent, { type: "delta" }>) {
  useChat.setState((state) => {
    const old = state.streams[event.sessionId],
      stream =
        old?.requestId === event.requestId
          ? old
          : { requestId: event.requestId, text: "", reasoning: "", seen: [] };
    const key = `${event.reasoning}:${event.index}`;
    if (stream.seen.includes(key)) return state;
    return {
      streams: {
        ...state.streams,
        [event.sessionId]: {
          ...stream,
          [event.reasoning ? "reasoning" : "text"]:
            stream[event.reasoning ? "reasoning" : "text"] + event.text,
          seen: [...stream.seen, key],
        },
      },
    };
  });
}

// 按到达顺序应用缓冲的增量；流已被清掉或被新请求接管的增量按过期丢弃，避免复活旧流。
function flushPendingDeltas() {
  if (!pendingDeltas.length) return;
  const queued = pendingDeltas;
  pendingDeltas = [];
  for (const delta of queued)
    if (useChat.getState().streams[delta.sessionId]?.requestId === delta.requestId)
      applyDelta(delta);
}

function emptyTimeline(): TimelineState {
  return { throughSeq: "0", turns: [] };
}
function storeTimeline(state: State, id: string, timeline: TimelineState, events: SessionEvent[]) {
  const lru = [id, ...state.timelineLru.filter((item) => item !== id)],
    allEvents = { ...state.events, [id]: events },
    timelines = { ...state.timelines, [id]: timeline };
  // 上限外的固定会话仍保留；优先淘汰上限内最久未用的非固定会话。
  const kept: string[] = [];
  for (const item of lru)
    if (kept.length < MAX_TIMELINE_SESSIONS || state.pinnedTimelineIds.includes(item))
      kept.push(item);
  const keep = new Set(kept);
  for (const evicted of lru)
    if (!keep.has(evicted)) {
      delete allEvents[evicted];
      delete timelines[evicted];
    }
  return { events: allEvents, timelines, timelineLru: kept };
}
function maxSeq(a: string, b: string) {
  return BigInt(a) >= BigInt(b) ? a : b;
}
function mergeEvents(a: SessionEvent[], b: SessionEvent[]) {
  return [...new Map([...a, ...b].map((event) => [event.id, event])).values()].sort((x, y) =>
    BigInt(x.seq) < BigInt(y.seq) ? -1 : BigInt(x.seq) > BigInt(y.seq) ? 1 : 0,
  );
}

// hook.started 加入提示、hook.completed 按键移除；partial 失败清掉该事件全部提示。
function applyHookStatus(state: State, event: SessionEvent): Record<string, HookStatusEntry[]> {
  const id = event.sessionId;
  const current = state.hookStatus[id] ?? [];
  const hookStatus = { ...state.hookStatus };
  if (event.kind === "hook.started") {
    const { event: name, callId, index, statusMessage } = event.data as Record<string, unknown>;
    const key = `${name}:${callId ?? ""}:${index ?? 0}`;
    const text = hookStatusText(
      String(name),
      typeof statusMessage === "string" ? statusMessage : null,
    );
    const entry: HookStatusEntry = { key, text };
    const others = current.filter((item) => item.key !== key);
    hookStatus[id] = [...others, entry];
    return hookStatus;
  }
  if (event.kind === "hook.completed") {
    const { event: name, callId, index, partial } = event.data as Record<string, unknown>;
    if (partial === true) {
      const prefix = `${name}:`;
      const rest = current.filter((item) => !item.key.startsWith(prefix));
      if (rest.length) hookStatus[id] = rest;
      else delete hookStatus[id];
      return hookStatus;
    }
    const key = `${name}:${callId ?? ""}:${index ?? 0}`;
    const rest = current.filter((item) => item.key !== key);
    if (rest.length) hookStatus[id] = rest;
    else delete hookStatus[id];
    return hookStatus;
  }
  delete hookStatus[id];
  return hookStatus;
}
