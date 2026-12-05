import { create } from "zustand";
export type SideView = "home" | "changes" | "preview" | "web" | "plans" | "pdf" | "chat";
export interface PlanTab {
  sessionId: string;
  title: string;
}
export interface ChatInitial {
  sessionId: string;
  text: string;
}
/// 单个会话的面板状态桶：网页、PDF、预览、计划标签页与侧聊绑定都随会话隔离，
/// 切换会话时展示另一桶，切回时整体恢复（含最后停留的视图）。
export interface SessionPanelTab {
  view: SideView;
  previewPath: string | null;
  webUrl: string | null;
  pdfPath: string | null;
  pdfRevision: number;
  planTabs: PlanTab[];
  planTabId: string | null;
  chatSessionId: string | null;
  chatParentSessionId: string | null;
}
const emptyTab = (): SessionPanelTab => ({
  view: "changes",
  previewPath: null,
  webUrl: null,
  pdfPath: null,
  pdfRevision: 0,
  planTabs: [],
  planTabId: null,
  chatSessionId: null,
  chatParentSessionId: null,
});
interface SidePanelState extends SessionPanelTab {
  open: boolean;
  /// 展示中的会话桶（无会话/草稿态为空串哨兵桶）。
  activeSessionId: string;
  sessionTabs: Record<string, SessionPanelTab>;
  chatDrafts: Record<string, string>;
  chatInitial: ChatInitial | null;
  setActiveSession: (sessionId: string) => void;
  /// 会话删除后遗忘其面板状态：删桶、清各桶内指向被删会话的侧聊绑定与计划标签页。
  forgetSessions: (sessionIds: string[]) => void;
  openPdf: (path: string) => void;
  openHome: () => void;
  openChanges: () => void;
  openPreview: (path: string) => void;
  /// ownerSessionId 用于模型事件归属：归属非当前会话时只记录、不弹面板。
  openWeb: (url: string, ownerSessionId?: string) => void;
  openPlans: () => void;
  openPlanDetail: (sessionId: string, title?: string) => void;
  setPlanTabTitle: (sessionId: string, title: string) => void;
  closePlanTab: (sessionId: string) => void;
  openChat: (sessionId: string, parentSessionId: string | null, initialText?: string) => void;
  setChatDraft: (sessionId: string, text: string) => void;
  consumeChatInitial: (sessionId: string) => string | null;
  closeChat: () => void;
  setView: (view: SideView) => void;
  updateWebUrl: (url: string | null) => void;
  toggle: () => void;
  close: () => void;
  reset: () => void;
}
/// 把补丁写入指定会话桶；桶即当前展示会话时同步顶层镜像字段。
function patchTab(
  state: SidePanelState,
  key: string,
  patch: Partial<SessionPanelTab>,
): Partial<SidePanelState> {
  const next = { ...emptyTab(), ...state.sessionTabs[key], ...patch };
  const sessionTabs = { ...state.sessionTabs, [key]: next };
  const result: Partial<SidePanelState> = { sessionTabs };
  if (key === state.activeSessionId) Object.assign(result, next);
  return result;
}
export const useSidePanel = create<SidePanelState>((set, get) => ({
  open: false,
  activeSessionId: "",
  sessionTabs: {},
  chatDrafts: {},
  chatInitial: null,
  ...emptyTab(),
  // 切换展示桶：桶缺失时用缺省视图，面板开合保持不变。
  setActiveSession: (sessionId) =>
    set((s) => ({
      activeSessionId: sessionId,
      ...(s.sessionTabs[sessionId] ?? emptyTab()),
    })),
  // 删除会话后清理：桶、各桶内侧聊绑定与计划标签页、草稿与首条文字。
  forgetSessions: (sessionIds) =>
    set((s) => {
      const deleted = new Set(sessionIds);
      const sessionTabs: Record<string, SessionPanelTab> = {};
      for (const [key, tab] of Object.entries(s.sessionTabs)) {
        if (deleted.has(key)) continue;
        const chatHits =
          (tab.chatSessionId !== null && deleted.has(tab.chatSessionId)) ||
          (tab.chatParentSessionId !== null && deleted.has(tab.chatParentSessionId));
        const planTabs = tab.planTabs.filter((t) => !deleted.has(t.sessionId));
        const planTabId = tab.planTabId && deleted.has(tab.planTabId) ? null : tab.planTabId;
        sessionTabs[key] =
          chatHits || planTabs.length !== tab.planTabs.length || planTabId !== tab.planTabId
            ? {
                ...tab,
                chatSessionId: chatHits ? null : tab.chatSessionId,
                chatParentSessionId: chatHits ? null : tab.chatParentSessionId,
                planTabs,
                planTabId,
              }
            : tab;
      }
      const chatDrafts = Object.fromEntries(
        Object.entries(s.chatDrafts).filter(([id]) => !deleted.has(id)),
      );
      const chatInitial =
        s.chatInitial && deleted.has(s.chatInitial.sessionId) ? null : s.chatInitial;
      const result: Partial<SidePanelState> = { sessionTabs, chatDrafts, chatInitial };
      // 当前桶被删或桶内引用被清时，展示态同步为清理后的桶（桶缺失即缺省，App 随后修正归属）。
      Object.assign(result, sessionTabs[s.activeSessionId] ?? emptyTab());
      return result;
    }),
  openPdf: (path) =>
    set((s) => ({
      open: true,
      ...patchTab(s, s.activeSessionId, {
        view: "pdf",
        pdfPath: path,
        pdfRevision: (s.sessionTabs[s.activeSessionId]?.pdfRevision ?? s.pdfRevision) + 1,
      }),
    })),
  // 主页：顶栏侧面板开关的落点，集中承载搜索入口与「查看更改 / 计划」按钮。
  openHome: () => set((s) => ({ open: true, ...patchTab(s, s.activeSessionId, { view: "home" }) })),
  openChanges: () =>
    set((s) => ({ open: true, ...patchTab(s, s.activeSessionId, { view: "changes" }) })),
  openPreview: (path) =>
    set((s) => ({
      open: true,
      ...patchTab(s, s.activeSessionId, { view: "preview", previewPath: path }),
    })),
  openWeb: (url, ownerSessionId) =>
    set((s) => {
      const key = ownerSessionId ?? s.activeSessionId;
      const patch = patchTab(s, key, { view: "web", webUrl: url });
      // 归属非当前会话（自动化/子代理开浏览器）：只记录到该会话桶，不打扰当前面板。
      return key === s.activeSessionId ? { open: true, ...patch } : patch;
    }),
  // 「计划」tab 显示跨会话索引；激活中的计划 tab 由 planTabId 指定。
  openPlans: () =>
    set((s) => ({
      open: true,
      ...patchTab(s, s.activeSessionId, { view: "plans", planTabId: null }),
    })),
  // 每个会话的计划一个独立标签页：重复打开只激活，不重复追加；tab 归属打开时的会话。
  openPlanDetail: (sessionId, title) =>
    set((s) => {
      const tab = s.sessionTabs[s.activeSessionId] ?? s;
      const planTabs = tab.planTabs.some((t) => t.sessionId === sessionId)
        ? tab.planTabs.map((t) => (t.sessionId === sessionId && title ? { ...t, title } : t))
        : [...tab.planTabs, { sessionId, title: title ?? "计划" }];
      return {
        open: true,
        ...patchTab(s, s.activeSessionId, { view: "plans", planTabId: sessionId, planTabs }),
      };
    }),
  // 详情加载到真实会话标题后回填 tab 标签。
  setPlanTabTitle: (sessionId, title) =>
    set((s) => {
      const tab = s.sessionTabs[s.activeSessionId] ?? s;
      return patchTab(s, s.activeSessionId, {
        planTabs: tab.planTabs.map((t) => (t.sessionId === sessionId ? { ...t, title } : t)),
      });
    }),
  // 关闭激活中的计划 tab 时回到计划索引，其余 tab 保留。
  closePlanTab: (sessionId) =>
    set((s) => {
      const tab = s.sessionTabs[s.activeSessionId] ?? s;
      return patchTab(s, s.activeSessionId, {
        planTabs: tab.planTabs.filter((t) => t.sessionId !== sessionId),
        planTabId: s.planTabId === sessionId ? null : s.planTabId,
      });
    }),
  // 侧聊：一次只承载一个会话（绑定写父会话即打开时刻会话的桶）；带首条文字时由
  // 侧聊视图在时间线激活后消费，避免实时事件早于 timeline 建立被 useChat 丢弃。
  openChat: (sessionId, parentSessionId, initialText) =>
    set((s) => ({
      open: true,
      chatInitial: initialText?.trim() ? { sessionId, text: initialText } : null,
      ...patchTab(s, s.activeSessionId, {
        view: "chat",
        chatSessionId: sessionId,
        chatParentSessionId: parentSessionId,
      }),
    })),
  setChatDraft: (sessionId, text) =>
    set((s) => ({ chatDrafts: { ...s.chatDrafts, [sessionId]: text } })),
  consumeChatInitial: (sessionId) => {
    const current = get().chatInitial;
    if (!current || current.sessionId !== sessionId) return null;
    set({ chatInitial: null });
    return current.text;
  },
  // 关闭侧聊视图：丢弃当前会话桶的绑定，其他视图与已输入草稿保留。
  // chatInitial 是顶层状态（不属于会话桶），清空动作在 patchTab 之外写顶层字段。
  closeChat: () =>
    set((s) => ({
      chatInitial: null,
      ...patchTab(s, s.activeSessionId, {
        chatSessionId: null,
        chatParentSessionId: null,
        view: s.view === "chat" ? "changes" : s.view,
      }),
    })),
  setView: (view) => set((s) => patchTab(s, s.activeSessionId, { view })),
  // 网页面板导航完成后同步实际地址（地址栏与「网页」tab 存在性），归属当前会话。
  updateWebUrl: (url) => set((s) => patchTab(s, s.activeSessionId, { webUrl: url })),
  toggle: () => set((s) => ({ open: !s.open })),
  close: () => set({ open: false }),
  // 全量还原（初始化与测试用）；切换工作区走 close()，各会话桶保留以便切回恢复。
  reset: () =>
    set({
      open: false,
      activeSessionId: "",
      sessionTabs: {},
      chatDrafts: {},
      chatInitial: null,
      ...emptyTab(),
    }),
}));
