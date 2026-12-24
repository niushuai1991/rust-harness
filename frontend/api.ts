import { Channel, invoke, isTauri } from "@tauri-apps/api/core";
import { rpcCommand } from "./remoteTransport";
import type { LiveEvent } from "./types";

/**
 * 宿主前端（主窗口）才具备 Tauri IPC 权限：「网页」面板加载的任意页面
 * （含手机连接地址）同样有 Tauri 注入，但不被 ACL capability 覆盖，invoke
 * 一律被拒（Command X not allowed by ACL）——这些页面必须走浏览器 WS 路径。
 * 面板 URL 校验禁止宿主形态地址（.localhost 后缀与 127.0.0.1:1420），按
 * origin 区分即可靠：打包宿主为 tauri.localhost，开发宿主为 devUrl 1420。
 */
export function isHostFrontendOrigin(hostname: string, port: string): boolean {
  return hostname === "tauri.localhost" || (hostname === "127.0.0.1" && port === "1420");
}

export const desktop = () => desktopAt(window.location.hostname, window.location.port, isTauri());

/** 桌面模式判定组合（纯函数，便于测试）：Tauri 注入与宿主 origin 必须同时成立。 */
export function desktopAt(hostname: string, port: string, hasTauriInjection: boolean): boolean {
  return hasTauriInjection && isHostFrontendOrigin(hostname, port);
}
export async function command<T>(name: string, body?: unknown): Promise<T> {
  if (desktop())
    return invoke<T>(name, body === undefined ? {} : (body as Record<string, unknown>));
  // 浏览器模式：命令经中转服务回环到桌面执行（remoteTransport 负责排队与超时）。
  return rpcCommand<T>(name, body ?? {});
}
/** 受理窗口：长命令（会话发送）在窗口期内返回的错误立即抛出；超窗视为已受理，回合错误经事件流呈现。 */
function acceptWithin<T>(call: Promise<T>, windowMs: number): Promise<T | void> {
  const settled = call.catch((error) => {
    throw error;
  });
  settled.catch(() => {}); // 竞速结束后晚到的失败不作为未处理拒绝
  return Promise.race([settled, new Promise<void>((resolve) => setTimeout(resolve, windowMs))]);
}
export function send(
  sessionId: string,
  text: string,
  modelId: string,
  onEvent: (event: LiveEvent) => void,
  attachments?: string[],
  effort?: string | null,
  quotes?: string[],
) {
  if (!desktop()) {
    // 手机端不持有 Tauri Channel；事件一律经远程事件流回传，这里只发起命令。
    const call = rpcCommand<void>("session_send", {
      sessionId,
      text,
      modelId,
      effort: effort ?? null,
      ...(attachments?.length ? { attachments } : {}),
      ...(quotes?.length ? { quotes } : {}),
    });
    return acceptWithin(call, 10_000);
  }
  const channel = new Channel<LiveEvent>();
  channel.onmessage = onEvent;
  return command<void>("session_send", {
    sessionId,
    text,
    modelId,
    effort: effort ?? null,
    onEvent: channel,
    ...(attachments?.length ? { attachments } : {}),
    ...(quotes?.length ? { quotes } : {}),
  });
}
export function resume(
  sessionId: string,
  expectedEndSeq: string,
  modelId: string,
  onEvent: (event: LiveEvent) => void,
  effort?: string | null,
) {
  if (!desktop()) {
    const call = rpcCommand<void>("session_resume", {
      sessionId,
      expectedEndSeq,
      modelId,
      effort: effort ?? null,
    });
    return acceptWithin(call, 10_000);
  }
  const channel = new Channel<LiveEvent>();
  channel.onmessage = onEvent;
  return command<void>("session_resume", {
    sessionId,
    expectedEndSeq,
    modelId,
    effort: effort ?? null,
    onEvent: channel,
  });
}
export function errorText(error: unknown): string {
  if (typeof error === "string") return error;
  if (error && typeof error === "object" && "message" in error) return String(error.message);
  return "操作失败，请重试。";
}
