import {
  memo,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
  type MouseEvent,
  type TouchEvent,
} from "react";
import { Check, Copy, X } from "lucide-react";
import ReactMarkdown, { defaultUrlTransform, type Components } from "react-markdown";
import remarkGfm from "remark-gfm";
import { highlightCode } from "./codeHighlight";
import { command, desktop, errorText } from "./api";
import { copyText } from "./copyText";
import { useSidePanel } from "./sidePanelStore";

export function httpUrl(value: string): boolean {
  try {
    const url = new URL(value);
    return url.protocol === "http:" || url.protocol === "https:";
  } catch {
    return false;
  }
}
/// 本地文件路径归一化：HTTP/HTTPS、其他协议与页内锚点返回 null；`file://` 与
/// Windows 绝对路径转换成可交给宿主的本地路径，相对路径原样返回。
export function localFilePath(value: string): string | null {
  if (httpUrl(value) || value.startsWith("//")) return null;
  try {
    if (/^file:\/\//i.test(value)) {
      const url = new URL(value);
      if (url.hostname && url.hostname !== "localhost") return null;
      value = decodeURIComponent(url.pathname).replace(/^\/([a-z]:\/)/i, "$1");
    } else if (/^[a-z][a-z0-9+.-]*:/i.test(value) && !/^[a-z]:[\\/]/i.test(value)) {
      // mailto:、javascript: 等其他协议不是文件路径。
      return null;
    } else value = decodeURIComponent(value);
  } catch {
    return null;
  }
  if (!value || value.startsWith("#")) return null;
  return value;
}
function localPdfPath(value: string): string | null {
  const path = localFilePath(value);
  return path && /\.pdf$/i.test(path) ? path : null;
}
/// 链接点击落点：HTTP(S) 打开网页视图，本地 PDF 打开 PDF 预览，Markdown 打开文件
/// 预览，其余本地文件交给系统关联程序；无法识别的链接返回 null（只阻止导航）。
export type SessionLinkTarget =
  | { kind: "web"; url: string }
  | { kind: "pdf"; path: string }
  | { kind: "preview"; path: string }
  | { kind: "file"; path: string };
