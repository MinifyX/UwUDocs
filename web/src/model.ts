// What the screens show, derived from the documents: names, groups, deadlines, the inbox and
// the selection. Pure, so it is tested without a browser.
import type { Doc, Kind } from "./api";
import { isoToDe } from "./format";

export const KINDS: Record<Kind, string> = {
  medical_invoice: "Arztrechnung",
  medical_report: "Arzt-Unterlagen",
  invoice: "Rechnung",
  payslip: "Lohnabrechnung",
  tax: "Steuer",
  contract: "Vertrag & Vollmacht",
  insurance: "Versicherung",
  certificate: "Bescheinigung",
  vehicle: "Fahrzeug",
  manual: "Anleitung",
  other: "Sonstiges",
};

/** The dot before a kind in the sidebar. */
export const KIND_DOT: Record<Kind, string> = {
  medical_invoice: "bg-account-violet",
  medical_report: "bg-account-violet",
  invoice: "bg-account-pink",
  payslip: "bg-account-sky",
  tax: "bg-account-mint",
  contract: "bg-account-amber",
  insurance: "bg-account-coral",
  certificate: "bg-account-mint",
  vehicle: "bg-account-sky",
  manual: "bg-account-amber",
  other: "bg-faint",
};

export const kindOf = (d: Doc): Kind => d.fields?.kind ?? "other";

// Without readable text the recognised title is only a placeholder; the file name says more.
export const label = (d: Doc) => (d.status === "done" && d.fields?.title) || d.filename;

export const subtitle = (d: Doc) =>
  [d.fields?.sender || d.fields?.doctor, d.fields?.date ? isoToDe(d.fields.date) : null].filter(Boolean).join(" · ") ||
  new Date(d.created_at * 1000).toLocaleDateString("de-DE");

/** Today as YYYY-MM-DD in local time. */
export const today = (now = new Date()) => now.toLocaleDateString("sv-SE");

/** YYYY-MM-DD plus some days. */
export function addDays(iso: string, days: number) {
  const d = new Date(`${iso}T12:00:00`);
  d.setDate(d.getDate() + days);
  return today(d);
}

const MONTH = new Intl.DateTimeFormat("de-DE", { month: "long", year: "numeric" });

/** Newest first, as the server sends them; one group per month the document was filed. */
export function groupByMonth(docs: Doc[]): [string, Doc[]][] {
  const groups = new Map<string, Doc[]>();
  for (const d of docs) {
    const m = MONTH.format(new Date(d.created_at * 1000));
    const list = groups.get(m);
    if (list) list.push(d);
    else groups.set(m, [d]);
  }
  return [...groups];
}

export interface Deadline {
  doc: Doc;
  what: "due" | "cancel";
  date: string;
  /** A due date that passed without being ticked off. */
  late?: boolean;
}

export const deadlineText = (d: Deadline) =>
  d.late ? `überfällig seit ${isoToDe(d.date)}` : `${d.what === "due" ? "fällig" : "kündbar bis"} ${isoToDe(d.date)}`;

/** The key that ticks a deadline off in the inbox ("Als bezahlt abhaken"). */
export const deadlineKey = (d: Pick<Deadline, "doc" | "what" | "date">) => `${d.what}:${d.doc.id}:${d.date}`;

/** Money and deadlines count once per purchase: at the main paper, never at a side paper or a copy. */
export const countsMoney = (d: Doc) => !d.same_purchase && !d.duplicate_of;

/** The full list with side papers whose main paper is gone (in the bin) counting on their own again. */
export function withMains(docs: Doc[]): Doc[] {
  const ids = new Set(docs.map((d) => d.id));
  return docs.map((d) => (d.same_purchase && !ids.has(d.same_purchase) ? { ...d, same_purchase: null } : d));
}

/** Overdue bills stay this long; older ones (e.g. an imported archive) count as settled. */
const LATE_DAYS = 60;

/**
 * Due dates and "cancel by" dates from `from` on, soonest first. With `done` (the ticked-off
 * keys), unpaid due dates of the last weeks stay as overdue; a passed "cancel by" is gone.
 */
export function deadlines(docs: Doc[], from: string, done?: ReadonlySet<string>): Deadline[] {
  const out: Deadline[] = [];
  const oldest = done ? addDays(from, -LATE_DAYS) : from;
  for (const doc of docs) {
    if (!countsMoney(doc)) continue;
    // Paid: no payment deadline left, whatever the paper says.
    const f = doc.paid && doc.fields ? { ...doc.fields, due: null } : doc.fields;
    if (f?.due && f.due >= from) out.push({ doc, what: "due", date: f.due });
    else if (f?.due && f.due >= oldest && !done!.has(deadlineKey({ doc, what: "due", date: f.due })))
      out.push({ doc, what: "due", date: f.due, late: true });
    if (f?.cancel_by && f.cancel_by >= from) out.push({ doc, what: "cancel", date: f.cancel_by });
  }
  return out.sort((a, b) => a.date.localeCompare(b.date));
}

/**
 * The one quiet mark a list row shows: the next deadline, else what the inbox wants. `item` is
 * the document's first open inbox entry other than `new` and `due` (see `markItems`).
 */
