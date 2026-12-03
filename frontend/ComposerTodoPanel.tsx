import { useEffect, useRef } from "react";
import { ListTodo, X } from "lucide-react";
import { TodoList } from "./TodoList";

/// 输入框下方清单图标弹出的待办面板：只读展示当前会话最新待办（模型经 todo_write 写入），
/// 完成状态复用 TodoList（完成项打勾划线）。数据由 App 拉取过滤传入；
/// 点开关按钮、点外部或按 Escape 收起（开关按钮的收起由 App 的 toggle 负责）。
export function ComposerTodoPanel({
  items,
  onClose,
}: {
  items: Record<string, unknown>[];
  onClose: () => void;
}) {
  const root = useRef<HTMLElement>(null);
  useEffect(() => {
    function outside(e: MouseEvent) {
      const t = e.target as Node;
      if (root.current?.contains(t)) return;
      if (t instanceof Element && t.closest('[aria-controls="todo-popover"]')) return;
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
  return (
    <section
      ref={root}
      id="todo-popover"
      className="composer-todo-panel"
      role="region"
      aria-label="待办清单"
    >
      <header className="composer-todo-head">
        <strong>
          <ListTodo size={14} aria-hidden="true" />
          待办清单
        </strong>
        <button type="button" className="icon-button" aria-label="收起待办清单" onClick={onClose}>
          <X size={14} />
        </button>
      </header>
      <div className="composer-todo-body">
        <TodoList items={items} />
      </div>
    </section>
  );
}
