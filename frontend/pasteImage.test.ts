import { describe, expect, it } from "vitest";
import { extractPastedImages, readAsBase64 } from "./pasteImage";

const NOW = new Date("2026-12-04T03:25:09");
function item(kind: string, type: string, file: File | null) {
  return { kind, type, getAsFile: () => file };
}

describe("extractPastedImages", () => {
  it("extracts image items with timestamped names and keeps order", () => {
    const png = new File([new Uint8Array(10)], "clip.png", { type: "image/png" });
    const jpg = new File([new Uint8Array(20)], "clip.jpg", { type: "image/jpeg" });
    const images = extractPastedImages(
      [
        item("file", "image/png", png),
        item("string", "text/plain", null),
        item("file", "image/jpeg", jpg),
      ],
      NOW,
    );
    expect(images.map((image) => image.name)).toEqual([
      "粘贴图片-032509.png",
      "粘贴图片-2-032509.jpg",
    ]);
    expect(images[0].mime).toBe("image/png");
  });

  it("ignores non-file items and null files", () => {
    expect(
      extractPastedImages(
        [item("string", "image/png", null), item("file", "image/png", null)],
        NOW,
      ),
    ).toEqual([]);
  });
});

describe("readAsBase64", () => {
  it("strips the data url prefix", async () => {
    const base64 = await readAsBase64(new Blob([new Uint8Array([1, 2, 3])]));
    expect(base64).toBe("AQID");
  });
});
