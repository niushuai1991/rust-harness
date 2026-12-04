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
interface SidePanelState {
  open: boolean;
  view: SideView;
  previewPath: string | null;
  webUrl: string | null;
  pdfPath: string | null;
  pdfRevision: number;
  planTabs: PlanTab[];
  planTabId: string | null;
  chatSessionId: string | null;
  chatParentSessionId: string | null;
  chatDrafts: Record<string, string>;
  chatInitial: ChatInitial | null;
  openPdf: (path: string) => void;
  openHome: () => void;
  openChanges: () => void;
  openPreview: (path: string) => void;
  openWeb: (url: string) => void;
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
export const useSidePanel = create<SidePanelState>((set, get) => ({
  open: false,
  view: "changes",
  previewPath: null,
  webUrl: null,
  pdfPath: null,
  pdfRevision: 0,
  planTabs: [],
  planTabId: null,
  chatSessionId: null,
  chatParentSessionId: null,
  chatDrafts: {},
  chatInitial: null,
  openPdf: (path) =>
    set((s) => ({ open: true, view: "pdf", pdfPath: path, pdfRevision: s.pdfRevision + 1 })),
  // 主页：顶栏侧面板开关的落点，集中承载搜索入口与「查看更改 / 计划」按钮。
  openHome: () => set({ open: true, view: "home" }),
  openChanges: () => set({ open: true, view: "changes" }),
  openPreview: (path) => set({ open: true, view: "preview", previewPath: path }),
  openWeb: (url) => set({ open: true, view: "web", webUrl: url }),
  // 「计划」tab 显示跨会话索引；激活中的计划 tab 由 planTabId 指定。
  openPlans: () => set({ open: true, view: "plans", planTabId: null }),
  // 每个会话的计划一个独立标签页：重复打开只激活，不重复追加。
  openPlanDetail: (sessionId, title) =>
    set((s) => ({
      open: true,
      view: "plans",
      planTabId: sessionId,
      planTabs: s.planTabs.some((t) => t.sessionId === sessionId)
        ? s.planTabs.map((t) => (t.sessionId === sessionId && title ? { ...t, title } : t))
        : [...s.planTabs, { sessionId, title: title ?? "计划" }],
    })),
  // 详情加载到真实会话标题后回填 tab 标签。
  setPlanTabTitle: (sessionId, title) =>
    set((s) => ({
      planTabs: s.planTabs.map((t) => (t.sessionId === sessionId ? { ...t, title } : t)),
    })),
  // 关闭激活中的计划 tab 时回到计划索引，其余 tab 保留。
  closePlanTab: (sessionId) =>
    set((s) => ({
      planTabs: s.planTabs.filter((t) => t.sessionId !== sessionId),
      planTabId: s.planTabId === sessionId ? null : s.planTabId,
    })),
  // 侧聊：一次只承载一个会话；带首条文字时由侧聊视图在时间线激活后消费，
  // 避免实时事件早于 timeline 建立被 useChat 丢弃。
  openChat: (sessionId, parentSessionId, initialText) =>
    set({
      open: true,
      view: "chat",
      chatSessionId: sessionId,
      chatParentSessionId: parentSessionId,
      chatInitial: initialText?.trim() ? { sessionId, text: initialText } : null,
    }),
  setChatDraft: (sessionId, text) =>
    set((s) => ({ chatDrafts: { ...s.chatDrafts, [sessionId]: text } })),
  consumeChatInitial: (sessionId) => {
    const current = get().chatInitial;
    if (!current || current.sessionId !== sessionId) return null;
    set({ chatInitial: null });
    return current.text;
  },
  // 关闭侧聊视图：丢弃当前会话绑定，其他视图与已输入草稿保留。
  closeChat: () =>
    set((s) => ({
      chatSessionId: null,
      chatParentSessionId: null,
      chatInitial: null,
      view: s.view === "chat" ? "changes" : s.view,
    })),
  setView: (view) => set({ view }),
  // 网页面板导航完成后同步实际地址（地址栏与「网页」tab 存在性）。
  updateWebUrl: (url) => set({ webUrl: url }),
  toggle: () => set((s) => ({ open: !s.open })),
  close: () => set({ open: false }),
  reset: () =>
    set({
      open: false,
      view: "changes",
      previewPath: null,
      webUrl: null,
      pdfPath: null,
      planTabs: [],
      planTabId: null,
      chatSessionId: null,
      chatParentSessionId: null,
      chatDrafts: {},
      chatInitial: null,
    }),
}));
