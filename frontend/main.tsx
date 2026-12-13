import React from "react";
import { createRoot } from "react-dom/client";
import { isTauri } from "@tauri-apps/api/core";
import { TOKEN_KEY } from "./remoteTransport";
import App from "./App";
import RemoteGate from "./RemoteGate";
import "./style.css";

// 手机浏览器模式：从 /pair/<code> 或 ?pair= 读取一次性配对码后经启动门进入；
// /connect/<token> 为长期直连地址（桌面「手机连接」面板常驻展示，可复制）；
// 桌面 WebView 直接挂载应用，行为与此前完全一致。
function pairCodeFromLocation(): string | null {
  const fromQuery = new URLSearchParams(location.search).get("pair");
  if (fromQuery) return fromQuery;
  const fromPath = location.pathname.match(/^\/pair\/([A-Za-z0-9]+)/);
  return fromPath ? fromPath[1] : null;
}

// 长期直连地址：把房间令牌写入本地存储后清掉 URL（令牌随后只留在本机）。
function acceptConnectToken(): boolean {
  const fromPath = location.pathname.match(/^\/connect\/([A-Za-z0-9]+)/);
  if (!fromPath) return false;
  localStorage.setItem(TOKEN_KEY, fromPath[1]);
  history.replaceState(null, "", "/");
  return true;
}

const isBrowserMode = !isTauri();
if (isBrowserMode) acceptConnectToken();
const pairCode = isBrowserMode ? pairCodeFromLocation() : null;

createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    {isBrowserMode ? <RemoteGate pairCode={pairCode} /> : <App />}
  </React.StrictMode>,
);
