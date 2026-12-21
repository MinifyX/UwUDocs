import { describe, expect, it } from "vitest";
import type { Doc, Fields } from "./api";
import { addDays, clickSelect, countsMoney, deadlines, groupByMonth, inboxItems, markItems, rowMark, withMains } from "./model";

const NOW = new Date("2026-12-17T10:00:00");
const T = NOW.getTime() / 1000;

const doc = (id: string, over: Partial<Doc> = {}, f: Partial<Fields> = {}): Doc => ({
  id,
  filename: `${id}.pdf`,
  content_type: "application/pdf",
  created_at: T - 30 * 86400,
  status: "done",
  fields: {
    kind: "invoice",
    title: id,
    sender: "Beispiel GmbH",
    doctor: null,
    date: "2026-11-01",
    due: null,
    total_cents: null,
    iban: null,
    invoice_number: null,
    ...f,
  },
  areas: [],
  area_by_hand: false,
  pages: 1,
  quality: [],
  turned: 0,
  duplicate_of: null,
  merge_with: null,
  split_from: null,
  merged: false,
  trashed_at: null,
  ...over,
});

describe("deadlines", () => {
  it("lists due and cancel-by dates from today, soonest first", () => {
    const list = deadlines(
      [
        doc("a", {}, { due: "2027-01-02" }),
        doc("b", {}, { cancel_by: "2026-12-20" }),
        doc("c", {}, { due: "2026-12-01", cancel_by: "2027-09-30" }),
      ],
      "2026-12-17",
    );
    expect(list.map((d) => [d.doc.id, d.what, d.date])).toEqual([
      ["b", "cancel", "2026-12-20"],
      ["a", "due", "2027-01-02"],
      ["c", "cancel", "2027-09-30"],
    ]);
  });

  it("keeps unpaid overdue bills of the last weeks until ticked off", () => {
    const late = doc("l", {}, { due: "2026-12-10", cancel_by: "2026-12-01" });
    const old = doc("o", {}, { due: "2025-01-10" });
    const open = deadlines([late, old], "2026-12-17", new Set());
    expect(open.map((d) => [d.doc.id, d.what, d.late])).toEqual([["l", "due", true]]);
    expect(rowMark(late, "2026-12-17", undefined, new Set())?.text).toBe("überfällig seit 10.12.2026");
    const items = inboxItems([late], { done: new Set(), now: NOW, immich: true });
    expect(items.map((i) => i.key)).toEqual(["due:l:2026-12-10"]);
    expect(deadlines([late], "2026-12-17", new Set(["due:l:2026-12-10"]))).toEqual([]);
  });

  it("counts a purchase once: never at side papers or copies, and not at all once paid", () => {
    const list = deadlines(
      [
        doc("bill", {}, { due: "2026-12-24", total_cents: 4900 }),
        doc("receipt", { same_purchase: "bill" }, { due: "2026-12-24", total_cents: 4900 }),
        doc("copy", { duplicate_of: "bill" }, { due: "2026-12-24", total_cents: 4900 }),
        doc("paid", { paid: true }, { due: "2026-12-26", cancel_by: "2027-01-31" }),
      ],
      "2026-12-17",
      new Set(),
    );
    expect(list.map((d) => `${d.what}:${d.doc.id}`)).toEqual(["due:bill", "cancel:paid"]);
  });

  it("adds days across months", () => {
    expect(addDays("2026-12-25", 14)).toBe("2027-01-08");
  });
});

