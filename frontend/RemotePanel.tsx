// 手机连接面板：中转服务器配置、桥接状态、扫码配对、命令白名单与远程活动（仅桌面模式生效）。
import { useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import QRCode from "qrcode";
import { command, desktop, errorText } from "./api";
import { copyText } from "./copyText";
import type { AuditRecord, RemoteStatus } from "./types";

const STATUS_LABEL: { [state in RemoteStatus["state"]]: string } = {
  disabled: "未启用",
  connecting: "正在连接服务器",
  waitingPair: "等待手机扫码",
  paired: "已配对",
  reconnecting: "重连中",
  error: "连接异常",
};

const AUDIT_LABEL: Record<AuditRecord["kind"], string> = {
  cmd: "命令",
  pair: "配对",
  "phone-online": "手机上线",
  "phone-offline": "手机下线",
  "room-gone": "房间回收",
};

// 白名单预设：手机端常用且安全的读写操作；写盘、安装类命令默认不在列。
const COMMON_CMDS = [
  "session_list",
  "session_get",
  "session_create",
  "session_send",
  "session_resume",
  "session_cancel",
  "session_steer",
  "session_timeline",
  "session_events",
  "session_active_list",
  "approval_list",
  "approval_resolve",
  "question_list",
  "question_resolve",
  "workspace_list",
  "workspace_diff",
  "workspace_file_preview",
];

function parseWhitelist(text: string): string[] {
  return text
    .split(/[\n,]/)
    .map((name) => name.trim())
    .filter(Boolean);
}

// 可复制链接行：点击写入剪贴板，按钮短暂显示「已复制」后还原。
function CopyableRow({ text, ariaLabel }: { text: string; ariaLabel: string }) {
  const [copied, setCopied] = useState(false);
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  useEffect(
    () => () => {
      if (timer.current !== null) clearTimeout(timer.current);
    },
    [],
  );
  return (
    <div className="remote-link-row" title={ariaLabel}>
      <code className="remote-link">{text}</code>
      <button
        type="button"
        className="soft"
        onClick={() => {
          copyText(text).catch(() => {});
          setCopied(true);
          if (timer.current !== null) clearTimeout(timer.current);
          timer.current = setTimeout(() => setCopied(false), 1500);
        }}
      >
        {copied ? "已复制" : "复制"}
      </button>
    </div>
  );
}

export function RemotePanel() {
  const [status, setStatus] = useState<RemoteStatus | null>(null);
  const [serverUrl, setServerUrl] = useState("");
  const [enabled, setEnabled] = useState(false);
  const [qrSvg, setQrSvg] = useState("");
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const [saving, setSaving] = useState(false);
  const serverUrlInitialized = useRef(false);
  // 命令白名单：开关关闭 = 不限制；开启时按列表逐条匹配（空列表不允许保存）。
  const [whitelistOn, setWhitelistOn] = useState(false);
  const [whitelistText, setWhitelistText] = useState("");
  const [audit, setAudit] = useState<AuditRecord[] | null>(null);
  // 手机常驻连接地址（<server>/connect/<token>）：配对完成后仍可复制，手机打开即连。
  const [pairLink, setPairLink] = useState("");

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
    command<string[]>("remote_whitelist_get")
      .then((list) => {
        if (disposed) return;
        if (list.length > 0) {
          setWhitelistOn(true);
          setWhitelistText(list.join("\n"));
        }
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

  // 审计随状态事件刷新（配对/手机上下线都会触发 remote-state）。
  const refreshAudit = () => {
    command<AuditRecord[]>("remote_audit_list", { limit: 20 })
      .then((rows) => setAudit(rows))
      .catch(() => {});
  };
  useEffect(refreshAudit, [status]);

  // 常驻连接地址：仅在非禁用且非等待扫码（二维码卡片已含一次性链接）时展示。
  useEffect(() => {
    if (!desktop()) return;
    if (!status || status.state === "disabled" || status.state === "waitingPair") {
      setPairLink("");
      return;
    }
    let disposed = false;
    command<string>("remote_pair_link_get")
      .then((link) => {
        if (!disposed) setPairLink(link);
      })
      .catch(() => {});
    return () => {
      disposed = true;
    };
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

  async function saveWhitelist() {
    setError("");
    setNotice("");
    const names = whitelistOn ? parseWhitelist(whitelistText) : [];
    if (whitelistOn && names.length === 0) {
      setError("限制开启时至少填写一条命令名");
      return;
    }
    try {
      await command("remote_whitelist_set", { whitelist: names });
      setNotice(names.length > 0 ? "白名单已保存并生效。" : "白名单已关闭，手机可执行全部命令。");
    } catch (e) {
      setError(errorText(e));
    }
  }

  // 关闭开关即视为解除限制，立即下发空清单；打开时先进入编辑态再保存。
  async function toggleWhitelistSwitch() {
    const next = !whitelistOn;
    setWhitelistOn(next);
    if (next) return;
    setError("");
    setNotice("");
    try {
      await command("remote_whitelist_set", { whitelist: [] });
      setNotice("白名单已关闭，手机可执行全部命令。");
    } catch (e) {
      setError(errorText(e));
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
            <CopyableRow text={status?.qr ?? ""} ariaLabel="复制配对链接" />
          </div>
        </div>
      )}
      {pairLink && (
        <div className="settings-field remote-pair-box">
          <div className="remote-pair-text">
            <p className="remote-link-title">手机连接地址（长期有效）</p>
            <p>手机浏览器打开此地址即可连接本机，无需扫码；连接一次后手机会记住，之后自动重连。</p>
            <CopyableRow text={pairLink} ariaLabel="复制手机连接地址" />
            <p className="field-note">该地址包含连接凭据，等同电脑完全控制权限，请勿发给他人。</p>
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
      <div className="settings-field remote-switch-row">
        <label htmlFor="remote-whitelist-enabled">限制手机可执行的命令</label>
        <button
          id="remote-whitelist-enabled"
          type="button"
          role="switch"
          aria-checked={whitelistOn}
          className={`switch${whitelistOn ? " is-on" : ""}`}
          onClick={toggleWhitelistSwitch}
        >
          <span className="knob" />
        </button>
      </div>
      {whitelistOn && (
        <div className="settings-field">
          <textarea
            id="remote-whitelist"
            className="remote-whitelist-textarea"
            value={whitelistText}
            onChange={(e) => setWhitelistText(e.target.value)}
            placeholder={"每行一个命令名，例如：\nsession_list\napproval_resolve"}
            rows={6}
            spellCheck={false}
            aria-label="白名单命令列表"
          />
          <p className="field-note">
            白名单逐条匹配 Tauri 命令名，列表外的命令手机发起时会收到 CMD_FORBIDDEN；
            保存后立即生效。所有执行记录可在下方「最近远程活动」查看。
          </p>
          <div className="remote-actions">
            <button
              type="button"
              className="soft"
              onClick={() => setWhitelistText(COMMON_CMDS.join("\n"))}
            >
              填入常用命令
            </button>
            <button type="button" className="soft" onClick={saveWhitelist}>
              保存白名单
            </button>
          </div>
        </div>
      )}
      <div className="settings-field remote-audit-box">
        <div className="remote-audit-head">
          <span>最近远程活动</span>
          <button type="button" className="soft" onClick={refreshAudit}>
            刷新
          </button>
        </div>
        {audit === null ? (
          <p className="field-note">读取中…</p>
        ) : audit.length === 0 ? (
          <p className="field-note">暂无记录；手机发起的操作会记入本地审计日志。</p>
        ) : (
          <ul className="remote-audit-list">
            {audit.map((entry, index) => (
              <li key={`${entry.time}-${index}`} className="remote-audit-item">
                <span className="remote-audit-time">{new Date(entry.time).toLocaleString()}</span>
                <span className="remote-audit-kind">{AUDIT_LABEL[entry.kind]}</span>
                <span className="remote-audit-meta">
                  {entry.kind === "cmd"
                    ? `${entry.name ?? "未知命令"} · ${entry.ok ? "成功" : `失败${entry.code ? `（${entry.code}）` : ""}`}`
                    : entry.detail || ""}
                </span>
              </li>
            ))}
          </ul>
        )}
      </div>
    </div>
  );
}
