// Dev only (`pnpm dev:mock`): the API with made-up documents in memory, so the screens can be seen
// and screenshotted without a server. vite.config.ts swaps it in for ../api in mode "mock"; the
// production build never imports it. Every name and number here is invented.
import type * as real from "../api";
import { PLANES, cut, type Picture, type Vec, type Volume } from "../viewer/ct";
import type { Area, Details, Doc, Fields, Immich, Imports, Suggestion, Vehicle } from "../api";

export class ApiError extends Error {
  constructor(
    message: string,
    readonly status = 0,
  ) {
    super(message);
  }
}

export const hex = (b: Uint8Array) => Array.from(b, (x) => x.toString(16).padStart(2, "0")).join("");
export const fromHex = (s: string) => new Uint8Array((s.match(/../g) ?? []).map((h) => parseInt(h, 16)));

const KEY = "a1".repeat(32);
const wait = <T>(v: T) => new Promise<T>((r) => setTimeout(() => r(v), 60));
const DAY = 86400;
const NOW = Math.floor(Date.now() / 1000);
const iso = (daysFromNow: number) => new Date((NOW + daysFromNow * DAY) * 1000).toLocaleDateString("sv-SE");
let seq = 0;
const id = () => (++seq).toString(16).padStart(64, "0");

const AREAS: Area[] = [
  { id: "privat", name: "Privat", words: [] },
  { id: "wohnung", name: "Wohnung", words: ["Stadtwerke"] },
  { id: "firma", name: "Firma", words: [] },
];

function doc(
  title: string,
  f: Partial<Fields>,
  more: Partial<Doc> & { age?: number } = {},
): Doc & { text: string } {
  const { age = 5, ...rest } = more;
  return {
    id: id(),
    filename: `${title.toLowerCase().replace(/\W+/g, "-")}.pdf`,
    content_type: "application/pdf",
    created_at: NOW - age * DAY,
    status: "done",
    fields: {
      kind: "invoice",
      title,
      sender: null,
      doctor: null,
      date: iso(-age),
      due: null,
      total_cents: null,
      iban: null,
      invoice_number: null,
      ...f,
    },
    areas: ["privat"],
    area_by_hand: false,
    pages: 2,
    quality: [],
    turned: 0,
    duplicate_of: null,
    merge_with: null,
    split_from: null,
    merged: false,
    trashed_at: null,
    important: false,
    text: `${title}\nBeispieltext.`,
    ...rest,
  };
}

