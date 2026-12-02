import { expect, it } from "vitest";
import { render, screen } from "@testing-library/react";
import { EventCard } from "./ConversationEvents";

it("显示迟到的编辑后 LSP 诊断", () => {
  render(
    <EventCard
      event={{
        id: "event",
        sessionId: "session",
        seq: "1",
        kind: "lsp.diagnostic",
        data: { path: "src/main.rs", content: "[编辑后语言服务器诊断：src/main.rs] 类型不匹配" },
        createdAt: "",
      }}
    />,
  );
  expect(screen.getByText(/类型不匹配/)).toBeInTheDocument();
});
