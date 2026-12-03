const printable = (value: unknown) =>
  typeof value === "string" ? value : JSON.stringify(value, null, 2);

export type TodoStatus = "completed" | "in_progress" | "pending";

/// 状态判定：三态 status 优先；
/// 旧事件无三态字段时回落布尔完成标记（done/completed）。
export function todoStatus(item: Record<string, unknown>): TodoStatus {
  const status = String(item.status ?? "");
  if (status === "completed" || status === "in_progress" || status === "pending") return status;
  return item.done === true || item.completed === true ? "completed" : "pending";
}

/// 文本兼容：新约定 content，旧事件回落 text/title。
const todoText = (item: Record<string, unknown>) =>
  String(item.content ?? item.text ?? item.title ?? printable(item));

export function TodoList({ items }: { items: Record<string, unknown>[] }) {
  return items.length ? (
    <ul className="todo-list">
      {items.map((item, index) => {
        const status = todoStatus(item);
        // 进行中的行优先展示 activeForm（正在执行的动作），缺省回落描述文本。
        const text =
          status === "in_progress" && item.activeForm ? String(item.activeForm) : todoText(item);
        return (
          <li
            key={index}
            className={
              status === "completed" ? "done" : status === "in_progress" ? "current" : undefined
            }
          >
            {status === "completed" ? "✓" : status === "in_progress" ? "▶" : "○"} {text}
          </li>
        );
      })}
    </ul>
  ) : (
    <p className="muted">清单为空。</p>
  );
}
