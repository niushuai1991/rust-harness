import { useEffect, useRef } from "react";
import { MessagesSquare, Plus, X } from "lucide-react";
import type { SessionInfo } from "./types";

export type ComposerSideChatPanelProps = {
  /// 当前会话的侧聊会话列表（App 侧按登记事件过滤后传入）。
  sessions: SessionInfo[];
  activeIds: Set<string>;
  /// 点击侧聊行：在右侧面板打开对应侧聊标签。
  onOpen: (session: SessionInfo) => void;
  /// 新建侧聊：走主输入框同款派生流程。
  onStart: () => void;
  onClose: () => void;
};

/// 输入框下方侧聊图标弹出的侧聊面板：列出当前会话的全部侧聊，运行中排前面，
/// 点击行在右侧面板打开对应侧聊标签；「新建侧聊」入口复用主流程派生。
export function ComposerSideChatPanel({
  sessions,
  activeIds,
  onOpen,
  onStart,
  onClose,
}: ComposerSideChatPanelProps) {
  const root = useRef<HTMLElement>(null);
  useEffect(() => {
    // 触发按钮的收起由 App 的 toggle 负责，这里只处理点外部与 Escape。
    function outside(e: MouseEvent) {
      const t = e.target as Node;
      if (root.current?.contains(t)) return;
      if (t instanceof Element && t.closest('[aria-controls="side-chat-popover"]')) return;
      onClose();
    }
    function key(e: KeyboardEvent) {
      if (e.key === "Escape") onClose();
    }
    document.addEventListener("mousedown", outside);
    document.addEventListener("keydown", key);
    return () => {
      document.removeEventListener("mousedown", outside);
      document.removeEventListener("keydown", key);
    };
  }, [onClose]);
  const ordered = [...sessions].sort((a, b) => {
    const ra = activeIds.has(a.id) ? 1 : 0,
      rb = activeIds.has(b.id) ? 1 : 0;
    if (ra !== rb) return rb - ra;
    return Date.parse(b.updatedAt) - Date.parse(a.updatedAt);
  });
  return (
    <section
      ref={root}
      id="side-chat-popover"
      className="subagent-panel"
      role="region"
      aria-label="侧聊列表"
    >
      <header className="subagent-panel-head">
        <strong>
          <MessagesSquare size={14} aria-hidden="true" />
          侧聊
        </strong>
        <button type="button" className="icon-button" aria-label="收起侧聊面板" onClick={onClose}>
          <X size={14} />
        </button>
      </header>
      {ordered.length ? (
        <div className="subagent-panel-list">
          {ordered.map((s) => {
            const live = activeIds.has(s.id);
            return (
              <div key={s.id} className="subagent-item">
                <button
                  type="button"
                  className="subagent-open"
                  title={s.title}
                  onClick={() => {
                    onOpen(s);
                    onClose();
                  }}
                >
                  <span className="session-title">{s.title}</span>
                  <em className="side-chat-badge">侧聊</em>
                  {live && <i className="live-dot" aria-label="侧聊运行中" />}
                </button>
              </div>
            );
          })}
        </div>
      ) : (
        <p className="muted empty-small">
          暂无侧聊会话。
          <br />用 /side 或下面的「新建侧聊」从当前会话派生。
        </p>
      )}
      <div className="side-chat-panel-actions">
        <button
          type="button"
          className="side-chat-new"
          onClick={() => {
            onStart();
            onClose();
          }}
        >
          <Plus size={13} aria-hidden="true" />
          新建侧聊
        </button>
      </div>
    </section>
  );
}
