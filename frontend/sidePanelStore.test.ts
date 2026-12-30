import { describe, expect, it } from "vitest";
import { useSidePanel } from "./sidePanelStore";

const panel = () => useSidePanel.getState();
const reset = () => useSidePanel.getState().reset();

describe("面板标签页缺省与按需打开", () => {
  it("缺省只有新标签页标签，打开面板不会预先摆出更改、预览、计划", () => {
    reset();
    expect(panel()).toMatchObject({
      open: false,
      tabs: ["home"],
      activeTab: "home",
      view: "home",
    });
    panel().openHome();
    expect(panel()).toMatchObject({
      open: true,
      tabs: ["home"],
      activeTab: "home",
      view: "home",
    });
  });
  it("桶未建立时打开事件直接以目标标签为首项，不预置新标签页", () => {
    reset();
    panel().openChanges();
    expect(panel().tabs).toEqual(["changes"]);
    expect(panel()).toMatchObject({ activeTab: "changes", view: "changes" });
    panel().openPreview("a.ts");
    expect(panel().tabs).toEqual(["changes", "preview"]);
    expect(panel()).toMatchObject({
      activeTab: "preview",
      view: "preview",
      previewPath: "a.ts",
    });
    panel().openChanges();
    expect(panel().tabs).toEqual(["changes", "preview"]);
    expect(panel().activeTab).toBe("changes");
    panel().openHome();
    expect(panel().tabs).toEqual(["changes", "preview", "home"]);
    expect(panel().activeTab).toBe("home");
  });
  it("面板已打开（含新标签页）时打开事件照常追加并激活，重复打开只激活", () => {
    reset();
    panel().openHome();
    panel().openChanges();
    expect(panel().tabs).toEqual(["home", "changes"]);
    expect(panel()).toMatchObject({ activeTab: "changes", view: "changes" });
    panel().openPreview("a.ts");
    expect(panel().tabs).toEqual(["home", "changes", "preview"]);
    expect(panel()).toMatchObject({
      activeTab: "preview",
      view: "preview",
      previewPath: "a.ts",
    });
    panel().openChanges();
    expect(panel().tabs).toEqual(["home", "changes", "preview"]);
    expect(panel().activeTab).toBe("changes");
  });
  it("预览、网页、PDF 各自只占一个标签，打开新文件只更新内容", () => {
    reset();
    panel().openPreview("a.ts");
    panel().openPreview("b.ts");
    panel().openWeb("https://a.example.com");
    panel().openWeb("https://b.example.com");
    panel().openPdf("a.pdf");
    panel().openPdf("b.pdf");
    expect(panel().tabs).toEqual(["preview", "web", "pdf"]);
    expect(panel()).toMatchObject({
      activeTab: "pdf",
      previewPath: "b.ts",
      webUrl: "https://b.example.com",
      pdfPath: "b.pdf",
    });
  });
});

