/// 剪贴板写入：clipboard API 只在安全上下文（HTTPS / localhost）存在，手机经
/// http + IP 地址访问中转页面时为 undefined，此时降级 `execCommand("copy")`
/// （隐藏 textarea，须在用户手势调用栈内执行）。
export async function copyText(text: string): Promise<void> {
  if (navigator.clipboard) {
    try {
      await navigator.clipboard.writeText(text);
      return;
    } catch {
      // 权限拒绝等：继续走 execCommand 兜底。
    }
  }
  const area = document.createElement("textarea");
  area.value = text;
  area.setAttribute("readonly", "");
  area.style.position = "fixed";
  area.style.opacity = "0";
  document.body.appendChild(area);
  area.select();
  try {
    if (!document.execCommand("copy")) throw new Error("copy failed");
  } finally {
    area.remove();
  }
}
