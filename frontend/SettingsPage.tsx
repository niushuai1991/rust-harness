import { useEffect, useRef, useState, type ReactNode } from "react";
import {
  ArrowRight,
  Archive,
  Bookmark,
  Brain,
  Check,
  ChevronRight,
  Cpu,
  Folder,
  Gauge,
  Globe,
  Info,
  Layers,
  Plug,
  Settings,
  ShieldCheck,
  Sparkles,
  Terminal,
  Undo2,
  X,
  type LucideIcon,
} from "lucide-react";
import { relativeLabel } from "./sessionList";
import type { SessionInfo, ModelConfig, WorkspaceInfo, ExecutionMode } from "./types";
import { PerformancePanel } from "./PerformancePanel";
import { NetworkPanel } from "./NetworkPanel";
import { ModelPanel } from "./ModelPanel";
import { AboutPanel } from "./AboutPanel";
import { McpPanel } from "./McpPanel";
import { HookSettingsPanel } from "./HookSettingsPanel";
import { LspPanel } from "./LspPanel";
import { MemoryPanel } from "./MemoryPanel";
import { WasmPluginsPanel } from "./WasmPluginsPanel";
import { FilePluginsPanel } from "./FilePluginsPanel";
import { RemotePanel } from "./RemotePanel";

export type SettingsPanelId = "presets" | "skills";
type SettingsSectionId =
  | "overview"
  | SettingsPanelId
  | "archive"
  | "memory"
  | "performance"
  | "network"
  | "models"
  | "mcp"
  | "lsp"
  | "hooks"
  | "plugins"
  | "remote"
  | "about";

export type SettingsCategoryId = Exclude<SettingsSectionId, "overview">;
type SettingsItem = {
  id: SettingsCategoryId;
  title: string;
  description: string;
  summary: string;
  group: string;
  icon: LucideIcon;
  legacyPanel?: SettingsPanelId;
};
const ITEMS: SettingsItem[] = [
  {
    id: "presets",
    title: "能力预设",
    description: "组合模型、推理档位与审批策略，保存常用工作方式。",
    summary: "3 个示例预设",
    group: "工作方式",
    icon: Bookmark,
    legacyPanel: "presets",
  },
  {
    id: "skills",
    title: "技能",
    description: "管理项目与用户技能，让助手按需加载专用工作指引。",
    summary: "2 个示例技能",
    group: "工作方式",
    icon: Sparkles,
    legacyPanel: "skills",
  },
  {
    id: "performance",
    title: "性能",
    description: "调整工具并发调度与上限、上下文自动压缩、HTTP 连接复用。",
    summary: "默认全部开启",
    group: "工作方式",
    icon: Gauge,
  },
  {
    id: "memory",
    title: "记忆",
    description: "自动记忆开关与当前项目的记忆内容预览。",
    summary: "默认开启 · 按项目维护",
    group: "工作方式",
    icon: Brain,
  },
  {
    id: "archive",
    title: "存档管理",
    description: "集中查看各项目的已归档会话，随时恢复到任务列表。",
    summary: "按项目分组 · 可恢复",
    group: "会话",
    icon: Archive,
  },
  {
    id: "plugins",
    title: "插件与权限",
    description: "导入 WASM 插件并授予能力，从市场安装文件插件并管理启停。",
    summary: "WASM 插件 · 文件插件市场",
    group: "扩展与安全",
    icon: Plug,
  },
  {
    id: "mcp",
    title: "MCP 配置",
    description: "添加和管理 MCP 服务器与会话连接。",
    summary: "服务器与连接",
    group: "扩展与安全",
    icon: Plug,
  },
  {
    id: "lsp",
    title: "LSP 配置",
    description: "管理语言服务器、自动诊断和运行状态。",
    summary: "语言服务器与诊断",
    group: "扩展与安全",
    icon: Plug,
  },
  {
    id: "hooks",
    title: "Agent Hooks",
    description: "选择兼容模式，添加并审核当前项目的命令 Hook。",
    summary: "兼容模式与项目 Hook",
    group: "扩展与安全",
    icon: ShieldCheck,
  },
  {
    id: "models",
    title: "模型设置",
    description: "管理模型供应商、API 连接与可用模型。",
    summary: "管理供应商与模型",
    group: "扩展与安全",
    icon: Cpu,
  },
  {
    id: "network",
    title: "网络",
    description: "配置模型与账号登录的代理：不使用代理、跟随系统或自定义地址。",
    summary: "默认跟随系统",
    group: "扩展与安全",
    icon: Globe,
  },
  {
    id: "remote",
    title: "手机连接",
    description: "配置自有中转服务器，手机浏览器扫码后操作同一套界面。",
    summary: "默认停用 · 扫码配对",
    group: "扩展与安全",
    icon: Globe,
  },
  {
    id: "about",
    title: "关于",
    description: "查看版本号、构建时间与对应的提交记录。",
    summary: "版本与构建信息",
    group: "关于",
    icon: Info,
  },
];
const GROUPS = ["工作方式", "会话", "扩展与安全", "关于"];
const INTRO: Record<SettingsCategoryId, string> = {
  presets: "把常用模型、推理档位和审批方式保存为一组配置，供 CLI / JSON-RPC / ACP 经预设名引用。",
  skills: "查看当前工作区和用户目录中的技能，并管理它们是否参与助手的技能目录。",
  performance:
    "工具并发调度、上下文自动压缩与 HTTP 连接复用均可独立开关；调整立即生效，下一回合起生效。",
  memory: "开启自动记忆后，助手跨会话维护项目记忆（偏好、更正与背景），无需手写指令文件。",
  plugins:
    "管理两类插件：WASM 插件从本地导入并按清单授权；文件插件从市场安装，提供技能、斜杠命令与 MCP 服务器，与 CLI 共用同一份登记。",
  mcp: "管理全局和当前项目的 MCP 服务器及会话连接。",
  lsp: "启用代码语义导航和编辑后的自动诊断，管理语言服务器配置。",
  hooks: "查看用户和项目配置中的 Hook，并管理当前会话执行目录中的项目 Hook。",
  models: "管理模型供应商、凭据和模型目录；API 密钥只保存在系统凭据管理器中。",
  network:
    "代理设置作用于模型请求、ChatGPT 账号登录、模型列表与额度查询；不使用代理时会忽略环境变量与系统代理。",
  archive: "归档后的会话不会出现在任务列表里，但仍保留在本机；在这里按项目查看并恢复。",
  remote:
    "手机浏览器经自有服务器中转接入桌面：扫码配对后可浏览会话、发送输入和处理审批，桌面端保持原样。",
  about: "查看当前安装的版本号、构建时间与对应的提交记录。",
};