describe("关闭标签", () => {
  it("关闭激活标签后激活左侧相邻标签，最后一个标签关闭时收起面板", () => {
    reset();
    panel().openHome();
    panel().openChanges();
    panel().openPreview("a.ts");
    panel().closeTab("preview");
    expect(panel()).toMatchObject({ open: true, activeTab: "changes", view: "changes" });
    expect(panel().tabs).toEqual(["home", "changes"]);
    // 关闭非激活标签不影响当前视图。
    panel().closeTab("home");
    expect(panel()).toMatchObject({ activeTab: "changes", view: "changes" });
    expect(panel().tabs).toEqual(["changes"]);
    panel().closeTab("changes");
    expect(panel()).toMatchObject({ open: false, tabs: [], activeTab: null });
  });
  it("关闭最左侧的激活标签时激活右侧相邻标签", () => {
    reset();
    panel().openHome();
    panel().openChanges();
    panel().openPreview("a.ts");
    panel().activateTab("home");
    panel().closeTab("home");
    expect(panel()).toMatchObject({ activeTab: "changes", view: "changes" });
    expect(panel().tabs).toEqual(["changes", "preview"]);
  });
  it("关闭计划详情标签移除计划登记，唯一标签关闭时面板收起", () => {
    reset();
    panel().openPlanDetail("s1", "会话一");
    expect(panel()).toMatchObject({ activeTab: "plan:s1", view: "plans", planTabId: "s1" });
    expect(panel().tabs).toEqual(["plan:s1"]);
    panel().closeTab("plan:s1");
    expect(panel()).toMatchObject({
      open: false,
      activeTab: null,
      planTabId: null,
      planTabs: [],
    });
  });
  it("关闭侧聊标签清除登记与待消费首条文字", () => {
    reset();
    panel().openChat("side-1", "a", "侧聊一", "首条文字");
    expect(panel()).toMatchObject({ activeTab: "side:side-1" });
    panel().closeTab("side:side-1");
    expect(panel()).toMatchObject({
      open: false,
      activeTab: null,
      chatTabs: [],
    });
    expect(panel().consumeChatInitial("side-1")).toBeNull();
  });
  it("close 只隐藏面板且保留标签，重开仍能看到原标签", () => {
    reset();
    panel().openChanges();
    panel().openPreview("a.ts");
    panel().close();
    expect(panel()).toMatchObject({
      open: false,
      tabs: ["changes", "preview"],
      activeTab: "preview",
    });
    panel().openHome();
    expect(panel()).toMatchObject({ open: true, activeTab: "home", view: "home" });
    expect(panel().tabs).toEqual(["changes", "preview", "home"]);
  });
});

describe("右侧面板状态", () => {
  it("openPlans 打开计划视图，close 保留视图而 reset 清理全部状态", () => {
    reset();
    panel().openPreview("a.ts");
    panel().openPlans();
    expect(panel()).toMatchObject({ open: true, view: "plans", previewPath: "a.ts" });
    panel().close();
    expect(panel()).toMatchObject({ open: false, view: "plans" });
    reset();
    expect(panel()).toMatchObject({
      open: false,
      view: "home",
      previewPath: null,
      webUrl: null,
    });
  });
  it("updateWebUrl 同步网页面板实际地址，reset 清理", () => {
    reset();
    panel().openWeb("https://example.com");
    panel().updateWebUrl("https://example.com/next");
    expect(panel().webUrl).toBe("https://example.com/next");
    reset();
    expect(panel().webUrl).toBeNull();
  });
  it("侧聊草稿按会话保留", () => {
    reset();
    panel().setChatDraft("side-1", "草稿一");
    panel().setChatDraft("side-2", "草稿二");
    expect(panel().chatDrafts).toEqual({ "side-1": "草稿一", "side-2": "草稿二" });
    reset();
    expect(panel().chatDrafts).toEqual({});
  });
});

