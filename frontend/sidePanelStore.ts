import { create } from "zustand";
export type SideView = "home" | "changes" | "preview" | "web" | "plans" | "pdf" | "chat";
/// 计划详情标签：每个会话一个，复用「计划」视图并按会话区分。
export type PlanSideTab = `plan:${string}`;
/// 侧聊标签：每个侧聊会话一个独立标签，复用「侧聊」视图并按侧聊区分。
export type SideChatTab = `side:${string}`;
export type SideTabId = SideView | PlanSideTab | SideChatTab;
const PLAN_PREFIX = "plan:";
const CHAT_PREFIX = "side:";
export const planSideTab = (sessionId: string): PlanSideTab => `${PLAN_PREFIX}${sessionId}`;
export const isPlanSideTab = (tab: SideTabId): tab is PlanSideTab => tab.startsWith(PLAN_PREFIX);
export const planSideTabSession = (tab: PlanSideTab) => tab.slice(PLAN_PREFIX.length);
export const sideChatTab = (sessionId: string): SideChatTab => `${CHAT_PREFIX}${sessionId}`;
export const isSideChatTab = (tab: SideTabId): tab is SideChatTab => tab.startsWith(CHAT_PREFIX);
export const sideChatTabSession = (tab: SideChatTab) => tab.slice(CHAT_PREFIX.length);
export interface PlanTab {
  sessionId: string;
  title: string;
}
/// 侧聊标签登记：标签归属打开时刻的父会话桶，登记侧聊与父会话的父子关系。
export interface ChatTabBinding {
  sessionId: string;
  parentSessionId: string | null;
}
/// /side 携带的首条文字载荷（保留类型供调用方表达；存储按侧聊会话 id 分桶）。
export interface ChatInitial {
  sessionId: string;
  text: string;
}
/// 单个会话的面板状态桶：已打开的标签、网页、PDF、预览、计划标签页与侧聊标签登记都随会话隔离，
/// 切换会话时展示另一桶，切回时整体恢复（含标签与最后激活的那一个）。
export interface SessionPanelTab {
  view: SideView;
  /// 已打开标签（从左到右）；桶缺失的展示态只有新标签页（home），其余视图由打开事件按需追加。
  tabs: SideTabId[];
  /// 当前激活标签；关闭最后一个标签后为 null（面板随之收起）。
  activeTab: SideTabId | null;
  previewPath: string | null;
  webUrl: string | null;
  pdfPath: string | null;
  pdfRevision: number;
  planTabs: PlanTab[];
  planTabId: string | null;
  chatTabs: ChatTabBinding[];
  chatTitles: Record<string, string>;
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
  chatTabs: [],
  chatTitles: {},
});
interface SidePanelState extends SessionPanelTab {
  open: boolean;
  /// 展示中的会话桶（无会话/草稿态为空串哨兵桶）。
  activeSessionId: string;
  sessionTabs: Record<string, SessionPanelTab>;
  chatDrafts: Record<string, string>;
  /// /side 携带的首条文字：按侧聊会话 id 分桶，由侧聊视图在时间线激活后消费。
  chatInitials: Record<string, string>;
  setActiveSession: (sessionId: string) => void;
  /// 会话删除后遗忘其面板状态：删桶、清各桶内指向被删会话的侧聊标签、计划标签页与对应标签。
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
  openChat: (
    sessionId: string,
    parentSessionId: string | null,
    title?: string,
    initialText?: string,
  ) => void;
  setChatDraft: (sessionId: string, text: string) => void;
  consumeChatInitial: (sessionId: string) => string | null;
  /// 关闭对应侧聊标签并清除登记与待消费首条文字；其他侧聊标签保留。
  closeChat: (sessionId: string) => void;
  /// 关闭标签；关闭激活标签时优先激活左侧相邻标签，全部关闭后面板收起。
  closeTab: (tab: SideTabId) => void;
  /// 切到已打开的标签（未打开则忽略）。
  activateTab: (tab: SideTabId) => void;
  setView: (view: SideView) => void;
  /// ownerSessionId 用于导航回显归属：命令窗口内的 agent 导航按发起会话写桶
  /// （非当前会话只记录、不弹面板），无归属（用户手动导航）写当前会话桶。
  updateWebUrl: (url: string | null, ownerSessionId?: string) => void;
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
/// 标签对应的视图与激活中的计划会话：计划详情标签复用「计划」视图，侧聊标签复用「侧聊」视图。
function viewOfTab(tab: SideTabId): { view: SideView; planTabId: string | null } {
  if (isPlanSideTab(tab)) return { view: "plans", planTabId: planSideTabSession(tab) };
  if (isSideChatTab(tab)) return { view: "chat", planTabId: null };
  return { view: tab, planTabId: null };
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
/// 打开标签：桶已存在时已打开只激活、未打开按需追加；extra 承载文件路径、网页地址等载荷。
/// 桶未建立（该会话面板从未打开过）时目标标签即首个标签，不预置缺省新标签页。
function withTab(
  state: SidePanelState,
  key: string,
  tab: SideTabId,
  extra: Partial<SessionPanelTab> = {},
): Partial<SidePanelState> {
  const current = state.sessionTabs[key] ?? { ...emptyTab(), tabs: [] };
  const tabs = current.tabs.includes(tab) ? current.tabs : [...current.tabs, tab];
  return patchTab(state, key, { ...extra, tabs, activeTab: tab, ...viewOfTab(tab) });
}
/// 生成去掉指定键的记录副本（chatTitles、chatInitials 局部删除用）。
function withoutKey(record: Record<string, string>, key: string): Record<string, string> {
  const next = { ...record };
  delete next[key];
  return next;
}
export const useSidePanel = create<SidePanelState>((set, get) => ({
  open: false,
  activeSessionId: "",
  sessionTabs: {},
  chatDrafts: {},
  chatInitials: {},
  ...emptyTab(),
  // 切换展示桶：桶缺失时用缺省新标签页标签，面板开合保持不变。
  setActiveSession: (sessionId) =>
    set((s) => ({
      activeSessionId: sessionId,
      ...(s.sessionTabs[sessionId] ?? emptyTab()),
    })),
  // 删除会话后清理：桶、各桶内侧聊标签（指向被删的侧聊或父会话）、计划标签页、
  // 指向被删会话的标签、草稿与首条文字。
  forgetSessions: (sessionIds) =>
    set((s) => {
      const deleted = new Set(sessionIds);
      const sessionTabs: Record<string, SessionPanelTab> = {};
      for (const [key, tab] of Object.entries(s.sessionTabs)) {
        if (deleted.has(key)) continue;
        const removedChats = tab.chatTabs.filter(
          (t) =>
            deleted.has(t.sessionId) ||
            (t.parentSessionId !== null && deleted.has(t.parentSessionId)),
        );
        const removedIds = new Set(removedChats.map((t) => t.sessionId));
        const chatTabs = tab.chatTabs.filter((t) => !removedIds.has(t.sessionId));
        const chatTitles: Record<string, string> = {};
        for (const [id, title] of Object.entries(tab.chatTitles))
          if (!removedIds.has(id)) chatTitles[id] = title;
        const planTabs = tab.planTabs.filter((t) => !deleted.has(t.sessionId));
        const tabs = tab.tabs.filter(
          (t) =>
            (!isSideChatTab(t) || !removedIds.has(sideChatTabSession(t))) &&
            (!isPlanSideTab(t) || !deleted.has(planSideTabSession(t))),
        );
        // 激活标签被清除时回退到最近的在位标签；不再有标签即视为空面板。
        const activeTab = fallbackTab(tab.tabs, tabs, tab.activeTab);
        const derived = activeTab ? viewOfTab(activeTab) : { view: tab.view, planTabId: null };
        const changed =
          removedChats.length > 0 ||
          chatTabs.length !== tab.chatTabs.length ||
          planTabs.length !== tab.planTabs.length ||
          tabs.length !== tab.tabs.length ||
          activeTab !== tab.activeTab;
        sessionTabs[key] = changed
          ? {
              ...tab,
              chatTabs,
              chatTitles,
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
      const chatInitials = Object.fromEntries(
        Object.entries(s.chatInitials).filter(([id]) => !deleted.has(id)),
      );
      const result: Partial<SidePanelState> = { sessionTabs, chatDrafts, chatInitials };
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
  // 新标签页（home）：顶栏侧面板开关与标签栏「+」的落点，集中承载搜索入口与「查看更改 / 侧边聊天 / 计划」按钮。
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
  // 侧聊：每个侧聊会话一个独立标签（绑定写父会话即打开时刻会话的桶）；重复打开只激活已有
  // 标签并回填标题。带首条文字时记录到 chatInitials，由侧聊视图在时间线激活后消费，
  // 避免实时事件早于 timeline 建立被 useChat 丢弃。
  openChat: (sessionId, parentSessionId, title, initialText) =>
    set((s) => {
      const tab = s.sessionTabs[s.activeSessionId] ?? { ...emptyTab(), tabs: [] };
      const chatTabs = tab.chatTabs.some((t) => t.sessionId === sessionId)
        ? tab.chatTabs.map((t) => (t.sessionId === sessionId ? { ...t, parentSessionId } : t))
        : [...tab.chatTabs, { sessionId, parentSessionId }];
      const chatTitles = {
        ...tab.chatTitles,
        [sessionId]: title ?? tab.chatTitles[sessionId] ?? "侧聊",
      };
      return {
        open: true,
        chatInitials: initialText?.trim()
          ? { ...s.chatInitials, [sessionId]: initialText }
          : s.chatInitials,
        ...withTab(s, s.activeSessionId, sideChatTab(sessionId), { chatTabs, chatTitles }),
      };
    }),
  setChatDraft: (sessionId, text) =>
    set((s) => ({ chatDrafts: { ...s.chatDrafts, [sessionId]: text } })),
  consumeChatInitial: (sessionId) => {
    const text = get().chatInitials[sessionId];
    if (text === undefined) return null;
    set({ chatInitials: withoutKey(get().chatInitials, sessionId) });
    return text;
  },
  // 关闭侧聊标签：标签与登记一起移除，其他侧聊标签与已输入草稿保留。
  closeChat: (sessionId) => get().closeTab(sideChatTab(sessionId)),
  closeTab: (tabId) =>
    set((s) => {
      const key = s.activeSessionId;
      const current = { ...emptyTab(), ...s.sessionTabs[key] };
      const index = current.tabs.indexOf(tabId);
      if (index < 0) return {};
      const tabs = current.tabs.filter((t) => t !== tabId);
      const patch: Partial<SessionPanelTab> = { tabs };
      const result: Partial<SidePanelState> = {};
      if (isPlanSideTab(tabId)) {
        const sessionId = planSideTabSession(tabId);
        patch.planTabs = current.planTabs.filter((t) => t.sessionId !== sessionId);
      }
      if (isSideChatTab(tabId)) {
        // 关闭侧聊标签：登记与标题一起移除；待消费首条文字按侧聊 id 顶层清理，无条件清除。
        const sessionId = sideChatTabSession(tabId);
        patch.chatTabs = current.chatTabs.filter((t) => t.sessionId !== sessionId);
        patch.chatTitles = withoutKey(current.chatTitles, sessionId);
        result.chatInitials = withoutKey(s.chatInitials, sessionId);
      }
      if (current.activeTab === tabId) {
        // 关闭激活标签：回退到最近的在位标签，全部关闭后面板收起。
        const next = fallbackTab(current.tabs, tabs, tabId);
        patch.activeTab = next;
        if (next) Object.assign(patch, viewOfTab(next));
        else patch.planTabId = null;
      }
      Object.assign(result, patchTab(s, key, patch));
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
  // 网页面板导航完成后同步实际地址（地址栏与「网页」标签内容）：带归属会话
  // （命令窗口内的 agent 导航）只写归属桶并补网页标签，不打扰当前面板；
  // 无归属（用户手动导航）归属当前会话。
  updateWebUrl: (url, ownerSessionId) =>
    set((s) => {
      if (ownerSessionId && ownerSessionId !== s.activeSessionId)
        return withTab(s, ownerSessionId, "web", { webUrl: url });
      return patchTab(s, s.activeSessionId, { webUrl: url });
    }),
  // 顶栏开关：关闭只隐藏面板保留标签；重新打开时若标签全被关掉，回到新标签页。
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
      chatInitials: {},
      ...emptyTab(),
    }),
}));
