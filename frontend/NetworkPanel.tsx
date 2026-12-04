import { useEffect, useRef, useState } from "react";
import { command, desktop, errorText } from "./api";
import type { ProxyMode, ProxySettings } from "./types";

const MODES: { id: ProxyMode; name: string; description: string }[] = [
  {
    id: "direct",
    name: "不使用代理",
    description: "模型与账号请求全部直连；忽略环境变量与系统代理设置。",
  },
  {
    id: "system",
    name: "跟随系统",
    description: "使用环境变量与操作系统代理设置（Windows 为 Internet 选项）；系统未配置时直连。",
  },
  {
    id: "custom",
    name: "自定义",
    description: "为模型与 ChatGPT 账号请求固定使用下方代理地址。",
  },
];

export function NetworkPanel() {
  const [settings, setSettings] = useState<ProxySettings | null>(null);
  const [urlText, setUrlText] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [status, setStatus] = useState("");
  // 最近一次确认（加载成功或保存成功）的设置；保存失败时按它回滚。
  const confirmed = useRef<ProxySettings | null>(null);
  useEffect(() => {
    command<ProxySettings>("proxy_settings_get")
      .then((value) => {
        confirmed.current = value;
        setSettings(value);
        setUrlText(value.url);
      })
      .catch((e) => setError(errorText(e)));
  }, []);
  const save = (next: ProxySettings) => {
    if (!desktop()) {
      setError("需要桌面宿主：请使用 Rust Harness 桌面应用打开。");
      return;
    }
    const previous = confirmed.current;
    setSettings(next);
    setError(null);
    setStatus("");
    command("proxy_settings_set", { settings: next })
      .then(() => {
        confirmed.current = next;
        setStatus("代理设置已保存，下一回合起生效。");
      })
      .catch((e) => {
        setError(errorText(e));
        if (previous) {
          setSettings(previous);
          setUrlText(previous.url);
        }
      });
  };
  const chooseMode = (mode: ProxyMode) => {
    if (!settings) return;
    if (mode === "custom") {
      if (!settings.url.trim()) {
        setSettings({ ...settings, mode });
        setError(null);
        setStatus("请填写代理地址后保存。");
        return;
      }
      save({ mode, url: settings.url.trim() });
      return;
    }
    save({ mode, url: "" });
  };
  const applyUrl = () => {
    if (!settings) return;
    const url = urlText.trim();
    if (!url) {
      setError("请填写代理地址，例如 http://127.0.0.1:7890 或 socks5://127.0.0.1:1080。");
      return;
    }
    save({ mode: "custom", url });
  };
  if (!settings)
    return (
      <div className="settings-example-list" aria-busy="true">
        {error ? (
          <p className="muted" role="alert">
            {error}
          </p>
        ) : (
          <p className="muted">正在加载代理设置…</p>
        )}
      </div>
    );
  return (
    <div className="settings-example-list settings-performance-list">
      {MODES.map((mode) => (
        <article className="settings-example-item" key={mode.id}>
          <span className="settings-example-copy">
            <strong>{mode.name}</strong>
            <small>{mode.description}</small>
          </span>
          <button
            type="button"
            role="radio"
            aria-checked={settings.mode === mode.id}
            aria-label={mode.name}
            className={`perf-toggle${settings.mode === mode.id ? " on" : ""}`}
            disabled={!desktop()}
            onClick={() => chooseMode(mode.id)}
          >
            <span className="perf-toggle-knob" />
          </button>
        </article>
      ))}
      {settings.mode === "custom" && (
        <article className="settings-example-item">
          <span className="settings-example-copy">
            <strong>代理地址</strong>
            <small>支持 http(s):// 与 socks5:// 地址，例如 http://127.0.0.1:7890。</small>
          </span>
          <input
            type="text"
            aria-label="自定义代理地址"
            value={urlText}
            placeholder="http://127.0.0.1:7890"
            onChange={(e) => setUrlText(e.target.value)}
            onBlur={applyUrl}
            onKeyDown={(e) => {
              if (e.key === "Enter") {
                e.preventDefault();
                applyUrl();
              }
            }}
          />
        </article>
      )}
      {status && (
        <p className="muted" role="status">
          {status}
        </p>
      )}
      {error && (
        <p className="muted" role="alert">
          {error}
        </p>
      )}
    </div>
  );
}