export function SettingsPage({
  onClose,
  onOpenPanel,
  archivedSessions,
  projectName,
  onRestore,
  models,
  onModelsSaved,
  initialSection,
  workspaceId,
  sessionId,
  sessionMode,
  workspaces,
  onPluginChanged,
}: {
  onClose: () => void;
  onOpenPanel: (panel: SettingsPanelId) => void;
  archivedSessions: SessionInfo[];
  projectName: (id: string) => string;
  onRestore: (id: string) => void;
  models: ModelConfig[];
  onModelsSaved: () => Promise<void>;
  initialSection?: SettingsCategoryId;
  workspaceId: string;
  sessionId: string;
  sessionMode?: ExecutionMode;
  workspaces: WorkspaceInfo[];
  onPluginChanged?: () => void;
}) {
  const [active, setActive] = useState<SettingsSectionId>(initialSection ?? "overview");
  const dialogRef = useRef<HTMLDivElement>(null),
    closeRef = useRef(onClose);
  closeRef.current = onClose;
  useEffect(() => {
    const previous = document.activeElement as HTMLElement | null;
    const first = dialogRef.current?.querySelector<HTMLElement>("[data-settings-initial-focus]");
    first?.focus();
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        closeRef.current();
        return;
      }
      if (event.key !== "Tab") return;
      const elements = [
        ...(dialogRef.current?.querySelectorAll<HTMLElement>(
          'button:not(:disabled),a[href],input:not(:disabled),select:not(:disabled),textarea:not(:disabled),[tabindex="0"]',
        ) ?? []),
      ];
      const firstElement = elements[0],
        lastElement = elements.at(-1);
      if (!firstElement) {
        event.preventDefault();
        return;
      }
      if (
        event.shiftKey &&
        (document.activeElement === firstElement || document.activeElement === dialogRef.current)
      ) {
        event.preventDefault();
        lastElement?.focus();
      } else if (
        !event.shiftKey &&
        (document.activeElement === lastElement || document.activeElement === dialogRef.current)
      ) {
        event.preventDefault();
        firstElement.focus();
      }
    };
    document.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("keydown", onKeyDown);
      previous?.focus();
    };
  }, []);
  const openPanel = (panel: SettingsPanelId) => onOpenPanel(panel);
  const selectSection = (section: SettingsSectionId) => setActive(section);
  const selected = active === "overview" ? null : ITEMS.find((item) => item.id === active)!;
  return (
    <div
      ref={dialogRef}
      className="settings-screen"
      role="dialog"
      aria-modal="true"
      aria-label="设置"
      tabIndex={-1}
    >
      <aside className="settings-sidebar">
        <div className="settings-brand">
          <span className="settings-brand-mark">
            <Terminal size={19} />
          </span>
          <span>
            Rust Harness<small>偏好与配置</small>
          </span>
        </div>
        <nav className="settings-nav" aria-label="设置导航">
          <button
            type="button"
            className={`settings-nav-item${active === "overview" ? " active" : ""}`}
            aria-current={active === "overview" ? "page" : undefined}
            data-settings-initial-focus
            onClick={() => setActive("overview")}
          >
            <Settings size={17} />
            <span>设置概览</span>
          </button>
          {GROUPS.map((group) => (
            <div className="settings-nav-group" key={group}>
              <div className="settings-nav-heading">{group}</div>
              {ITEMS.filter((item) => item.group === group).map(({ id, title, icon: Icon }) => (
                <button
                  type="button"
                  key={id}
                  className={`settings-nav-item${active === id ? " active" : ""}`}
                  aria-current={active === id ? "page" : undefined}
                  onClick={() => selectSection(id)}
                >
                  <Icon size={17} />
                  <span>{title}</span>
                  {active === id && <ChevronRight size={14} className="settings-nav-chevron" />}
                </button>
              ))}
            </div>
          ))}
        </nav>
        <div className="settings-sidebar-foot">
          <button type="button" className="settings-back-button" onClick={onClose}>
            <ArrowRight size={16} />
            <span>返回工作台</span>
          </button>
        </div>
      </aside>
      <section className="settings-main" aria-label="设置内容">
        <header className="settings-topbar">
          <div className="settings-breadcrumb">
            <span>设置</span>
            {selected && (
              <>
                <ChevronRight size={14} />
                <strong>{selected.title}</strong>
              </>
            )}
          </div>
          <div className="settings-top-actions">
            <button
              type="button"
              className="settings-close"
              aria-label="关闭设置，返回工作台"
              title="关闭设置"
              onClick={onClose}
            >
              <X size={18} />
            </button>
          </div>
        </header>
        <div className="settings-scroll">
          {selected ? (
            <SettingsCategory
              workspaceId={workspaceId}
              sessionId={sessionId}
              sessionMode={sessionMode}
              workspaces={workspaces}
              item={selected}
              onOpenPanel={openPanel}
              archivedSessions={archivedSessions}
              projectName={projectName}
              onRestore={onRestore}
              models={models}
              onModelsSaved={onModelsSaved}
              onPluginChanged={onPluginChanged}
            />
          ) : (
            <SettingsOverview onSelect={selectSection} />
          )}
        </div>
      </section>
    </div>
  );
}

