import { describe, expect, it } from "vitest";
import { useSidePanel } from "./sidePanelStore";

describe("右侧面板状态", () => {
  it("openPlans 打开计划视图，close 保留视图而 reset 清理全部状态", () => {
    useSidePanel.getState().reset();
    useSidePanel.getState().openPreview("a.ts");
    useSidePanel.getState().openPlans();
    expect(useSidePanel.getState()).toMatchObject({
      open: true,
      view: "plans",
      previewPath: "a.ts",
    });
    useSidePanel.getState().close();
    expect(useSidePanel.getState()).toMatchObject({ open: false, view: "plans" });
    useSidePanel.getState().reset();
    expect(useSidePanel.getState()).toMatchObject({
      open: false,
      view: "changes",
      previewPath: null,
      webUrl: null,
    });
  });
  it("openPreview 打开面板、切到预览并记录文件路径", () => {
    useSidePanel.getState().reset();
    useSidePanel.getState().openPreview("src/app.ts");
    const state = useSidePanel.getState();
    expect(state.open).toBe(true);
    expect(state.view).toBe("preview");
    expect(state.previewPath).toBe("src/app.ts");
  });
  it("openChanges 打开面板并回到更改视图，保留预览路径", () => {
    useSidePanel.getState().reset();
    useSidePanel.getState().openPreview("a.ts");
    useSidePanel.getState().openChanges();
    const state = useSidePanel.getState();
    expect(state.open).toBe(true);
    expect(state.view).toBe("changes");
    expect(state.previewPath).toBe("a.ts");
  });
  it("toggle 切换开合，close 只隐藏不丢视图状态，reset 全部还原", () => {
    useSidePanel.getState().reset();
    useSidePanel.getState().openPreview("a.ts");
    useSidePanel.getState().toggle();
    expect(useSidePanel.getState().open).toBe(false);
    useSidePanel.getState().toggle();
    expect(useSidePanel.getState().open).toBe(true);
    useSidePanel.getState().close();
    expect(useSidePanel.getState().previewPath).toBe("a.ts");
    useSidePanel.getState().reset();
    const state = useSidePanel.getState();
    expect(state.open).toBe(false);
    expect(state.view).toBe("changes");
    expect(state.previewPath).toBeNull();
  });
  it("updateWebUrl 同步网页面板实际地址，reset 清理", () => {
    useSidePanel.getState().reset();
    useSidePanel.getState().openWeb("https://example.com");
    useSidePanel.getState().updateWebUrl("https://example.com/next");
    expect(useSidePanel.getState().webUrl).toBe("https://example.com/next");
    useSidePanel.getState().reset();
    expect(useSidePanel.getState().webUrl).toBeNull();
  });
  it("openHome 打开面板并显示主页视图，close 只隐藏", () => {
    useSidePanel.getState().reset();
    useSidePanel.getState().openHome();
    expect(useSidePanel.getState()).toMatchObject({ open: true, view: "home" });
    useSidePanel.getState().close();
    expect(useSidePanel.getState()).toMatchObject({ open: false, view: "home" });
    useSidePanel.getState().reset();
    expect(useSidePanel.getState().view).toBe("changes");
  });
  it("openChat 打开侧聊视图并记录会话与父会话，首条文字只消费一次", () => {
    useSidePanel.getState().reset();
    useSidePanel.getState().openChat("side-1", "a", "顺便问个问题");
    expect(useSidePanel.getState()).toMatchObject({
      open: true,
      view: "chat",
      chatSessionId: "side-1",
      chatParentSessionId: "a",
      chatInitial: { sessionId: "side-1", text: "顺便问个问题" },
    });
    expect(useSidePanel.getState().consumeChatInitial("side-1")).toBe("顺便问个问题");
    expect(useSidePanel.getState().chatInitial).toBeNull();
    expect(useSidePanel.getState().consumeChatInitial("side-1")).toBeNull();
  });
  it("切到其他视图或关闭面板保留侧聊会话，closeChat/reset 清理", () => {
    useSidePanel.getState().reset();
    useSidePanel.getState().openChat("side-1", "a");
    useSidePanel.getState().openPreview("a.ts");
    expect(useSidePanel.getState()).toMatchObject({ view: "preview", chatSessionId: "side-1" });
    useSidePanel.getState().close();
    expect(useSidePanel.getState()).toMatchObject({ open: false, chatSessionId: "side-1" });
    useSidePanel.getState().setView("chat");
    useSidePanel.getState().closeChat();
    expect(useSidePanel.getState()).toMatchObject({
      view: "changes",
      chatSessionId: null,
      chatParentSessionId: null,
    });
    useSidePanel.getState().reset();
  });
  it("closeChat 清除待消费的首条文字，且不把 chatInitial 写入会话桶", () => {
    useSidePanel.getState().reset();
    const panel = useSidePanel.getState();
    panel.setActiveSession("s1");
    panel.openChat("side-1", "s1", "首条文字");
    panel.closeChat();
    expect(useSidePanel.getState().chatInitial).toBeNull();
    expect(Object.keys(useSidePanel.getState().sessionTabs.s1)).not.toContain("chatInitial");
    useSidePanel.getState().reset();
  });
  it("切到曾关闭侧聊的会话不丢未消费的首条文字", () => {
    useSidePanel.getState().reset();
    const panel = useSidePanel.getState();
    panel.setActiveSession("s2");
    panel.openChat("side-2", "s2");
    panel.closeChat();
    panel.setActiveSession("s1");
    panel.openChat("side-1", "s1", "首条文字");
    // 会话二的桶不应残留 chatInitial；否则切回会话二时未消费的首条文字被覆盖丢失。
    panel.setActiveSession("s2");
    expect(useSidePanel.getState().chatInitial).toEqual({ sessionId: "side-1", text: "首条文字" });
    useSidePanel.getState().reset();
  });
  it("侧聊草稿按会话保留", () => {
    useSidePanel.getState().reset();
    useSidePanel.getState().setChatDraft("side-1", "草稿一");
    useSidePanel.getState().setChatDraft("side-2", "草稿二");
    expect(useSidePanel.getState().chatDrafts).toEqual({ "side-1": "草稿一", "side-2": "草稿二" });
    useSidePanel.getState().reset();
    expect(useSidePanel.getState().chatDrafts).toEqual({});
  });
});

