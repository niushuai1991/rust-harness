import { useEffect, useRef, useState } from "react";
import {
  AlertTriangle,
  Check,
  ChevronDown,
  FileMinus,
  FilePen,
  FilePlus,
  GitBranch,
  RefreshCw,
} from "lucide-react";
import { command, errorText } from "./api";
import { DiffView, diffStats, parseUnifiedDiff } from "./DiffView";
import type { ExecutionMode, FileChange, WorkspaceFileDiff } from "./types";
type DiffState = { loading?: boolean; view?: WorkspaceFileDiff; error?: string };
const KIND_ICONS: { [kind: string]: typeof FilePen } = {
  modified: FilePen,
  added: FilePlus,
  deleted: FileMinus,
};
// 改动审阅视图：自 DiffPanel 迁入右侧面板；diff 懒加载，打开期间轮询保留用户勾选。
// 副本模式改动经审阅同步回源项目；direct/worktree 模式只读展示源项目下各
// worktree 分支的改动（按来源分组，含手动 git worktree add 创建的），无同步动作。
export function ChangesView({
  workspaceId,
  executionMode = "replica",
}: {
  workspaceId: string;
  executionMode?: ExecutionMode;
}) {
  const reviewable = executionMode === "replica";
  const [changes, setChanges] = useState<FileChange[]>([]),
    [selected, setSelected] = useState<string[]>([]),
    [error, setError] = useState(""),
    [busy, setBusy] = useState(false),
    [confirm, setConfirm] = useState(false),
    [loaded, setLoaded] = useState(false),
    [status, setStatus] = useState("");
  const [expanded, setExpanded] = useState<Record<string, boolean>>({}),
    [diffs, setDiffs] = useState<Record<string, DiffState>>({});
  const changesRef = useRef<FileChange[]>([]),
    expandedRef = useRef<Record<string, boolean>>({});
  expandedRef.current = expanded;
  // 同一文件可在多个 worktree 各有一条改动：展开与差异缓存键带来源 worktree。
  const changeKey = (c: FileChange) => `${c.worktree ?? ""}:${c.path}`;
  async function load(resetSelection: boolean) {
    setError("");
    try {
      const list = await command<FileChange[]>("workspace_diff", { workspaceId });
      const oldKeys = new Set(changesRef.current.map(changeKey));
      setChanges(list);
      changesRef.current = list;
      setLoaded(true);
      if (resetSelection) {
        setSelected(reviewable ? list.filter((c) => !c.conflict).map((c) => c.path) : []);
        setConfirm(false);
        // 清空差异缓存后，对保持展开的文件自动重算，避免展开区悬空。
        setDiffs({});
        for (const key of Object.keys(expandedRef.current))
          if (expandedRef.current[key]) void loadDiff(key);
      } else if (reviewable) {
        setSelected((prev) => [
          ...prev.filter((p) => list.some((c) => c.path === p)),
          ...list.filter((c) => !c.conflict && !oldKeys.has(changeKey(c))).map((c) => c.path),
        ]);
      }
    } catch (e) {
      setError(errorText(e));
    }
  }
  useEffect(() => {
    void load(true);
    const timer = setInterval(() => {
      void load(false);
    }, 5000);
    return () => clearInterval(timer);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [workspaceId, reviewable]);
  async function apply() {
    setBusy(true);
    setError("");
    try {
      await command("workspace_apply", {
        workspaceId,
        paths: selected,
        reviewed: changes.filter((change) => selected.includes(change.path)),
      });
      setConfirm(false);
      setStatus("已将选中更改同步到原项目。");
      await load(true);
    } catch (e) {
      setError(errorText(e));
      setConfirm(false);
    } finally {
      setBusy(false);
    }
  }
  function toggleExpand(key: string) {
    setExpanded((old) => ({ ...old, [key]: !old[key] }));
    if (!diffs[key]) void loadDiff(key);
  }
  async function loadDiff(key: string) {
    const target = changesRef.current.find((c) => changeKey(c) === key);
    if (!target) return;
    setDiffs((old) => ({ ...old, [key]: { loading: true } }));
    try {
      const view = await command<WorkspaceFileDiff>("workspace_file_diff", {
        workspaceId,
        path: target.path,
        worktree: target.worktree ?? null,
      });
      setDiffs((old) => ({ ...old, [key]: { view } }));
    } catch (e) {
      setDiffs((old) => ({ ...old, [key]: { error: errorText(e) } }));
    }
  }
  // 按来源 worktree 分组（后端已按 worktree 排序，连续同源归组）；副本模式全部无来源。
  const groups: { worktree: string | null; items: FileChange[] }[] = [];
  for (const c of changes) {
    const last = groups[groups.length - 1];
    if (last && (last.worktree ?? null) === (c.worktree ?? null)) last.items.push(c);
    else groups.push({ worktree: c.worktree ?? null, items: [c] });
  }
  const emptyCopy = reviewable
    ? {
        title: "工作副本没有待同步更改",
        note: "下一次改进，从一个想法开始。",
      }
    : {
        title: "源项目下没有 worktree 改动",
        note: "手动或会话创建的 git worktree（源项目目录内）出现改动后会显示在这里。",
      };
  return (
    <>
      <div className="changes-bar">
        <p>
          {reviewable
            ? "对比托管工作副本与原项目。展开文件查看行级差异，勾选后同步。"
            : "只读展示源项目下各 worktree 分支的改动（源项目自身的未提交改动不在此列）。"}
        </p>
        <button type="button" className="soft" disabled={busy} onClick={() => void load(true)}>
          <RefreshCw size={14} />
          刷新
        </button>
      </div>
      {error && (
        <p role="alert" className="inline-error">
          {error}
        </p>
      )}
      {status && (
        <p role="status" className="success">
          {status}
        </p>
      )}
      <div className="changes-list">
        {loaded && !changes.length && (
          <div className="diff-empty">
            <Check size={26} />
            <h3>{emptyCopy.title}</h3>
            <p className="muted">{emptyCopy.note}</p>
          </div>
        )}
        {groups.map((group) => (
          <section className="diff-group" key={group.worktree ?? "_main"}>
            {group.worktree && (
              <h4 className="diff-group-title">
                <GitBranch size={13} />
                {group.worktree}
              </h4>
            )}
            {group.items.map((c) => {
              const key = changeKey(c);
              const state = diffs[key],
                stats = state?.view?.unified
                  ? diffStats(parseUnifiedDiff(state.view.unified))
                  : null;
              const Icon = KIND_ICONS[c.kind] ?? FilePen;
              return (
                <article className="diff-file" key={key}>
                  <div className="diff-file-row">
                    {reviewable && (
                      <input
                        type="checkbox"
                        checked={selected.includes(c.path)}
                        disabled={c.conflict || busy}
                        aria-label={`选择 ${c.path}`}
                        onChange={(e) =>
                          setSelected((old) =>
                            e.target.checked ? [...old, c.path] : old.filter((p) => p !== c.path),
                          )
                        }
                      />
                    )}
                    <button
                      type="button"
                      className="diff-file-toggle"
                      aria-expanded={!!expanded[key]}
                      onClick={() => toggleExpand(key)}
                    >
                      <ChevronDown size={14} className="chev" />
                      <Icon size={14} />
                      <span className="diff-path">{c.path}</span>
                    </button>
                    {stats && (stats.add > 0 || stats.del > 0) && (
                      <span className="diff-file-stat">
                        {stats.add > 0 && <b className="stat-add">+{stats.add}</b>}
                        {stats.del > 0 && <b className="stat-del">−{stats.del}</b>}
                      </span>
                    )}
                    {c.conflict ? (
                      <span className="conflict-chip">冲突</span>
                    ) : (
                      <em className={`change-kind`}>{c.kind}</em>
                    )}
                  </div>
                  {expanded[key] && (
                    <>
                      {c.conflict && (
                        <div className="conflict-note">
                          <AlertTriangle size={14} />
                          原项目在同步前也发生了变更，需先处理冲突才能同步此文件。
                        </div>
                      )}
                      {state?.loading ? (
                        <p className="muted diff-loading">正在计算差异…</p>
                      ) : state?.error ? (
                        <p role="alert" className="inline-error">
                          {state.error}
                        </p>
                      ) : state?.view?.unified ? (
                        <DiffView diff={state.view.unified} />
                      ) : state?.view ? (
                        <p className="muted diff-loading">
                          二进制文件或文本超过 1 MiB，不渲染行级差异。
                        </p>
                      ) : null}
                    </>
                  )}
                </article>
              );
            })}
          </section>
        ))}
      </div>
      <div className="changes-foot">
        {reviewable ? (
          <>
            <span className="muted">已选择 {selected.length} 个文件</span>
            {confirm ? (
              <>
                <span>确认写入原项目？</span>
                <button onClick={() => setConfirm(false)} disabled={busy}>
                  返回审阅
                </button>
                <button className="primary" onClick={apply} disabled={busy}>
                  {busy ? "同步中…" : "确认应用更改"}
                </button>
              </>
            ) : (
              <button
                className="primary"
                disabled={busy || !selected.length}
                onClick={() => setConfirm(true)}
              >
                同步选中文件
              </button>
            )}
          </>
        ) : (
          <span className="muted">
            {executionMode === "worktree"
              ? "worktree 改动已直接落盘到各分支，合并走项目自身的版本控制。"
              : "改动已写入源项目与各 worktree 分支，合并走项目自身的版本控制。"}
          </span>
        )}
      </div>
    </>
  );
}
