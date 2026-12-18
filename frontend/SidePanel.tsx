import { lazy, Suspense, useEffect, useRef, useState } from "react";
import { PanelRight, Plus, X } from "lucide-react";
import {
  isPlanSideTab,
  isSideChatTab,
  planSideTabSession,
  sideChatTabSession,
  useSidePanel,
  type PlanTab,
  type SideTabId,
} from "./sidePanelStore";
import { command, desktop } from "./api";
import { ChangesView } from "./ChangesView";
import { PreviewView } from "./PreviewView";
import { WebPanel } from "./WebPanel";
import { PlanDetailPanel, PlansPanel } from "./PlansPanel";
import { SideChatView, type SideChatViewProps } from "./SideChatView";
import { SidePanelHome } from "./SidePanelHome";
const PdfView = lazy(() => import("./PdfView").then((module) => ({ default: module.PdfView })));
import type { ExecutionMode } from "./types";
const WIDTH_KEY = "side-panel-width";
const MIN_WIDTH = 280;
function savedWidth() {
  const value = Number(localStorage.getItem(WIDTH_KEY));
  return Number.isFinite(value) && value >= MIN_WIDTH ? value : 430;
}
/// 标签文字：计划详情与侧聊标签取登记的标题，其余为固定名称。
function tabLabel(tab: SideTabId, planTabs: PlanTab[], chatTitles: Record<string, string>) {
  if (isPlanSideTab(tab)) {
    const sessionId = planSideTabSession(tab);
    return planTabs.find((t) => t.sessionId === sessionId)?.title ?? "计划";
  }
  if (isSideChatTab(tab)) return chatTitles[sideChatTabSession(tab)] ?? "侧聊";
  switch (tab) {
    case "home":
      return "新标签页";
    case "changes":
      return "更改";
    case "preview":
      return "预览";
    case "web":
      return "网页";
    case "pdf":
      return "PDF";
    case "plans":
      return "计划";
    case "chat":
      return "侧聊";
  }
}
export type SideChatHostProps = Omit<SideChatViewProps, "sessionId" | "parentSessionId">;
// 右侧面板容器：缺省只有「新标签页」标签，更改 / 预览 / 计划等按事件打开并可逐个关闭；
// 每个侧聊会话一个独立标签。宽度手写 pointer 拖拽并记忆（避免整树重渲染）。
export function SidePanel({
  workspaceId,
  executionMode,
  currentSessionId = "",
  planRevision = 0,
  onOpenSession = () => {},
  onStartSideChat,
  sideChat,
}: {
  workspaceId: string;
  executionMode?: ExecutionMode;
  currentSessionId?: string;
  planRevision?: number;
  onOpenSession?: (sessionId: string, workspaceId: string) => void;
  /// 「新标签页」视图里的「侧边聊天」入口：由宿主派生侧聊并打开侧聊标签。
  onStartSideChat?: () => void;
  sideChat?: SideChatHostProps;
}) {
  const open = useSidePanel((s) => s.open),
    tabs = useSidePanel((s) => s.tabs),
    activeTab = useSidePanel((s) => s.activeTab),
    previewPath = useSidePanel((s) => s.previewPath),
    webUrl = useSidePanel((s) => s.webUrl),
    pdfPath = useSidePanel((s) => s.pdfPath),
    pdfRevision = useSidePanel((s) => s.pdfRevision),
    planTabs = useSidePanel((s) => s.planTabs),
    chatTabs = useSidePanel((s) => s.chatTabs),
    chatTitles = useSidePanel((s) => s.chatTitles),
    activateTab = useSidePanel((s) => s.activateTab),
    closeTab = useSidePanel((s) => s.closeTab),
    openHome = useSidePanel((s) => s.openHome),
    close = useSidePanel((s) => s.close);
  const pdfSession = useRef({ revision: pdfRevision, sessionId: currentSessionId });
  if (pdfSession.current.revision !== pdfRevision)
    pdfSession.current = { revision: pdfRevision, sessionId: currentSessionId };
  const [width, setWidth] = useState(savedWidth);
  const widthRef = useRef(width);
  widthRef.current = width;
  const chatActive = activeTab !== null && isSideChatTab(activeTab) && !!sideChat;
  // 侧聊有待处理审批/提问时在对应标签上提示（侧聊不出现在侧栏，不能只靠会话行徽标）。
  function chatAttention(sessionId: string) {
    return (
      !!sideChat &&
      (sideChat.approvals.some((item) => item.sessionId === sessionId) ||
        sideChat.questions.some((item) => item.sessionId === sessionId))
    );
  }
  useEffect(() => {
    if (!open) return;
    // 输入框内的 Escape 留给输入框（如关闭补全/取消编辑），不关闭整个面板。
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || e.defaultPrevented) return;
      const target = e.target instanceof Element ? e.target : null;
      if (
        target &&
        (target.closest("textarea,input,select") || (target as HTMLElement).isContentEditable)
      )
        return;
      close();
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [open, close]);
  // 关闭网页标签时销毁面板 webview 释放页面资源；其余标签仅移除标签本身。
  function closeSideTab(tab: SideTabId) {
    closeTab(tab);
    if (tab === "web") void command("web_panel_close").catch(() => {});
  }
  function startDrag(e: React.PointerEvent<HTMLDivElement>) {
    e.preventDefault();
    const handle = e.currentTarget;
    handle.setPointerCapture(e.pointerId);
    const move = (ev: PointerEvent) => {
      const max = Math.min(window.innerWidth * 0.6, 880);
      setWidth(Math.min(Math.max(MIN_WIDTH, window.innerWidth - ev.clientX), max));
    };
    const up = () => {
      handle.removeEventListener("pointermove", move);
      handle.removeEventListener("pointerup", up);
      try {
        localStorage.setItem(WIDTH_KEY, String(widthRef.current));
      } catch {
        /* 隐私模式等场景忽略 */
      }
    };
    handle.addEventListener("pointermove", move);
    handle.addEventListener("pointerup", up);
  }
  if (!open) return null;
  function renderContent() {
    if (activeTab === null) return null;
    if (isPlanSideTab(activeTab))
      return <PlanDetailPanel sessionId={planSideTabSession(activeTab)} revision={planRevision} />;
    if (isSideChatTab(activeTab)) return null; // 侧聊内容由下方常驻挂载渲染。
    switch (activeTab) {
      case "home":
        return (
          <SidePanelHome
            workspaceId={workspaceId}
            sessionId={currentSessionId}
            onStartSideChat={onStartSideChat}
          />
        );
      case "changes":
        return <ChangesView workspaceId={workspaceId} executionMode={executionMode} />;
      case "preview":
        return (
          <PreviewView workspaceId={workspaceId} sessionId={currentSessionId} path={previewPath} />
        );
      case "pdf":
        return pdfPath ? (
          <Suspense fallback={<div className="side-empty">正在加载 PDF…</div>}>
            <PdfView key={pdfRevision} path={pdfPath} sessionId={pdfSession.current.sessionId} />
          </Suspense>
        ) : (
          <div className="side-empty">没有可预览的 PDF</div>
        );
      case "plans":
        return (
          <PlansPanel
            currentSessionId={currentSessionId}
            revision={planRevision}
            onOpenSession={onOpenSession}
          />
        );
      case "web":
        return desktop() ? (
          <WebPanel url={webUrl} />
        ) : (
          <div className="side-empty">网页面板需要在桌面端使用</div>
        );
      case "chat":
        return null;
    }
  }
  return (
    <aside
      className="side-panel"
      style={{ width }}
      aria-label={chatActive ? "侧聊面板" : "文件面板"}
    >
      <header className="side-panel-head">
        <div className="side-panel-tabs" role="tablist" aria-label="面板视图">
          {tabs.map((tab) => {
            // 「网页」标签依赖桌面 WebView2，浏览器（手机）模式隐藏入口。
            if (tab === "web" && !desktop()) return null;
            const label = tabLabel(tab, planTabs, chatTitles);
            const attention = isSideChatTab(tab) && chatAttention(sideChatTabSession(tab));
            return (
              <div key={tab} className={`side-tab${activeTab === tab ? " is-active" : ""}`}>
                <button
                  type="button"
                  role="tab"
                  title={label}
                  aria-selected={activeTab === tab}
                  onClick={() => activateTab(tab)}
                >
                  {label}
                  {attention && (
                    <span className="tab-dot" role="img" aria-label="侧聊有待处理事项" />
                  )}
                </button>
                <button
                  type="button"
                  className="side-tab-close"
                  aria-label={`关闭${label}`}
                  title={`关闭${label}`}
                  onClick={() => closeSideTab(tab)}
                >
                  <X size={11} />
                </button>
              </div>
            );
          })}
        </div>
        <button
          type="button"
          className="tab-add"
          aria-label="新建标签页"
          title="新建标签页"
          onClick={openHome}
        >
          <Plus size={14} />
        </button>
        <button
          type="button"
          className="side-panel-close"
          aria-label="关闭面板"
          title="关闭面板"
          onClick={close}
        >
          <PanelRight size={18} />
        </button>
      </header>
      <div className={`side-panel-body${chatActive ? " is-chat" : ""}`}>
        {/* 侧聊常驻挂载：每个打开的侧聊标签各挂一个视图，切到其他标签只隐藏，切回保留草稿与滚动位置。 */}
        {sideChat &&
          tabs.filter(isSideChatTab).map((tab) => {
            const sessionId = sideChatTabSession(tab);
            const parentSessionId =
              chatTabs.find((t) => t.sessionId === sessionId)?.parentSessionId ?? null;
            return (
              <div key={sessionId} className="side-chat-pane" hidden={activeTab !== tab}>
                <SideChatView
                  sessionId={sessionId}
                  parentSessionId={parentSessionId}
                  {...sideChat}
                />
              </div>
            );
          })}
        {renderContent()}
      </div>
      <div
        className="side-panel-resizer"
        role="separator"
        aria-orientation="vertical"
        aria-label="调整面板宽度"
        onPointerDown={startDrag}
      />
    </aside>
  );
}
