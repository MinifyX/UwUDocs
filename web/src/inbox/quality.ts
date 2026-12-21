import type { Quality } from "../api";

const size = (n: number) => (n < 1024 * 1024 ? `${Math.max(1, Math.round(n / 1024))} KB` : `${(n / 1024 / 1024).toFixed(1).replace(".", ",")} MB`);

/** "2480 × 3508 Pixel · 300 dpi · Text durchsuchbar · 1,2 MB" */
export const qualityText = (q: Quality) =>
  [
    q.width && q.height ? `${q.width} × ${q.height} Pixel` : q.text && "Digitales Original, kein Scan",
    q.dpi && `${q.dpi} dpi`,
    q.width && q.text && "Text durchsuchbar",
    size(q.size),
  ]
    .filter(Boolean)
    .join(" · ");

/** Whether the paper that goes has more pages than every one that stays, e.g. the only scan of the back. */
export const losesPages = (going: number, staying: number[]) => staying.every((n) => n < going);

/** Which of two versions is the better one, and whether they are the very same file; `null` where nothing decides. */
export function compareQuality(a: Quality, b: Quality): "a" | "b" | "same" | null {
  if (a.sha256 === b.sha256) return "same";
  // Made on a computer: sharp at any size, no scan comes near.
  const digital = (q: Quality) => q.text && !q.width;
  if (digital(a) !== digital(b)) return digital(a) ? "a" : "b";
  const pixels = (q: Quality) => (q.width ?? 0) * (q.height ?? 0);
  const [pa, pb] = [pixels(a), pixels(b)];
  if (!pa || !pb) return null;
  // A clear difference only: a slightly wider margin is no better scan.
  if (Math.max(pa, pb) > Math.min(pa, pb) * 1.2) return pa > pb ? "a" : "b";
  if (a.text !== b.text) return a.text ? "a" : "b";
  return null;
}