function SettingsOverview({ onSelect }: { onSelect: (section: SettingsSectionId) => void }) {
  return (
    <div className="settings-content">
      <div className="settings-eyebrow">PREFERENCES</div>
      <h1>设置</h1>
      <p className="settings-lead">管理 Rust Harness 的工作方式、技能、扩展权限和模型连接。</p>
      <div className="settings-overview-banner">
        <div className="settings-banner-icon">
          <Layers size={20} />
        </div>
        <div>
          <strong>把常用配置集中在一起</strong>
          <p>选择左侧分类，或从下方卡片进入。页面会覆盖工作台，返回后继续当前会话。</p>
        </div>
        <span className="settings-banner-sparkle">
          <Sparkles size={18} />
        </span>
      </div>
      <div className="settings-card-grid" aria-label="设置分类">
        {ITEMS.map(({ id, title, description, summary, icon: Icon }) => (
          <button
            type="button"
            className="settings-category-card"
            key={id}
            onClick={() => onSelect(id)}
          >
            <span className="settings-card-icon">
              <Icon size={18} />
            </span>
            <span className="settings-card-arrow">
              <ArrowRight size={16} />
            </span>
            <strong>{title}</strong>
            <span className="settings-card-description">{description}</span>
            <span className="settings-card-summary">
              <Check size={13} />
              {summary}
            </span>
          </button>
        ))}
      </div>
    </div>
  );
}