describe("计划标签页", () => {
  it("openPlanDetail 打开独立计划 tab，重复打开只激活不重复追加", () => {
    useSidePanel.getState().reset();
    useSidePanel.getState().openPlanDetail("s1", "会话一");
    expect(useSidePanel.getState()).toMatchObject({
      open: true,
      view: "plans",
      planTabId: "s1",
    });
    expect(useSidePanel.getState().planTabs).toEqual([{ sessionId: "s1", title: "会话一" }]);
    useSidePanel.getState().openPlanDetail("s2");
    expect(useSidePanel.getState().planTabs).toEqual([
      { sessionId: "s1", title: "会话一" },
      { sessionId: "s2", title: "计划" },
    ]);
    useSidePanel.getState().openPlanDetail("s1", "会话一新名");
    expect(useSidePanel.getState().planTabs).toEqual([
      { sessionId: "s1", title: "会话一新名" },
      { sessionId: "s2", title: "计划" },
    ]);
    expect(useSidePanel.getState().planTabId).toBe("s1");
  });
  it("closePlanTab 移除标签；关闭激活 tab 回到计划索引", () => {
    useSidePanel.getState().reset();
    useSidePanel.getState().openPlanDetail("s1");
    useSidePanel.getState().openPlanDetail("s2");
    useSidePanel.getState().openPlanDetail("s1");
    useSidePanel.getState().closePlanTab("s2");
    expect(useSidePanel.getState().planTabs.map((t) => t.sessionId)).toEqual(["s1"]);
    expect(useSidePanel.getState().planTabId).toBe("s1");
    useSidePanel.getState().closePlanTab("s1");
    expect(useSidePanel.getState().planTabs).toEqual([]);
    expect(useSidePanel.getState().planTabId).toBeNull();
    expect(useSidePanel.getState().view).toBe("plans");
  });
  it("openPlans 显示计划索引并清除激活计划 tab，reset 清空", () => {
    useSidePanel.getState().reset();
    useSidePanel.getState().openPlanDetail("s1");
    useSidePanel.getState().openPlans();
    expect(useSidePanel.getState()).toMatchObject({ open: true, view: "plans", planTabId: null });
    useSidePanel.getState().reset();
    expect(useSidePanel.getState().planTabs).toEqual([]);
    expect(useSidePanel.getState().planTabId).toBeNull();
  });
});

