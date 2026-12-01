import { create } from "zustand";
import type { SessionEvent, LiveEvent, TimelinePage, TimelineTurn, HookStatusEntry } from "./types";
import { hookStatusText } from "./types";

const MAX_TIMELINE_SESSIONS = 4,
  MAX_EVENTS_PER_PAGE = 200;
export interface Stream {
  requestId: string;
  text: string;
  reasoning: string;
  seen: string[];
}
export interface TimelineState {
  olderCursor: string | null;
  hasOlder: boolean;
  throughSeq: string;
  pagesLoaded: number;
  loadedOlder: boolean;
  pages: SessionEvent[][];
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
  replaceTimelinePage: (id: string, page: TimelinePage) => void;
  mergeLatestTimelinePages: (id: string, pages: TimelinePage[]) => void;
  prependTimelinePage: (id: string, page: TimelinePage) => void;
  activateTimeline: (id: string) => void;
  timeline: (id: string) => TimelineState | undefined;
  pinTimeline: (id: string) => void;
  unpinTimeline: (id: string) => void;
  receive: (event: LiveEvent) => void;
  clearStream: (id: string) => void;
}
export const useChat = create<State>((set, get) => ({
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
  replaceTimelinePage: (id, page) =>
    set((state) => {
      const newer = (state.events[id] ?? []).filter(
        (event) => BigInt(event.seq) > BigInt(page.throughSeq),
      );
      return storeTimeline(state, id, timelineFromPage(page, newer));
    }),
  mergeLatestTimelinePages: (id, incoming) =>
    set((state) => {
      const current = state.timelines[id];
      if (!current || !incoming.length) return state;
      const all = incoming.reduce(
          (events, page) => mergeEvents(events, page.events),
          state.events[id] ?? [],
        ),
        pages = chunkEvents(all);
      const turns = [
        ...new Map(
          [...current.turns, ...[...incoming].reverse().flatMap((page) => page.turns ?? [])].map(
            (turn) => [turn.startSeq, turn],
          ),
        ).values(),
      ];
      const throughSeq = incoming.reduce(
        (seq, page) => maxSeq(seq, page.throughSeq),
        current.throughSeq,
      );
      return storeTimeline(state, id, {
        ...current,
        pages,
        pagesLoaded: pages.length,
        turns,
        throughSeq,
      });
    }),
  // 历史不限页数：用户加载多少页就保留多少页，直到切出会话。
  prependTimelinePage: (id, page) =>
    set((state) => {
      const current = state.timelines[id];
      if (!current) return state;
      const pages = [page.events, ...current.pages];
      return storeTimeline(state, id, {
        ...current,
        pages,
        turns: [
          ...new Map(
            [...(page.turns ?? []), ...current.turns].map((turn) => [turn.startSeq, turn]),
          ).values(),
        ],
        olderCursor: page.olderCursor,
        hasOlder: page.hasOlder,
        pagesLoaded: pages.length,
        loadedOlder: true,
      });
    }),
  activateTimeline: (id) =>
    set((state) => storeTimeline(state, id, state.timelines[id] ?? emptyTimeline())),
  timeline: (id) => get().timelines[id],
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
  receive: (event) =>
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
        const pages = appendDurable(current.pages, event.event);
        return {
          ...storeTimeline(state, id, {
            ...current,
            pages,
            throughSeq: maxSeq(current.throughSeq, event.event.seq),
          }),
          streams,
          hookStatus,
        };
      }
      if (event.type === "status")
        return { statuses: { ...state.statuses, [event.sessionId]: event.status } };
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
    }),
}));

function timelineFromPage(page: TimelinePage, newer: SessionEvent[] = []): TimelineState {
  const all = mergeEvents(page.events, newer),
    pages = chunkEvents(all);
  return {
    olderCursor: page.olderCursor,
    hasOlder: page.hasOlder,
    throughSeq: all.reduce((seq, event) => maxSeq(seq, event.seq), page.throughSeq),
    pagesLoaded: pages.length,
    loadedOlder: false,
    pages,
    turns: page.turns ?? [],
  };
}
function emptyTimeline(): TimelineState {
  return {
    olderCursor: null,
    hasOlder: false,
    throughSeq: "0",
    pagesLoaded: 0,
    loadedOlder: false,
    pages: [],
    turns: [],
  };
}
function storeTimeline(state: State, id: string, timeline: TimelineState) {
  const lru = [id, ...state.timelineLru.filter((item) => item !== id)],
    events = { ...state.events, [id]: flattenPages(timeline.pages) },
    timelines = { ...state.timelines, [id]: timeline };
  // 上限外的固定会话仍保留；优先淘汰上限内最久未用的非固定会话。
  const kept: string[] = [];
  for (const item of lru)
    if (kept.length < MAX_TIMELINE_SESSIONS || state.pinnedTimelineIds.includes(item))
      kept.push(item);
  const keep = new Set(kept);
  for (const evicted of lru)
    if (!keep.has(evicted)) {
      delete events[evicted];
      delete timelines[evicted];
    }
  return { events, timelines, timelineLru: kept };
}
function flattenPages(pages: SessionEvent[][]) {
  return pages.reduce((all, page) => mergeEvents(all, page), [] as SessionEvent[]);
}
// 满页时另起一页而不是裁掉最早事件：实时追加不能丢任何已到达的会话内容。
function appendDurable(pages: SessionEvent[][], event: SessionEvent): SessionEvent[][] {
  if (pages.some((page) => page.some((existing) => existing.id === event.id))) return pages;
  if (!pages.length) return [[event]];
  const last = mergeEvents(pages[pages.length - 1], [event]);
  if (last.length > MAX_EVENTS_PER_PAGE) return [...pages, [event]];
  return [...pages.slice(0, -1), last];
}
function chunkEvents(events: SessionEvent[]): SessionEvent[][] {
  const chunks: SessionEvent[][] = [];
  for (let index = 0; index < events.length; index += MAX_EVENTS_PER_PAGE)
    chunks.push(events.slice(index, index + MAX_EVENTS_PER_PAGE));
  return chunks;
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
