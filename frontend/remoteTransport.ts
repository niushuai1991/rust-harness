// 浏览器（手机）模式远程传输：经中转服务与桌面桥接通信。
// 命令走 cmd/cmd-res 回环（桌面 WebView 执行真实 Tauri 命令），事件由桌面广播实时推送。
// 线格式与 crates/harness-remote-protocol 一致：Frame 变体名 kebab-case，字段保持原样。
import type { LiveEvent } from "./types";

/// 手机本地存储的房间令牌键；长期直连地址（/connect/<token>）也写入此键。
export const TOKEN_KEY = "remote.room_token";
const CMD_TIMEOUT_MS = 30_000;
const RECONNECT_MAX_MS = 30_000;
/// token 重连遇 ROOM_GONE 的等待宽限：电脑端重启/未联网时房间由桌面重连自动重建，
/// 期间持续重试；超时仍被拒说明电脑端已重置配对，旧凭据永久失效才要求重新扫码。
const ROOM_GONE_GRACE_MS = 60_000;

export type RemoteBoot =
  | { phase: "connecting"; attempt: number }
  | { phase: "pairing"; message: string }
  | { phase: "ready" }
  | { phase: "offline"; message: string };

interface PendingRequest {
  resolve: (value: unknown) => void;
  reject: (error: Error) => void;
  timer: ReturnType<typeof setTimeout>;
}

let socket: WebSocket | null = null;
let boot: RemoteBoot = { phase: "connecting", attempt: 0 };
let desktopOnline = true;
let seq = 0;
let attempt = 0;
let stopped = false;
let pairCode: string | null = null;
let pairConsumed = false;
let reconnectTimer: ReturnType<typeof setTimeout> | null = null;
let pingTimer: ReturnType<typeof setInterval> | null = null;
/// 首次收到 ROOM_GONE 的时刻（token 重连宽限计时）；恢复连接后清零。
let roomGoneSince: number | null = null;
/// 下一次退避重连在启动门上展示的提示语；展示一次后清空。
let reconnectNotice: string | null = null;
const pending = new Map<number, PendingRequest>();
const queued: Array<{ id: number; name: string; params: unknown }> = [];
const bootSubs = new Set<(boot: RemoteBoot) => void>();
const eventSubs = new Set<(event: LiveEvent) => void>();
const onlineSubs = new Set<(online: boolean) => void>();

export function getBoot(): RemoteBoot {
  return boot;
}

export function subscribeBoot(cb: (boot: RemoteBoot) => void): () => void {
  bootSubs.add(cb);
  return () => bootSubs.delete(cb);
}

export function subscribeRemoteEvent(cb: (event: LiveEvent) => void): () => void {
  eventSubs.add(cb);
  return () => eventSubs.delete(cb);
}

export function isDesktopOnline(): boolean {
  return desktopOnline;
}

export function subscribeDesktopOnline(cb: (online: boolean) => void): () => void {
  onlineSubs.add(cb);
  return () => onlineSubs.delete(cb);
}

function setBoot(next: RemoteBoot): void {
  boot = next;
  bootSubs.forEach((cb) => cb(next));
}

function setDesktopOnline(online: boolean): void {
  if (desktopOnline === online) return;
  desktopOnline = online;
  onlineSubs.forEach((cb) => cb(online));
}

/** 启动远程连接；pair 为扫码页 URL 里的配对码（可为 null，走本地 token 重连）。 */
export function startRemote(pair: string | null): void {
  // 已有 token 优先用 token 重连（扫码 URL 里的旧配对码是一次性的，重放会被拒）。
  if (localStorage.getItem(TOKEN_KEY)) {
    pairCode = null;
    pairConsumed = true;
  } else {
    pairCode = pair;
    pairConsumed = pair === null;
  }
  stopped = false;
  roomGoneSince = null;
  reconnectNotice = null;
  document.addEventListener("visibilitychange", onVisibility);
  openSocket();
}

export function stopRemote(): void {
  stopped = true;
  document.removeEventListener("visibilitychange", onVisibility);
  if (reconnectTimer) clearTimeout(reconnectTimer);
  if (pingTimer) clearInterval(pingTimer);
  reconnectTimer = null;
  pingTimer = null;
  socket?.close();
  socket = null;
}

function onVisibility(): void {
  // 回到前台立即重连：锁屏/切后台后系统可能已掐断连接。
  if (!document.hidden && (!socket || socket.readyState > WebSocket.OPEN)) {
    attempt = 0;
    openSocket();
  }
}

function openSocket(): void {
  if (stopped) return;
  if (reconnectTimer) {
    clearTimeout(reconnectTimer);
    reconnectTimer = null;
  }
  if (socket) {
    socket.onclose = null;
    socket.onerror = null;
    socket.onmessage = null;
    try {
      socket.close();
    } catch {
      // 忽略旧连接关闭异常
    }
  }
  setBoot({ phase: "connecting", attempt });
  const protocol = location.protocol === "https:" ? "wss:" : "ws:";
  const ws = new WebSocket(`${protocol}//${location.host}/ws`);
  socket = ws;
  ws.onopen = () => {
    const token = localStorage.getItem(TOKEN_KEY);
    sendFrame({
      type: "hello",
      role: "phone",
      name: "手机浏览器",
      token: pairConsumed ? (token ?? undefined) : undefined,
      pair: pairConsumed ? undefined : (pairCode ?? undefined),
    });
  };
  ws.onmessage = (event) => {
    try {
      handleFrame(JSON.parse(String(event.data)));
    } catch {
      // 非 JSON 帧忽略
    }
  };
  ws.onclose = () => {
    socket = null;
    if (pingTimer) clearInterval(pingTimer);
    pingTimer = null;
    if (stopped) return;
    setDesktopOnline(false);
    scheduleReconnect();
  };
}

