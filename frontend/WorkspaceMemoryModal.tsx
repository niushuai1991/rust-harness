import { useEffect, useState } from "react";
import { Plus, Trash2 } from "lucide-react";
import { Modal } from "./Modal";
import { command, errorText } from "./api";
import { buildMemoryContent, parseMemoryEntries } from "./memoryEntries";

type MemorySettings = {
  enabled: boolean;
  path: string;
  content: string;
};

export function WorkspaceMemoryModal({
  workspaceId,
  workspaceName,
  onClose,
}: {
  workspaceId: string;
  workspaceName: string;
  onClose: () => void;
}) {
  const [entries, setEntries] = useState<string[] | null>(null);
  const [path, setPath] = useState("");
  const [saved, setSaved] = useState(false);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    command<MemorySettings>("workspace_memory_get", { workspaceId })
      .then((value) => {
        setEntries(parseMemoryEntries(value.content));
        setPath(value.path);
        setError(null);
      })
      .catch((e) => setError(errorText(e)));
  }, [workspaceId]);
  const setEntry = (index: number, value: string) => {
    setEntries((current) => {
      if (!current) return current;
      const next = [...current];
      next[index] = value;
      return next;
    });
    setSaved(false);
  };
  const removeEntry = (index: number) => {
    setEntries((current) => (current ? current.filter((_, i) => i !== index) : current));
    setSaved(false);
  };
  const addEntry = () => {
    setEntries((current) => (current ? [...current, ""] : [""]));
    setSaved(false);
  };
  const save = async () => {
    if (!entries) return;
    setError(null);
    try {
      const value = await command<MemorySettings>("workspace_memory_save", {
        workspaceId,
        content: buildMemoryContent(entries),
      });
      setEntries(parseMemoryEntries(value.content));
      setPath(value.path);
      setSaved(true);
    } catch (e) {
      setError(errorText(e));
    }
  };
  return (
    <Modal title={`查看记忆 · ${workspaceName}`} onClose={onClose} wide>
      <div className="memory-editor">
        {entries === null ? (
          <p className="muted" aria-busy="true">
            {error ?? "正在加载记忆…"}
          </p>
        ) : (
          <>
            <p className="muted memory-editor-path">
              {path || "当前项目还没有记忆文件，保存后自动创建。"}
            </p>
            {entries.length === 0 && (
              <p className="muted">暂无记忆。添加一条或让助手在会话中维护。</p>
            )}
            {entries.map((entry, index) => (
              <div className="memory-entry-row" key={index}>
                <input
                  value={entry}
                  placeholder="记忆内容"
                  aria-label={`记忆条目 ${index + 1}`}
                  onChange={(e) => setEntry(index, e.target.value)}
                />
                <button
                  type="button"
                  aria-label="删除记忆条目"
                  title="删除记忆条目"
                  onClick={() => removeEntry(index)}
                >
                  <Trash2 size={14} />
                </button>
              </div>
            ))}
            <div className="memory-editor-actions">
              <button type="button" onClick={addEntry}>
                <Plus size={14} />
                添加记忆
              </button>
              <button type="button" className="primary" onClick={() => void save()}>
                保存
              </button>
            </div>
            {saved && <p className="muted">已保存；助手下一回合起读到最新记忆。</p>}
            {error && (
              <p className="muted" role="alert">
                {error}
              </p>
            )}
          </>
        )}
      </div>
    </Modal>
  );
}
