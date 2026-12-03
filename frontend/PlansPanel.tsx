import { useCallback, useEffect, useState } from "react";
import { ListTodo, MessageSquare, RefreshCw, Target } from "lucide-react";
import { SessionMarkdown } from "./SessionLinks";
import { command, errorText } from "./api";
import { useSidePanel } from "./sidePanelStore";
import { TodoList } from "./TodoList";
import type { PlanStateOverview, SessionEvent, TimelinePage } from "./types";

const STATE_KINDS = ["todo.state", "plan.state", "goal.state"];
const MAX_PLAN_HISTORY_PAGES = 3;
const KIND_LABEL: { [kind: string]: string } = {
  "todo.state": "待办清单",
  "plan.state": "计划",
  "goal.state": "目标",
};
const localTime = (iso: string) => {
  const t = Date.parse(iso);
  return Number.isFinite(t) ? new Date(t).toLocaleString() : iso;
};
const todoItems = (data: Record<string, unknown>) =>
  Array.isArray(data.items) ? (data.items as Record<string, unknown>[]) : [];
const isDone = (item: Record<string, unknown>) =>
  item.done === true || item.completed === true || item.status === "completed";
const todoSummary = (data: Record<string, unknown>) => {
  const items = todoItems(data);
  return `${items.length} 项 · ${items.filter(isDone).length} 已完成`;
};
const planSnippet = (data: Record<string, unknown>) => {
  const text = String(data.content ?? "");
  return text.length > 80 ? `${text.slice(0, 80)}…` : text;
};

export function PlansPanel({
  currentSessionId,
  onOpenSession,
  revision = 0,
}: {
  currentSessionId: string;
  onOpenSession: (sessionId: string, workspaceId: string) => void;
  revision?: number;
}) {
  const [entries, setEntries] = useState<PlanStateOverview[]>([]),
    [error, setError] = useState(""),
    [loaded, setLoaded] = useState(false);
  const [expanded, setExpanded] = useState(""),
    [history, setHistory] = useState<Record<string, SessionEvent[] | null>>({});
  async function load() {
    setError("");
    try {
      setEntries(await command<PlanStateOverview[]>("plan_overview"));
      setLoaded(true);
    } catch (e) {
      setError(errorText(e));
    }
  }
  useEffect(() => {
    void load();
  }, []);
  // 事件驱动自动刷新：模型写入 todo/plan/goal 后 revision 递增，打开期间重拉汇总（revision=0 为首挂载，由上面的 effect 负责）。
  useEffect(() => {
    if (revision > 0) void load();
  }, [revision]);
  const order = entries
    .map((e) => e.sessionId)
    .filter((id, index, all) => all.indexOf(id) === index);
  const groups = order.map((sessionId) => ({
    sessionId,
    items: entries.filter((e) => e.sessionId === sessionId),
  }));
  async function toggleHistory(sessionId: string) {
    if (expanded === sessionId) {
      setExpanded("");
      return;
    }
    setExpanded(sessionId);
    if (history[sessionId] === undefined) {
      setHistory((old) => ({ ...old, [sessionId]: null }));
      try {
        const list: SessionEvent[] = [];
        let beforeSeq: string | undefined;
        for (let index = 0; index < MAX_PLAN_HISTORY_PAGES; index++) {
          const page = await command<TimelinePage>(
            "session_timeline_page",
            beforeSeq ? { sessionId, beforeSeq } : { sessionId },
          );
          list.push(...page.events);
          if (!page.hasOlder || !page.olderCursor) break;
          beforeSeq = page.olderCursor;
        }
        setHistory((old) => ({
          ...old,
          [sessionId]: list
            .filter((e) => STATE_KINDS.includes(e.kind))
            .sort((a, b) =>
              BigInt(a.seq) > BigInt(b.seq) ? -1 : BigInt(a.seq) < BigInt(b.seq) ? 1 : 0,
            ),
        }));
      } catch (e) {
        setError(errorText(e));
        setHistory((old) => {
          const next = { ...old };
          delete next[sessionId];
          return next;
        });
      }
    }
  }
  return (
    <div className="plans-panel">
      <div className="diff-intro">
        <p className="muted">
          所有会话的最新待办、计划与目标，由模型经工具写入，这里只读查看；事件流仍是事实来源。
        </p>
        <button disabled={!loaded} onClick={load}>
          <RefreshCw size={15} />
          刷新
        </button>
      </div>
      {error && (
        <p role="alert" className="inline-error">
          {error}
        </p>
      )}
      {loaded && !groups.length && (
        <div className="diff-empty">
          <Target size={28} />
          <h3>还没有任何计划或目标</h3>
          <p className="muted">会话中让模型记录待办、计划或目标后，会在这里汇总。</p>
        </div>
      )}
      <div className="plan-groups">
        {groups.map((g) => (
          <article key={g.sessionId} className="plan-group">
            <header className="plan-group-heading">
              <MessageSquare size={16} />
              <strong>{g.items[0].sessionTitle}</strong>
              <small className="muted">更新于 {localTime(g.items[0].updatedAt)}</small>
              <div className="plan-group-actions">
                <button
                  type="button"
                  onClick={() => onOpenSession(g.sessionId, g.items[0].workspaceId)}
                >
                  {g.sessionId === currentSessionId ? "当前会话" : "查看会话"}
                </button>
                <button type="button" onClick={() => void toggleHistory(g.sessionId)}>
                  {expanded === g.sessionId ? "收起历史" : "演变历史"}
                </button>
              </div>
            </header>
            {expanded === g.sessionId &&
              (history[g.sessionId] === null ? (
                <p className="muted">加载中…</p>
              ) : (
                <div className="plan-history">
                  <p className="muted">为控制内存，仅显示最近 3 页状态记录。</p>
                  {!history[g.sessionId]?.length && <p className="muted">该会话暂无状态记录。</p>}
                  {history[g.sessionId]?.map((h) => (
                    <div key={h.id} className="plan-history-row">
                      <small className="muted">
                        {localTime(h.createdAt)} · {KIND_LABEL[h.kind] ?? h.kind}
                      </small>
                      <span>
                        {h.kind === "todo.state" ? todoSummary(h.data) : planSnippet(h.data)}
                      </span>
                    </div>
                  ))}
                </div>
              ))}
            {g.items.map((e) => (
              <section key={e.kind} className="plan-entry">
                <div className="subagent-row">
                  {e.kind === "todo.state" ? <ListTodo size={15} /> : <Target size={15} />}
                  <strong>{KIND_LABEL[e.kind] ?? e.kind}</strong>
                  <small className="muted">{localTime(e.updatedAt)}</small>
                  {e.kind === "plan.state" && (
                    <button
                      type="button"
                      onClick={() =>
                        useSidePanel.getState().openPlanDetail(e.sessionId, e.sessionTitle)
                      }
                    >
                      标签页打开
                    </button>
                  )}
                </div>
                {e.kind === "todo.state" ? (
                  <TodoList items={todoItems(e.data)} />
                ) : (
                  <div className="prose">
                    <SessionMarkdown sessionLinks={false} content={String(e.data.content ?? "")} />
                  </div>
                )}
              </section>
            ))}
          </article>
        ))}
      </div>
    </div>
  );
}

