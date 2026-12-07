import { useState, type FormEvent } from "react";
import { GitCompareArrows, MessagesSquare, Search, Target } from "lucide-react";
import { useSidePanel } from "./sidePanelStore";

const SEARCH_URL = "https://www.bing.com/search?q=";
// 带协议前缀：http://、https:// 等直接按网址打开（其余协议交给网页视图报错）。
const SCHEME_LIKE = /^[a-z][a-z0-9+.-]*:\/\//i;
// 无协议的「域名[:端口][/路径]」形态：补 https:// 后打开；含空格或中文一律按搜索处理。
const DOMAIN_LIKE =
  /^[a-z0-9](?:[a-z0-9-]*[a-z0-9])?(?:\.[a-z0-9](?:[a-z0-9-]*[a-z0-9])?)+(?::\d+)?(?:[/?#]\S*)?$/i;

// 新标签页输入框解析：网址原样/补协议，普通文字转必应搜索地址；空输入返回 null。
export function resolveOpenQuery(raw: string): string | null {
  const text = raw.trim();
  if (!text) return null;
  if (SCHEME_LIKE.test(text)) return text;
  if (!/\s/.test(text) && DOMAIN_LIKE.test(text)) return `https://${text}`;
  return SEARCH_URL + encodeURIComponent(text);
}

// 新标签页视图：搜索输入框 +「查看更改 / 侧边聊天 / 计划」入口；预览不设按钮。
export function SidePanelHome({
  workspaceId,
  sessionId = "",
  onStartSideChat,
}: {
  workspaceId: string;
  sessionId?: string;
  onStartSideChat?: () => void;
}) {
  const [value, setValue] = useState("");
  const canSideChat = !!sessionId && !!onStartSideChat;
  function submit(e: FormEvent) {
    e.preventDefault();
    const url = resolveOpenQuery(value);
    if (!url) return;
    useSidePanel.getState().openWeb(url);
    setValue("");
  }
  return (
    <div className="side-panel-home">
      <form className="home-search" onSubmit={submit}>
        <Search size={15} aria-hidden="true" />
        <input
          value={value}
          onChange={(e) => setValue(e.target.value)}
          placeholder="搜索网页或输入 URL"
          aria-label="搜索网页或输入 URL"
        />
      </form>
      <div className="home-open">
        <div className="home-open-label">打开</div>
        <div className="home-actions">
          <button
            type="button"
            className="home-action"
            disabled={!workspaceId}
            title={workspaceId ? "" : "无项目会话没有关联项目，没有可审阅的变更"}
            onClick={() => useSidePanel.getState().openChanges()}
          >
            <GitCompareArrows size={20} />
            查看更改
          </button>
          <button
            type="button"
            className="home-action home-action-wide"
            disabled={!sessionId || !onStartSideChat}
            title={canSideChat ? "" : "侧聊需要先有会话"}
            onClick={onStartSideChat}
          >
            <MessagesSquare size={20} />
            侧边聊天
          </button>
          <button
            type="button"
            className="home-action"
            onClick={() => useSidePanel.getState().openPlans()}
          >
            <Target size={20} />
            计划
          </button>
        </div>
      </div>
    </div>
  );
}