describe("会话隔离", () => {
  it("初始为无会话哨兵桶，setActiveSession 切换展示桶", () => {
    useSidePanel.getState().reset();
    expect(useSidePanel.getState().activeSessionId).toBe("");
    useSidePanel.getState().setActiveSession("s1");
    expect(useSidePanel.getState().activeSessionId).toBe("s1");
    // 目标桶缺失时回缺省视图，面板开合不受切换影响。
    useSidePanel.getState().openHome();
    useSidePanel.getState().setActiveSession("s2");
    expect(useSidePanel.getState()).toMatchObject({ open: true, view: "changes" });
  });
  it("会话各自的网页、PDF、预览与计划 tab 互不可见，切回恢复", () => {
    useSidePanel.getState().reset();
    const panel = useSidePanel.getState();
    panel.setActiveSession("s1");
    panel.openWeb("https://a.example.com");
    panel.openPdf("report.pdf");
    panel.openPreview("src/a.ts");
    panel.openPlanDetail("p1", "计划一");
    panel.openChat("side-1", "s1");
    expect(useSidePanel.getState()).toMatchObject({
      view: "chat",
      webUrl: "https://a.example.com",
      pdfPath: "report.pdf",
      previewPath: "src/a.ts",
      planTabId: "p1",
      chatSessionId: "side-1",
    });
    // 切到会话二：会话一的 tab 全部隐藏，视图回缺省。
    useSidePanel.getState().setActiveSession("s2");
    expect(useSidePanel.getState()).toMatchObject({
      view: "changes",
      webUrl: null,
      pdfPath: null,
      previewPath: null,
      planTabs: [],
      planTabId: null,
      chatSessionId: null,
      chatParentSessionId: null,
    });
    // 会话二打开自己的网页，地址与会话一互不影响。
    useSidePanel.getState().openWeb("https://b.example.com");
    expect(useSidePanel.getState()).toMatchObject({
      view: "web",
      webUrl: "https://b.example.com",
    });
    // 切回会话一：tab 与视图整体恢复。
    useSidePanel.getState().setActiveSession("s1");
    expect(useSidePanel.getState()).toMatchObject({
      view: "chat",
      webUrl: "https://a.example.com",
      pdfPath: "report.pdf",
      previewPath: "src/a.ts",
      planTabId: "p1",
      chatSessionId: "side-1",
    });
  });
  it("openWeb 指定归属会话时只记录不弹面板", () => {
    useSidePanel.getState().reset();
    const panel = useSidePanel.getState();
    panel.setActiveSession("s1");
    panel.setActiveSession("s2");
    panel.close();
    panel.openWeb("https://x.example.com", "s1");
    // 非当前会话：只写归属桶，面板保持关闭、当前视图不变。
    expect(useSidePanel.getState()).toMatchObject({ open: false, view: "changes", webUrl: null });
    expect(useSidePanel.getState().sessionTabs.s1).toMatchObject({
      view: "web",
      webUrl: "https://x.example.com",
    });
    useSidePanel.getState().setActiveSession("s1");
    expect(useSidePanel.getState()).toMatchObject({ view: "web", webUrl: "https://x.example.com" });
  });
  it("updateWebUrl 与计划 tab 操作都归属当前会话的桶", () => {
    useSidePanel.getState().reset();
    const panel = useSidePanel.getState();
    panel.setActiveSession("s1");
    panel.openWeb("https://a.example.com");
    panel.openPlanDetail("p1");
    panel.setActiveSession("s2");
    panel.updateWebUrl("https://late.example.com");
    panel.openPlanDetail("p2");
    panel.setPlanTabTitle("p2", "计划二");
    expect(useSidePanel.getState()).toMatchObject({
      webUrl: "https://late.example.com",
      planTabId: "p2",
    });
    expect(useSidePanel.getState().planTabs).toEqual([{ sessionId: "p2", title: "计划二" }]);
    useSidePanel.getState().setActiveSession("s1");
    expect(useSidePanel.getState()).toMatchObject({
      webUrl: "https://a.example.com",
      planTabId: "p1",
    });
    expect(useSidePanel.getState().planTabs).toEqual([{ sessionId: "p1", title: "计划" }]);
  });
  it("close 只关面板，会话桶保留；reset 全部还原", () => {
    useSidePanel.getState().reset();
    const panel = useSidePanel.getState();
    panel.setActiveSession("s1");
    panel.openWeb("https://a.example.com");
    panel.setActiveSession("s2");
    panel.openPreview("b.ts");
    panel.close();
    expect(useSidePanel.getState().open).toBe(false);
    panel.setActiveSession("s1");
    panel.openHome();
    expect(useSidePanel.getState()).toMatchObject({ open: true, view: "home" });
    expect(useSidePanel.getState().webUrl).toBe("https://a.example.com");
    useSidePanel.getState().reset();
    expect(useSidePanel.getState()).toMatchObject({
      open: false,
      activeSessionId: "",
      view: "changes",
      webUrl: null,
    });
    expect(useSidePanel.getState().sessionTabs).toEqual({});
  });
  it("forgetSessions 清理被删会话的桶与桶内引用", () => {
    useSidePanel.getState().reset();
    const panel = useSidePanel.getState();
    panel.setActiveSession("s1");
    panel.openWeb("https://a.example.com");
    panel.openChat("side-1", "s1");
    panel.setChatDraft("side-1", "草稿");
    panel.openPlanDetail("p3");
    panel.setActiveSession("s2");
    panel.openPreview("b.ts");
    // 当前会话 s2 打开过指向 s3 的计划 tab；删除 s1（当前桶）、s3（被引用）、side-1（侧聊会话）。
    panel.openPlanDetail("s3");
    panel.forgetSessions(["s1", "s3", "side-1"]);
    const state = useSidePanel.getState();
    expect(state.sessionTabs.s1).toBeUndefined();
    expect(state.sessionTabs.s2).toMatchObject({ previewPath: "b.ts", planTabId: null });
    expect(state.sessionTabs.s2.planTabs.map((t) => t.sessionId)).toEqual([]);
    expect(state.chatDrafts).toEqual({});
    // 当前桶未被删除：视图保留（计划索引），被清掉的只有引用数据。
    expect(state).toMatchObject({
      view: "plans",
      planTabId: null,
      webUrl: null,
      chatSessionId: null,
    });
  });
});
