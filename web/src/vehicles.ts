// Which documents belong to one car. The FIN is the car; plates change over time, so a plate
// joins a FIN wherever one document shows both, and the person joins what no paper connects.
import type { Doc, Vehicle } from "./api";
import { countsMoney } from "./model";

export interface Car {
  /** Plates and FINs as written on the documents, first seen first. */
  keys: string[];
  /** The person's entry for this car, if any (name, joined plates). */
  vehicle: Vehicle | null;
  name: string;
  docs: Doc[];
}

/** "KR-JK 1004", "kr jk1004" → "KRJK1004". */
export const norm = (key: string) => key.toUpperCase().replace(/[\s-]/g, "");
const isVin = (key: string) => norm(key).length === 17;

export function cars(docs: Doc[], vehicles: Vehicle[]): Car[] {
  const up = new Map<string, string>();
  const find = (k: string): string => {
    const p = up.get(k) ?? k;
    if (p === k) return k;
    const root = find(p);
    up.set(k, root);
    return root;
  };
  const shown = new Map<string, string>();
  const join = (keys: string[]) => {
    const ks = keys.filter((k) => k.trim()).map((k) => {
      if (!shown.has(norm(k))) shown.set(norm(k), k.trim());
      return norm(k);
    });
    const [first, ...rest] = ks;
    if (first) for (const k of rest) up.set(find(k), find(first));
  };
  const docKeys = (d: Doc) => [d.fields?.vin, d.fields?.plate].filter((k): k is string => !!k);
  for (const d of docs) join(docKeys(d));
  for (const v of vehicles) join(v.keys);

  const byRoot = new Map<string, Car>();
  const car = (key: string) => {
    const root = find(key);
    let c = byRoot.get(root);
    if (!c) byRoot.set(root, (c = { keys: [], vehicle: null, name: "", docs: [] }));
    return c;
  };
  for (const [k, display] of shown) car(k).keys.push(display);
  for (const v of vehicles) {
    const first = v.keys.find((k) => k.trim());
    if (first) {
      const c = car(norm(first));
      c.vehicle ??= v;
    }
  }
  for (const d of docs) {
    const first = docKeys(d)[0];
    if (first) car(norm(first)).docs.push(d);
  }
  const all = [...byRoot.values()];
  for (const c of all) {
    const plates = c.keys.filter((k) => !isVin(k));
    c.name = c.vehicle?.name.trim() || plates[plates.length - 1] || c.keys[0] || "Fahrzeug";
  }
  return all.sort((a, b) => b.docs.length - a.docs.length);
}

/** Money per year, newest year first, from the document date (else when it was filed). */
export function costs(docs: Doc[]): [number, number][] {
  const years = new Map<number, number>();
  for (const d of docs) {
    const cents = d.fields?.total_cents;
    if (cents == null || !countsMoney(d)) continue;
    const year = d.fields?.date ? Number(d.fields.date.slice(0, 4)) : new Date(d.created_at * 1000).getFullYear();
    years.set(year, (years.get(year) ?? 0) + cents);
  }
  return [...years].sort((a, b) => b[0] - a[0]);
}

/** Documents with a due date from `from` (YYYY-MM-DD) on, soonest first. */
export const upcoming = (docs: Doc[], from: string) =>
  docs.filter((d) => countsMoney(d) && !d.paid && d.fields?.due && d.fields.due >= from).sort((a, b) => a.fields!.due!.localeCompare(b.fields!.due!));
