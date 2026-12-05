import { useState, type FormEvent } from "react";
import { desktop, errorText } from "./api";

type Ref = string | { source: "environment" | "credential"; name: string };
type Row = { key: string; source: "literal" | "environment" | "credential"; name: string };
const refRow = ([key, ref]: [string, Ref]): Row =>
  typeof ref === "string" ? { key, source: "literal", name: ref } : { key, ...ref };
type Transport =
  | {
      type: "stdio";
      command: string;
      args: string[];
      cwd?: string | null;
      env?: Record<string, Ref>;
    }
  | { type: "streamableHttp"; url: string; headers?: Record<string, Ref> };
export type ServerConfig = {
  id: string;
  enabled: boolean;
  transport: Transport;
  startupTimeoutSecs?: number;
  toolTimeoutSecs?: number;
  enabledTools?: string[] | null;
  disabledTools?: string[];
};
export type Scope = { kind: "global" } | { kind: "project"; workspaceId: string };

type Entry = { scope: Scope; config: ServerConfig; trusted: boolean };
const blank = (): ServerConfig => ({
  id: "",
  enabled: true,
  transport: { type: "streamableHttp", url: "", headers: {} },
  startupTimeoutSecs: 30,
  toolTimeoutSecs: 60,
  enabledTools: null,
  disabledTools: [],
});
const object = (v: unknown): v is Record<string, unknown> =>
  !!v && typeof v === "object" && !Array.isArray(v);
function keys(value: Record<string, unknown>, allowed: string[]) {
  const unknown = Object.keys(value).filter((k) => !allowed.includes(k));
  if (unknown.length) throw new Error(`不支持的字段：${unknown.join(", ")}`);
}
function refs(value: unknown): Record<string, Ref> {
  if (value === undefined) return {};
  if (!object(value)) throw new Error("环境变量或请求头必须是对象。");
  const result: Record<string, Ref> = Object.create(null);
  for (const [key, v] of Object.entries(value)) {
    if (typeof v !== "string") throw new Error(`环境变量或请求头 ${key} 必须是字符串。`);
    result[key] = v;
  }
  return result;
}
function stringArray(v: unknown, name: string): string[] {
  if (!Array.isArray(v) || !v.every((x) => typeof x === "string"))
    throw new Error(`${name}必须是字符串数组。`);
  return v;
}
function parseServer(value: unknown, id: string): ServerConfig {
  if (!object(value)) throw new Error("服务器配置必须是 JSON 对象。");
  const type = value.type === undefined ? ("command" in value ? "stdio" : "http") : value.type;
  if (type !== "stdio" && type !== "streamable-http" && type !== "http")
    throw new Error("不支持的传输方式。");
  keys(
    value,
    type === "stdio" ? ["type", "command", "args", "cwd", "env"] : ["type", "url", "headers"],
  );
  let transport: Transport;
  if (type === "stdio") {
    if (typeof value.command !== "string" || !value.command.trim())
      throw new Error("可执行程序必须是字符串且不能为空。");
    if (value.cwd !== undefined && typeof value.cwd !== "string")
      throw new Error("工作目录必须是字符串。");
    transport = {
      type: "stdio",
      command: value.command,
      args: value.args === undefined ? [] : stringArray(value.args, "启动参数"),
      cwd: value.cwd as string | null | undefined,
      env: refs(value.env),
    };
  } else {
    if (typeof value.url !== "string" || !value.url.trim())
      throw new Error("服务器地址必须是非空字符串。");
    if (!value.url.includes("${")) {
      let url: URL;
      try {
        url = new URL(value.url);
      } catch {
        throw new Error("服务器地址无效。");
      }
      if (!["http:", "https:"].includes(url.protocol) || url.username || url.password)
        throw new Error("服务器地址必须使用 HTTP 或 HTTPS，且不能包含登录凭据。");
    }
    transport = { type: "streamableHttp", url: value.url, headers: refs(value.headers) };
  }
  return { ...blank(), id, transport };
}
function parseImport(raw: string): Record<string, ServerConfig> {
  const value: unknown = JSON.parse(raw);
  if (!object(value)) throw new Error("配置必须是 JSON 对象。");
  if ("mcpServers" in value) {
    keys(value, ["mcpServers"]);
    if (!object(value.mcpServers) || !Object.keys(value.mcpServers).length)
      throw new Error("mcpServers 必须包含服务器。");
    return Object.fromEntries(
      Object.entries(value.mcpServers).map(([id, v]) => {
        if (
          !/^[A-Za-z0-9_-]{1,100}$/.test(id) ||
          [
            "__proto__",
            "__defineGetter__",
            "__defineSetter__",
            "__lookupGetter__",
            "__lookupSetter__",
          ].includes(id) ||
          [
            "webagent",
            "claude-code-remote",
            "hearthbot",
            "remote-devices",
            "claude_ai",
            "ccr-email",
            "workspace",
            "computer-use",
            "claude-device",
            "claude-in-chrome",
            "Claude_in_Chrome",
            "Claude_Preview",
            "Claude_Browser",
          ].includes(id.split("__", 1)[0])
        )
          throw new Error("服务器标识无效。");
        if (object(v) && "transport" in v) throw new Error("不支持本系统 JSON 格式。");
        return [id, parseServer(v, id)];
      }),
    );
  }
  throw new Error("配置必须包含 mcpServers 对象。");
}

