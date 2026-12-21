import { describe, expect, it } from "vitest";
import type { Quality } from "../api";
import { compareQuality, losesPages, qualityText } from "./quality";

const q = (o: Partial<Quality>): Quality => ({ size: 1_258_291, sha256: JSON.stringify(o), width: null, height: null, dpi: null, text: false, ...o });
const scan = q({ width: 2480, height: 3508, dpi: 300 });

describe("quality of two versions", () => {
  it("in words", () => {
    expect(qualityText({ ...scan, text: true })).toBe("2480 × 3508 Pixel · 300 dpi · Text durchsuchbar · 1,2 MB");
    expect(qualityText(q({ text: true, size: 40_000 }))).toBe("Digitales Original, kein Scan · 39 KB");
    expect(qualityText(q({ size: 10 }))).toBe("1 KB");
  });
  it("names the better one only where something decides", () => {
    expect(compareQuality(scan, scan)).toBe("same");
    expect(compareQuality(scan, q({ width: 1240, height: 1754, dpi: 150 }))).toBe("a");
    expect(compareQuality(scan, q({ text: true }))).toBe("b");
    expect(compareQuality(scan, { ...scan, sha256: "x", text: true })).toBe("b");
    expect(compareQuality(scan, q({ width: 2500, height: 3500, dpi: 300 }))).toBeNull();
    expect(compareQuality(scan, q({}))).toBeNull();
  });
  it("warns when the only back would go", () => {
    expect(losesPages(2, [1])).toBe(true);
    expect(losesPages(2, [1, 2])).toBe(false);
    expect(losesPages(1, [2])).toBe(false);
  });
});
