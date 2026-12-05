import { useEffect, useState } from "react";
import { command, errorText } from "./api";

type Server = {
  id: string;
  command: string;
  args: string[];
  extensions: string[];
  initializationOptions: unknown;
};
type Settings = { enabled: boolean; servers: Server[] };
type Status = {
  workspaceId: string;
  serverId: string;
  running: boolean;
  documents: number;
  diagnostics: number;
  scopeId?: string;
  executionRoot?: string;
  error?: string;
  state?: string;
};

export function LspPanel({ workspaceId }: { workspaceId: string }) {
  const [settings, setSettings] = useState<Settings | null>(null);
  const [status, setStatus] = useState<Status[]>([]);
  const [error, setError] = useState("");
  const [jsonText, setJsonText] = useState("");
  const [draft, setDraft] = useState<{
    originalId?: string;
    id: string;
    command: string;
    extensions: string;
    args: string;
    options: string;
  } | null>(null);
  const refresh = () =>
    command<Status[]>("lsp_status", { workspaceId: workspaceId || null })
      .then(setStatus)
      .catch((e) => setError(errorText(e)));
  useEffect(() => {
    command<Settings>("lsp_settings_get")
      .then((value) => {
        setSettings(value);
        setJsonText(JSON.stringify(value.servers, null, 2));
      })
      .catch((e) => setError(errorText(e)));
    void refresh();
    const timer = window.setInterval(() => void refresh(), 2000);
    return () => window.clearInterval(timer);
  }, [workspaceId]);
  const save = async (next: Settings) => {
    try {
      await command("lsp_settings_set", next);
      const normalized = {
        ...next,
        servers: next.servers.map((server) => ({
          ...server,
          args: server.args ?? [],
          extensions: server.extensions ?? [],
          initializationOptions: server.initializationOptions ?? null,
        })),
      };
      setSettings(normalized);
      setJsonText(JSON.stringify(normalized.servers, null, 2));
      setError("");
      await refresh();
      return true;
    } catch (e) {
      setError(errorText(e));
      return false;
    }
  };
  if (!settings) return <p>{error || "正在加载语言服务器设置…"}</p>;
  return (
    <div className="settings-example-list lsp-panel">
      <article className="settings-example-item">
        <span className="settings-example-copy">
          <strong>启用 LSP</strong>
          <small>启用源码导航和编辑后诊断。</small>
        </span>
        <button
          type="button"
          role="switch"
          aria-label="启用 LSP"
          aria-checked={settings.enabled}
          className={`perf-toggle${settings.enabled ? " on" : ""}`}
          onClick={() => void save({ ...settings, enabled: !settings.enabled })}
        >
          <span className="perf-toggle-knob" />
        </button>
      </article>
      <button
        type="button"
        onClick={() =>
          setDraft({ id: "", command: "", extensions: "", args: "[]", options: "null" })
        }
      >
        添加服务器
      </button>
      {draft && (
        <form
          className="settings-form lsp-editor"
          onSubmit={(event) => {
            event.preventDefault();
            try {
              const args: unknown = JSON.parse(draft.args);
              if (!Array.isArray(args) || args.some((arg) => typeof arg !== "string"))
                throw new Error("参数必须是字符串数组");
              const server: Server = {
                id: draft.id.trim(),
                command: draft.command.trim(),
                extensions: draft.extensions
                  .split(",")
                  .map((ext) => ext.trim().replace(/^\./, ""))
                  .filter(Boolean),
                args,
                initializationOptions: JSON.parse(draft.options),
              };
              if (!server.id || !server.command) throw new Error("请填写服务器标识和启动命令");
              if (
                settings.servers.some(
                  (existing) => existing.id === server.id && existing.id !== draft.originalId,
                )
              )
                throw new Error("服务器标识重复");
              const servers = settings.servers.filter(
                (existing) => existing.id !== draft.originalId,
              );
              void save({ ...settings, servers: [...servers, server] }).then((ok) => {
                if (ok) setDraft(null);
              });
            } catch (e) {
              setError(errorText(e));
            }
          }}
        >
          <label>
            服务器标识
            <input
              aria-label="服务器标识"
              value={draft.id}
              onChange={(e) => setDraft({ ...draft, id: e.target.value })}
            />
          </label>
          <label>
            启动命令
            <input
              aria-label="启动命令"
              value={draft.command}
              onChange={(e) => setDraft({ ...draft, command: e.target.value })}
            />
          </label>
          <label>
            文件扩展名
            <input
              aria-label="文件扩展名"
              value={draft.extensions}
              onChange={(e) => setDraft({ ...draft, extensions: e.target.value })}
              placeholder="例如 rs,ts"
            />
          </label>
          <label>
            启动参数（JSON 数组）
            <input
              aria-label="启动参数"
              value={draft.args}
              onChange={(e) => setDraft({ ...draft, args: e.target.value })}
            />
          </label>
          <label>
            初始化选项（JSON）
            <textarea
              aria-label="初始化选项"
              spellCheck={false}
              value={draft.options}
              onChange={(e) => setDraft({ ...draft, options: e.target.value })}
            />
          </label>
          <button type="submit">保存服务器</button>
          <button type="button" onClick={() => setDraft(null)}>
            取消
          </button>
        </form>
      )}
      <label className="lsp-json-label">
        服务器配置（JSON）
        <textarea
          aria-label="服务器配置"
          rows={14}
          spellCheck={false}
          value={jsonText}
          onChange={(e) => setJsonText(e.target.value)}
        />
      </label>
      <button
        type="button"
        onClick={() => {
          try {
            const servers: unknown = JSON.parse(jsonText);
            if (!Array.isArray(servers)) throw new Error("服务器配置必须是数组");
            void save({ ...settings, servers: servers as Server[] });
          } catch (e) {
            setError(errorText(e));
          }
        }}
      >
        保存服务器配置
      </button>
      {settings.servers.map((server) => (
        <article className="settings-example-item" key={server.id}>
          <span className="settings-example-copy">
            <strong>{server.id}</strong>
            <small>
              {settings.enabled
                ? status.some((s) => s.serverId === server.id && s.running)
                  ? "运行中"
                  : "未启动"
                : "已禁用"}
            </small>
          </span>
          <input aria-label={`${server.id} 命令`} value={server.command} readOnly />
          <button
            type="button"
            aria-label={`编辑 ${server.id}`}
            onClick={() =>
              setDraft({
                originalId: server.id,
                id: server.id,
                command: server.command,
                extensions: server.extensions.join(","),
                args: JSON.stringify(server.args),
                options: JSON.stringify(server.initializationOptions),
              })
            }
          >
            编辑
          </button>
          <button
            type="button"
            aria-label={`删除 ${server.id}`}
            onClick={() =>
              void save({
                ...settings,
                servers: settings.servers.filter((item) => item.id !== server.id),
              })
            }
          >
            删除
          </button>
        </article>
      ))}
      {status.map((entry) => (
        <article className="settings-example-item" key={`${entry.scopeId}-${entry.serverId}`}>
          <span className="settings-example-copy">
            <strong>
              {entry.serverId}:{" "}
              {entry.state === "starting"
                ? "启动中"
                : entry.running
                  ? "运行中"
                  : entry.error
                    ? "启动失败"
                    : "已停止"}
            </strong>
            <small>{entry.executionRoot}</small>
            {entry.error && <small>{entry.error}</small>}
            <small>重启后将在下次使用时启动。</small>
          </span>
          {entry.scopeId && (
            <button
              type="button"
              aria-label={`重启 ${entry.serverId}`}
              onClick={() => {
                void command("lsp_restart_at", {
                  workspaceId: entry.workspaceId,
                  scopeId: entry.scopeId,
                  serverId: entry.serverId,
                })
                  .then(refresh)
                  .catch((e) => setError(errorText(e)));
              }}
            >
              重启
            </button>
          )}
        </article>
      ))}
      {error && <p role="alert">{error}</p>}
    </div>
  );
}
