import { cleanup, render } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const { markdownRender } = vi.hoisted(() => ({ markdownRender: vi.fn() }));
// 用 spy 组件替换 react-markdown：memo 命中时 props 不变不应再次进入解析。
vi.mock("react-markdown", () => ({
  default: (props: { children?: unknown }) => markdownRender(props),
  defaultUrlTransform: (url: string) => url,
}));

import { SessionMarkdown } from "./SessionLinks";

afterEach(cleanup);
beforeEach(() => markdownRender.mockReset());

describe("SessionMarkdown 渲染 memo", () => {
  it("内容不变时复用上次结果，不重复解析 Markdown", () => {
    const view = render(<SessionMarkdown content="同一段内容" />);
    markdownRender.mockClear();
    view.rerender(<SessionMarkdown content="同一段内容" />);
    expect(markdownRender).not.toHaveBeenCalled();
    view.rerender(<SessionMarkdown content="另一段内容" />);
    expect(markdownRender).toHaveBeenCalledTimes(1);
  });

  it("sessionLinks 开关变化时重新解析", () => {
    const view = render(<SessionMarkdown content="内容" sessionLinks />);
    markdownRender.mockClear();
    view.rerender(<SessionMarkdown content="内容" sessionLinks={false} />);
    expect(markdownRender).toHaveBeenCalledTimes(1);
  });
});
