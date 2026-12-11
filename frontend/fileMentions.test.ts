import { describe, expect, it } from "vitest";
import { fileTokenUnderCursor, filterFiles, completeFile } from "./fileMentions";

describe("文件引用", () => {
  it("只识别光标所在的 @ 文件查询", () => {
    expect(fileTokenUnderCursor("看 @src/ma 然后", 9)).toEqual({
      token: "@src/ma",
      start: 2,
      end: 9,
    });
    expect(fileTokenUnderCursor("mail a@b.com", 12)).toBeNull();
    expect(fileTokenUnderCursor("看 @src/ma 然后", 11)).toBeNull();
  });
  it("忽略大小写过滤路径并限制候选数量", () => {
    expect(filterFiles(["src/Main.ts", "README.md"], "MAIN")).toEqual(["src/Main.ts"]);
    expect(
      filterFiles(
        Array.from({ length: 30 }, (_, i) => `${i}.ts`),
        "",
      ),
    ).toHaveLength(20);
  });
  it("保留文件名中的反引号", () => {
    expect(completeFile("@a", { token: "@a", start: 0, end: 2 }, "a`b.ts").text).toBe(
      "``a`b.ts`` ",
    );
  });
  it("替换整个查询并保留后续文字，空格路径明确标示", () => {
    expect(
      completeFile("看 @src/a 后续", { token: "@src/a", start: 2, end: 8 }, "src/a b.ts"),
    ).toEqual({ text: "看 `src/a b.ts` 后续", cursor: 14 });
  });
});