export function sessionLinkTarget(href: string): SessionLinkTarget | null {
  if (httpUrl(href)) return { kind: "web", url: href };
  const path = localFilePath(href);
  if (!path) return null;
  if (/\.pdf$/i.test(path)) return { kind: "pdf", path };
  if (/\.(md|markdown)$/i.test(path)) return { kind: "preview", path };
  return { kind: "file", path };
}
function SessionLink({ href, children }: { href?: string; children?: ReactNode }) {
  const [menu, setMenu] = useState<{ x: number; y: number } | null>(null),
    [error, setError] = useState("");
  // 触屏长按唤出操作菜单：记录起点与计时器，移动超过阈值视为滚动并取消。
  const touch = useRef<{ x: number; y: number; timer: number } | null>(null),
    longPressed = useRef(false);
  const target = href ? sessionLinkTarget(href) : null,
    valid = target?.kind === "web";
  useEffect(() => {
    if (!menu) return;
    const dismiss = () => setMenu(null);
    const key = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.stopPropagation();
        setMenu(null);
      }
    };
    document.addEventListener("mousedown", dismiss);
    document.addEventListener("keydown", key, true);
    return () => {
      document.removeEventListener("mousedown", dismiss);
      document.removeEventListener("keydown", key, true);
    };
  }, [menu]);
  const menuAt = (x: number, y: number) => ({
    x: Math.max(4, Math.min(x, window.innerWidth - 190)),
    y: Math.max(4, Math.min(y, window.innerHeight - 90)),
  });
  const context = (event: MouseEvent) => {
    event.preventDefault();
    if (!valid) return;
    // 只弹链接菜单：阻止冒泡到消息容器的右键处理，避免「引用/复制」菜单叠加弹出。
    event.stopPropagation();
    // 触屏长按已弹出菜单时（Android 会同时派发 contextmenu）保留现有位置。
    setMenu((prev) => prev ?? menuAt(event.clientX, event.clientY));
  };
  const touchStart = (event: TouchEvent) => {
    if (event.touches.length !== 1) return;
    const t = event.touches[0];
    longPressed.current = false;
    const timer = window.setTimeout(() => {
      longPressed.current = true;
      setMenu((prev) => prev ?? menuAt(t.clientX, t.clientY));
    }, 500);
    touch.current = { x: t.clientX, y: t.clientY, timer };
  };
  const touchMove = (event: TouchEvent) => {
    const held = touch.current;
    if (!held) return;
    const t = event.touches[0];
    if (Math.hypot(t.clientX - held.x, t.clientY - held.y) > 10) {
      window.clearTimeout(held.timer);
      touch.current = null;
    }
  };
  const touchEnd = (event: TouchEvent) => {
    const held = touch.current;
    if (!held) return;
    window.clearTimeout(held.timer);
    touch.current = null;
    // 长按已弹出菜单：阻止浏览器把这次触摸合成为模拟 mousedown（会立刻关闭菜单）。
    if (longPressed.current) event.preventDefault();
  };
  const touchCancel = () => {
    const held = touch.current;
    if (!held) return;
    window.clearTimeout(held.timer);
    touch.current = null;
  };
  async function perform(action: "copy" | "open") {
    setMenu(null);
    setError("");
    try {
      if (action === "copy") await copyText(href!);
      // 浏览器（手机）模式在手机本机打开；桌面交给宿主调系统默认浏览器。
      else if (desktop()) await command("open_external_link", { url: href });
      else window.open(href, "_blank", "noopener,noreferrer");
    } catch (e) {
      setError(errorText(e));
    }
  }
  /// 无法在面板内预览的本地文件交给系统关联程序；相对路径由宿主按会话执行根解析。
  async function openFile(path: string) {
    setError("");
    try {
      const sessionId = useSidePanel.getState().activeSessionId;
      await command("open_local_file", { path, sessionId: sessionId || null });
    } catch (e) {
      setError(errorText(e));
    }
  }
  return (
    <>
      <a
        href={href}
        className="session-link"
        onClick={(event) => {
          // 任何链接都不交给 WebView2 默认导航：相对路径会把整个应用页面导航走。
          event.preventDefault();
          // 长按唤出菜单后的松手不当作点击。
          if (longPressed.current) {
            longPressed.current = false;
            return;
          }
          if (!target) return;
          // 浏览器（手机）模式：网页视图依赖桌面 WebView2，HTTP(S) 改在本机新标签打开。
          if (!desktop() && target.kind === "web") {
            window.open(target.url, "_blank", "noopener,noreferrer");
            return;
          }
          if (target.kind === "web") useSidePanel.getState().openWeb(target.url);
          else if (target.kind === "pdf") useSidePanel.getState().openPdf(target.path);
          else if (target.kind === "preview") useSidePanel.getState().openPreview(target.path);
          else void openFile(target.path);
        }}
        onContextMenu={context}
        onTouchStart={touchStart}
        onTouchMove={touchMove}
        onTouchEnd={touchEnd}
        onTouchCancel={touchCancel}
      >
        {children}
      </a>
      {menu && (
        <div
          className="session-context-menu link-context-menu"
          role="menu"
          aria-label="链接操作"
          style={{ left: menu.x, top: menu.y }}
          onMouseDown={(event) => event.stopPropagation()}
        >
          <button type="button" role="menuitem" onClick={() => void perform("copy")}>
            复制链接
          </button>
          <button type="button" role="menuitem" onClick={() => void perform("open")}>
            在默认浏览器中打开
          </button>
        </div>
      )}
      {error && (
        <span role="alert" className="inline-error">
          {error}
        </span>
      )}
    </>
  );
}
/// 从围栏原文提取复制正文：去掉首行语言信息行与末行闭合围栏，正文原样保留
/// （含引用与缩进前缀，避免误伤 shell 提示符、diff 标记等内容）。
function fencedCodeBody(raw: string): string | null {
  const open = /^```(?!`)[^`\r\n]*(?:\r\n|\r|\n)/.exec(raw);
  if (!open) return null;
  const rest = raw.slice(open[0].length);
  const close = /(?:^|\r\n|\r|\n)[ \t]*(?:> ?)*```[ \t]*$/.exec(rest);
  if (!close) return null;
  return rest.slice(0, close.index);
}
function CodeBlock({ raw, body, children }: { raw: string; body: string; children?: ReactNode }) {
  const [state, setState] = useState<"idle" | "success" | "error">("idle");
  useEffect(() => {
    if (state === "idle") return;
    const timer = window.setTimeout(() => setState("idle"), 2000);
    return () => window.clearTimeout(timer);
  }, [state]);
  async function copy() {
    try {
      await copyText(body);
      setState("success");
    } catch {
      setState("error");
    }
  }
  const language =
    raw
      .match(/^```([^\r\n]*)/)?.[1]
      .trim()
      .split(/\s+/)[0] || "text";
  return (
    <div className="markdown-code-block">
      <div className="markdown-code-header">
        <span>{language}</span>
        <button
          type="button"
          className={`markdown-code-copy ${state}`}
          aria-label="复制代码块"
          title={state === "success" ? "已复制" : state === "error" ? "复制失败" : "复制代码块"}
          onClick={() => void copy()}
        >
          {state === "success" ? (
            <Check size={15} />
          ) : state === "error" ? (
            <X size={15} />
          ) : (
            <Copy size={15} />
          )}
        </button>
      </div>
      <pre>{children}</pre>
      <span className="markdown-code-status" role="status">
        {state === "success" ? "已复制" : state === "error" ? "复制失败" : ""}
      </span>
    </div>
  );
}
export const SessionMarkdown = memo(function SessionMarkdown({
  content,
  sessionLinks = true,
}: {
  content: string;
  sessionLinks?: boolean;
}) {
  const components = useMemo<Components>(
    () => ({
      ...(sessionLinks
        ? { a: ({ href, children }) => <SessionLink href={href}>{children}</SessionLink> }
        : {}),
      // 围栏代码块的 code 带 language-xxx class：支持的语言渲染高亮令牌，
      // highlight.js 输出已转义，可安全注入；其余保持纯文本。
      code: ({ className, children }) => {
        const match = /language-(\S+)/.exec(className ?? "");
        const html = match
          ? highlightCode(match[1], typeof children === "string" ? children : "")
          : null;
        if (html === null) return <code>{children}</code>;
        return <code dangerouslySetInnerHTML={{ __html: html }} />;
      },
      pre: ({ node, children }) => {
        const start = node?.position?.start.offset,
          end = node?.position?.end.offset;
        const raw = start !== undefined && end !== undefined ? content.slice(start, end) : "";
        const body = fencedCodeBody(raw);
        if (body === null) return <pre>{children}</pre>;
        return (
          <CodeBlock raw={raw} body={body}>
            {children}
          </CodeBlock>
        );
      },
    }),
    [content, sessionLinks],
  );
  return (
    <ReactMarkdown
      urlTransform={(url) => (sessionLinks && localFilePath(url) ? url : defaultUrlTransform(url))}
      remarkPlugins={[remarkGfm]}
      components={components}
    >
      {content}
    </ReactMarkdown>
  );
});
export function LinkedText({ content }: { content: string }) {
  const parts = content.split(
    /(https?:\/\/[^\s<>"'，。！？、；：）】]+|[a-z]:[\\/][^\r\n<>"'，。！？、；：）】]*?\.pdf(?=$|[\s.,;:!?)，。！？、；：）】]))/gi,
  );
  return (
    <>
      {parts.map((part, index) => {
        if (!/^https?:\/\//i.test(part))
          return /^[a-z]:[\\/]/i.test(part) && localPdfPath(part) ? (
            <SessionLink key={index} href={part}>
              {part}
            </SessionLink>
          ) : (
            part
          );
        let url = part.replace(/[.,;:!?]+$/, "");
        while (
          url.endsWith(")") &&
          (url.match(/\)/g)?.length ?? 0) > (url.match(/\(/g)?.length ?? 0)
        )
          url = url.slice(0, -1);
        return httpUrl(url) ? (
          <span key={index}>
            <SessionLink href={url}>{url}</SessionLink>
            {part.slice(url.length)}
          </span>
        ) : (
          part
        );
      })}
    </>
  );
}
