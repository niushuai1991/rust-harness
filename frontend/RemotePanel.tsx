// 手机连接面板：中转服务器配置、桥接状态与扫码配对入口（仅桌面模式生效）。
import { useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import QRCode from "qrcode";
import { command, desktop, errorText } from "./api";
import type { RemoteStatus } from "./types";

const STATUS_LABEL: { [state in RemoteStatus["state"]]: string } = {
  disabled: "未启用",
  connecting: "正在连接服务器",
  waitingPair: "等待手机扫码",
  paired: "已配对",
  reconnecting: "重连中",
  error: "连接异常",
};

export function RemotePanel() {
  const [status, setStatus] = useState<RemoteStatus | null>(null);
  const [serverUrl, setServerUrl] = useState("");
  const [enabled, setEnabled] = useState(false);
  const [qrSvg, setQrSvg] = useState("");
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const [saving, setSaving] = useState(false);
  const serverUrlInitialized = useRef(false);

  useEffect(() => {
    if (!desktop()) return;
    let disposed = false;
    const stops: Array<() => void> = [];
    command<RemoteStatus>("remote_status")
      .then((s) => {
        if (disposed) return;
        setStatus(s);
        if (!serverUrlInitialized.current && s.state !== "disabled") {
          setServerUrl(s.server);
          setEnabled(true);
        }
        serverUrlInitialized.current = true;
      })
      .catch(() => {});
    listen<RemoteStatus>("remote-state", (event) => {
      if (disposed) return;
      setStatus(event.payload);
      serverUrlInitialized.current = true;
    })
      .then((un) => {
        if (disposed) un();
        else stops.push(un);
      })
      .catch(() => {});
    return () => {
      disposed = true;
      stops.forEach((stop) => stop());
    };
  }, []);

  // 等待扫码时把配对链接渲染成二维码（本地生成，无外部请求）。
  useEffect(() => {
    const qr = status?.state === "waitingPair" ? status.qr : "";
    if (!qr) {
      setQrSvg("");
      return;
    }
    QRCode.toString(qr, { type: "svg", margin: 1, width: 208 })
      .then((svg) => setQrSvg(svg))
      .catch(() => setQrSvg(""));
  }, [status]);

  async function save(enabledNext: boolean) {
    setSaving(true);
    setError("");
    setNotice("");
    try {
      const url = serverUrl.trim();
      if (enabledNext && !/^https?:\/\/|^wss?:\/\//i.test(url))
        throw new Error("服务器地址需以 https:// 或 http:// 开头");
      await command("remote_configure", { serverUrl: url, enabled: enabledNext });
      setEnabled(enabledNext);
      setNotice(enabledNext ? "已保存，桥接正在连接。" : "已停用手机连接。");
    } catch (e) {
      setError(errorText(e));
    } finally {
      setSaving(false);
    }
  }

  async function resetPairing() {
    setError("");
    setNotice("");
    try {
      await command("remote_pair_reset");
      setNotice("已重置配对，请用手机重新扫码。");
    } catch (e) {
      setError(errorText(e));
    }
  }

  if (!desktop())
    return (
      <div className="remote-panel">
        <p className="remote-hint">手机连接在桌面端配置；手机浏览器扫码后即可使用同一套界面。</p>
      </div>
    );

  const statusText = status ? STATUS_LABEL[status.state] : "…";
  const phoneOnline = status?.state === "paired" && status.phoneOnline;
  const waiting = status?.state === "waitingPair";

  return (
    <div className="remote-panel">
      <div className="settings-field">
        <label htmlFor="remote-server-url">中转服务器地址</label>
        <input
          id="remote-server-url"
          value={serverUrl}
          onChange={(e) => setServerUrl(e.target.value)}
          placeholder="https://relay.example.com"
          autoComplete="off"
          spellCheck={false}
        />
        <p className="field-note">
          自有服务器上运行 <code>harness-relay</code>（见仓库 crates/harness-relay 的部署说明），
          地址填其 HTTPS 入口；手机与本机都会经该服务器中转。
        </p>
      </div>
      <div className="settings-field remote-switch-row">
        <label htmlFor="remote-enabled">启用手机连接</label>
        <button
          id="remote-enabled"
          type="button"
          role="switch"
          aria-checked={enabled}
          className={`switch${enabled ? " is-on" : ""}`}
          disabled={saving}
          onClick={() => save(!enabled)}
        >
          <span className="knob" />
        </button>
      </div>
      <div className="remote-status-row">
        <span className={`remote-badge${status?.state === "error" ? " is-error" : ""}`}>
          {statusText}
        </span>
        {status?.state === "paired" && (
          <span className="remote-peer-state">{phoneOnline ? "手机已连接" : "手机未连接"}</span>
        )}
        {status?.state === "reconnecting" && (
          <span className="remote-peer-state">第 {status.attempt + 1} 次重试</span>
        )}
      </div>
      {waiting && (
        <div className="remote-pair-box">
          {qrSvg ? (
            <div
              className="remote-qr"
              aria-label="配对二维码"
              dangerouslySetInnerHTML={{ __html: qrSvg }}
            />
          ) : (
            <div className="remote-qr remote-qr-empty">生成二维码中…</div>
          )}
          <div className="remote-pair-text">
            <p>手机浏览器扫码打开配对页，即可使用与桌面一致的界面。</p>
            <code className="remote-link">{status?.qr}</code>
          </div>
        </div>
      )}
      {status?.state === "error" && <p className="remote-error">{status.message}</p>}
      {error && <p className="remote-error">{error}</p>}
      {notice && <p className="remote-notice">{notice}</p>}
      <div className="remote-actions">
        <button type="button" className="soft" onClick={resetPairing} disabled={saving}>
          重置配对
        </button>
      </div>
    </div>
  );
}
