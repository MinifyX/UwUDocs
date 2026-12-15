import { describe, expect, it } from "vitest";
import { addBlock, chips, terms, without } from "./search";

describe("search text", () => {
  it("keeps phrases and blocks together", () => {
    expect(terms('art:rechnung "Kunden nr {Eins von:a b|c}" -mahnung').map((t) => t.text)).toEqual([
      "art:rechnung",
      '"Kunden nr {Eins von:a b|c}"',
      "-mahnung",
    ]);
  });

  it("reads filters and patterns as chips, words stay text", () => {
    const labels = chips('art:rech von:telekom ab:03.2025 betrag:>100 "Kundennummer {Zahl}" strom -gas art:xyz', [
      { name: "Privat" },
    ]).map((c) => c.label.replaceAll("\u00a0", " "));
    expect(labels).toEqual([
      "Art: Rechnung",
      "Von: telekom",
      "Ab März 2025",
      "Betrag ab 100 €",
      "Muster: „Kundennummer“ + Zahl",
      "Ohne „gas“",
    ]);
  });

  it("removes a chip's term and joins blocks to the words before", () => {
    const text = "strom betrag:>100 gas";
    expect(without(text, terms(text)[1]!)).toBe("strom gas");
    expect(addBlock("telekom Kundennummer", "{Zahl}")).toBe('telekom "Kundennummer {Zahl}"');
    expect(addBlock('"Rechnung Nr"', "{Zahl}")).toBe('"Rechnung Nr {Zahl}"');
    expect(addBlock("art:steuer", "{Datum}")).toBe("art:steuer {Datum}");
  });
});
