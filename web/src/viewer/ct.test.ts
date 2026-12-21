import { describe, expect, it } from "vitest";
import { PLANES, camera, cut, int16, parts, pick, project, shade, spread, type Vec, type Volume } from "./ct";

describe("cut", () => {
  it("goes through the volume in every direction", () => {
    // 4 × 5 × 6 values that say where they lie.
    const data = Int16Array.from({ length: 120 }, (_, i) => (i % 4) + 10 * (Math.floor(i / 4) % 5) + 100 * Math.floor(i / 20));
    const vol: Volume = { size: [4, 5, 6], spacing: [1, 1, 2], data };
    const [across, front, side] = PLANES;
    expect([cut(vol, across, 3), cut(vol, front, 2), cut(vol, side, 1)].map((p) => [p.w, p.h, p.data[p.w + 1]])).toEqual([
      [4, 5, 311],
      [4, 6, 121],
      [5, 6, 111],
    ]);
  });
});

describe("shade", () => {
  it("runs from black to white within the window, the head up", () => {
    const pic = { w: 1, h: 3, data: Int16Array.from([-200, 60, 500]) };
    const gray = (invert: boolean, up: boolean) => [...shade(pic, [40, 400], invert, up)].filter((_, i) => i % 4 === 0);
    expect(gray(false, false)).toEqual([0, 140, 255]);
    expect(gray(false, true)).toEqual([255, 140, 0]);
    expect(gray(true, false)).toEqual([255, 115, 0]);
  });
});

describe("spread", () => {
  it("leaves out single extreme values", () => {
    const data = new Int16Array(2000).map((_, i) => i % 100);
    data[7] = 32000;
    expect(spread(data)).toEqual([0, 99]);
  });
});

describe("parts", () => {
  it("takes an answer apart, wherever it lies", () => {
    const b = new Uint8Array([9, 2, 0, 0, 0, 123, 125, 4, 0, 0, 0, 1, 0, 255, 255]).subarray(1);
    const [head, rest] = parts(b);
    expect([head, [...int16(rest)]]).toEqual(["{}", [1, -1]]);
  });
});

describe("3D", () => {
  // Only one dense value, off the middle.
  const one: Volume = { size: [21, 21, 21], spacing: [1, 1, 1], data: new Int16Array(21 ** 3) };
  one.data[(14 * 21 + 6) * 21 + 4] = 900;
  const at: Vec = [4.5 / 21, 6.5 / 21, 14.5 / 21];
  it("looks from the front with the head up", () => {
    const flat = camera({ yaw: 0, pitch: 0, zoom: 1 }).map((d) => d.map((v) => Math.round(v) + 0));
    expect(flat).toEqual([[1, 0, 0], [0, 0, 1], [0, 1, 0]]);
  });
  it("finds the place that is seen, from any side", () => {
    for (const view of [{ yaw: 0, pitch: 0, zoom: 1 }, { yaw: 2.4, pitch: 0.7, zoom: 1 }, { yaw: -1, pitch: -1.2, zoom: 1 }]) {
      const [x, y, depth] = project(one, view, at);
      const hit = pick(one, view, x, y, 500, null)!;
      hit.forEach((s, a) => expect(Math.abs(s - at[a]!)).toBeLessThan(1 / 21));
      expect(pick(one, view, x + 4, y, 500, null)).toBeNull();
      expect(pick(one, view, x, y, 500, depth + 2)).toBeNull();
    }
  });
});