describe("侧聊标签页", () => {
  it("openChat 打开独立侧聊标签并登记绑定与标题，首条文字只消费一次", () => {
    reset();
    panel().openChat("side-1", "a", "会话 A · 侧聊", "顺便问个问题");
    expect(panel()).toMatchObject({ open: true, view: "chat", activeTab: "side:side-1" });
    expect(panel().tabs).toEqual(["side:side-1"]);
    expect(panel().chatTabs).toEqual([{ sessionId: "side-1", parentSessionId: "a" }]);
    expect(panel().chatTitles).toEqual({ "side-1": "会话 A · 侧聊" });
    expect(panel().consumeChatInitial("side-1")).toBe("顺便问个问题");
    expect(panel().consumeChatInitial("side-1")).toBeNull();
    // 未带首条文字的侧聊不产生待消费文字。
    panel().openChat("side-2", "a", "会话 A · 侧聊 2");
    expect(panel().consumeChatInitial("side-2")).toBeNull();
  });
  it("每个侧聊独立一个标签，重复打开只激活已有标签不新增", () => {
    reset();
    panel().openChat("side-1", "a", "侧聊一");
    panel().openChat("side-2", "a", "侧聊二");
    expect(panel().tabs).toEqual(["side:side-1", "side:side-2"]);
    expect(panel().activeTab).toBe("side:side-2");
    expect(panel().chatTabs.map((t) => t.sessionId)).toEqual(["side-1", "side-2"]);
    panel().openChat("side-1", "a", "侧聊一");
    expect(panel().tabs).toEqual(["side:side-1", "side:side-2"]);
    expect(panel().activeTab).toBe("side:side-1");
    expect(panel().chatTabs).toHaveLength(2);
  });
  it("closeChat(sessionId) 只关闭对应侧聊，其他侧聊标签与登记保留", () => {
    reset();
    panel().openChat("side-1", "a", "侧聊一");
    panel().openChat("side-2", "a", "侧聊二", "首条");
    panel().closeChat("side-2");
    expect(panel().tabs).toEqual(["side:side-1"]);
    expect(panel().chatTabs.map((t) => t.sessionId)).toEqual(["side-1"]);
    expect(panel().chatTitles).toEqual({ "side-1": "侧聊一" });
    expect(panel().consumeChatInitial("side-2")).toBeNull();
    // 关闭激活标签后回退到相邻侧聊标签。
    expect(panel().activeTab).toBe("side:side-1");
    expect(panel().view).toBe("chat");
  });
  it("切到其他视图或关闭面板保留侧聊标签，closeChat 清理", () => {
    reset();
    panel().openChat("side-1", "a");
    panel().openPreview("a.ts");
    expect(panel()).toMatchObject({
      view: "preview",
      chatTabs: [{ sessionId: "side-1", parentSessionId: "a" }],
    });
    panel().close();
    expect(panel()).toMatchObject({ open: false });
    expect(panel().chatTabs).toHaveLength(1);
    panel().activateTab("side:side-1");
    panel().closeChat("side-1");
    expect(panel().chatTabs).toEqual([]);
    reset();
  });
  it("closeChat 清除待消费的首条文字，且不把 chatInitials 写入会话桶", () => {
    reset();
    panel().setActiveSession("s1");
    panel().openChat("side-1", "s1", "侧聊一", "首条文字");
    panel().closeChat("side-1");
    expect(panel().consumeChatInitial("side-1")).toBeNull();
    expect(Object.keys(panel().sessionTabs.s1)).not.toContain("chatInitials");
    reset();
  });
  it("切到曾关闭侧聊的会话不丢未消费的首条文字", () => {
    reset();
    panel().setActiveSession("s2");
    panel().openChat("side-2", "s2");
    panel().closeChat("side-2");
    panel().setActiveSession("s1");
    panel().openChat("side-1", "s1", "侧聊一", "首条文字");
    // chatInitials 按侧聊会话 id 顶层分桶，切换展示桶不影响待消费文字。
    panel().setActiveSession("s2");
    expect(panel().consumeChatInitial("side-1")).toBe("首条文字");
    reset();
  });
});

describe("计划标签页", () => {
  it("openPlanDetail 打开独立计划 tab，重复打开只激活不重复追加", () => {
    reset();
    panel().openPlanDetail("s1", "会话一");
    expect(panel()).toMatchObject({ open: true, view: "plans", planTabId: "s1" });
    expect(panel().planTabs).toEqual([{ sessionId: "s1", title: "会话一" }]);
    panel().openPlanDetail("s2");
    expect(panel().planTabs).toEqual([
      { sessionId: "s1", title: "会话一" },
      { sessionId: "s2", title: "计划" },
    ]);
    expect(panel().tabs).toEqual(["plan:s1", "plan:s2"]);
    panel().openPlanDetail("s1", "会话一新名");
    expect(panel().planTabs).toEqual([
      { sessionId: "s1", title: "会话一新名" },
      { sessionId: "s2", title: "计划" },
    ]);
    expect(panel().planTabId).toBe("s1");
    expect(panel().tabs).toEqual(["plan:s1", "plan:s2"]);
  });
  it("closePlanTab 移除标签并回退到相邻标签，计划索引标签保留", () => {
    reset();
    panel().openPlans();
    panel().openPlanDetail("s1");
    panel().openPlanDetail("s2");
    panel().closePlanTab("s2");
    expect(panel().planTabs.map((t) => t.sessionId)).toEqual(["s1"]);
    expect(panel()).toMatchObject({ activeTab: "plan:s1", planTabId: "s1" });
    panel().closePlanTab("s1");
    expect(panel().planTabs).toEqual([]);
    expect(panel().planTabId).toBeNull();
    // 计划索引标签仍在，回退到它而不是缺省新标签页。
    expect(panel()).toMatchObject({ activeTab: "plans", view: "plans" });
  });
  it("openPlans 显示计划索引并清除激活计划 tab，reset 清空", () => {
    reset();
    panel().openPlanDetail("s1");
    panel().openPlans();
    expect(panel()).toMatchObject({ open: true, view: "plans", planTabId: null });
    expect(panel().tabs).toEqual(["plan:s1", "plans"]);
    reset();
    expect(panel().planTabs).toEqual([]);
    expect(panel().planTabId).toBeNull();
  });
});

