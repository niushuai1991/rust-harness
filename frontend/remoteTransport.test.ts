// remoteTransport 单测：注入假 WebSocket，覆盖排队、回环解析与配对失效处理。
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import {
  getBoot,
  isDesktopOnline,
  rpcCommand,
  startRemote,
  stopRemote,
  subscribeBoot,
  subscribeRemoteEvent,
} from "./remoteTransport";

class MockWebSocket {
  static OPEN = 1;
  static CONNECTING = 0;
  static CLOSING = 2;
  static CLOSED = 3;
  static instances: MockWebSocket[] = [];
  readyState = MockWebSocket.CONNECTING;
  sent: string[] = [];
  onopen: (() => void) | null = null;
  onmessage: ((ev: { data: string }) => void) | null = null;
  onclose: (() => void) | null = null;
  onerror: (() => void) | null = null;
  constructor(_url: string) {
    void _url;
    MockWebSocket.instances.push(this);
  }
  send(data: string) {
    this.sent.push(data);
  }
  close() {
    if (this.readyState === MockWebSocket.CLOSED) return;
    this.readyState = MockWebSocket.CLOSED;
    this.onclose?.();
  }
  // 测试驱动
  open() {
    this.readyState = MockWebSocket.OPEN;
    this.onopen?.();
  }
  frame(frame: unknown) {
    this.onmessage?.({ data: JSON.stringify(frame) });
  }
}

function currentSocket(): MockWebSocket {
  const socket = MockWebSocket.instances.at(-1);
  if (!socket) throw new Error("no socket");
  return socket;
}

function frames(socket: MockWebSocket) {
  return socket.sent.map((text) => JSON.parse(text) as Record<string, unknown>);
}

beforeEach(() => {
  vi.stubGlobal("WebSocket", MockWebSocket as unknown as typeof WebSocket);
  localStorage.clear();
});

afterEach(() => {
  stopRemote();
  vi.unstubAllGlobals();
});

it("配对成功后进入 ready 并持久化 token", async () => {
  const bootStates: string[] = [];
  subscribeBoot((boot) => bootStates.push(boot.phase));
  startRemote("12345678");
  const socket = currentSocket();
  socket.open();
  const hello = frames(socket).find((frame) => frame.type === "hello");
  expect(hello).toMatchObject({ type: "hello", role: "phone", pair: "12345678" });
  socket.frame({ type: "hello-ok", token: "room-token", paired: true });
  expect(getBoot().phase).toBe("ready");
  expect(localStorage.getItem("remote.room_token")).toBe("room-token");
  expect(bootStates.at(-1)).toBe("ready");
  expect(isDesktopOnline()).toBe(true);
});

it("断连期间的命令排队，连接建立后统一发出并回环解析结果", async () => {
  startRemote(null);
  const socket = currentSocket();
  const call = rpcCommand<{ items: number[] }>("session_list", { workspaceId: "w1" });
  // 连接未就绪：请求入队，不出网
  expect(frames(socket).every((frame) => frame.type === "hello")).toBe(true);
  socket.open();
  socket.frame({ type: "hello-ok", token: "t", paired: true });
  await Promise.resolve();
  const sent = frames(socket).filter((frame) => frame.type === "data");
  expect(sent).toHaveLength(1);
  expect(sent[0].payload).toMatchObject({ kind: "cmd", name: "session_list" });
  const payload = sent[0].payload as { id: number };
  socket.frame({
    type: "data",
    payload: { kind: "cmd-res", id: payload.id, ok: true, result: { items: [1, 2] } },
  });
  await expect(call).resolves.toEqual({ items: [1, 2] });
});

it("事件帧分发给订阅者", async () => {
  startRemote(null);
  const socket = currentSocket();
  socket.open();
  socket.frame({ type: "hello-ok", token: "t", paired: true });
  const seen: unknown[] = [];
  subscribeRemoteEvent((event) => seen.push(event));
  socket.frame({
    type: "data",
    payload: {
      kind: "event",
      live: { type: "status", sessionId: "s1", status: "running" },
    },
  });
  expect(seen).toEqual([{ type: "status", sessionId: "s1", status: "running" }]);
});

it("token 重连遇 ROOM_GONE 先等待电脑上线，不清 token 不停止重试", async () => {
  vi.useFakeTimers();
  try {
    localStorage.setItem("remote.room_token", "room-token");
    startRemote(null);
    const socket = currentSocket();
    socket.open();
    socket.frame({ type: "error", code: "ROOM_GONE", message: "房间已回收" });
    // 电脑端尚未上线（房间待重建）：不清 token，提示等待并保持自动重试。
    expect(getBoot()).toMatchObject({
      phase: "offline",
      message: expect.stringContaining("电脑暂未上线"),
    });
    expect(localStorage.getItem("remote.room_token")).toBe("room-token");
    // 服务端回 error 后关闭连接，退避重连照常进行。
    socket.close();
    await vi.advanceTimersByTimeAsync(1000);
    const retried = currentSocket();
    expect(retried).not.toBe(socket);
    retried.open();
    retried.frame({ type: "error", code: "ROOM_GONE", message: "房间已回收" });
    expect(getBoot().phase).toBe("offline");
    expect(localStorage.getItem("remote.room_token")).toBe("room-token");
    // 电脑上线后 hello-ok 即恢复就绪。
    retried.frame({ type: "hello-ok", token: "room-token", paired: true });
    expect(getBoot().phase).toBe("ready");
  } finally {
    vi.useRealTimers();
  }
});

it("ROOM_GONE 持续超过宽限期后清 token 并停在重新扫码页", async () => {
  vi.useFakeTimers();
  try {
    localStorage.setItem("remote.room_token", "stale");
    startRemote(null);
    let socket = currentSocket();
    socket.open();
    socket.frame({ type: "error", code: "ROOM_GONE", message: "房间已回收" });
    socket.close();
    // 退避重试循环内持续 ROOM_GONE：1+2+4+8+16+30=61s 超过 60s 宽限。
    for (const delay of [1000, 2000, 4000, 8000, 16000, 30000]) {
      await vi.advanceTimersByTimeAsync(delay);
      socket = currentSocket();
      socket.open();
      socket.frame({ type: "error", code: "ROOM_GONE", message: "房间已回收" });
      socket.close();
    }
    expect(getBoot().phase).toBe("pairing");
    expect(localStorage.getItem("remote.room_token")).toBeNull();
    // 判定失效后不再自动重连。
    const count = MockWebSocket.instances.length;
    await vi.advanceTimersByTimeAsync(60000);
    expect(MockWebSocket.instances.length).toBe(count);
  } finally {
    vi.useRealTimers();
  }
});

it("peer-state 反映电脑在线状态", async () => {
  startRemote(null);
  const socket = currentSocket();
  socket.open();
  socket.frame({ type: "hello-ok", token: "t", paired: true });
  socket.frame({ type: "peer-state", peer: "device", online: false });
  expect(isDesktopOnline()).toBe(false);
  socket.frame({ type: "peer-state", peer: "device", online: true });
  expect(isDesktopOnline()).toBe(true);
});
