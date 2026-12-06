import { GitCompareArrows, MessagesSquare } from "lucide-react";
import { useSidePanel } from "./sidePanelStore";
/// 新建标签页：集中列出可以按需打开的内容。预览、网页、PDF 等仍由各自的事件触发。
export function SidePanelNewTab({
  workspaceId,
  sessionId,
  onStartSideChat,
}: {
  workspaceId: string;
  sessionId: string;
  onStartSideChat?: () => void;
}) {
  const canChanges = !!workspaceId;
  const canSideChat = !!sessionId && !!onStartSideChat;
  return (
    <div className="side-new-tab">
      <p className="side-new-tab-hint">选择一个要在右侧打开的内容</p>
      <div className="side-new-tab-actions">
        <button
          type="button"
          disabled={!canChanges}
          title={canChanges ? "" : "无项目会话没有关联项目，没有可审阅的变更"}
          onClick={() => useSidePanel.getState().openChanges()}
        >
          <span className="side-new-tab-icon">
            <GitCompareArrows size={17} />
          </span>
          <span className="side-new-tab-text">
            更改
            <span>查看工作区文件改动</span>
          </span>
        </button>
        <button
          type="button"
          disabled={!canSideChat}
          title={
            canSideChat ? "" : sessionId ? "当前会话正在运行或不可派生侧聊" : "侧聊需要先有会话"
          }
          onClick={onStartSideChat}
        >
          <span className="side-new-tab-icon">
            <MessagesSquare size={17} />
          </span>
          <span className="side-new-tab-text">
            侧边聊天
            <span>从当前会话派生侧聊，主会话保持不变</span>
          </span>
        </button>
      </div>
    </div>
  );
}
