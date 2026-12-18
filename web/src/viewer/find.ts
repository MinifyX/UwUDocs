/** One page's text as pdf.js's text layer splits it: its strings and where each starts in `joined`. */
export interface PageText {
  items: string[];
  starts: number[];
  /** All strings in one, lower case, a space after each line end. */
  joined: string;
}

export interface Hit {
  page: number;
  start: number;
  end: number;
}

/** Lower case where that keeps the length, so offsets stay those of the text layer. */
const low = (s: string) => {
  const l = s.toLowerCase();
  return l.length === s.length ? l : s;
};

/** From pdf.js text content items; marked-content entries (no `str`) have no text div and are skipped. */
export function pageText(items: readonly ({ str?: string; hasEOL?: boolean } | object)[]): PageText {
  const out: PageText = { items: [], starts: [], joined: "" };
  for (const it of items) {
    if (!("str" in it) || it.str === undefined) continue;
    out.starts.push(out.joined.length);
    out.items.push(it.str);
    out.joined += low(it.str) + ("hasEOL" in it && it.hasEOL ? " " : "");
  }
  return out;
}

export const normalize = (q: string) => low(q.trim().replace(/\s+/g, " "));

/** Every place `q` stands, page by page (pages from 1; texts not read yet are skipped). */
export function findHits(texts: readonly (PageText | undefined)[], q: string): Hit[] {
  const needle = normalize(q);
  const hits: Hit[] = [];
  if (!needle) return hits;
  texts.forEach((t, i) => {
    if (!t) return;
    for (let at = t.joined.indexOf(needle); at >= 0; at = t.joined.indexOf(needle, at + needle.length))
      hits.push({ page: i + 1, start: at, end: at + needle.length });
  });
  return hits;
}

export interface Mark {
  from: number;
  to: number;
  current: boolean;
}

/** The hits of one page cut along its text items: item index → ranges in that item's string. */
export function marksOf(t: PageText, hits: readonly (Hit & { current: boolean })[]) {
  const out = new Map<number, Mark[]>();
  for (const h of hits)
    t.items.forEach((s, i) => {
      const from = Math.max(h.start, t.starts[i]!) - t.starts[i]!;
      const to = Math.min(h.end, t.starts[i]! + s.length) - t.starts[i]!;
      if (to > from) out.set(i, [...(out.get(i) ?? []), { from, to, current: h.current }]);
    });
  return out;
}
