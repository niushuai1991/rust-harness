import { useEffect, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { command, errorText } from "./api";
import { HookTrustPanel } from "./HookTrustPanel";
import type { ExecutionMode, WorkspaceInfo } from "./types";

type Hook = {
  source: string;
  sourceKind: "rust_harness" | "claude_code";
  event: string;
  matcher: string | null;
  command: string;
  args: string[] | null;
  statusMessage?: string | null;
  disabled: boolean;
  diagnostic?: boolean;
  unavailable?: boolean;
  digest?: string;
  trusted?: boolean;
  executionMode?: string;
  scriptPath?: string | null;
};
const sourceRank = (item: Hook) => (item.sourceKind === "claude_code" ? 1 : 0);
const isHook = (item: Hook) => !item.diagnostic && item.event !== "DisableClaudeHooks";

function HookModal({
  title,
  close,
  children,
}: {
  title: string;
  close: () => void;
  children: ReactNode;
}) {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const previous = document.activeElement as HTMLElement | null;
    ref.current?.querySelector<HTMLButtonElement>("button")?.focus();
    return () => previous?.focus();
  }, []);
  function keyDown(event: KeyboardEvent) {
    event.stopPropagation();
    if (event.key === "Escape") {
      event.preventDefault();
      close();
    }
    if (event.key === "Tab") {
      const elements = [
        ...(ref.current?.querySelectorAll<HTMLElement>(
          'button:not(:disabled),input:not(:disabled),select:not(:disabled),summary,[tabindex="0"]',
        ) ?? []),
      ].filter(
        (element) => element.tagName === "SUMMARY" || !element.closest("details:not([open])"),
      );
      if (event.shiftKey && document.activeElement === elements[0]) {
        event.preventDefault();
        elements.at(-1)?.focus();
      } else if (!event.shiftKey && document.activeElement === elements.at(-1)) {
        event.preventDefault();
        elements[0]?.focus();
      }
    }
  }
  return (
    <div
      className="hook-settings-overlay"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) close();
      }}
    >
      <div
        className="hook-settings-modal"
        ref={ref}
        role="dialog"
        aria-modal="true"
        aria-label={title}
        onKeyDown={keyDown}
      >
        <header>
          <h2>{title}</h2>
          <button type="button" aria-label="关闭" onClick={close}>
            ×
          </button>
        </header>
        <div className="hook-settings-body">{children}</div>
      </div>
    </div>
  );
}

type ProjectResult = { items: Hook[]; loading: boolean; error: string };