export function McpEditor({
  entry,
  workspaceId,
  busy,
  onSave,
  onCancel,
}: {
  entry?: Entry;
  workspaceId: string;
  busy: boolean;
  onSave: (scope: Scope, config: ServerConfig, create: boolean) => Promise<void>;
  onCancel: () => void;
}) {
  const [config, setConfig] = useState<ServerConfig>(() => entry?.config ?? blank());
  const [scope, setScope] = useState<Scope>(() => entry?.scope ?? { kind: "global" });
  const [args, setArgs] = useState(() =>
    JSON.stringify(config.transport.type === "stdio" ? config.transport.args : []),
  );
  const [allow, setAllow] = useState(() => JSON.stringify(config.enabledTools ?? null));
  const [deny, setDeny] = useState(() => JSON.stringify(config.disabledTools ?? []));
  const [raw, setRaw] = useState("");
  const [imports, setImports] = useState<Record<string, ServerConfig>>({});
  const [selected, setSelected] = useState("");
  const [error, setError] = useState("");
  const [rows, setRows] = useState(() =>
    Object.entries(
      config.transport.type === "stdio"
        ? (config.transport.env ?? {})
        : (config.transport.headers ?? {}),
    ).map(refRow),
  );
  function load(c: ServerConfig) {
    setConfig(c);
    setArgs(JSON.stringify(c.transport.type === "stdio" ? c.transport.args : []));
    setAllow(JSON.stringify(c.enabledTools ?? null));
    setDeny(JSON.stringify(c.disabledTools ?? []));
    setRows(
      Object.entries(
        c.transport.type === "stdio" ? (c.transport.env ?? {}) : (c.transport.headers ?? {}),
      ).map(refRow),
    );
  }
  async function submit(e: FormEvent) {
    e.preventDefault();
    setError("");
    try {
      const allowed: unknown = JSON.parse(allow),
        denied: unknown = JSON.parse(deny);
      const map: Record<string, Ref> = Object.create(null);
      for (const row of rows) {
        if (
          !row.key.trim() ||
          (row.source !== "literal" && !row.name.trim()) ||
          Object.hasOwn(map, row.key)
        )
          throw new Error("引用名称不能为空或重复。");
        map[row.key] = row.source === "literal" ? row.name : { source: row.source, name: row.name };
      }
      const transport: Transport =
        config.transport.type === "stdio"
          ? { ...config.transport, args: stringArray(JSON.parse(args), "启动参数"), env: map }
          : { ...config.transport, headers: map };
      const final = {
        ...config,
        transport,
        enabledTools: allowed === null ? null : stringArray(allowed, "允许工具"),
        disabledTools: stringArray(denied, "禁止工具"),
      };
      await onSave(scope, final, !entry);
    } catch (e) {
      setError(errorText(e));
    }
  }
  return (
    <form className="settings-form mcp-editor" onSubmit={(e) => void submit(e)}>
      <h4>{entry ? "编辑服务器" : "添加服务器"}</h4>
      {!entry && (
        <details>
          <summary>从 JSON 导入</summary>
          <label>
            导入服务器 JSON
            <textarea
              spellCheck={false}
              value={raw}
              onChange={(e) => {
                setRaw(e.target.value);
                setImports({});
                setSelected("");
              }}
            />
          </label>
          <button
            type="button"
            onClick={() => {
              try {
                const parsed = parseImport(raw);
                setImports(parsed);
                setSelected(Object.keys(parsed)[0]);
                setError("");
              } catch (e) {
                setImports({});
                setSelected("");
                setError(e instanceof SyntaxError ? "JSON 语法无效。" : errorText(e));
              }
            }}
          >
            解析 JSON
          </button>
          {selected && (
            <>
              <label>
                选择导入的服务器
                <select value={selected} onChange={(e) => setSelected(e.target.value)}>
                  {Object.keys(imports).map((k) => (
                    <option key={k} value={k}>
                      {k}
                    </option>
                  ))}
                </select>
              </label>
              <button
                type="button"
                onClick={() => {
                  load(imports[selected]);
                  setError("");
                }}
              >
                导入所选服务器
              </button>
            </>
          )}
        </details>
      )}
      {error && (
        <p role="alert" className="inline-error">
          {error}
        </p>
      )}
      <label>
        配置范围
        <select
          value={scope.kind}
          disabled={busy || !!entry}
          onChange={(e) =>
            setScope(
              e.target.value === "project" ? { kind: "project", workspaceId } : { kind: "global" },
            )
          }
        >
          <option value="global">全局</option>
          <option value="project" disabled={!workspaceId}>
            当前项目
          </option>
        </select>
      </label>
      <label>
        服务器标识
        <input
          required
          value={config.id}
          disabled={busy || !!entry}
          onChange={(e) => setConfig({ ...config, id: e.target.value })}
          placeholder="字母、数字、连字符或下划线"
        />
      </label>
      <label>
        配置传输方式
        <select
          value={config.transport.type}
          disabled={busy}
          onChange={(e) => {
            const transport: Transport =
              e.target.value === "stdio"
                ? { type: "stdio", command: "", args: [], env: {} }
                : { type: "streamableHttp", url: "", headers: {} };
            setConfig({ ...config, transport });
            setRows([]);
          }}
        >
          <option value="streamableHttp">Streamable HTTP</option>
          <option value="stdio">本地 stdio 进程</option>
        </select>
      </label>
      {config.transport.type === "stdio" ? (
        <>
          <label>
            配置可执行程序
            <input
              required
              value={config.transport.command}
              onChange={(e) =>
                setConfig({
                  ...config,
                  transport: {
                    ...(config.transport as Extract<Transport, { type: "stdio" }>),
                    command: e.target.value,
                  },
                })
              }
            />
          </label>
          <label>
            配置启动参数（JSON 字符串数组）
            <input value={args} onChange={(e) => setArgs(e.target.value)} />
          </label>
          <label>
            工作目录（执行根内相对路径）
            <input
              value={config.transport.cwd ?? ""}
              onChange={(e) =>
                setConfig({
                  ...config,
                  transport: {
                    ...(config.transport as Extract<Transport, { type: "stdio" }>),
                    cwd: e.target.value || null,
                  },
                })
              }
            />
          </label>
        </>
      ) : (
        <label>
          配置服务器地址
          <input
            required
            type="text"
            value={config.transport.url}
            onChange={(e) =>
              setConfig({
                ...config,
                transport: {
                  ...(config.transport as Extract<Transport, { type: "streamableHttp" }>),
                  url: e.target.value,
                },
              })
            }
          />
        </label>
      )}
      <fieldset>
        <legend>{config.transport.type === "stdio" ? "环境变量" : "请求头"}</legend>
        <p className="muted">可以填写字符串、环境变量模板或系统凭据引用；明文会保存在本机。</p>
        {rows.map((row, index) => (
          <div key={index}>
            <label>
              名称
              <input
                value={row.key}
                onChange={(e) =>
                  setRows(rows.map((r, i) => (i === index ? { ...r, key: e.target.value } : r)))
                }
              />
            </label>
            <label>
              引用类型
              <select
                value={row.source}
                onChange={(e) =>
                  setRows(
                    rows.map((r, i) =>
                      i === index ? { ...r, source: e.target.value as Row["source"] } : r,
                    ),
                  )
                }
              >
                <option value="literal">字符串或变量模板</option>
                <option value="environment">环境变量</option>
                <option value="credential">系统凭据</option>
              </select>
            </label>
            <label>
              {row.source === "literal" ? "值或变量模板" : "引用名称"}
              <input
                value={row.name}
                onChange={(e) =>
                  setRows(rows.map((r, i) => (i === index ? { ...r, name: e.target.value } : r)))
                }
              />
            </label>
            <button type="button" onClick={() => setRows(rows.filter((_, i) => i !== index))}>
              移除引用
            </button>
          </div>
        ))}
        <button
          type="button"
          onClick={() => setRows([...rows, { key: "", source: "environment", name: "" }])}
        >
          添加引用
        </button>
      </fieldset>
      <label>
        启动超时（秒）
        <input
          type="number"
          required
          min={1}
          max={3600}
          value={config.startupTimeoutSecs ?? 30}
          onChange={(e) => setConfig({ ...config, startupTimeoutSecs: Number(e.target.value) })}
        />
      </label>
      <label>
        工具调用超时（秒）
        <input
          type="number"
          required
          min={1}
          max={3600}
          value={config.toolTimeoutSecs ?? 60}
          onChange={(e) => setConfig({ ...config, toolTimeoutSecs: Number(e.target.value) })}
        />
      </label>
      <label>
        允许工具（JSON 数组，null 表示全部）
        <input value={allow} onChange={(e) => setAllow(e.target.value)} />
      </label>
      <label>
        禁止工具（JSON 数组）
        <input value={deny} onChange={(e) => setDeny(e.target.value)} />
      </label>
      <label className="mcp-enabled">
        <input
          type="checkbox"
          checked={config.enabled}
          onChange={(e) => setConfig({ ...config, enabled: e.target.checked })}
        />
        启用服务器
      </label>
      <button className="primary" disabled={busy || !desktop()}>
        保存服务器配置
      </button>
      <button type="button" disabled={busy} onClick={onCancel}>
        取消
      </button>
    </form>
  );
}