const VIN = "WVWZZZ1JZXW004711";
const docs: (Doc & { text: string })[] = [
  doc("Jahresabrechnung Strom 2026", { sender: "Stadtwerke Beispielstadt", total_cents: 12840, due: iso(16), iban: "DE89 3704 0044 0532 0130 00", invoice_number: "4711-2026" }, { areas: ["privat", "wohnung"], age: 3, pages: 2 }),
  doc("Anleitung Beispiel Technik", { kind: "manual", sender: "Beispiel Technik" }, { age: 8, pages: 4, enhanced: [1, 2], lightened: [], straightened: [1, 2], removed: [3] }),
  doc("CT: Beispielkörper", { kind: "medical_report", sender: "Radiologie Beispielstadt" }, { age: 7, pages: 162, dicom: true, filename: "ct.zip", content_type: "application/zip" }),
  doc("Rechnung Heizungswartung", { sender: "Heizungsbau Beispiel", total_cents: 18950, due: iso(-6) }, { age: 20 }),
  doc("Rechnung Zahnreinigung", { kind: "medical_invoice", sender: "Zahnarztpraxis Muster", doctor: "Dr. Beispiel", total_cents: 8612, due: iso(13) }, { age: 6 }),
  doc("Lohnabrechnung November", { kind: "payslip", sender: "Beispiel GmbH", total_cents: 241390 }, { areas: ["firma"], age: 12 }),
  doc("Beitragsrechnung Kfz 2027", { kind: "insurance", sender: "Versicherung Beispiel AG", total_cents: 41200, due: iso(15), plate: "AB-CD 123", vin: VIN }, { age: 14 }),
  doc("4 gescannte Fotos", { kind: "other", title: null }, { age: 0, filename: "scan-fotos.pdf", pages: 1, photos: { count: 4, note: "Urlaub", date: "2009", done: true, error: null } }),
  doc("Foto", { kind: "other", title: null }, { age: 0, filename: "scan-0815.pdf", pages: 1, photos: { count: 1, note: null, date: null, done: false, error: null, ask: true } }),
  doc("Mobilfunk-Rechnung und Bußgeld", { sender: "Telefonanbieter Beispiel", total_cents: 3999 }, {
    age: 0,
    pages: 5,
    split_at: [3, 5],
    split_why: [
      { at: 3, reasons: ["neuer Absender: Bußgeldstelle Beispielkreis", "Datum 6 Monate später"] },
      { at: 5, reasons: ["„Seite 1 von 1“ beginnt neu", "neue Anrede"] },
    ],
  }),
  doc("Zulassungsbescheinigung Teil I", { kind: "vehicle", sender: "Zulassungsstelle", plate: "AB-CD 123", vin: VIN }, { age: 1, duplicate_of: "" }),
  doc("Leasingvertrag Fahrzeug", { kind: "contract", sender: "Leasing Beispiel GmbH", total_cents: 28900, cancel_by: iso(40), plate: "AB-CD 123", vin: VIN }, { age: 2, pages: 20 }),
  doc("Mietvertrag Wohnung", { kind: "contract", sender: "Hausverwaltung Muster", cancel_by: iso(250) }, { age: 45, areas: ["wohnung"], pages: 8 }),
  doc("Steuerbescheid 2025", { kind: "tax", sender: "Finanzamt Beispielstadt", total_cents: -31200 }, { age: 19 }),
  doc("Prüfbericht Hauptuntersuchung", { kind: "vehicle", sender: "Prüfstelle", plate: "XY-Z 99", vin: VIN, due: iso(700) }, { age: 28 }),
  doc("Geburtsurkunde", { kind: "certificate", sender: "Standesamt Beispielstadt" }, { age: 60, important: true, pages: 1 }),
  doc("Abiturzeugnis", { kind: "certificate", sender: "Gymnasium Beispielstadt" }, { age: 61, important: true }),
  doc("Werkstattrechnung Inspektion", { kind: "vehicle", sender: "Autohaus Muster", total_cents: 61420, plate: "AB-CD 123" }, { age: 33 }),
  doc("Unbekannter Brief", { kind: "other", sender: null, title: "Brief" }, { age: 1, quality: ["sehr blass"] }),
  doc("Rechnung Webhosting Dezember", { sender: "Hosting Beispiel GmbH", total_cents: 4900, due: iso(9), invoice_number: "RE-2026-0042" }, { age: 2, paid: true }),
  doc("Zahlungsbeleg Webhosting", { sender: "Hosting Beispiel GmbH", total_cents: 4900, invoice_number: "RE-2026-0042" }, { age: 2, pages: 1 }),
  doc("E-Mail: Ihre Rechnung RE-2026-0042", { sender: "Hosting Beispiel GmbH", total_cents: 4900, invoice_number: "RE-2026-0042" }, { age: 2, pages: 1, content_type: "message/rfc822", filename: "ihre-rechnung.eml" }),
  doc("Zulassungsbescheinigung Teil I (Original)", { kind: "vehicle", sender: "Zulassungsstelle", plate: "AB-CD 123", vin: VIN }, { age: 30, pages: 1 }),
  doc("Bußgeldbescheid Geschwindigkeit", { kind: "vehicle", sender: "Bußgeldstelle Beispielkreis", total_cents: 3000, due: iso(5), plate: "AB-CD 123" }, { age: 4 }),
  doc("Mietvertrag Seiten 1–2", { kind: "contract", sender: "Beispiel Wohnbau GmbH" }, { age: 3, pages: 2 }),
  doc("Mietvertrag Seiten 3–4", { kind: "contract", sender: null }, { age: 3, pages: 2 }),
  doc("Angebot Gartenpflege", { sender: "Garten Beispiel GmbH", total_cents: 45000 }, {
    age: 1,
    pages: 1,
    filename: "angebot.docx",
    content_type: "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
  }),
];
// The copy points at an older original; receipt and mail belong to the bill's purchase.
const byTitle = (t: string) => docs.find((d) => d.fields?.title === t)!;
byTitle("Zulassungsbescheinigung Teil I").duplicate_of = byTitle("Zulassungsbescheinigung Teil I (Original)").id;
byTitle("Zahlungsbeleg Webhosting").same_purchase = byTitle("Rechnung Webhosting Dezember").id;
byTitle("E-Mail: Ihre Rechnung RE-2026-0042").same_purchase = byTitle("Rechnung Webhosting Dezember").id;
byTitle("Mietvertrag Seiten 3–4").merge_with = byTitle("Mietvertrag Seiten 1–2").id;
const bin: (Doc & { text: string })[] = [doc("Alter Werbebrief", { kind: "other", sender: "Beispiel Versand" }, { age: 40, trashed_at: NOW - DAY })];
let cars: Vehicle[] = [];
let immichState: Immich = { url: "https://immich.example.com", connected: true, album: "Gescannte Fotos" };

