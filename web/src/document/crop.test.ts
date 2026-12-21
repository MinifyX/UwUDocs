import { describe, expect, it } from "vitest";
import { drag, isWhole, printed, WHOLE } from "./crop";

describe("cropping a page", () => {
  it("frame stays on the page and big enough to grab", () => {
    const p = { x: 0.2, y: 0.2, w: 0.5, h: 0.5 };
    expect(drag(p, "move", 1, -1)).toEqual({ x: 0.5, y: 0, w: 0.5, h: 0.5 });
    const n = drag(p, "n", 0.3, 0.1);
    expect([n.x, n.y, n.w, n.h].map((v) => v.toFixed(2))).toEqual(["0.20", "0.30", "0.50", "0.40"]);
    expect(drag(p, "se", 9, 9)).toEqual({ x: 0.2, y: 0.2, w: 0.8, h: 0.8 });
    const tiny = drag(p, "w", 9, 0);
    expect(tiny.w).toBeCloseTo(0.04);
    expect(tiny.x + tiny.w).toBeCloseTo(0.7);
    expect(isWhole(WHOLE)).toBe(true);
    expect(isWhole(p)).toBe(false);
  });

  it("finds the printed part, not a speck", () => {
    const [w, h] = [200, 300];
    const px = new Uint8ClampedArray(w * h * 4).fill(255);
    const dot = (x: number, y: number, c: number[]) => px.set(c, (y * w + x) * 4);
    expect(printed(px, w, h)).toBeNull();
    dot(150, 40, [0, 0, 0]);
    expect(printed(px, w, h)).toBeNull();
    // A card in pale green on the lower half.
    for (let y = 150; y < 280; y++) for (let x = 20; x < 180; x++) dot(x, y, [215, 240, 215]);
    const p = printed(px, w, h)!;
    expect(p.x).toBeCloseTo(0.09);
    expect(p.y).toBeCloseTo(0.49);
    expect(p.x + p.w).toBeCloseTo(0.91);
    expect(p.y + p.h).toBeCloseTo(280 / 300 + 0.01);
  });
});