function scheduleReconnect(): void {
  if (stopped || boot.phase === "pairing") return;
  attempt += 1;
  setBoot({ phase: "offline", message: reconnectNotice ?? "连接断开，自动重试中…" });
  reconnectNotice = null;
  const delay = Math.min(1000 * 2 ** Math.min(attempt - 1, 5), RECONNECT_MAX_MS);
  reconnectTimer = setTimeout(openSocket, delay);
}

interface RelayFrame {
  type?: string;
  code?: string;
  message?: string;
  token?: string;
  paired?: boolean;
  pair_code?: string;
  payload?: unknown;
  peer?: string;
  online?: boolean;
}

function handleFrame(frame: RelayFrame): void {
  switch (frame.type) {
    case "hello-ok": {
      attempt = 0;
      roomGoneSince = null;
      if (frame.token) localStorage.setItem(TOKEN_KEY, frame.token);
      pairCode = null;
      pairConsumed = true;
      setDesktopOnline(true);
      setBoot({ phase: "ready" });
      flushQueue();
      break;
    }
    case "error": {
      if (frame.code === "ROOM_GONE" && pairConsumed) {
        // token 重连被拒：电脑端可能尚未上线（房间待重建）。宽限期内保持 token
        // 继续退避重试，电脑端上线重建房间后自动恢复；超时才判定凭据失效。
        const now = Date.now();
        if (roomGoneSince === null) roomGoneSince = now;
        if (now - roomGoneSince < ROOM_GONE_GRACE_MS) {
          reconnectNotice = "电脑暂未上线，电脑端打开应用并联网后自动恢复连接";
          setBoot({ phase: "offline", message: reconnectNotice });
          break;
        }
      }
      roomGoneSince = null;
      const fatalPairing =
        frame.code === "ROOM_GONE" ||
        frame.code === "PAIR_INVALID" ||
        frame.code === "PAIR_EXPIRED" ||
        frame.code === "PHONE_BUSY";
      if (fatalPairing) {
        // 配对凭据失效：清 token 停止自动重连，等待用户重新扫码。
        localStorage.removeItem(TOKEN_KEY);
        pairConsumed = false;
        stopped = true;
        socket?.close();
        socket = null;
        setBoot({ phase: "pairing", message: frame.message ?? "配对已失效" });
      } else {
        reconnectNotice = frame.message ?? "连接被拒绝";
        setBoot({ phase: "offline", message: reconnectNotice });
        scheduleReconnect();
      }
      break;
    }
    case "data": {
      handlePayload(frame.payload);
      break;
    }
    case "ping": {
      sendFrame({ type: "pong" });
      break;
    }
    case "peer-state": {
      setDesktopOnline(frame.peer === "device" ? frame.online !== false : desktopOnline);
      break;
    }
    default:
      break;
  }
}

interface BusinessPayload {
  kind?: string;
  id?: number;
  ok?: boolean;
  result?: unknown;
  error?: { code?: string; message?: string };
  live?: LiveEvent;
}

function handlePayload(payload: unknown): void {
  const data = payload as BusinessPayload;
  switch (data.kind) {
    case "cmd-res": {
      const entry = data.id !== undefined ? pending.get(data.id) : undefined;
      if (!entry) return; // 超时或竞速放弃的晚到响应
      clearTimeout(entry.timer);
      pending.delete(data.id!);
      if (data.ok) entry.resolve(data.result);
      else
        entry.reject(
          new Error(data.error?.message ?? `远程命令失败（${data.error?.code ?? "UNKNOWN"}）`),
        );
      break;
    }
    case "event": {
      if (data.live) eventSubs.forEach((cb) => cb(data.live as LiveEvent));
      break;
    }
    default:
      break;
  }
}

function sendFrame(frame: Record<string, unknown>): void {
  if (socket && socket.readyState === WebSocket.OPEN) {
    socket.send(JSON.stringify(frame));
  }
}

function flushQueue(): void {
  for (const item of queued.splice(0)) {
    sendFrame({
      type: "data",
      payload: { kind: "cmd", id: item.id, name: item.name, params: item.params },
    });
  }
}

/** 远程执行桌面命令（回环）；断连期间请求排队，连接建立后发出。 */
export function rpcCommand<T>(
  name: string,
  params?: unknown,
  timeoutMs = CMD_TIMEOUT_MS,
): Promise<T> {
  const id = ++seq;
  return new Promise<T>((resolve, reject) => {
    const entry: PendingRequest = {
      resolve: resolve as (value: unknown) => void,
      reject,
      timer: setTimeout(() => {
        pending.delete(id);
        reject(new Error(`远程命令 ${name} 超时`));
      }, timeoutMs),
    };
    pending.set(id, entry);
    const connected = socket && socket.readyState === WebSocket.OPEN && boot.phase === "ready";
    if (connected) {
      sendFrame({
        type: "data",
        payload: { kind: "cmd", id, name, params: params ?? {} },
      });
    } else {
      queued.push({ id, name, params: params ?? {} });
    }
  });
}