const find = (i: string) => {
  const d = docs.find((x) => x.id === i);
  if (!d) throw new ApiError("Nicht gefunden.", 404);
  return d;
};
const strip = ({ text: _t, ...d }: Doc & { text: string }): Doc => d;

export async function connect(): Promise<real.KeyCheck> {
  return { state: "ok", key: KEY };
}
export const acceptKey = (_key: string) => undefined;
export const loggedIn = () => true;
export const setup = async (_n: string, _p: string, _c: string) => "MOCK-RECOVERY-KEY";
export const login = async (_n: string, _p: string) => undefined;
export const recover = async (_n: string, _k: string, _p: string) => undefined;
export const logout = async () => undefined;

export const documents = (q: string) => {
  const words = q.toLowerCase().split(/\s+/).filter(Boolean);
  const list = words.length
    ? docs
        .filter((d) => words.every((w) => `${d.fields?.title} ${d.fields?.sender} ${d.text}`.toLowerCase().includes(w)))
        .map((d) => ({ ...strip(d), match: words[0]!, page: d.pages > 2 ? 3 : 1 }))
    : docs.map(strip);
  return wait(list.sort((a, b) => b.created_at - a.created_at));
};
export const details = (i: string) => {
  const d = find(i);
  return wait<Details>({ status: d.status, fields: d.fields!, text: d.text, edited: false });
};
export const saveFields = (i: string, fields: Fields) => wait((find(i).fields = fields));
export const areas = () => wait(AREAS);
export const saveAreas = (a: Area[]) => wait(AREAS.splice(0, AREAS.length, ...a));
export const setAreas = (i: string, a: string[] | null) => {
  const d = find(i);
  d.areas = a ?? d.areas;
  d.area_by_hand = a !== null;
  return wait({});
};
export const related = (i: string) =>
  wait(docs.filter((d) => d.id !== i && d.fields?.sender && d.fields.sender === find(i).fields?.sender).map((d) => ({ ...strip(d), reason: "gleicher Absender" })));
export const remove = (i: string) => {
  const d = find(i);
  docs.splice(docs.indexOf(d), 1);
  bin.unshift({ ...d, trashed_at: NOW });
  return wait({});
};
export const trash = () => wait({ documents: bin.map(strip), keep_days: 30 });
export const restore = (i: string) => {
  const d = bin.find((x) => x.id === i)!;
  bin.splice(bin.indexOf(d), 1);
  docs.push({ ...d, trashed_at: null });
  return wait({});
};
export const purge = (i: string) => wait(bin.splice(bin.findIndex((x) => x.id === i), 1));
export const undo = (i: string, what: "pages" | "made") => {
  const d = find(i);
  if (what === "pages") Object.assign(d, { pages: d.pages + (d.removed?.length ?? 0), removed: [], enhanced: [], straightened: [], file: id() });
  return wait({});
};
export const removePages = (i: string, pages: number[]) => {
  const d = find(i);
  return wait(void Object.assign(d, { removed: pages, pages: d.pages - pages.length, file: id() }));
};
export const dismiss = (i: string, what: "quality" | "duplicate" | "merge" | "photo" | "split" | "purchase") => {
  const d = find(i);
  if (what === "purchase") d.same_purchase = null;
  if (what === "quality") d.quality = [];
  if (what === "duplicate") d.duplicate_of = null;
  if (what === "merge") d.merge_with = null;
  if (what === "split") d.split_at = [];
  if (what === "photo") d.photos = null;
  return wait({});
};
export async function merge(i: string, withId?: string) {
  const d = find(i);
  const into = find(withId ?? d.merge_with ?? "");
  for (const x of [d, into]) docs.splice(docs.indexOf(x), 1);
  const merged = { ...into, id: id(), pages: into.pages + d.pages, merged: true, paid: into.paid || !!d.paid };
  for (const x of docs) if (x.same_purchase === into.id) x.same_purchase = merged.id;
  docs.push(merged);
  return wait(merged.id);
}
export async function split(i: string, at?: number[]) {
  const d = find(i);
  const cuts = at ?? d.split_at ?? [];
  const starts = [1, ...cuts];
  docs.splice(docs.indexOf(d), 1);
  const parts = starts.map((s, n) => doc(`${d.fields?.title} (Teil ${n + 1})`, { sender: d.fields?.sender }, { age: 0, pages: (starts[n + 1] ?? d.pages + 1) - s, split_from: d.id }));
  docs.push(...parts);
  return wait(parts.map((p) => p.id));
}