// 单会话计划标签页内容：每个计划 tab 只显示该会话的最新计划（plan.state）。
export function PlanDetailPanel({
  sessionId,
  revision = 0,
}: {
  sessionId: string;
  revision?: number;
}) {
  const [entry, setEntry] = useState<PlanStateOverview | null>(null),
    [error, setError] = useState(""),
    [loaded, setLoaded] = useState(false);
  const load = useCallback(async () => {
    setError("");
    try {
      const entries = await command<PlanStateOverview[]>("plan_overview");
      setEntry(entries.find((e) => e.sessionId === sessionId && e.kind === "plan.state") ?? null);
      setLoaded(true);
    } catch (e) {
      setError(errorText(e));
    }
  }, [sessionId]);
  useEffect(() => {
    void load();
  }, [load]);
  // 事件驱动自动刷新：revision 变化时重拉该会话最新计划（与索引面板同通道）。
  useEffect(() => {
    if (revision > 0) void load();
  }, [revision]);
  // 加载到真实会话标题后回填 tab 标签（打开时可能只知道会话 id）。
  useEffect(() => {
    if (entry) useSidePanel.getState().setPlanTabTitle(sessionId, entry.sessionTitle);
  }, [entry, sessionId]);
  return (
    <div className="plans-panel">
      <div className="diff-intro">
        <p className="muted">该会话的最新计划，由模型经工具写入，这里只读查看。</p>
        <button disabled={!loaded} onClick={() => void load()}>
          <RefreshCw size={15} />
          刷新
        </button>
        <button type="button" onClick={() => useSidePanel.getState().closePlanTab(sessionId)}>
          关闭标签页
        </button>
      </div>
      {error && (
        <p role="alert" className="inline-error">
          {error}
        </p>
      )}
      {loaded && !entry && (
        <div className="diff-empty">
          <Target size={28} />
          <h3>该会话还没有计划</h3>
          <p className="muted">会话中让模型记录计划后，会在这里显示最新内容。</p>
        </div>
      )}
      {entry && (
        <article className="plan-group">
          <header className="plan-group-heading">
            <MessageSquare size={16} />
            <strong>{entry.sessionTitle}</strong>
            <small className="muted">更新于 {localTime(entry.updatedAt)}</small>
          </header>
          <div className="prose">
            <SessionMarkdown sessionLinks={false} content={String(entry.data.content ?? "")} />
          </div>
        </article>
      )}
    </div>
  );
}
