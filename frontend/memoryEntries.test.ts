import { describe, expect, it } from "vitest";
import { buildMemoryContent, parseMemoryEntries } from "./memoryEntries";

describe("parseMemoryEntries", () => {
  it("提取条目行并去掉「- 」前缀", () => {
    const content = "# Memory Index\n\n- [用户偏好](user.md) — 回答使用中文\n- 编译前先跑 clippy\n";
    expect(parseMemoryEntries(content)).toEqual([
      "[用户偏好](user.md) — 回答使用中文",
      "编译前先跑 clippy",
    ]);
  });

  it("跳过标题行、空行与非条目文本", () => {
    const content = "# Memory Index\n\n说明文字\n\n- 条目甲\n\n## 附注\n- 条目乙";
    expect(parseMemoryEntries(content)).toEqual(["条目甲", "条目乙"]);
  });

  it("空内容返回空数组", () => {
    expect(parseMemoryEntries("")).toEqual([]);
    expect(parseMemoryEntries("# Memory Index\n")).toEqual([]);
  });
});

describe("buildMemoryContent", () => {
  it("规范化为标题加每条一行的索引", () => {
    expect(buildMemoryContent(["条目甲", "条目乙"])).toBe("# Memory Index\n\n- 条目甲\n- 条目乙\n");
  });

  it("丢弃空白条目", () => {
    expect(buildMemoryContent(["  ", "条目甲", ""])).toBe("# Memory Index\n\n- 条目甲\n");
  });

  it("无条目时只保留标题", () => {
    expect(buildMemoryContent([])).toBe("# Memory Index\n");
  });
});