function SettingsCategory({
  workspaceId,
  sessionId,
  sessionMode,
  workspaces,
  item,
  onOpenPanel,
  archivedSessions,
  projectName,
  onRestore,
  models,
  onModelsSaved,
  onPluginChanged,
}: {
  item: SettingsItem;
  workspaceId: string;
  sessionId: string;
  sessionMode?: ExecutionMode;
  workspaces: WorkspaceInfo[];
  onOpenPanel: (panel: SettingsPanelId) => void;
  archivedSessions: SessionInfo[];
  projectName: (id: string) => string;
  onRestore: (id: string) => void;
  models: ModelConfig[];
  onModelsSaved: () => Promise<void>;
  onPluginChanged?: () => void;
}) {
  const Icon = item.icon;
  // 存档管理的项目分组折叠状态：组件内临时状态，切换分类保留，关闭设置页或回概览即重置。
  const [collapsedGroups, setCollapsedGroups] = useState<string[]>([]);
  const toggleArchiveGroup = (id: string) =>
    setCollapsedGroups((old) => (old.includes(id) ? old.filter((x) => x !== id) : [...old, id]));
  return (
    <div className="settings-content settings-category-content">
      <div className="settings-eyebrow">{item.group.toUpperCase()}</div>
      <div className="settings-category-heading">
        <div>
          <h1>{item.title}</h1>
          <p className="settings-lead">{INTRO[item.id]}</p>
        </div>
        <span className="settings-category-icon">
          <Icon size={21} />
        </span>
      </div>
      {item.id !== "archive" &&
        item.id !== "memory" &&
        item.id !== "performance" &&
        item.id !== "network" &&
        item.id !== "remote" &&
        item.id !== "models" &&
        item.id !== "mcp" &&
        item.id !== "lsp" &&
        item.id !== "hooks" &&
        item.id !== "plugins" &&
        item.id !== "about" && (
          <div className="settings-preview-notice">
            <Sparkles size={15} />
            <span>页面布局预览 · 下方为示例内容，不会修改真实设置</span>
          </div>
        )}
      {item.id === "presets" && <PresetPreview />}
      {item.id === "skills" && <SkillsPreview />}
      {item.id === "archive" && (
        <ArchivePreview
          archived={archivedSessions}
          projectName={projectName}
          onRestore={onRestore}
          collapsedGroups={collapsedGroups}
          onToggleGroup={toggleArchiveGroup}
        />
      )}
      {item.id === "memory" && <MemoryPanel workspaceId={workspaceId} />}
      {item.id === "performance" && <PerformancePanel />}
      {item.id === "network" && <NetworkPanel />}
      {item.id === "remote" && <RemotePanel />}
      {item.id === "mcp" && <McpPanel workspaceId={workspaceId} sessionId={sessionId} />}
      {item.id === "lsp" && <LspPanel workspaceId={workspaceId} />}
      {item.id === "hooks" && (
        <HookSettingsPanel
          workspaces={workspaces}
          sessionId={workspaceId ? sessionId : ""}
          sessionMode={sessionMode}
        />
      )}
      {item.id === "models" && <ModelPanel models={models} onSaved={onModelsSaved} />}
      {item.id === "about" && <AboutPanel />}
      {item.id === "plugins" && (
        <>
          <WasmPluginsPanel
            workspaceId={workspaceId}
            sessionId={workspaceId ? sessionId : ""}
            onChanged={onPluginChanged}
          />
          <FilePluginsPanel />
        </>
      )}
      {item.legacyPanel && (
        <div className="settings-existing-action">
          <div>
            <strong>继续使用当前管理功能</strong>
            <p>此版先展示设置页的导航与布局；原有配置面板暂时保持不变。</p>
          </div>
          <button
            type="button"
            className="settings-manage-button"
            onClick={() => onOpenPanel(item.legacyPanel!)}
          >
            打开现有面板
            <ArrowRight size={15} />
          </button>
        </div>
      )}
    </div>
  );
}

