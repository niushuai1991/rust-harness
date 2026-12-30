import { useEffect, useRef, useState } from "react";
import { ArrowLeft, ArrowRight, Ellipsis, RotateCw } from "lucide-react";
import { command, errorText } from "./api";
import { isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useSidePanel } from "./sidePanelStore";
let queue: Promise<void> = Promise.resolve();
function enqueue(action: () => Promise<unknown>, onError?: (error: unknown) => void) {
  queue = queue
    .catch(() => {})
    .then(async () => {
      try {
        await action();
      } catch (error) {
        onError?.(error);
      }
    });
}
export function WebPanel({ url }: { url: string | null }) {
  const area = useRef<HTMLDivElement>(null),
    settingsButton = useRef<HTMLButtonElement>(null),
    [error, setError] = useState("");
  const [liveUrl, setLiveUrl] = useState<string | null>(url),
    [canBack, setCanBack] = useState(false),
    [canForward, setCanForward] = useState(false);
  // 「...」设置菜单与忽略证书错误开关：状态读取失败（非 Windows 或可视后端
  // 不可用）时整个设置入口不渲染。agent 经 browser_configure 的修改通过
  // web-panel-cert-ignore 事件同步到这里。
  const [certSettings, setCertSettings] = useState(false),
    [certIgnore, setCertIgnore] = useState(false),
    [certMenu, setCertMenu] = useState<{ x: number; y: number } | null>(null);
  // 已应用的地址：load-status 回显后跳过重复打开，避免 open→事件→open 循环。
  const applied = useRef<string | null>(null);
  async function history(action: string) {
    try {
      await command("web_panel_history", { action });
    } catch (e) {
      setError(errorText(e));
    }
  }
  // 设置入口初始状态（用户偏好跨重启持久，默认关闭）。
  useEffect(() => {
    if (!isTauri()) return;
    let active = true;
    // Promise.resolve 兜底：测试中 restoreAllMocks 后 command 可能返回 undefined。
    Promise.resolve(command<boolean>("web_panel_ignore_certificate_errors"))
      .then((enabled) => {
        if (!active) return;
        setCertSettings(true);
        setCertIgnore(Boolean(enabled));
      })
      .catch(() => {});
    return () => {
      active = false;
    };
  }, []);
  // 设置菜单：外部按下或 Escape 关闭（同链接右键菜单模式）。
  useEffect(() => {
    if (!certMenu) return;
    const dismiss = () => setCertMenu(null);
    const key = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.stopPropagation();
        setCertMenu(null);
      }
    };
    document.addEventListener("mousedown", dismiss);
    document.addEventListener("keydown", key, true);
    return () => {
      document.removeEventListener("mousedown", dismiss);
      document.removeEventListener("keydown", key, true);
    };
  }, [certMenu]);
  // 打开/换页：web_panel_open 幂等（webview 已存在则导航，不重建）。
  useEffect(() => {
    if (!url || applied.current === url) return;
    applied.current = url;
    setError("");
    setLiveUrl(url);
    enqueue(
      async () => {
        await command("web_panel_open", { url });
      },
      (e) => {
        setError(errorText(e));
      },
    );
  }, [url]);
  // 事件订阅与 bounds 同步；卸载仅隐藏 webview（面板 webview 持久化，供模型继续操作）。
  useEffect(() => {
    let active = true,
      unlisteners: Array<() => void> = [];
    const listeners = isTauri()
      ? Promise.all([
          // 载荷第三位是导航归属会话：命令窗口内的 agent 导航带发起会话，
          // 按归属写桶；null（用户手动导航）归属当前展示会话。
          listen<[boolean, string | null, string | null]>("web-panel-load-status", (event) => {
            if (!active) return;
            const [ok, current, owner] = event.payload;
            setLiveUrl(current);
            applied.current = current;
            useSidePanel.getState().updateWebUrl(current, owner ?? undefined);
            setError(ok ? "" : "网页加载失败，请检查网络或在系统浏览器中打开。");
          }),
          listen("web-panel-close-request", () => {
            if (active) useSidePanel.getState().close();
          }),
          listen<[boolean, boolean]>("web-panel-history", (event) => {
            if (!active) return;
            setCanBack(event.payload[0]);
            setCanForward(event.payload[1]);
          }),
          listen<boolean>("web-panel-cert-ignore", (event) => {
            if (!active) return;
            setCertIgnore(event.payload);
          }),
        ]).then((stops) => {
          if (active) unlisteners = stops;
          else stops.forEach((stop) => stop());
        })
      : Promise.resolve();
    let lastBounds = "";
    const sync = () => {
      if (!area.current) return;
      const rect = area.current.getBoundingClientRect();
      const visible =
        !document.querySelector(".overlay, .link-context-menu") &&
        rect.width > 0 &&
        rect.height > 0;
      const next = JSON.stringify([rect.left, rect.top, rect.width, rect.height, visible]);
      if (next === lastBounds) return;
      lastBounds = next;
      enqueue(
        () =>
          command("web_panel_bounds", {
            x: rect.left,
            y: rect.top,
            width: rect.width,
            height: rect.height,
            visible,
          }),
        (e) => {
          if (active) setError(errorText(e));
        },
      );
    };
    const resize = typeof ResizeObserver !== "undefined" ? new ResizeObserver(sync) : null;
    if (area.current) resize?.observe(area.current);
    const observer = new MutationObserver(sync);
    observer.observe(document.body, { childList: true, subtree: true });
    window.addEventListener("resize", sync);
    sync();
    return () => {
      active = false;
      unlisteners.forEach((stop) => stop());
      resize?.disconnect();
      observer.disconnect();
      window.removeEventListener("resize", sync);
      enqueue(() =>
        command("web_panel_bounds", { x: 0, y: 0, width: 0, height: 0, visible: false }),
      );
    };
  }, []);
  async function external() {
    const target = liveUrl ?? url;
    if (!target) return;
    try {
      await command("open_external_link", { url: target });
    } catch (e) {
      setError(errorText(e));
    }
  }
  function openSettings() {
    const rect = settingsButton.current?.getBoundingClientRect();
    if (!rect) return;
    setCertMenu({
      x: Math.max(4, Math.min(rect.right - 190, window.innerWidth - 196)),
      y: Math.min(rect.bottom + 6, window.innerHeight - 80),
    });
  }
  async function toggleCertIgnore() {
    const next = !certIgnore;
    try {
      await command("web_panel_set_ignore_certificate_errors", { enabled: next });
      setCertIgnore(next);
      // 开关对新加载生效：开启后刷新一次，重试刚才证书失败的页面。
      if (next && (liveUrl ?? url)) await history("reload");
    } catch (e) {
      setError(errorText(e));
    }
  }
  return (
    <div className="web-panel">
      <div className="web-panel-address">
        <button
          type="button"
          aria-label="后退"
          disabled={!canBack}
          onClick={() => void history("back")}
        >
          <ArrowLeft size={15} />
        </button>
        <button
          type="button"
          aria-label="前进"
          disabled={!canForward}
          onClick={() => void history("forward")}
        >
          <ArrowRight size={15} />
        </button>
        <button type="button" aria-label="刷新" onClick={() => void history("reload")}>
          <RotateCw size={15} />
        </button>
        <span title={liveUrl ?? url ?? ""}>{liveUrl ?? url ?? "请选择网页链接"}</span>
        {(liveUrl ?? url) && (
          <button type="button" onClick={() => void external()}>
            浏览器打开
          </button>
        )}
        {certSettings && (
          <button
            type="button"
            ref={settingsButton}
            aria-label="浏览器设置"
            aria-haspopup="menu"
            aria-expanded={certMenu !== null}
            onClick={openSettings}
          >
            <Ellipsis size={15} />
          </button>
        )}
      </div>
      {error && (
        <div role="alert" className="inline-error">
          网页无法打开：{error}
        </div>
      )}
      {certMenu && (
        <div
          className="session-context-menu link-context-menu web-panel-menu"
          role="menu"
          aria-label="浏览器设置"
          style={{ left: certMenu.x, top: certMenu.y }}
          onMouseDown={(event) => event.stopPropagation()}
        >
          <button
            type="button"
            role="menuitemcheckbox"
            aria-checked={certIgnore}
            title="忽略自签名/无效证书（对模型 browser_configure 同一生效；开启后自动刷新当前页）"
            onClick={() => void toggleCertIgnore()}
          >
            忽略证书错误
          </button>
        </div>
      )}
      <div className="web-panel-content" ref={area} />
    </div>
  );
}
