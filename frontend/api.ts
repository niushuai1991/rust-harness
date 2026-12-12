import { Channel, invoke, isTauri } from "@tauri-apps/api/core";
import { rpcCommand } from "./remoteTransport";
import type { LiveEvent } from "./types";
export const desktop = () => isTauri();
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
