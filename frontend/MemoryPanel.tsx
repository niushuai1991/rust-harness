import { useEffect, useState } from "react";
import { command, errorText } from "./api";

type MemorySettings = {
  enabled: boolean;
  path: string;
  content: string;
};

export function MemoryPanel({ workspaceId }: { workspaceId: string }) {
  const [memory, setMemory] = useState<MemorySettings | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    if (!workspaceId) {
      setError("当前未选择项目；工作区记忆按项目维护，打开一个项目后可查看与开关。");
      return;
    }
    command<MemorySettings>("workspace_memory_get", { workspaceId })
      .then((value) => {
        setMemory(value);
        setError(null);
      })
      .catch((e) => setError(errorText(e)));
  }, [workspaceId]);
  const toggle = (value: boolean) => {
    if (!memory) return;
    const next = { ...memory, enabled: value };
    setMemory(next);
    setError(null);
    command("workspace_memory_set_enabled", { enabled: value }).catch((e) => {
      setError(errorText(e));
      setMemory(memory);
    });
  };
  if (!memory)
    return (
      <div className="settings-example-list" aria-busy="true">
        {error ? <p className="muted">{error}</p> : <p className="muted">正在加载记忆设置…</p>}
      </div>
    );
  return (
    <div className="settings-example-list settings-performance-list">
      <article className="settings-example-item">
        <span className="settings-example-copy">
          <strong>自动记忆</strong>
          <small>
            开启后助手会在会话中自动维护本项目的工作区记忆（用户偏好、更正与项目背景），
            并在后续会话自动带上下文；对全局所有项目生效，下一回合起生效。
          </small>
        </span>
        <button
          type="button"
          role="switch"
          aria-checked={memory.enabled}
          aria-label="自动记忆"
          className={`perf-toggle${memory.enabled ? " on" : ""}`}
          onClick={() => toggle(!memory.enabled)}
        >
          <span className="perf-toggle-knob" />
        </button>
      </article>
      <article className="settings-example-item">
        <span className="settings-example-copy">
          <strong>记忆索引</strong>
          <small>{memory.path || "当前项目还没有记忆文件；助手保存记忆后自动创建。"}</small>
        </span>
      </article>
      {memory.content ? (
        <pre className="settings-path-note memory-preview">{memory.content}</pre>
      ) : (
        <p className="muted">暂无记忆。可以在会话中让助手「记住」某个偏好或背景信息。</p>
      )}
      {error && (
        <p className="muted" role="alert">
          {error}
        </p>
      )}
    </div>
  );
}