export const crop = (i: string, pages: { page: number }[]) => wait(void Object.assign(find(i), { cropped: pages.map((p) => p.page), file: id() }));
export const uncrop = (i: string) => wait(void (find(i).cropped = []));

/** A page as a small drawing: a heading bar and grey lines. */
export async function pagePicture(_i: string, n: number, large = false) {
  const lines = Array.from({ length: 9 }, (_, k) => `<rect x="14" y="${40 + k * 12}" width="${60 + ((k * 37 + n * 13) % 50)}" height="4" fill="#e9dde4"/>`).join("");
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="${large ? 848 : 140}" height="${large ? 1200 : 198}" viewBox="0 0 140 198"><rect width="140" height="198" fill="#fff"/><rect x="14" y="16" width="${40 + n * 6}" height="9" rx="2" fill="#716672"/>${lines}<text x="120" y="188" font-size="11" fill="#716672" text-anchor="end">${n}</text></svg>`;
  return URL.createObjectURL(new Blob([svg], { type: "image/svg+xml" }));
}

let update: real.Updates = {
  version: "0.6.0",
  commit: "ca243e1",
  release: false,
  found: { checked_at: NOW, error: null, version: null, behind: 2, commits: ["Jedes Dokument lässt sich ansehen", "Updates direkt aus der Weboberfläche"] },
  helper: true,
  command: "docker run --rm --entrypoint cat ghcr.io/minifyx/uwudocs-server:edge /usr/local/share/uwudocs-host.sh | sudo bash -s install",
  job: null,
  log: "",
};
let looks = 0;
export const updates = () => {
  // Each look moves the pretend update on.
  if (update.job && ++looks > 1) update = { ...update, job: { ...update.job, state: looks > 5 ? "rolledBack" : "running", reason: looks > 3 ? "restart" : "pull" }, log: "Lade das neue Image …" };
  return wait(update);
};
export const checkUpdates = () => wait(update);
export const runUpdate = (password: string) => {
  if (password !== "test") return wait<{ ok: boolean; error?: string }>({ ok: false, error: "Das Passwort stimmt nicht." });
  looks = 0;
  update = { ...update, job: { id: "1", state: "waiting", reason: "", at: NOW } };
  return wait<{ ok: boolean; error?: string }>({ ok: true });
};
export const immich = () => wait(immichState);

const importState: Imports = {
  immich: { enabled: true, scanning: false, checked: 0, total: null, imported: 0, last_error: null },
  folders: [{ path: "/volume1/scans/handy", checked: 37, imported: 2, last_error: null }],
};
let sugs: Suggestion[] = [
  { id: "s1", source: "immich", thumb: true, reason: "Sieht aus wie eine Rechnung: Betrag, Datum und IBAN erkannt.", taken_at: `${iso(-1)}T18:42:00Z` },
  { id: "s2", source: "folder", thumb: true, reason: "Ein Brief mit Absender und Anrede.", taken_at: null },
];
export const imports = () => {
  const im = importState.immich;
  // Each look moves the pretend library search on.
  if (im.scanning) {
    im.checked = Math.min(im.total ?? 0, im.checked + 60);
    im.imported = Math.floor(im.checked / 80);
    im.scanning = im.checked < (im.total ?? 0);
  }
  return wait(structuredClone(importState));
};
export const scanImmichLibrary = async () => {
  Object.assign(importState.immich, { scanning: true, checked: 0, total: 240, imported: 0 });
};
export const setImmichImport = async (enabled: boolean) => {
  importState.immich.enabled = enabled;
};
export const suggestions = () => wait([...sugs]);
/** A photo of a paper on a table: a slanted white sheet with lines. */
export async function suggestionPicture(i: string) {
  const lines = Array.from({ length: 10 }, (_, k) => `<rect x="70" y="${110 + k * 22}" width="${150 + ((k * 41) % 90)}" height="7" fill="#c9c2c8"/>`).join("");
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="400" height="520"><rect width="400" height="520" fill="${i === "s1" ? "#8a6a4f" : "#5d6b7a"}"/><g transform="rotate(-4 200 260)"><rect x="50" y="50" width="300" height="420" fill="#fbfaf7"/><rect x="70" y="72" width="140" height="14" fill="#716672"/>${lines}</g></svg>`;
  return URL.createObjectURL(new Blob([svg], { type: "image/svg+xml" }));
}
export async function acceptSuggestion(i: string) {
  sugs = sugs.filter((s) => s.id !== i);
  const d = doc("Foto-Dokument", { kind: null, title: null }, { age: 0, filename: "foto.pdf", pages: 1, status: "pending" });
  docs.push(d);
  return d.id;
}
export const rejectSuggestion = async (i: string) => {
  sugs = sugs.filter((s) => s.id !== i);
};
export const intakeStatus = () => wait({ connections: 1 });
export const saveImmich = async (url: string, _key: string) => {
  immichState = { ...immichState, url, connected: true };
  return { ok: true };
};
export const removeImmich = async () => {
  immichState = { ...immichState, connected: false };
};
export const retryImmich = async () => undefined;
export const sendToImmich = (i: string) => {
  const d = find(i);
  if (d.photos) d.photos = { ...d.photos, ask: false, done: true };
  return wait({});
};
export const vehicles = () => wait(cars);
export const saveVehicles = async (v: Vehicle[]) => {
  cars = v;
};
export const pairIntake = async () => ({ token: "mock-token", public_key: "b2".repeat(32) });
export const revokeIntake = async () => undefined;
export const pinnedKey = () => KEY;

