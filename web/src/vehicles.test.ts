import { describe, expect, it } from "vitest";
import type { Doc, Fields } from "./api";
import { cars, costs, upcoming } from "./vehicles";

const doc = (id: string, f: Partial<Fields>): Doc =>
  ({ id, created_at: 0, fields: { kind: "vehicle", ...f } }) as unknown as Doc;
const VIN = "WVWZZZ1JZXW000001";

describe("cars", () => {
  it("joins old and new plates through the FIN and by hand", () => {
    const docs = [
      doc("a", { plate: "KR-JK 1004", vin: VIN }),
      doc("b", { plate: "KK-LV 404", vin: VIN }),
      doc("c", { plate: "KK LV 404" }),
      doc("d", { plate: "AB-C 1" }),
      doc("e", {}),
    ];
    const found = cars(docs, []);
    expect(found).toHaveLength(2);
    expect(found[0]?.docs.map((d) => d.id)).toEqual(["a", "b", "c"]);
    expect(found[0]?.keys).toContain(VIN);
    const joined = cars(docs, [{ id: "v", name: "Golf", keys: ["AB-C 1", "KR-JK 1004"] }]);
    expect(joined).toHaveLength(1);
    expect(joined[0]?.name).toBe("Golf");
    expect(joined[0]?.docs).toHaveLength(4);
  });

  it("sums costs per year and lists what is due", () => {
    const docs = [
      doc("a", { date: "2025-03-01", total_cents: 100, due: "2026-01-31" }),
      doc("b", { date: "2025-09-01", total_cents: 50, due: "2027-05-31" }),
      doc("c", { date: "2026-01-01", total_cents: 7 }),
    ];
    expect(costs(docs)).toEqual([
      [2026, 7],
      [2025, 150],
    ]);
    expect(upcoming(docs, "2026-12-17").map((d) => d.id)).toEqual(["b"]);
  });

  it("counts side papers of a purchase and copies never, paid bills are not upcoming", () => {
    const docs = [
      doc("bill", { date: "2026-03-01", total_cents: 100, due: "2027-01-31" }),
      { ...doc("receipt", { date: "2026-03-02", total_cents: 100, due: "2027-01-31" }), same_purchase: "bill" },
      { ...doc("copy", { date: "2026-03-01", total_cents: 100, due: "2027-01-31" }), duplicate_of: "bill" },
      { ...doc("paid", { date: "2026-04-01", total_cents: 30, due: "2027-02-28" }), paid: true },
    ];
    expect(costs(docs)).toEqual([[2026, 130]]);
    expect(upcoming(docs, "2026-12-17").map((d) => d.id)).toEqual(["bill"]);
  });
});
