import { useEffect, useRef, useState, type RefObject } from "react";
import { desktop } from "./api";
import { waitForMessage } from "./turnNavigatorText";
import { useChat } from "./store";
import type { SessionEvent, TurnNavigatorEntry } from "./types";

type Options = {
  sessionId: string;
  events: SessionEvent[];
  activeSessionId: RefObject<string>;
  autoFollow: RefObject<boolean>;
  conversationRef: RefObject<HTMLElement | null>;
  setError: (error: string) => void;
};
// 回合导航目录：时间线全量加载后直接从事件派生，不再有独立的目录分页接口。
export function useTurnNavigation({
  sessionId,
  events,
  activeSessionId,
  autoFollow,
  conversationRef,
  setError,
}: Options) {
  const [navState, setNavState] = useState<{ id: string; entries: TurnNavigatorEntry[] }>({
    id: "",
    entries: [],
  });
  const [navActive, setNavActive] = useState<string | null>(null),
    [jumping, setJumping] = useState(false);
  const jumpRequest = useRef(0);
  useEffect(() => {
    ++jumpRequest.current;
    setJumping(false);
    setNavActive(null);
    setNavState({ id: sessionId, entries: [] });
  }, [sessionId]);
  useEffect(() => {
    if (!sessionId || !desktop()) return;
    const entries = events.filter((e) => e.kind === "user.message").map(navFromEvent);
    if (entries.length)
      setNavState((old) =>
        old.id === sessionId ? { id: sessionId, entries: mergeNav(old.entries, entries) } : old,
      );
  }, [events, sessionId]);
  async function jumpToTurn(id: string) {
    const task = ++jumpRequest.current,
      session = sessionId;
    autoFollow.current = false;
    setJumping(true);
    setNavActive(id);
    try {
      if (!useChat.getState().events[session]?.some((e) => e.id === id)) {
        if (task === jumpRequest.current && activeSessionId.current === session)
          setError("目标消息不在当前时间线，请重新打开会话后重试。");
        return;
      }
      const isCurrent = () => task === jumpRequest.current && activeSessionId.current === session;
      const target = await waitForMessage(
        () =>
          Array.from(
            conversationRef.current?.querySelectorAll<HTMLElement>("[data-message-id]") ?? [],
          ).find((el) => el.dataset.messageId === id) ?? null,
        isCurrent,
      );
      if (!isCurrent()) return;
      if (!target) {
        setError("目标消息尚未显示，请重试。");
        return;
      }
      target.scrollIntoView?.({ block: "start", behavior: "smooth" });
    } finally {
      if (task === jumpRequest.current) setJumping(false);
    }
  }
  function syncNavPosition(node: HTMLElement) {
    const top = node.getBoundingClientRect().top;
    let current: string | null = null;
    node.querySelectorAll<HTMLElement>("[data-message-id]").forEach((el) => {
      if (el.getBoundingClientRect().top <= top + 110) current = el.dataset.messageId ?? null;
    });
    if (current) setNavActive(current);
  }
  return {
    navState,
    navActive,
    jumping,
    jumpToTurn,
    syncNavPosition,
    cancelJump: () => {
      ++jumpRequest.current;
      setJumping(false);
    },
  };
}

function mergeNav(a: TurnNavigatorEntry[], b: TurnNavigatorEntry[]): TurnNavigatorEntry[] {
  return [...new Map([...a, ...b].map((item) => [item.eventId, item])).values()].sort((x, y) =>
    BigInt(x.seq) < BigInt(y.seq) ? -1 : BigInt(x.seq) > BigInt(y.seq) ? 1 : 0,
  );
}
function navFromEvent(event: SessionEvent): TurnNavigatorEntry {
  const text =
    typeof event.data.content === "string" ? event.data.content.trim().replace(/\s+/gu, " ") : "";
  const chars = Array.from(
    new Intl.Segmenter(undefined, { granularity: "grapheme" }).segment(text || "用户输入"),
    (part) => part.segment,
  );
  return {
    eventId: event.id,
    seq: event.seq,
    preview: chars.slice(0, 160).join(""),
    previewTruncated: chars.length > 160,
  };
}