export function HookSettingsPanel({
  workspaces,
  sessionId = "",
  sessionMode,
}: {
  workspaces: WorkspaceInfo[];
  sessionId?: string;
  sessionMode?: ExecutionMode;
}) {
  const [mode, setMode] = useState("");
  const [users, setUsers] = useState<Hook[]>([]);
  const [projectResults, setProjectResults] = useState<Record<string, ProjectResult>>({});
  const [error, setError] = useState("");
  const [operationError, setOperationError] = useState("");
  const [usersLoading, setUsersLoading] = useState(true);
  const [selectedId, setSelectedId] = useState("");
  const [revision, setRevision] = useState(0);
  const [busy, setBusy] = useState(false),
    [modal, setModal] = useState<"user" | "project" | "choose-project" | "session" | null>(null);
  const [event, setEvent] = useState("PreToolUse"),
    [matcher, setMatcher] = useState(""),
    [hookCommand, setHookCommand] = useState("");
  const [args, setArgs] = useState(""),
    [timeout, setTimeout] = useState(""),
    [shell, setShell] = useState("");
  function selectProject(workspaceId: string) {
    setSelectedId(workspaceId);
    setOperationError("");
    setEvent("PreToolUse");
    setMatcher("");
    setHookCommand("");
    setArgs("");
    setTimeout("");
    setShell("");
    setModal("project");
  }
  useEffect(() => {
    void command<string>("hooks_compatibility_get")
      .then(setMode)
      .catch((e) => setError(errorText(e)));
  }, []);
  useEffect(() => {
    if (!mode) return;
    let active = true;
    setUsers([]);
    setError("");
    setOperationError("");
    setUsersLoading(true);
    const visible = workspaces.filter((workspace) => !workspace.hidden);
    setProjectResults(
      Object.fromEntries(
        visible.map((workspace) => [workspace.id, { items: [], loading: true, error: "" }]),
      ),
    );
    void command<Hook[]>("hooks_user_list")
      .then((items) => {
        if (active) setUsers(items);
      })
      .catch((e) => {
        if (active) setError(errorText(e));
      })
      .finally(() => {
        if (active) setUsersLoading(false);
      });
    for (const workspace of visible) {
      void command<Hook[]>("hooks_workspace_list", { workspaceId: workspace.id })
        .then((items) => {
          if (active)
            setProjectResults((old) => ({
              ...old,
              [workspace.id]: { items, loading: false, error: "" },
            }));
        })
        .catch((e) => {
          if (active)
            setProjectResults((old) => ({
              ...old,
              [workspace.id]: { items: [], loading: false, error: errorText(e) },
            }));
        });
    }
    return () => {
      active = false;
    };
  }, [mode, workspaces, revision]);
  async function changeMode(next: string) {
    setBusy(true);
    setError("");
    try {
      await command("hooks_compatibility_set", { mode: next });
      setMode(next);
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(false);
    }
  }
  async function refresh() {
    setBusy(true);
    try {
      const currentMode = await command<string>("hooks_compatibility_get");
      if (currentMode === mode) setRevision((value) => value + 1);
      else setMode(currentMode);
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(false);
    }
  }
  async function refreshProjects(workspaceId: string) {
    try {
      const items = await command<Hook[]>("hooks_workspace_list", { workspaceId });
      setProjectResults((old) => ({ ...old, [workspaceId]: { items, loading: false, error: "" } }));
    } catch (e) {
      setProjectResults((old) => ({
        ...old,
        [workspaceId]: { items: [], loading: false, error: errorText(e) },
      }));
    }
  }
  async function changeTrust(item: Hook) {
    const workspaceId = selectedId;
    setBusy(true);
    setOperationError("");
    try {
      await command(item.trusted ? "hooks_workspace_revoke" : "hooks_workspace_trust", {
        workspaceId,
        digest: item.digest,
      });
      await refreshProjects(workspaceId);
    } catch (e) {
      setOperationError(errorText(e));
    } finally {
      setBusy(false);
    }
  }
  async function addHook() {
    const workspaceId = selectedId;
    setBusy(true);
    setOperationError("");
    try {
      let parsedArgs: string[] | undefined;
      if (args.trim()) {
        const value: unknown = JSON.parse(args);
        if (!Array.isArray(value) || !value.every((v) => typeof v === "string"))
          throw new Error("参数必须是 JSON 字符串数组");
        parsedArgs = value;
      }
      const parsedTimeout = timeout ? Number(timeout) : undefined;
      if (
        parsedTimeout !== undefined &&
        (!Number.isInteger(parsedTimeout) || parsedTimeout < 1 || parsedTimeout > 600)
      )
        throw new Error("超时必须是 1 至 600 秒的整数");
      await command("hooks_workspace_add", {
        workspaceId,
        request: {
          event,
          matcher,
          command: hookCommand,
          expectedMode: mode,
          args: parsedArgs,
          timeout: parsedTimeout,
          shell: shell || undefined,
        },
      });
      await refreshProjects(workspaceId);
      setHookCommand("");
    } catch (e) {
      setOperationError(errorText(e));
    } finally {
      setBusy(false);
    }
  }
  const selectedProject = workspaces.find(
    (workspace) => workspace.id === selectedId && !workspace.hidden,
  );
  const selectedResult = projectResults[selectedId];
  const projects = selectedResult?.items ?? [];
  const projectError = selectedResult?.error ?? "";
  const projectsLoading = selectedResult?.loading ?? true;
  const visibleProjects = workspaces.filter((workspace) => !workspace.hidden);
  const hasDuplicateName = (workspace: WorkspaceInfo) =>
    visibleProjects.some((other) => other.id !== workspace.id && other.name === workspace.name);
  const anyProjectLoading = visibleProjects.some(
    (workspace) => !projectResults[workspace.id] || projectResults[workspace.id].loading,
  );
  const displayProjects = visibleProjects.filter((workspace) => {
    const result = projectResults[workspace.id];
    return (
      !!result &&
      !result.loading &&
      (!!result.error || result.items.some((item) => item.diagnostic || isHook(item)))
    );
  });
  function list(items: Hook[], project: boolean) {
    return [...items]
      .sort((a, b) => sourceRank(a) - sourceRank(b) || a.source.localeCompare(b.source))
      .map((item, index) => (
        <article className="hook-settings-entry" key={`${item.digest ?? item.source}-${index}`}>
          <div className="hook-settings-entry-head">
            <strong>
              {item.event === "DisableClaudeHooks" ? "关闭 Claude Code Hook" : item.event}
            </strong>
            <span>
              {item.diagnostic
                ? "配置有误"
                : item.unavailable
                  ? "配置有误，无法执行"
                  : item.disabled
                    ? "已停用"
                    : project
                      ? item.trusted
                        ? "已信任"
                        : "待审核"
                      : "用户配置"}
            </span>
          </div>
          <p>
            来源：{item.sourceKind === "rust_harness" ? "Rust Harness" : "Claude Code"} ·{" "}
            <code>{item.source}</code>
          </p>
          {item.diagnostic ? (
            <p role="alert">{item.command}</p>
          ) : item.event === "DisableClaudeHooks" ? (
            <p>此声明会关闭 Claude Code 用户级和项目级 Hook，不影响 Rust Harness 和插件 Hook。</p>
          ) : (
            <>
              <p>匹配器：{item.matcher || "全部"}</p>
              <p>
                命令：<code>{item.command}</code>
              </p>
              {item.args && (
                <p>
                  参数：<code>{JSON.stringify(item.args)}</code>
                </p>
              )}
              {item.statusMessage && <p>运行提示：{item.statusMessage}</p>}
              {project && !item.unavailable && (
                <>
                  <p>执行方式：{item.executionMode || "默认"}</p>
                  <p>入口脚本：{item.scriptPath || "无法识别，未纳入摘要"}</p>
                </>
              )}
            </>
          )}
          {project && !item.disabled && (
            <button type="button" disabled={busy} onClick={() => void changeTrust(item)}>
              {item.trusted
                ? "撤销信任"
                : item.event === "DisableClaudeHooks"
                  ? "信任此声明"
                  : "信任此 Hook"}
            </button>
          )}
        </article>
      ));
  }
  return (
    <section className="hook-settings">
      <div className="hook-settings-mode">
        <div>
          <strong>Hook 兼容模式</strong>
          <p>
            切换模式不会删除配置；旧 Rust Harness 配置需选择 Rust Harness 或两者都支持才能运行。
          </p>
        </div>
        <select
          aria-label="Hook 兼容模式"
          value={mode}
          disabled={!mode || busy}
          onChange={(e) => void changeMode(e.target.value)}
        >
          <option value="">正在加载…</option>
          <option value="claude_code">Claude Code</option>
          <option value="rust_harness">Rust Harness</option>
          <option value="both">两者都支持</option>
        </select>
      </div>
      <p className="hook-settings-help">
        支持同步命令 Hook，其他类型和不支持的字段会报告错误。项目中的关闭声明也可能停用 Claude Code
        用户 Hook。
      </p>
      <button type="button" disabled={!mode || busy} onClick={() => void refresh()}>
        刷新 Hook 配置
      </button>
      {error && <p role="alert">{error}</p>}
      <div className="hook-settings-group">
        <h3>用户配置</h3>
        <button className="hook-settings-source" type="button" onClick={() => setModal("user")}>
          <span>
            <strong>用户配置</strong>
            <small>
              <span>
                {error
                  ? "读取失败"
                  : usersLoading
                    ? "正在加载…"
                    : `${users.filter((item) => !item.diagnostic).length} 个 Hooks`}
              </span>
              {!error && !usersLoading && users.some((item) => item.diagnostic) && (
                <span> · {users.filter((item) => item.diagnostic).length} 项配置有误</span>
              )}
            </small>
          </span>
          <span>查看全部 ›</span>
        </button>
      </div>
      <div className="hook-settings-group">
        <h3>项目配置</h3>
        {visibleProjects.length > 0 && (
          <button type="button" disabled={busy} onClick={() => setModal("choose-project")}>
            添加项目 Hook
          </button>
        )}
        {anyProjectLoading && <p>正在加载项目 Hook…</p>}
        {!anyProjectLoading && displayProjects.length === 0 && <p>没有配置 Hook 的项目。</p>}
        {displayProjects.map((workspace) => {
          const result = projectResults[workspace.id];
          const entries = result?.items ?? [];
          const loading = result?.loading ?? true;
          const projectError = result?.error ?? "";
          const pending = entries.filter((entry) => !entry.disabled && !entry.trusted).length;
          return (
            <div key={workspace.id}>
              <button
                className="hook-settings-source"
                type="button"
                disabled={busy}
                onClick={() => selectProject(workspace.id)}
              >
                <span>
                  <strong>{workspace.name}</strong>
                  {hasDuplicateName(workspace) && <small>{workspace.sourcePath}</small>}
                  <small>
                    <span>
                      {projectError
                        ? "读取失败"
                        : loading
                          ? "正在加载…"
                          : `${entries.filter(isHook).length} 个 Hooks`}
                    </span>
                    {!projectError && !loading && entries.some((item) => item.diagnostic) && (
                      <span> · {entries.filter((item) => item.diagnostic).length} 项配置有误</span>
                    )}
                  </small>
                </span>
                <span>{!projectError && pending > 0 ? `${pending} 项待审核　` : ""}›</span>
              </button>
              {projectError && !(modal === "project" && selectedId === workspace.id) && (
                <p role="alert">{projectError}</p>
              )}
            </div>
          );
        })}
      </div>
      {sessionId && sessionMode !== "direct" && (
        <div className="hook-settings-group">
          <h3>当前会话执行目录</h3>
          <p>隔离副本或 worktree 的 Hook 单独审核，不继承项目源目录的信任。</p>
          <button type="button" onClick={() => setModal("session")}>
            管理当前会话执行目录 Hook
          </button>
        </div>
      )}
      {modal === "session" && sessionId && (
        <HookModal
          title="当前会话执行目录"
          close={() => {
            setModal(null);
            void refresh();
          }}
        >
          <HookTrustPanel sessionId={sessionId} manage />
        </HookModal>
      )}
      {modal === "user" && (
        <HookModal title="用户配置" close={() => setModal(null)}>
          <p>用户级 Hooks 按配置文件列出。</p>
          {error && <p role="alert">{error}</p>}
          {usersLoading && !error && <p>正在加载…</p>}
          {!usersLoading && !error && users.length === 0 && <p>没有用户 Hook。</p>}
          {list(users, false)}
        </HookModal>
      )}
      {modal === "choose-project" && (
        <HookModal title="选择项目" close={() => setModal(null)}>
          <p>选择要添加 Hook 的项目，配置将写入项目源目录。</p>
          {visibleProjects.map((workspace) => (
            <button
              className="hook-settings-source"
              type="button"
              key={workspace.id}
              onClick={() => selectProject(workspace.id)}
            >
              <span>
                <strong>{workspace.name}</strong>
                {hasDuplicateName(workspace) && <small>{workspace.sourcePath}</small>}
              </span>
            </button>
          ))}
        </HookModal>
      )}
      {modal === "project" && selectedProject && (
        <HookModal title={selectedProject.name} close={() => setModal(null)}>
          <p>
            项目源目录：<code>{selectedProject.sourcePath}</code>。副本和 worktree
            按各自执行目录单独审核。
          </p>
          <p>
            直接执行模式下命令以当前用户权限运行。入口脚本加载的其他文件和网络内容不包含在信任摘要中，请审核后再授权。
          </p>
          <details className="hook-settings-add">
            <summary>添加项目 Hook</summary>
            <div className="settings-form">
              <p>
                写入：
                <code>
                  {mode === "claude_code" ? ".claude/settings.json" : ".rh/.settings.json"}
                </code>
              </p>
              <label>
                事件
                <select aria-label="事件" value={event} onChange={(e) => setEvent(e.target.value)}>
                  {[
                    "SessionStart",
                    "UserPromptSubmit",
                    "PreToolUse",
                    "PermissionRequest",
                    "PostToolUse",
                    "PostToolUseFailure",
                    "Stop",
                    "Notification",
                    "PostToolBatch",
                  ].map((name) => (
                    <option key={name}>{name}</option>
                  ))}
                </select>
              </label>
              <label>
                匹配器
                <input
                  aria-label="匹配器"
                  value={matcher}
                  onChange={(e) => setMatcher(e.target.value)}
                  placeholder="留空匹配全部"
                />
              </label>
              <label>
                命令
                <input
                  aria-label="命令"
                  value={hookCommand}
                  onChange={(e) => setHookCommand(e.target.value)}
                />
              </label>
              <label>
                参数（JSON 数组，可选）
                <input aria-label="参数" value={args} onChange={(e) => setArgs(e.target.value)} />
              </label>
              <label>
                超时（秒，可选）
                <input
                  aria-label="超时"
                  value={timeout}
                  onChange={(e) => setTimeout(e.target.value)}
                />
              </label>
              <label>
                命令解释器
                <select
                  aria-label="命令解释器"
                  value={shell}
                  onChange={(e) => setShell(e.target.value)}
                >
                  <option value="">默认</option>
                  <option value="powershell">PowerShell</option>
                  <option value="bash">Bash</option>
                </select>
              </label>
              <button
                type="button"
                disabled={busy || projectsLoading || !hookCommand.trim()}
                onClick={() => void addHook()}
              >
                添加 Hook
              </button>
              <p>添加后仍需审核信任才能执行。</p>
            </div>
          </details>
          {projectError && <p role="alert">{projectError}</p>}
          {operationError && <p role="alert">{operationError}</p>}
          {projectsLoading && !projectError && <p>正在加载…</p>}
          {!projectsLoading && !projectError && projects.length === 0 && <p>该项目没有 Hook。</p>}
          {list(projects, true)}
        </HookModal>
      )}
    </section>
  );
}
