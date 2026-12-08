import { useEffect, useState } from "react";
import { FileCode } from "lucide-react";
import { command, errorText } from "./api";
import type { WorkspaceFilePreview } from "./types";
export const PREVIEW_MAX_BYTES = 32768;
// Markdown 文档按面板宽度折行阅读，代码与其他文本保持不换行、可横向滚动。
const MARKDOWN_PATH = /\.(md|markdown)$/i;
// 右侧面板的文件预览：workspace_file_preview 后端截断 32KiB，二进制文件显示占位；
// 带会话时相对路径由宿主按该会话的执行根解析（直接模式与 worktree 模式不读副本）。
export function PreviewView({
  workspaceId,
  sessionId,
  path,
}: {
  workspaceId: string;
  sessionId?: string;
  path: string | null;
}) {
  const [preview, setPreview] = useState<WorkspaceFilePreview | null>(null),
    [error, setError] = useState(""),
    [busy, setBusy] = useState(false);
  useEffect(() => {
    setPreview(null);
    setError("");
    if (!path || (!workspaceId && !sessionId)) return;
    let alive = true;
    setBusy(true);
    command<WorkspaceFilePreview>("workspace_file_preview", {
      workspaceId,
      path,
      sessionId: sessionId || null,
    })
      .then((p) => {
        if (alive) setPreview(p);
      })
      .catch((e) => {
        if (alive) setError(errorText(e));
      })
      .finally(() => {
        if (alive) setBusy(false);
      });
    return () => {
      alive = false;
    };
  }, [workspaceId, sessionId, path]);
  if (!path)
    return (
      <div className="side-empty">
        <p className="muted">从聊天流的工具卡点击文件名，即可在这里查看工作副本文件。</p>
      </div>
    );
  if (error)
    return (
      <div className="side-empty">
        <p role="alert" className="inline-error">
          {error}
        </p>
      </div>
    );
  if (busy)
    return (
      <div className="side-empty">
        <p className="muted">正在读取文件…</p>
      </div>
    );
  if (!preview) return null;
  const wrap = MARKDOWN_PATH.test(preview.path);
  return (
    <>
      <div className="preview-head">
        <FileCode size={15} />
        <span title={preview.path}>{preview.path}</span>
      </div>
      {preview.binary ? (
        <div className="side-empty">
          <p className="muted">二进制文件，暂不支持预览（{preview.sizeBytes} 字节）。</p>
        </div>
      ) : (
        <div className={`preview-body${wrap ? " is-wrap" : ""}`}>
          {wrap ? (
            // Markdown：每个逻辑行一组行号 + 正文，正文按面板宽度折行；行号只标在逻辑行首。
            preview.content
              .replace(/\r\n?/g, "\n")
              .split("\n")
              .map((line, index) => (
                <div className="preview-row" key={index}>
                  <span className="preview-row-no" aria-hidden="true">
                    {index + 1}
                  </span>
                  <span className="preview-row-text">{line}</span>
                </div>
              ))
          ) : (
            <>
              <div className="preview-gutter" aria-hidden="true">
                {preview.content.split("\n").map((_, index) => (
                  <span key={index}>{index + 1}</span>
                ))}
              </div>
              <pre className="preview-text">{preview.content}</pre>
            </>
          )}
        </div>
      )}
      {preview.truncated && !preview.binary && (
        <div className="preview-truncated">
          仅显示前 {PREVIEW_MAX_BYTES / 1024} KiB，文件更大（共{" "}
          {Math.max(1, Math.round(preview.sizeBytes / 1024))} KiB）。
        </div>
      )}
    </>
  );
}
