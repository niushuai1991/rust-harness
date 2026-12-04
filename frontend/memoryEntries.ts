export function parseMemoryEntries(content: string): string[] {
  return content
    .split(/\r?\n/)
    .filter((line) => line.trimStart().startsWith("- "))
    .map((line) => line.trim().slice(2).trim());
}

export function buildMemoryContent(entries: string[]): string {
  const items = entries
    .map((entry) => entry.trim())
    .filter((entry) => entry.length > 0)
    .map((entry) => `- ${entry}`);
  return ["# Memory Index", "", ...items].join("\n") + (items.length ? "\n" : "");
}
