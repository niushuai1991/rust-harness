import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { copyText } from "./copyText";

function defineClipboard(value: unknown) {
  Object.defineProperty(navigator, "clipboard", { configurable: true, value });
}
function defineExecCommand(result: boolean) {
  // jsdom 未实现 execCommand：先补上再 spy。
  if (!document.execCommand) document.execCommand = () => false;
  return vi.spyOn(document, "execCommand").mockReturnValue(result);
}

beforeEach(() => {
  // jsdom 本身没有 clipboard API；显式置空模拟 http 非安全上下文（手机远程页面）。
  defineClipboard(undefined);
});
afterEach(() => {
  vi.restoreAllMocks();
});

describe("copyText 剪贴板降级", () => {
  it("clipboard 可用时直接写入，不走 execCommand", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    defineClipboard({ writeText });
    const exec = defineExecCommand(true);
    await copyText("内容");
    expect(writeText).toHaveBeenCalledWith("内容");
    expect(exec).not.toHaveBeenCalled();
  });

  it("clipboard 缺失（http 非安全上下文）时降级 execCommand 并清理临时元素", async () => {
    const exec = defineExecCommand(true);
    await copyText("http://example.com/a?b=1");
    expect(exec).toHaveBeenCalledWith("copy");
    expect(document.querySelectorAll("textarea")).toHaveLength(0);
  });

  it("clipboard 写入失败时降级 execCommand", async () => {
    defineClipboard({ writeText: vi.fn().mockRejectedValue(new Error("denied")) });
    const exec = defineExecCommand(true);
    await copyText("降级内容");
    expect(exec).toHaveBeenCalledWith("copy");
    expect(document.querySelectorAll("textarea")).toHaveLength(0);
  });

  it("execCommand 返回 false 时抛错，由调用方提示失败", async () => {
    defineExecCommand(false);
    await expect(copyText("内容")).rejects.toThrow();
    expect(document.querySelectorAll("textarea")).toHaveLength(0);
  });
});
