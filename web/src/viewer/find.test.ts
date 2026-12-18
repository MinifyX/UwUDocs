import { describe, expect, it } from "vitest";
import { findHits, marksOf, pageText } from "./find";

describe("search in PDF text", () => {
  const t = pageText([{ str: "Kunden", hasEOL: false }, { type: "beginMarkedContent" }, { str: "nummer: 4711", hasEOL: true }, { str: "KUNDENNUMMER" }]);

  it("finds across items, case-insensitively, with offsets per item", () => {
    expect(t.joined).toBe("kundennummer: 4711 kundennummer");
    const hits = findHits([undefined, t], "  Kunden  ");
    expect(hits).toEqual([
      { page: 2, start: 0, end: 6 },
      { page: 2, start: 19, end: 25 },
    ]);
    const span = findHits([t], "dennum")[0]!;
    const marks = marksOf(t, [{ ...span, current: true }]);
    expect(marks.get(0)).toEqual([{ from: 3, to: 6, current: true }]);
    expect(marks.get(1)).toEqual([{ from: 0, to: 3, current: true }]);
    expect(marks.has(2)).toBe(false);
  });

  it("finds nothing for an empty query", () => {
    expect(findHits([t], " ")).toEqual([]);
  });
});