export function rowMark(
  doc: Doc,
  from: string,
  item: InboxItem | undefined,
  done?: ReadonlySet<string>,
  soon = addDays(from, 30),
): { text: string; tone: "warn" | "ok" | "quiet" } | null {
  if (doc.status === "pending") return { text: "wird gelesen", tone: "quiet" };
  const next = deadlines([doc], from, done)[0];
  if (next && next.date <= soon) return { text: deadlineText(next), tone: "warn" };
  if (item) return { text: INBOX_MARK[item.kind], tone: "warn" };
  if (doc.photos?.done) return { text: "in Immich", tone: "ok" };
  if (next) return { text: deadlineText(next), tone: "quiet" };
  return null;
}

export type InboxKind = "split" | "duplicate" | "purchase" | "merge" | "quality" | "unreadable" | "photo" | "due" | "check" | "new";

export interface InboxItem {
  /** Stable while the reason stays; ticking it off remembers this. */
  key: string;
  kind: InboxKind;
  doc: Doc;
  /** For `due`: the deadline. */
  deadline?: Deadline;
  /** For `check`: which facts are missing. */
  missing?: string[];
  /** For `purchase`: the side papers of `doc`'s purchase (receipt, order mail …). */
  others?: Doc[];
}

const INBOX_MARK: Record<InboxKind, string> = {
  split: "aufteilen?",
  duplicate: "doppelt",
  purchase: "gleicher Kauf",
  merge: "zusammenführen?",
  quality: "schwer lesbar",
  unreadable: "nicht lesbar",
  photo: "Foto",
  due: "Frist",
  check: "prüfen",
  new: "neu",
};

/** Per document, the inbox entry its row mark shows; one pass instead of a search per row. */
export function markItems(items: InboxItem[]): Map<string, InboxItem> {
  const out = new Map<string, InboxItem>();
  for (const i of items) if (i.kind !== "new" && i.kind !== "due" && !out.has(i.doc.id)) out.set(i.doc.id, i);
  return out;
}

const ORDER: InboxKind[] = ["split", "duplicate", "purchase", "merge", "quality", "unreadable", "photo", "due", "check", "new"];
/** New documents and unsure facts are asked about this long after filing. */
const FRESH_DAYS = 14;

/**
 * Everything that wants a look, in one list: the server's questions (split, duplicate, merge,
 * quality, photos), deadlines soon, documents with facts missing, and new documents. `done` holds
 * the keys the person ticked off here; the server's questions go away through `dismiss` instead.
 */
export function inboxItems(
  docs: Doc[],
  opts: { done: ReadonlySet<string>; now: Date; immich: boolean },
): InboxItem[] {
  const from = today(opts.now);
  const fresh = opts.now.getTime() / 1000 - FRESH_DAYS * 86400;
  const out: InboxItem[] = [];
  // Side papers by their main paper; one entry per purchase.
  const sides = new Map<string, Doc[]>();
  for (const d of docs) if (d.same_purchase && d.status !== "pending") sides.set(d.same_purchase, [...(sides.get(d.same_purchase) ?? []), d]);
  for (const doc of docs) {
    const mine: InboxItem[] = [];
    const add = (kind: InboxKind, extra: Partial<InboxItem> = {}, key = `${kind}:${doc.id}`) =>
      mine.push({ key, kind, doc, ...extra });
    if (doc.status === "pending") continue;
    if (doc.split_at?.length && doc.content_type === "application/pdf" && doc.pages > 1) add("split");
    if (doc.duplicate_of) add("duplicate");
    const others = sides.get(doc.id);
    if (others) add("purchase", { others }, `purchase:${doc.id}:${others.map((o) => o.id).join(",")}`);
    if (doc.merge_with) add("merge");
    if (doc.quality.length) add("quality");
    if (doc.status === "unreadable") add("unreadable");
    if (doc.photos && !doc.photos.done && (doc.photos.ask || doc.photos.error || !opts.immich)) add("photo");
    for (const d of deadlines([doc], from, opts.done))
      if (d.date <= addDays(from, d.what === "due" ? 30 : 60)) add("due", { deadline: d }, deadlineKey(d));
    if (doc.created_at >= fresh && doc.status === "done" && !doc.photos) {
      const f = doc.fields;
      const missing = [
        !f?.kind || f.kind === "other" ? "Art" : "",
        !f?.sender && !f?.doctor ? "Absender" : "",
        !f?.date ? "Datum" : "",
      ].filter(Boolean);
      if (missing.length) add("check", { missing });
      else if (!mine.length) add("new");
    }
    out.push(...mine.filter((i) => !opts.done.has(i.key)));
  }
  return out.sort((a, b) => ORDER.indexOf(a.kind) - ORDER.indexOf(b.kind));
}

/**
 * A click in a list with selection: plain toggles one, `range` (Shift) selects from the last
 * clicked row to this one. Returns the new selection and the new anchor.
 */
export function clickSelect(
  ids: readonly string[],
  selected: ReadonlySet<string>,
  anchor: string | null,
  id: string,
  range: boolean,
): { selected: Set<string>; anchor: string } {
  const next = new Set(selected);
  const a = anchor ? ids.indexOf(anchor) : -1;
  const b = ids.indexOf(id);
  if (range && a >= 0 && b >= 0) {
    // The range takes the anchor's state: from a ticked anchor it ticks, from an unticked it clears.
    const on = selected.has(anchor!);
    for (const x of ids.slice(Math.min(a, b), Math.max(a, b) + 1)) {
      if (on) next.add(x);
      else next.delete(x);
    }
    return { selected: next, anchor: anchor! };
  }
  if (next.has(id)) next.delete(id);
  else next.add(id);
  return { selected: next, anchor: id };
}
