import { useEffect, useState } from "react";
import { command, errorText } from "./api";

type Hook = {
  digest: string;
  source: string;
  event: string;
  matcher: string | null;
  command: string;
  args: string[] | null;
  executionMode?: string;
  scriptPath: string | null;
  scriptBound: boolean;
  trusted: boolean;
};

export function HookTrustPanel({
  sessionId,
  onComplete,
  manage = false,
}: {
  sessionId: string;
  onComplete?: () => void;
  manage?: boolean;
}) {
  const [entries, setEntries] = useState<Hook[]>([]);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [mode, setMode] = useState<string | null>(null);
  const [event, setEvent] = useState("PreToolUse");
  const [matcher, setMatcher] = useState("");
  const [hookCommand, setHookCommand] = useState("");
  const [args, setArgs] = useState("");
  const [timeout, setTimeout] = useState("");
  const [shell, setShell] = useState("");
  useEffect(() => {
    if (manage)
      void command<string>("hooks_compatibility_get")
        .then(setMode)
        .catch((e) => setError(errorText(e)));
  }, [manage]);
  useEffect(() => {
    let active = true;
    setEntries([]);
    setError("");
    if (sessionId)
      void command<Hook[]>("hooks_project_review", { sessionId })
        .then((items) => {
          if (active) setEntries(items);
        })
        .catch((e) => {
          if (active) setError(errorText(e));
        });
    return () => {
      active = false;
    };
  }, [sessionId]);

  async function change(entry: Hook) {
    setBusy(true);
    setError("");
    try {
      await command(entry.trusted ? "hooks_project_revoke" : "hooks_project_trust", {
        sessionId,
        digest: entry.digest,
      });
      const updated = await command<Hook[]>("hooks_project_review", { sessionId });
      setEntries(updated);
      if (!entry.trusted && updated.every((item) => item.trusted)) onComplete?.();
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(false);
    }
  }

  async function changeMode(next: string) {
    setBusy(true);
    setError("");
    try {
      await command("hooks_compatibility_set", { mode: next });
      setMode(next);
      if (sessionId) setEntries(await command<Hook[]>("hooks_project_review", { sessionId }));
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(false);
    }
  }

  async function addHook() {
    setBusy(true);
    setError("");
    try {
      let parsedArgs: string[] | undefined;
      if (args.trim()) {
        const value: unknown = JSON.parse(args);
        if (!Array.isArray(value) || !value.every((item) => typeof item === "string"))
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
      setEntries(await command<Hook[]>("hooks_project_review", { sessionId }));
      setHookCommand("");
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <section>
      {manage && (
        <div className="settings-form">
          <label>
            Hook 兼容模式
            <select
              aria-label="Hook 兼容模式"
              value={mode ?? ""}
              disabled={!mode || busy}
              onChange={(e) => void changeMode(e.target.value)}
            >
              {!mode && <option value="">正在加载…</option>}
              <option value="claude_code">Claude Code</option>
              <option value="rust_harness">Rust Harness</option>
              <option value="both">两者都支持</option>
            </select>
          </label>
          <p>
            切换模式不会删除配置；现有 Rust Harness 配置需选择 Rust Harness
            或两者都支持才能运行。支持同步命令 Hook，其他类型和不支持的字段会报告错误。
          </p>
          {mode && sessionId && (
            <>
              <h3>添加项目 Hook</h3>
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
                  ].map((item) => (
                    <option key={item}>{item}</option>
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
                <input
                  aria-label="参数"
                  value={args}
                  onChange={(e) => setArgs(e.target.value)}
                  placeholder={'例如 ["-File", "check.ps1"]'}
                />
              </label>
              <label>
                超时（秒，可选）
                <input
                  aria-label="超时"
                  value={timeout}
                  onChange={(e) => setTimeout(e.target.value)}
                  inputMode="numeric"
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
            </>
          )}
        </div>
      )}
      {!sessionId && <p>请选择项目会话后审核其 Hook。</p>}
      {error && <p role="alert">{error}</p>}
      {sessionId && (
        <>
          <p>
            直接执行模式下命令以当前用户权限运行。入口脚本加载的其他文件和网络内容不包含在信任摘要中，请审核后再授权。
          </p>
          {!error && entries.length === 0 && <p>当前会话没有项目 Hook。</p>}
          {entries.map((entry) => (
            <article key={entry.digest}>
              <h3>
                {entry.event === "DisableClaudeHooks" ? "关闭 Claude Code Hook" : entry.event} ·{" "}
                {entry.trusted ? "已信任" : "等待审核"}
              </h3>
              <p>来源：{entry.source}</p>
              {entry.event === "DisableClaudeHooks" ? (
                <p>
                  此声明会关闭 Claude Code 用户级和项目级 Hook，不影响 Rust Harness 和插件 Hook。
                </p>
              ) : (
                <>
                  <p>匹配：{entry.matcher || "全部"}</p>
                  {entry.executionMode && (
                    <p>
                      执行方式：
                      {entry.executionMode === "direct"
                        ? "直接执行"
                        : entry.executionMode === "bash"
                          ? "Bash"
                          : "PowerShell"}
                    </p>
                  )}
                  <p>
                    命令：<code>{entry.command}</code>
                  </p>
                  {entry.args && (
                    <p>
                      参数：<code>{JSON.stringify(entry.args)}</code>
                    </p>
                  )}
                  <p>入口脚本：{entry.scriptPath || "无法识别，未纳入摘要"}</p>
                </>
              )}
              <button disabled={busy} onClick={() => void change(entry)}>
                {entry.trusted
                  ? "撤销信任"
                  : entry.event === "DisableClaudeHooks"
                    ? "信任此声明"
                    : "信任此 Hook"}
              </button>
            </article>
          ))}
        </>
      )}
    </section>
  );
}