/** Latin-1 text as a PDF string literal (WinAnsi covers the umlauts). */
const pdfText = (t: string) =>
  `(${[...t].map((c) => (c === "(" || c === ")" || c === "\\" ? `\\${c}` : c.charCodeAt(0) < 128 ? c : c.charCodeAt(0) < 256 ? `\\${c.charCodeAt(0).toString(8)}` : "?")).join("")})`;

/** Made-up lines for a page, so the viewer's text layer and search have something to find. */
const BODY = [
  "Sehr geehrte Damen und Herren,",
  "vielen Dank für Ihren Auftrag. Kundennummer: 4711",
  "Rechnungsbetrag: 128,40 EUR, zahlbar innerhalb von 14 Tagen.",
  "Bitte überweisen Sie den Betrag auf das unten genannte Konto.",
  "Mit freundlichen Grüßen",
];

/** A real, tiny PDF with a heading and some lines per page, so the viewer has something to show. */
function pdf(title: string, pages: number) {
  const objs: string[] = ["<< /Type /Catalog /Pages 2 0 R >>", ""];
  const kids: string[] = [];
  for (let p = 1; p <= pages; p++) {
    const page = objs.length + 1;
    const lines = BODY.map((l, k) => `0 -22 Td ${pdfText(k === 1 && p === 3 ? `${l} (Seite 3)` : l)} Tj`).join(" ");
    const content = `BT /F1 18 Tf 60 760 Td ${pdfText(`${title} - Seite ${p}`)} Tj /F1 11 Tf 0 -20 Td ${lines} ET`;
    objs.push(`<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents ${page + 1} 0 R /Resources << /Font << /F1 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >> >> >> >>`);
    objs.push(`<< /Length ${content.length} >>\nstream\n${content}\nendstream`);
    kids.push(`${page} 0 R`);
  }
  objs[1] = `<< /Type /Pages /Kids [${kids.join(" ")}] /Count ${pages} >>`;
  let out = "%PDF-1.4\n";
  const offsets = objs.map((o, i) => {
    const at = out.length;
    out += `${i + 1} 0 obj\n${o}\nendobj\n`;
    return at;
  });
  const xref = out.length;
  out += `xref\n0 ${objs.length + 1}\n0000000000 65535 f \n${offsets.map((o) => `${String(o).padStart(10, "0")} 00000 n \n`).join("")}`;
  out += `trailer\n<< /Size ${objs.length + 1} /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`;
  return new TextEncoder().encode(out);
}

