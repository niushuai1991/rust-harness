export type FileToken = { token: string; start: number; end: number };

export function fileTokenUnderCursor(text: string, cursor: number): FileToken | null {
  const start = text.slice(0, cursor).replace(/\S+$/, "").length;
  const match = /^\S*/.exec(text.slice(start));
  const end = start + (match?.[0].length ?? 0);
  const token = text.slice(start, end);
  return cursor <= end && token.startsWith("@") ? { token, start, end } : null;
}

export function filterFiles(files: string[], query: string): string[] {
  const q = query.toLowerCase();
  return files.filter((path) => path.toLowerCase().includes(q)).slice(0, 20);
}

export function completeFile(text: string, token: FileToken, path: string) {
  const runs = path.match(/`+/g) ?? [];
  const delimiter = "`".repeat(Math.max(0, ...runs.map((run) => run.length)) + 1);
  const padding = path.startsWith("`") || path.endsWith("`") ? " " : "";
  const completed = `${delimiter}${padding}${path}${padding}${delimiter}`;
  const space = /\s/.test(text[token.end] ?? "") ? "" : " ";
  return {
    text: text.slice(0, token.start) + completed + space + text.slice(token.end),
    cursor: token.start + completed.length + space.length,
  };
}