describe("会话隔离", () => {
  it("初始为无会话哨兵桶，setActiveSession 切换展示桶", () => {
    reset();
    expect(panel().activeSessionId).toBe("");
    panel().setActiveSession("s1");
    expect(panel().activeSessionId).toBe("s1");
    // 目标桶缺失时回缺省新标签页标签，面板开合不受切换影响。
    panel().openChanges();
    panel().setActiveSession("s2");
    expect(panel()).toMatchObject({ open: true, view: "home", tabs: ["home"], activeTab: "home" });
  });
  it("会话各自的标签互不可见，切回恢复标签与激活项", () => {
    reset();
    panel().setActiveSession("s1");
    panel().openWeb("https://a.example.com");
    panel().openPdf("report.pdf");
    panel().openPreview("src/a.ts");
    panel().openPlanDetail("p1", "计划一");
    panel().openChat("side-1", "s1");
    expect(panel()).toMatchObject({
      activeTab: "side:side-1",
      webUrl: "https://a.example.com",
      pdfPath: "report.pdf",
      previewPath: "src/a.ts",
      // planTabId 跟随激活标签：激活侧聊时不再是计划详情。
      planTabId: null,
    });
    expect(panel().tabs).toEqual(["web", "pdf", "preview", "plan:p1", "side:side-1"]);
    // 切到会话二：会话一的标签全部隐藏，只剩缺省新标签页。
    panel().setActiveSession("s2");
    expect(panel()).toMatchObject({
      tabs: ["home"],
      activeTab: "home",
      view: "home",
      webUrl: null,
      pdfPath: null,
      previewPath: null,
      planTabs: [],
      planTabId: null,
      chatTabs: [],
    });
    // 会话二打开自己的网页，地址与会话一互不影响。
    panel().openWeb("https://b.example.com");
    expect(panel()).toMatchObject({ view: "web", webUrl: "https://b.example.com" });
    // 切回会话一：标签与激活项整体恢复。
    panel().setActiveSession("s1");
    expect(panel()).toMatchObject({
      tabs: ["web", "pdf", "preview", "plan:p1", "side:side-1"],
      activeTab: "side:side-1",
      webUrl: "https://a.example.com",
      pdfPath: "report.pdf",
      previewPath: "src/a.ts",
      planTabId: null,
    });
  });
  it("openWeb 指定归属会话时只记录不弹面板，并给该会话追加网页标签", () => {
    reset();
    panel().setActiveSession("s1");
    panel().setActiveSession("s2");
    panel().close();
    panel().openWeb("https://x.example.com", "s1");
    // 非当前会话：只写归属桶，面板保持关闭、当前视图不变。
    expect(panel()).toMatchObject({ open: false, view: "home", webUrl: null });
    expect(panel().sessionTabs.s1).toMatchObject({
      view: "web",
      webUrl: "https://x.example.com",
      tabs: ["web"],
      activeTab: "web",
    });
    panel().setActiveSession("s1");
    expect(panel()).toMatchObject({ view: "web", webUrl: "https://x.example.com" });
  });
  it("updateWebUrl 与计划 tab 操作都归属当前会话的桶", () => {
    reset();
    panel().setActiveSession("s1");
    panel().openWeb("https://a.example.com");
    panel().openPlanDetail("p1");
    panel().setActiveSession("s2");
    panel().updateWebUrl("https://late.example.com");
    panel().openPlanDetail("p2");
    panel().setPlanTabTitle("p2", "计划二");
    expect(panel()).toMatchObject({
      webUrl: "https://late.example.com",
      planTabId: "p2",
    });
    expect(panel().planTabs).toEqual([{ sessionId: "p2", title: "计划二" }]);
    panel().setActiveSession("s1");
    expect(panel()).toMatchObject({ webUrl: "https://a.example.com", planTabId: "p1" });
    expect(panel().planTabs).toEqual([{ sessionId: "p1", title: "计划" }]);
  });
  it("updateWebUrl 带归属会话时只写归属桶并补网页标签，不打扰当前面板", () => {
    reset();
    panel().setActiveSession("s1");
    panel().openWeb("https://a.example.com/one");
    panel().setActiveSession("s2");
    panel().close();
    // 会话 A 的 agent 导航完成（面板已存在场景）：归属 A，只写 A 桶、不弹面板。
    panel().updateWebUrl("https://a.example.com/two", "s1");
    expect(panel()).toMatchObject({ open: false, view: "home", webUrl: null });
    expect(panel().sessionTabs.s1).toMatchObject({
      webUrl: "https://a.example.com/two",
      tabs: ["web"],
      activeTab: "web",
    });
    // 归属当前展示会话时维持原语义：写当前桶。
    panel().setActiveSession("s1");
    panel().updateWebUrl("https://a.example.com/three", "s1");
    expect(panel().webUrl).toBe("https://a.example.com/three");
  });
  it("close 只关面板，会话桶保留；reset 全部还原", () => {
    reset();
    panel().setActiveSession("s1");
    panel().openWeb("https://a.example.com");
    panel().setActiveSession("s2");
    panel().openPreview("b.ts");
    panel().close();
    expect(panel().open).toBe(false);
    panel().setActiveSession("s1");
    panel().openHome();
    expect(panel()).toMatchObject({ open: true, view: "home" });
    expect(panel().webUrl).toBe("https://a.example.com");
    reset();
    expect(panel()).toMatchObject({
      open: false,
      activeSessionId: "",
      view: "home",
      webUrl: null,
    });
    expect(panel().sessionTabs).toEqual({});
  });
  it("forgetSessions 清理被删会话的桶、桶内引用与指向它的标签", () => {
    reset();
    panel().setActiveSession("s1");
    panel().openWeb("https://a.example.com");
    panel().openChat("side-1", "s1");
    panel().setChatDraft("side-1", "草稿");
    panel().openPlanDetail("p3");
    panel().setActiveSession("s2");
    panel().openPreview("b.ts");
    // 当前会话 s2 打开过指向 s3 的计划 tab；删除 s1（被引用桶）、s3（被引用）、side-1（侧聊会话）。
    panel().openPlanDetail("s3");
    panel().forgetSessions(["s1", "s3", "side-1"]);
    const state = panel();
    expect(state.sessionTabs.s1).toBeUndefined();
    expect(state.sessionTabs.s2).toMatchObject({ previewPath: "b.ts", planTabId: null });
    expect(state.sessionTabs.s2.planTabs.map((t) => t.sessionId)).toEqual([]);
    expect(state.sessionTabs.s2.tabs).toEqual(["preview"]);
    expect(state.chatDrafts).toEqual({});
    // 激活的计划详情标签被清除后回退到仍存在的标签，计划索引标签保留。
    expect(state).toMatchObject({
      activeTab: "preview",
      view: "preview",
      planTabId: null,
      webUrl: null,
      chatTabs: [],
    });
  });
  it("forgetSessions 清理父会话被删时桶内的侧聊标签，其他侧聊保留", () => {
    reset();
    panel().setActiveSession("s1");
    panel().openChat("side-1", "s1", "侧聊一");
    panel().openChat("side-2", "s1", "侧聊二");
    // 删除父会话 s1：桶内指向它的两个侧聊标签都要清除；当前展示桶被删后展示态回退缺省新标签页。
    panel().forgetSessions(["s1"]);
    expect(panel().chatTabs).toEqual([]);
    expect(panel().tabs).toEqual(["home"]);
    reset();
  });
});
