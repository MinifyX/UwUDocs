/** A part of a page, as shares (0 to 1) of its width and height. */
export interface Part {
  x: number;
  y: number;
  w: number;
  h: number;
}

export const WHOLE: Part = { x: 0, y: 0, w: 1, h: 1 };
/** Smaller cannot be grabbed any more. */
const MIN = 0.04;

/** Which edges a handle moves: "n", "se" …; "move" shifts the whole frame. */
export type Handle = "nw" | "n" | "ne" | "e" | "se" | "s" | "sw" | "w" | "move";

const clamp = (v: number, min: number, max: number) => Math.min(Math.max(v, min), max);

/** The frame after dragging `handle` by this share of the page; it stays on the page. */
export function drag(p: Part, handle: Handle, dx: number, dy: number): Part {
  if (handle === "move") return { ...p, x: clamp(p.x + dx, 0, 1 - p.w), y: clamp(p.y + dy, 0, 1 - p.h) };
  let [l, t, r, b] = [p.x, p.y, p.x + p.w, p.y + p.h];
  if (handle.includes("w")) l = clamp(l + dx, 0, r - MIN);
  if (handle.includes("e")) r = clamp(r + dx, l + MIN, 1);
  if (handle.includes("n")) t = clamp(t + dy, 0, b - MIN);
  if (handle.includes("s")) b = clamp(b + dy, t + MIN, 1);
  return { x: l, y: t, w: r - l, h: b - t };
}

export const isWhole = (p: Part) => p.w > 0.995 && p.h > 0.995;

/**
 * The printed part of a page picture (RGBA), with a little air around it: dark or coloured pixels
 * count, single specks do not. `null` for an empty page.
 */
export function printed(px: Uint8ClampedArray, width: number, height: number): Part | null {
  const ink = (x: number, y: number) => {
    const i = (y * width + x) * 4;
    const [r, g, b] = [px[i]!, px[i + 1]!, px[i + 2]!];
    return Math.min(r, g, b) < 225;
  };
  // Rows with enough ink, then the columns within them.
  const span = (n: number, count: (i: number) => number, enough: number) => {
    let [first, last] = [-1, -1];
    for (let i = 0; i < n; i++) {
      if (count(i) < enough) continue;
      if (first < 0) first = i;
      last = i;
    }
    return first < 0 ? null : ([first, last + 1] as const);
  };
  const rows = span(
    height,
    (y) => {
      let n = 0;
      for (let x = 0; x < width; x++) if (ink(x, y)) n++;
      return n;
    },
    Math.max(2, width * 0.008),
  );
  if (!rows) return null;
  const cols = span(
    width,
    (x) => {
      let n = 0;
      for (let y = rows[0]; y < rows[1]; y++) if (ink(x, y)) n++;
      return n;
    },
    Math.max(2, (rows[1] - rows[0]) * 0.008),
  );
  if (!cols) return null;
  const air = 0.01;
  const l = Math.max(0, cols[0] / width - air);
  const t = Math.max(0, rows[0] / height - air);
  return { x: l, y: t, w: Math.min(1, cols[1] / width + air) - l, h: Math.min(1, rows[1] / height + air) - t };
}
