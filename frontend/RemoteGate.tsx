// 手机浏览器模式的启动门：连接/配对就绪前不挂载应用，展示当前阶段与指引。
import { useEffect, useState } from "react";
import App from "./App";
import { getBoot, startRemote, subscribeBoot, type RemoteBoot } from "./remoteTransport";

export default function RemoteGate({ pairCode }: { pairCode: string | null }) {
  const [boot, setBoot] = useState<RemoteBoot>(getBoot());
  useEffect(() => {
    startRemote(pairCode);
    return subscribeBoot(setBoot);
  }, [pairCode]);
  if (boot.phase === "ready") return <App />;
  return (
    <div className="remote-gate">
      <div className="remote-gate-card">
        {boot.phase === "connecting" && (
          <>
            <h1>正在连接电脑…</h1>
            <p>{boot.attempt > 0 ? `第 ${boot.attempt + 1} 次尝试` : "首次握手"}</p>
          </>
        )}
        {boot.phase === "offline" && (
          <>
            <h1>电脑暂不可达</h1>
            <p>{boot.message}</p>
            <button type="button" onClick={() => location.reload()}>
              立即重试
            </button>
          </>
        )}
        {boot.phase === "pairing" && (
          <>
            <h1>需要配对</h1>
            <p>{boot.message}</p>
            <p>请在桌面端打开「设置 → 手机连接」，重新生成二维码并用手机扫码；本页保留在此等待。</p>
            <button type="button" onClick={() => location.reload()}>
              重试
            </button>
          </>
        )}
      </div>
    </div>
  );
}
