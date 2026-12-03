// 剪贴板粘贴图片的提取与编码：粘贴项可能是屏幕截图（image/png）或复制的图片文件。
export const PASTE_IMAGE_MAX_BYTES = 20 * 1024 * 1024;

export interface PasteItemLike {
  kind: string;
  type: string;
  getAsFile: () => File | null;
}

export interface ExtractedPasteImage {
  file: File;
  name: string;
  mime: string;
}

function mimeExtension(mime: string): string {
  if (mime === "image/jpeg") return ".jpg";
  if (mime === "image/webp") return ".webp";
  if (mime === "image/gif") return ".gif";
  if (mime === "image/bmp") return ".bmp";
  return ".png";
}

// 提取剪贴板中的图片文件并生成带时间戳的名字：第一张「粘贴图片-HHmmss.png」，
// 同批多张按序号递增；非文件项与非 image/* 项忽略。
export function extractPastedImages(
  items: ArrayLike<PasteItemLike>,
  now: Date = new Date(),
): ExtractedPasteImage[] {
  const stamp = now.toTimeString().slice(0, 8).replaceAll(":", "");
  const images: ExtractedPasteImage[] = [];
  for (const item of Array.from(items)) {
    if (item.kind !== "file" || !item.type.startsWith("image/")) continue;
    const file = item.getAsFile();
    if (!file) continue;
    const suffix = images.length === 0 ? "" : `-${images.length + 1}`;
    images.push({
      file,
      name: `粘贴图片${suffix}-${stamp}${mimeExtension(item.type)}`,
      mime: item.type,
    });
  }
  return images;
}

// File → 去掉 data: 前缀的纯 base64（宿主 artifact_import_data 入参）。
export function readAsBase64(file: Blob): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => {
      const result = String(reader.result ?? "");
      const comma = result.indexOf(",");
      resolve(comma >= 0 ? result.slice(comma + 1) : result);
    };
    reader.onerror = () => reject(reader.error ?? new Error("读取剪贴板图片失败"));
    reader.readAsDataURL(file);
  });
}
