import React from "react";
import { createRoot } from "react-dom/client";
import { isTauri } from "@tauri-apps/api/core";
import App from "./App";
import RemoteGate from "./RemoteGate";
import "./style.css";

// 手机浏览器模式：从 /pair/<code> 或 ?pair= 读取一次性配对码后经启动门进入；
// 桌面 WebView 直接挂载应用，行为与此前完全一致。
function pairCodeFromLocation(): string | null {
  const fromQuery = new URLSearchParams(location.search).get("pair");
  if (fromQuery) return fromQuery;
  const fromPath = location.pathname.match(/^\/pair\/([A-Za-z0-9]+)/);
  return fromPath ? fromPath[1] : null;
}

const isBrowserMode = !isTauri();
const pairCode = isBrowserMode ? pairCodeFromLocation() : null;

createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    {isBrowserMode ? <RemoteGate pairCode={pairCode} /> : <App />}
  </React.StrictMode>,
);