function PresetPreview() {
  return (
    <div className="settings-example-list">
      <PreviewItem
        icon={<Bookmark size={16} />}
        title="默认（无覆盖）"
        description="不覆盖当前模型选择"
        badge="内置"
        selected
      />
      <PreviewItem
        icon={<Terminal size={16} />}
        title="快速开发"
        description="DeepSeek V4 Pro · high · 自动编辑"
        badge="常用"
      />
      <PreviewItem
        icon={<ShieldCheck size={16} />}
        title="谨慎审阅"
        description="GLM-5.3 · max · 每次确认"
        badge="自定义"
      />
    </div>
  );
}
function SkillsPreview() {
  return (
    <div className="settings-example-list">
      <PreviewItem
        icon={<Sparkles size={16} />}
        title="$rust-review"
        description="按项目规范检查 Rust 代码并补充测试"
        badge="项目 · 已启用"
      />
      <PreviewItem
        icon={<Sparkles size={16} />}
        title="$personal-ledger"
        description="记账项目维护约定与开发流程"
        badge="用户 · 已启用"
      />
      <div className="settings-path-note">
        <code>.agents/skills/&lt;名称&gt;/SKILL.md</code>
        <span>项目技能目录</span>
      </div>
    </div>
  );
}
function ArchivePreview({
  archived,
  projectName,
  onRestore,
  collapsedGroups,
  onToggleGroup,
}: {
  archived: SessionInfo[];
  projectName: (id: string) => string;
  onRestore: (id: string) => void;
  collapsedGroups: string[];
  onToggleGroup: (workspaceId: string) => void;
}) {
  // 按项目分组：组内按最后更新倒序，组间按组内最新会话倒序。
  const byWorkspace = new Map<string, SessionInfo[]>();
  for (const item of [...archived].sort(
    (a, b) => Date.parse(b.updatedAt) - Date.parse(a.updatedAt),
  )) {
    const list = byWorkspace.get(item.workspaceId);
    if (list) list.push(item);
    else byWorkspace.set(item.workspaceId, [item]);
  }
  if (!archived.length)
    return (
      <p className="muted settings-archive-empty">
        还没有归档的会话。在侧栏对会话执行「存档」后，会话会按项目显示在这里。
      </p>
    );
  return (
    <>
      {[...byWorkspace.entries()].map(([workspaceId, list]) => {
        const name = projectName(workspaceId) || workspaceId;
        const open = !collapsedGroups.includes(workspaceId);
        return (
          <section key={workspaceId} aria-label={`已归档会话：${name}`}>
            <button
              type="button"
              className="archive-group-toggle"
              aria-expanded={open}
              onClick={() => onToggleGroup(workspaceId)}
            >
              <ChevronRight size={13} className="chev" aria-hidden="true" />
              <Folder size={13} aria-hidden="true" />
              <span>{name}</span>
              <small>{list.length}</small>
            </button>
            {open && (
              <div className="settings-example-list">
                {list.map((item) => (
                  <article key={item.id} className="settings-example-item">
                    <span className="settings-example-icon">
                      <Archive size={16} />
                    </span>
                    <span className="settings-example-copy">
                      <strong>{item.title}</strong>
                      <small>
                        归档于 {relativeLabel(item.archivedAt ?? item.updatedAt, new Date())}
                      </small>
                    </span>
                    <button
                      type="button"
                      className="settings-manage-button"
                      onClick={() => onRestore(item.id)}
                    >
                      <Undo2 size={13} />
                      恢复
                    </button>
                  </article>
                ))}
              </div>
            )}
          </section>
        );
      })}
    </>
  );
}

function PreviewItem({
  icon,
  title,
  description,
  badge,
  selected = false,
}: {
  icon: ReactNode;
  title: string;
  description: string;
  badge: string;
  selected?: boolean;
}) {
  return (
    <article className={`settings-example-item${selected ? " selected" : ""}`}>
      <span className="settings-example-icon">{icon}</span>
      <span className="settings-example-copy">
        <strong>{title}</strong>
        <small>{description}</small>
      </span>
      <span className="settings-example-badge">{badge}</span>
    </article>
  );
}
