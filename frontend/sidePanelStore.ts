import { create } from "zustand";
export type SideView = "home" | "changes" | "preview" | "web" | "plans" | "pdf" | "chat" | "new";
/// 计划详情标签：每个会话一个，复用「计划」视图并按会话区分。
export type PlanSideTab = `plan:${string}`;
export type SideTabId = SideView | PlanSideTab;
const PLAN_PREFIX = "plan:";
export const planSideTab = (sessionId: string): SideTabId => `${PLAN_PREFIX}${sessionId}`;
export const isPlanSideTab = (tab: SideTabId): tab is PlanSideTab => tab.startsWith(PLAN_PREFIX);
export const planSideTabSession = (tab: PlanSideTab) => tab.slice(PLAN_PREFIX.length);
export interface PlanTab {
  sessionId: string;
  title: string;
}
export interface ChatInitial {
  sessionId: string;
  text: string;
}
/// 单个会话的面板状态桶：已打开的标签、网页、PDF、预览、计划标签页与侧聊绑定都随会话隔离，
/// 切换会话时展示另一桶，切回时整体恢复（含标签与最后激活的那一个）。
export interface SessionPanelTab {
  view: SideView;
  /// 已打开标签（从左到右），缺省桶只有主页；其余视图由打开事件按需追加。
  tabs: SideTabId[];
  /// 当前激活标签；关闭最后一个标签后为 null（面板随之收起）。
  activeTab: SideTabId | null;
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
  view: "home",
  tabs: ["home"],
  activeTab: "home",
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
  /// 会话删除后遗忘其面板状态：删桶、清各桶内指向被删会话的侧聊绑定、计划标签页与对应标签。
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
  /// 新建标签页（单实例）：承载「更改 / 侧边聊天」等打开入口。
  openNewTab: () => void;
  /// 关闭标签；关闭激活标签时优先激活左侧相邻标签，全部关闭后面板收起。
  closeTab: (tab: SideTabId) => void;
  /// 切到已打开的标签（未打开则忽略）。
  activateTab: (tab: SideTabId) => void;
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
/// 标签对应的视图与激活中的计划会话：计划详情标签复用「计划」视图。
function viewOfTab(tab: SideTabId): { view: SideView; planTabId: string | null } {
  return isPlanSideTab(tab)
    ? { view: "plans", planTabId: planSideTabSession(tab) }
    : { view: tab, planTabId: null };
}
/// 标签被移除后应激活哪一个：先向左侧找最近的在位标签，再向右侧找，都没有则取首个。
function fallbackTab(
  original: SideTabId[],
  remaining: SideTabId[],
  active: SideTabId | null,
): SideTabId | null {
  if (!active) return remaining[0] ?? null;
  if (remaining.includes(active)) return active;
  const index = original.indexOf(active);
  for (let i = index - 1; i >= 0; i -= 1) if (remaining.includes(original[i])) return original[i];
  for (let i = index + 1; i < original.length; i += 1)
    if (remaining.includes(original[i])) return original[i];
  return remaining[0] ?? null;
}
/// 打开标签：已存在只激活，不重复追加；extra 承载文件路径、网页地址等载荷。
function withTab(
  state: SidePanelState,
  key: string,
  tab: SideTabId,
  extra: Partial<SessionPanelTab> = {},
): Partial<SidePanelState> {
  const current = { ...emptyTab(), ...state.sessionTabs[key] };
  const tabs = current.tabs.includes(tab) ? current.tabs : [...current.tabs, tab];
  return patchTab(state, key, { ...extra, tabs, activeTab: tab, ...viewOfTab(tab) });
}
export const useSidePanel = create<SidePanelState>((set, get) => ({
  open: false,
  activeSessionId: "",
  sessionTabs: {},
  chatDrafts: {},
  chatInitial: null,
  ...emptyTab(),
  // 切换展示桶：桶缺失时用缺省主页标签，面板开合保持不变。
  setActiveSession: (sessionId) =>
    set((s) => ({
      activeSessionId: sessionId,
      ...(s.sessionTabs[sessionId] ?? emptyTab()),
    })),
  // 删除会话后清理：桶、各桶内侧聊绑定、计划标签页、指向被删会话的标签、草稿与首条文字。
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
        const tabs = tab.tabs.filter(
          (t) =>
            (t !== "chat" || !chatHits) &&
            (!isPlanSideTab(t) || !deleted.has(planSideTabSession(t))),
        );
        // 激活标签被清除时回退到最近的在位标签；不再有标签即视为空面板。
        const activeTab = fallbackTab(tab.tabs, tabs, tab.activeTab);
        const derived = activeTab ? viewOfTab(activeTab) : { view: tab.view, planTabId: null };
        const changed =
          chatHits ||
          planTabs.length !== tab.planTabs.length ||
          tabs.length !== tab.tabs.length ||
          activeTab !== tab.activeTab;
        sessionTabs[key] = changed
          ? {
              ...tab,
              chatSessionId: chatHits ? null : tab.chatSessionId,
              chatParentSessionId: chatHits ? null : tab.chatParentSessionId,
              planTabs,
              tabs,
              activeTab,
              ...derived,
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
      ...withTab(s, s.activeSessionId, "pdf", {
        pdfPath: path,
        pdfRevision: (s.sessionTabs[s.activeSessionId]?.pdfRevision ?? s.pdfRevision) + 1,
      }),
    })),
  // 主页：顶栏侧面板开关的落点，集中承载搜索入口与「查看更改 / 计划」按钮。
  openHome: () => set((s) => ({ open: true, ...withTab(s, s.activeSessionId, "home") })),
  openChanges: () => set((s) => ({ open: true, ...withTab(s, s.activeSessionId, "changes") })),
  openPreview: (path) =>
    set((s) => ({
      open: true,
      ...withTab(s, s.activeSessionId, "preview", { previewPath: path }),
    })),
  openWeb: (url, ownerSessionId) =>
    set((s) => {
      const key = ownerSessionId ?? s.activeSessionId;
      const patch = withTab(s, key, "web", { webUrl: url });
      // 归属非当前会话（自动化/子代理开浏览器）：只记录到该会话桶，不打扰当前面板。
      return key === s.activeSessionId ? { open: true, ...patch } : patch;
    }),
  // 「计划」标签显示跨会话索引；会话计划详情各占一个独立标签。
  openPlans: () => set((s) => ({ open: true, ...withTab(s, s.activeSessionId, "plans") })),
  // 每个会话的计划一个独立标签：重复打开只激活，不重复追加；标签归属打开时的会话。
  openPlanDetail: (sessionId, title) =>
    set((s) => {
      const tab = s.sessionTabs[s.activeSessionId] ?? s;
      const planTabs = tab.planTabs.some((t) => t.sessionId === sessionId)
        ? tab.planTabs.map((t) => (t.sessionId === sessionId && title ? { ...t, title } : t))
        : [...tab.planTabs, { sessionId, title: title ?? "计划" }];
      return {
        open: true,
        ...withTab(s, s.activeSessionId, planSideTab(sessionId), { planTabs }),
      };
    }),
  // 详情加载到真实会话标题后回填标签页标签。
  setPlanTabTitle: (sessionId, title) =>
    set((s) => {
      const tab = s.sessionTabs[s.activeSessionId] ?? s;
      return patchTab(s, s.activeSessionId, {
        planTabs: tab.planTabs.map((t) => (t.sessionId === sessionId ? { ...t, title } : t)),
      });
    }),
  // 关闭计划详情标签：标签与计划登记一起移除，激活项由 closeTab 回退。
  closePlanTab: (sessionId) => get().closeTab(planSideTab(sessionId)),
  // 侧聊：一次只承载一个会话（绑定写父会话即打开时刻会话的桶）；带首条文字时由
  // 侧聊视图在时间线激活后消费，避免实时事件早于 timeline 建立被 useChat 丢弃。
  openChat: (sessionId, parentSessionId, initialText) =>
    set((s) => ({
      open: true,
      chatInitial: initialText?.trim() ? { sessionId, text: initialText } : null,
      ...withTab(s, s.activeSessionId, "chat", {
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
  // 关闭侧聊标签：丢弃当前会话桶的绑定，其他标签与已输入草稿保留。
  // chatInitial 是顶层状态（不属于会话桶），清空动作在 patchTab 之外写顶层字段。
  closeChat: () => {
    const state = get();
    if (state.tabs.includes("chat")) {
      get().closeTab("chat");
      return;
    }
    set({
      chatInitial: null,
      ...patchTab(state, state.activeSessionId, {
        chatSessionId: null,
        chatParentSessionId: null,
      }),
    });
  },
  openNewTab: () => set((s) => ({ open: true, ...withTab(s, s.activeSessionId, "new") })),
  closeTab: (tabId) =>
    set((s) => {
      const key = s.activeSessionId;
      const current = { ...emptyTab(), ...s.sessionTabs[key] };
      const index = current.tabs.indexOf(tabId);
      if (index < 0) return {};
      const tabs = current.tabs.filter((t) => t !== tabId);
      const patch: Partial<SessionPanelTab> = { tabs };
      if (isPlanSideTab(tabId)) {
        const sessionId = planSideTabSession(tabId);
        patch.planTabs = current.planTabs.filter((t) => t.sessionId !== sessionId);
      }
      if (tabId === "chat") {
        patch.chatSessionId = null;
        patch.chatParentSessionId = null;
      }
      if (current.activeTab === tabId) {
        // 关闭激活标签：回退到最近的在位标签，全部关闭后面板收起。
        const next = fallbackTab(current.tabs, tabs, tabId);
        patch.activeTab = next;
        if (next) Object.assign(patch, viewOfTab(next));
        else patch.planTabId = null;
      }
      const result: Partial<SidePanelState> = { ...patchTab(s, key, patch) };
      if (tabId === "chat" && s.activeSessionId === key) result.chatInitial = null;
      if (tabs.length === 0) result.open = false;
      return result;
    }),
  activateTab: (tabId) =>
    set((s) => {
      const current = { ...emptyTab(), ...s.sessionTabs[s.activeSessionId] };
      if (!current.tabs.includes(tabId)) return {};
      return patchTab(s, s.activeSessionId, { activeTab: tabId, ...viewOfTab(tabId) });
    }),
  // 兼容旧入口：切换到对应标签（未打开则忽略）。
  setView: (view) => get().activateTab(view),
  // 网页面板导航完成后同步实际地址（地址栏与「网页」标签内容），归属当前会话。
  updateWebUrl: (url) => set((s) => patchTab(s, s.activeSessionId, { webUrl: url })),
  // 顶栏开关：关闭只隐藏面板保留标签；重新打开时若标签全被关掉，回到主页。
  toggle: () =>
    set((s) => {
      if (s.open) return { open: false };
      const current = { ...emptyTab(), ...s.sessionTabs[s.activeSessionId] };
      if (current.tabs.length > 0) return { open: true };
      return { open: true, ...withTab(s, s.activeSessionId, "home") };
    }),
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