export const download = async (i: string) => {
  const d = find(i);
  return pdf(d.fields?.title ?? d.filename, d.pages);
};
// An invented body: skin, a ring of ribs, a spine, two lungs and a heart.
function density(x: number, y: number, z: number) {
  const [a, b] = [(x - 64) / 56, (y - 48) / 40];
  const r = Math.hypot(a, b);
  if (Math.hypot((x - 64) / 7, (y - 76) / 7) < 1) return z % 12 < 9 ? 700 : 60;
  if (r > 1) return -1000;
  if (r > 0.86) return -90;
  if (r > 0.76) return z > 30 && z < 140 && (z + Math.round(b * 10) + 16) % 16 < 6 ? 600 : 50;
  if (Math.hypot((x - 76) / 16, (y - 38) / 14, (z - 80) / 18) < 1) return 45;
  if (Math.hypot((x - 64 - Math.sign(x - 64) * 24) / 20, (y - 46) / 24, (z - 90) / 48) < 1) return -820;
  return 40;
}
export const ct = (_i: string) =>
  wait<real.CtSeries[]>([
    { name: "Übersicht", modality: "CT", volume: false, count: 2, along: 2, window: [40, 400], invert: false },
    { name: "Weichteile 1,5 mm", modality: "CT", volume: true, count: 160, along: 2, window: [40, 400], invert: false },
  ]);
export const ctVolume = (_i: string, n: number) => {
  const size: Vec = n ? [128, 96, 160] : [128, 160, 2];
  const data = new Int16Array(size[0] * size[1] * size[2]);
  for (let z = 0, o = 0; z < size[2]; z++)
    for (let y = 0; y < size[1]; y++) for (let x = 0; x < size[0]; x++) data[o++] = n ? density(x, y, z) : z ? density(x, 76, 159 - y) : density(64, x * 0.75, 159 - y);
  return wait<Volume>({ size, spacing: [2.8, 2.8, 2.4], data });
};
export const ctSlice = async (i: string, n: number, k: number): Promise<Picture> => cut(await ctVolume(i, n), PLANES[0], k);
export const officePdf = async (i: string) => {
  const d = find(i);
  await new Promise((r) => setTimeout(r, 600)); // the server's LibreOffice takes a moment
  return pdf(d.fields?.title ?? d.filename, 3);
};
export const quality = async (i: string): Promise<real.Quality> => {
  const copy = !!find(i).duplicate_of;
  return wait({ size: copy ? 410_000 : 1_840_000, sha256: i, width: copy ? 1240 : 2480, height: copy ? 1754 : 3508, dpi: copy ? 150 : 300, text: !copy });
};
export const mail = async (i: string): Promise<real.Mail> => {
  const d = find(i);
  if (d.content_type !== "message/rfc822") throw new ApiError("Nicht gefunden.", 404);
  return wait({
    subject: d.fields?.title ?? null,
    from: "Hosting Beispiel GmbH <rechnung@example.com>",
    to: ["kunde@example.com"],
    cc: ["buchhaltung@example.com"],
    date: new Date((NOW - 2 * DAY) * 1000).toISOString(),
    html:
      '<div style="font-family:sans-serif"><img src="https://example.com/logo.png" alt="Logo"><h1 style="color:#b0306a">Ihre Rechnung RE-2026-0042</h1>' +
      "<p>Guten Tag,</p><p>anbei Ihre Rechnung über <b>49,00 EUR</b>. Der Betrag wird am 20. eines Monats abgebucht.</p>" +
      '<script>document.body.innerHTML="Skript lief"</script><p>Viele Grüße<br>Ihr Hosting-Team</p></div>',
    text: "Guten Tag,\nanbei Ihre Rechnung über 49,00 EUR.",
    attachments: [
      { index: 0, name: "RE-2026-0042.pdf", content_type: "application/pdf", size: 48213 },
      { index: 1, name: null, content_type: "text/plain", size: 120 },
    ],
  });
};
export const mailAttachment = async (_i: string, index: number) => (index === 0 ? pdf("RE-2026-0042", 1) : new TextEncoder().encode("Anhang"));
export async function upload(file: File) {
  docs.push(doc(file.name, { kind: null, title: null }, { age: 0, filename: file.name, status: "pending" }));
}
export const setImportant = async (i: string, on: boolean) => {
  find(i).important = on;
};
// Like the server: PDFs and JPEGs go in, the rest is skipped.
const exportable = (d: Doc) => d.content_type === "application/pdf" || d.content_type === "image/jpeg";
export const exportPdf = async (ids: string[]) => ({
  pdf: new Blob([pdf(`Export (${ids.length})`, Math.max(1, ids.length)) as Uint8Array<ArrayBuffer>], { type: "application/pdf" }),
  skipped: ids.filter((i) => !exportable(find(i))).length,
});