describe("inboxItems", () => {
  const opts = { done: new Set<string>(), now: NOW, immich: true };

  it("collects the server's questions, deadlines soon, unsure and new documents", () => {
    const items = inboxItems(
      [
        doc("split", { split_at: [3], pages: 4 }),
        doc("dup", { duplicate_of: "x" }),
        doc("soon", {}, { due: "2026-12-24" }),
        doc("later", {}, { due: "2027-03-01" }),
        doc("cancel", {}, { cancel_by: "2027-02-01" }),
        doc("fresh", { created_at: T - 86400 }),
        doc("unsure", { created_at: T - 86400 }, { sender: null, kind: "other" }),
        doc("old"),
        doc("reading", { status: "pending", created_at: T }),
      ],
      opts,
    );
    expect(items.map((i) => `${i.kind}:${i.doc.id}`)).toEqual([
      "split:split",
      "duplicate:dup",
      "due:soon",
      "due:cancel",
      "check:unsure",
      "new:fresh",
    ]);
    expect(items.find((i) => i.kind === "check")?.missing).toEqual(["Art", "Absender"]);
  });

  it("asks once per purchase, with all its side papers, and never for monthly bills", () => {
    const items = inboxItems(
      [
        doc("bill", {}, { total_cents: 4900 }),
        doc("receipt", { same_purchase: "bill" }, { total_cents: 4900 }),
        doc("mail", { same_purchase: "bill" }, { total_cents: 4900 }),
        doc("lost", { same_purchase: "gone" }),
        doc("jan", {}, { total_cents: 999, date: "2026-10-01" }),
        doc("feb", {}, { total_cents: 999, date: "2026-11-01" }),
      ],
      opts,
    );
    expect(items.map((i) => [i.kind, i.doc.id, i.others?.map((o) => o.id)])).toEqual([["purchase", "bill", ["receipt", "mail"]]]);
  });

  it("leaves out what was ticked off, until the reason changes", () => {
    const d = doc("a", {}, { due: "2026-12-24" });
    const [item] = inboxItems([d], opts);
    expect(inboxItems([d], { ...opts, done: new Set([item!.key]) })).toEqual([]);
    const moved = doc("a", {}, { due: "2026-12-28" });
    expect(inboxItems([moved], { ...opts, done: new Set([item!.key]) })).toHaveLength(1);
  });

  it("asks about photos only when they cannot go to Immich", () => {
    const p = doc("p", { photos: { count: 2, note: null, date: null, done: false, error: null } });
    expect(inboxItems([p], opts)).toEqual([]);
    expect(inboxItems([p], { ...opts, immich: false }).map((i) => i.kind)).toEqual(["photo"]);
  });

  it("asks before pictures that may be medical go to Immich", () => {
    const p = doc("p", { photos: { count: 1, note: null, date: null, done: false, error: null, ask: true } });
    expect(inboxItems([p], opts).map((i) => i.kind)).toEqual(["photo"]);
  });

  it("does not offer a new document that has a question already", () => {
    const items = inboxItems([doc("q", { created_at: T, quality: ["blass"] })], opts);
    expect(items.map((i) => i.kind)).toEqual(["quality"]);
  });
});

describe("withMains", () => {
  it("lets a side paper count again once its main paper is gone", () => {
    const [kept, lost] = withMains([doc("bill"), doc("receipt", { same_purchase: "gone" })]);
    expect(countsMoney(lost!)).toBe(true);
    expect(withMains([kept!, doc("r", { same_purchase: "bill" })]).map(countsMoney)).toEqual([true, false]);
  });
});

describe("rowMark", () => {
  it("shows the next deadline, else the open question", () => {
    expect(rowMark(doc("a", {}, { cancel_by: "2027-01-10" }), "2026-12-17", undefined)?.text).toBe("kündbar bis 10.01.2027");
    const d = doc("b", { duplicate_of: "x" });
    const item = markItems(inboxItems([d], { done: new Set(), now: NOW, immich: true })).get("b");
    expect(rowMark(d, "2026-12-17", item)?.text).toBe("doppelt");
    expect(rowMark(doc("c"), "2026-12-17", undefined)).toBeNull();
  });
});

describe("groupByMonth", () => {
  it("keeps the order and groups by filing month", () => {
    const g = groupByMonth([doc("a", { created_at: T }), doc("b", { created_at: T }), doc("c")]);
    expect(g.map(([m, ds]) => [m, ds.map((d) => d.id)])).toEqual([
      ["Dezember 2026", ["a", "b"]],
      ["November 2026", ["c"]],
    ]);
  });
});

describe("clickSelect", () => {
  const ids = ["a", "b", "c", "d", "e"];

  it("toggles one and remembers it as the anchor", () => {
    const r = clickSelect(ids, new Set(["a"]), null, "c", false);
    expect([...r.selected]).toEqual(["a", "c"]);
    expect(r.anchor).toBe("c");
    expect([...clickSelect(ids, r.selected, r.anchor, "c", false).selected]).toEqual(["a"]);
  });

  it("selects a range with Shift, in either direction", () => {
    expect([...clickSelect(ids, new Set(["d"]), "d", "b", true).selected].sort()).toEqual(["b", "c", "d"]);
    expect([...clickSelect(ids, new Set(["b"]), "b", "e", true).selected].sort()).toEqual(["b", "c", "d", "e"]);
  });

  it("clears a range when the anchor was cleared", () => {
    const r = clickSelect(ids, new Set(["a", "b", "c", "d"]), "b", "b", false);
    expect([...clickSelect(ids, r.selected, r.anchor, "d", true).selected]).toEqual(["a"]);
  });
});
