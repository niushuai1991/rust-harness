import { useEffect, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { command, errorText } from "./api";

type Hook = {
  source: string;
  sourceKind: "rust_harness" | "claude_code";
  event: string;
  matcher: string | null;
  command: string;
  args: string[] | null;
  disabled: boolean;
  diagnostic?: boolean;
  unavailable?: boolean;
  digest?: string;
  trusted?: boolean;
  executionMode?: string;
  scriptPath?: string | null;
};
const sourceRank = (item: Hook) => (item.sourceKind === "claude_code" ? 1 : 0);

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

export function HookSettingsPanel({
  sessionId,
  projectName,
}: {
  sessionId: string;
  projectName: string;
}) {
  const [mode, setMode] = useState("");
  const [users, setUsers] = useState<Hook[]>([]),
    [projects, setProjects] = useState<Hook[]>([]);
  const [error, setError] = useState(""),
    [projectError, setProjectError] = useState("");
  const [operationError, setOperationError] = useState("");
  const [usersLoading, setUsersLoading] = useState(true),
    [projectsLoading, setProjectsLoading] = useState(true);
  const [revision, setRevision] = useState(0);
  const [busy, setBusy] = useState(false),
    [modal, setModal] = useState<"user" | "project" | null>(null);
  const [event, setEvent] = useState("PreToolUse"),
    [matcher, setMatcher] = useState(""),
    [hookCommand, setHookCommand] = useState("");
  const [args, setArgs] = useState(""),
    [timeout, setTimeout] = useState(""),
    [shell, setShell] = useState("");
  useEffect(() => {
    void command<string>("hooks_compatibility_get")
      .then(setMode)
      .catch((e) => setError(errorText(e)));
  }, []);
  useEffect(() => {
    if (!mode) return;
    let active = true;
    setUsers([]);
    setProjects([]);
    setError("");
    setProjectError("");
    setOperationError("");
    setUsersLoading(true);
    setProjectsLoading(true);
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
    if (sessionId)
      void command<Hook[]>("hooks_project_list", { sessionId })
        .then((items) => {
          if (active) setProjects(items);
        })
        .catch((e) => {
          if (active) setProjectError(errorText(e));
        })
        .finally(() => {
          if (active) setProjectsLoading(false);
        });
    return () => {
      active = false;
    };
  }, [mode, sessionId, revision]);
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
  async function refreshProjects() {
    try {
      setProjects(await command<Hook[]>("hooks_project_list", { sessionId }));
      setProjectError("");
    } catch (e) {
      setProjectError(errorText(e));
    }
  }
  async function changeTrust(item: Hook) {
    setBusy(true);
    setOperationError("");
    try {
      await command(item.trusted ? "hooks_project_revoke" : "hooks_project_trust", {
        sessionId,
        digest: item.digest,
      });
      await refreshProjects();
    } catch (e) {
      setOperationError(errorText(e));
    } finally {
      setBusy(false);
    }
  }
  async function addHook() {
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
      await command("hooks_project_add", {
        sessionId,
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
      await refreshProjects();
      setHookCommand("");
    } catch (e) {
      setOperationError(errorText(e));
    } finally {
      setBusy(false);
    }
  }
  const pending = projects.filter((entry) => !entry.disabled && !entry.trusted).length;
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
        {sessionId ? (
          <>
            <button
              className="hook-settings-source"
              type="button"
              onClick={() => setModal("project")}
            >
              <span>
                <strong>{projectName || "当前项目"}</strong>
                <small>
                  <span>
                    {projectError
                      ? "读取失败"
                      : projectsLoading
                        ? "正在加载…"
                        : `${projects.filter((item) => !item.diagnostic).length} 个 Hooks`}
                  </span>
                  {!projectError &&
                    !projectsLoading &&
                    projects.some((item) => item.diagnostic) && (
                      <span> · {projects.filter((item) => item.diagnostic).length} 项配置有误</span>
                    )}
                </small>
              </span>
              <span>{!projectError && pending > 0 ? `${pending} 项待审核　` : ""}›</span>
            </button>
            {projectError && modal !== "project" && <p role="alert">{projectError}</p>}
          </>
        ) : (
          <p>请选择项目会话后查看项目配置。</p>
        )}
      </div>
      {modal === "user" && (
        <HookModal title="用户配置" close={() => setModal(null)}>
          <p>用户级 Hooks 按配置文件列出。</p>
          {error && <p role="alert">{error}</p>}
          {usersLoading && !error && <p>正在加载…</p>}
          {!usersLoading && !error && users.length === 0 && <p>没有用户 Hook。</p>}
          {list(users, false)}
        </HookModal>
      )}
      {modal === "project" && (
        <HookModal title={projectName || "当前项目"} close={() => setModal(null)}>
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
                disabled={busy || !hookCommand.trim()}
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
          {!projectsLoading && !projectError && projects.length === 0 && (
            <p>当前会话没有项目 Hook。</p>
          )}
          {list(projects, true)}
        </HookModal>
      )}
    </section>
  );
}
