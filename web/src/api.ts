// The sealed API from the browser. Sealing and opening run in uwudocs-wasm, the same Rust code
// as the apps; this file only fetches, keeps the pinned server key and the session.
import { int16, parts, type Picture, type Volume } from "./viewer/ct";
import init, { seal } from "./wasm/uwudocs_wasm.js";

const PIN_KEY = "uwudocs.serverKey";
const TOKEN_KEY = "uwudocs.token";

export class ApiError extends Error {
  constructor(
    message: string,
    readonly status = 0,
  ) {
    super(message);
  }
}

export type Kind =
  | "medical_invoice"
  | "medical_report"
  | "invoice"
  | "payslip"
  | "tax"
  | "contract"
  | "insurance"
  | "certificate"
  | "vehicle"
  | "manual"
  | "other";

export interface Fields {
  kind: Kind | null;
  title: string | null;
  sender: string | null;
  doctor: string | null;
  date: string | null;
  due: string | null;
  total_cents: number | null;
  iban: string | null;
  invoice_number: string | null;
  /** Number plate, e.g. "KR-AB 123". */
  plate?: string | null;
  /** Vehicle identification number (FIN). */
  vin?: string | null;
  /** Contracts: the last day a notice must arrive (YYYY-MM-DD). */
  cancel_by?: string | null;
}

export interface Doc {
  id: string;
  filename: string;
  content_type: string;
  created_at: number;
  status: "pending" | "done" | "unreadable";
  fields: Fields | null;
  /** Ids of the areas the document sits in: none, one or several. */
  areas: string[];
  /** Put there by hand; otherwise sorted automatically. */
  area_by_hand: boolean;
  /** In search results: the text a building block found, e.g. "Kundennummer: 4711". */
  match?: string | null;
  pages: number;
  /** Why the scan is hard to read; empty when fine or the person said so. */
  quality: string[];
  /** Degrees the picture has to be turned clockwise to stand upright (PDFs are turned already). */
  turned: number;
  /** This is a copy of that document. */
  duplicate_of: string | null;
  /** This likely goes on from that document. */
  merge_with: string | null;
  /** Cut out of that pile. */
  split_from: string | null;
  /** Put together from two documents. */
  merged: boolean;
  trashed_at: number | null;
  /** CT, MRI or X-ray pictures (DICOM), shown as the PDF the server makes of them. */
  dicom?: boolean;
  /** Pages cropped by hand; `file` changes with the stored file. */
  cropped?: number[];
  file?: string;
  /** A scan of photos only, on its way to Immich. */
  photos?: Photos | null;
  /** Pages changed on their own (the original lies in the bin): of them made readable, and with scanner streaks wiped out. */
  enhanced?: number[];
  lightened?: number[];
  streaks?: number[];
  /** Turned level; left out (as numbered in the original): empty ones and those taken out by hand. */
  straightened?: number[];
  removed?: number[];
  /** Pages (from 1) where another document may begin: a question to the person. */
  split_at?: number[];
  /** An important paper (certificate, ID, will …): found by the server or set by hand. */
  important?: boolean;
  /** In search results: the first page (from 1) with a hit. */
  page?: number | null;
  /** A side paper (payment receipt, order mail, copy) of the same purchase: the id of the main paper. */
  same_purchase?: string | null;
  /** Paid: a receipt belongs to it, or it says so itself. No payment deadline is open then. */
  paid?: boolean;
  /** Why the server suggests each cut in `split_at`, in short German words. */
  split_why?: { at: number; reasons: string[] }[];
}

export interface Photos {
  count: number;
  /** What the backs say. */
  note: string | null;
  /** Year or month the backs name, e.g. "2009" or "2009-07". */
  date: string | null;
  done: boolean;
  error: string | null;
  /** Not surely everyday photos (maybe a CT or X-ray): stays here until the person sends it. */
  ask?: boolean;
}

export interface Area {
  id: string;
  name: string;
  /** Words that put a document into this area. */
  words: string[];
}

export interface Details {
  status: Doc["status"];
  fields: Fields;
  text: string;
  edited: boolean;
}

let serverKey: Uint8Array | null = null;

export const hex = (b: Uint8Array) => Array.from(b, (x) => x.toString(16).padStart(2, "0")).join("");
export const fromHex = (s: string) => new Uint8Array((s.match(/../g) ?? []).map((h) => parseInt(h, 16)));

export type KeyCheck = { state: "ok" | "new"; key: string } | { state: "changed"; key: string; pinned: string };

/** Loads the crypto and fetches the server's transport key; compares it with the pinned one. */
export async function connect(): Promise<KeyCheck> {
  await init();
  const res = await fetch("/api/server-key", { cache: "no-store" }).catch(() => null);
  const key: unknown = res?.ok ? ((await res.json()) as { public_key?: unknown }).public_key : null;
  if (typeof key !== "string" || !/^[0-9a-f]{64}$/.test(key)) throw new ApiError("Der UwUDocs-Server antwortet nicht.");
  const pinned = localStorage.getItem(PIN_KEY);
  if (pinned && pinned !== key) return { state: "changed", key, pinned };
  serverKey = fromHex(key);
  if (!pinned) localStorage.setItem(PIN_KEY, key);
  return { state: pinned ? "ok" : "new", key };
}

/** After a server was set up anew on purpose. */
export function acceptKey(key: string) {
  localStorage.setItem(PIN_KEY, key);
  serverKey = fromHex(key);
}

// The token stays in localStorage; the server ends the session after 30 idle days or on logout.
export const loggedIn = () => localStorage.getItem(TOKEN_KEY) !== null;

const MESSAGES: Record<number, string> = {
  401: "Name oder Passwort stimmt nicht, oder die Sitzung ist abgelaufen.",
  404: "Nicht gefunden.",
  429: "Zu viele Fehlversuche. Bitte später noch einmal versuchen.",
};

/** One sealed round trip. Returns the body of a 2xx reply. */
const call = async (method: string, path: string, body?: Uint8Array, headers?: Record<string, string>) =>
  (await exchange(method, path, body, headers)).out;

/** `call`, also returning the reply header `want` (lower case). */
async function exchange(
  method: string,
  path: string,
  body: Uint8Array = new Uint8Array(),
  headers: Record<string, string> = {},
  want?: string,
) {
  if (!serverKey) throw new ApiError("Nicht verbunden.");
  const token = localStorage.getItem(TOKEN_KEY);
  if (token) headers = { ...headers, authorization: `Bearer ${token}` };
  const sealed = seal(serverKey, method, path, JSON.stringify(headers), Date.now() / 1000, body);
  try {
    const res = await fetch("/api/sealed", {
      method: "POST",
      headers: { "content-type": "application/octet-stream" },
      body: sealed.takeWire() as Uint8Array<ArrayBuffer>,
      cache: "no-store",
    }).catch((e: unknown) => {
      throw new ApiError(`Server nicht erreichbar: ${String(e)}`);
    });
    // Refusals before the request was opened (busy, too large) come unsealed: shown, never trusted.
    if (!res.ok) throw new ApiError(`Der Server lehnt ab (${res.status}): ${(await res.text()).slice(0, 200)}`, res.status);
    let reply;
    try {
      reply = sealed.open(new Uint8Array(await res.arrayBuffer()));
    } catch {
      throw new ApiError("Die Antwort kommt nicht vom gepinnten Server.");
    }
    const status = reply.status;
    const got = want ? reply.header(want) : undefined;
    const out = reply.takeBody();
    reply.free();
    if (status >= 200 && status < 300) return { out, got };
    if (status === 401) localStorage.removeItem(TOKEN_KEY);
    let message = MESSAGES[status];
    if (!message) {
      const text = new TextDecoder().decode(out);
      let reason = text.slice(0, 200);
      try {
        reason = (JSON.parse(text) as { error?: string }).error ?? reason;
      } catch {
        // not JSON: the plain text is the reason
      }
      message =
        status === 400 && reason.includes("clock wrong")
          ? "Die Uhr dieses Geräts geht falsch. Bitte Datum und Uhrzeit prüfen."
          : status === 400 && reason === "empty file"
            ? "Die Datei ist leer (0 Byte)."
            : `Der Server lehnt ab (${status}): ${reason}`;
    }
    throw new ApiError(message, status);
  } finally {
    sealed.free();
  }
}

async function json<T>(method: string, path: string, body?: unknown): Promise<T> {
  const bytes = body === undefined ? undefined : new TextEncoder().encode(JSON.stringify(body));
  const out = await call(method, path, bytes, body === undefined ? {} : { "content-type": "application/json" });
  return JSON.parse(new TextDecoder().decode(out)) as T;
}

const takeToken = ({ token }: { token: string }) => localStorage.setItem(TOKEN_KEY, token);

/** Creates the first account; returns the recovery key, shown this once. */
export const setup = (name: string, password: string, setup_code: string) =>
  json<{ recovery_key: string }>("POST", "/api/setup", { name, password, setup_code }).then((r) => r.recovery_key);

export const login = (name: string, password: string) =>
  json<{ token: string }>("POST", "/api/login", { name, password }).then(takeToken);

export const recover = (name: string, recovery_key: string, new_password: string) =>
  json<{ token: string }>("POST", "/api/recover", { name, recovery_key, new_password }).then(takeToken);

export async function logout() {
  try {
    await call("POST", "/api/logout");
  } finally {
    localStorage.removeItem(TOKEN_KEY);
  }
}

export const documents = (q: string) =>
  json<{ documents: Doc[] }>("GET", q.trim() ? `/api/search?q=${encodeURIComponent(q.trim())}` : "/api/documents").then(
    (r) => r.documents,
  );

export const details = (id: string) => json<Details>("GET", `/api/documents/${id}/details`);
export const saveFields = (id: string, fields: Fields) => json("PUT", `/api/documents/${id}/fields`, fields);
export const areas = () => json<{ areas: Area[] }>("GET", "/api/areas").then((r) => r.areas);
export const saveAreas = (areas: Area[]) => json("PUT", "/api/areas", { areas });
/** By hand into these areas (`[]`: none); `null` hands the document back to automatic sorting. */
export const setAreas = (id: string, areas: string[] | null) => json("PUT", `/api/documents/${id}/area`, { areas });
/** Documents that belong with this one, each with the reason in words. */
export const related = (id: string) =>
  json<{ related: (Doc & { reason: string })[] }>("GET", `/api/documents/${id}/related`).then((r) => r.related);
/** Into the bin; back with `restore` for some days. */
export const remove = (id: string) => json("DELETE", `/api/documents/${id}`);
export const trash = () => json<{ documents: Doc[]; keep_days: number }>("GET", "/api/trash");
export const restore = (id: string) => json("POST", `/api/documents/${id}/restore`);
/** Deletes a document in the bin for good. */
export const purge = (id: string) => json("DELETE", `/api/trash/${id}`);
/** Undoes a split (from any part) or a merge. */
/** "pages": what was done to its pages; "made": the split or merge it was made by. */
export const undo = (id: string, what: "pages" | "made") => json("POST", `/api/documents/${id}/undo`, { what });
/** The person says a note is wrong, for good. */
export const dismiss = (id: string, what: "quality" | "duplicate" | "merge" | "photo" | "split" | "purchase") =>
  json("POST", `/api/documents/${id}/dismiss`, { what });
/** Appends this document to the one in its `merge_with`, or to `withId`; returns the new document's id. */
export const merge = (id: string, withId?: string) =>
  json<{ id: string }>("POST", `/api/documents/${id}/merge`, withId ? { with: withId } : undefined).then((r) => r.id);
/** Splits a PDF where new documents begin (pages from 1; none: the suggested ones); the PDF goes to the bin. */
export const split = (id: string, at?: number[]) =>
  json<{ ids: string[] }>("POST", `/api/documents/${id}/split`, at ? { at } : undefined).then((r) => r.ids);
/** Page `n` of a PDF as a small JPEG, as an object URL the caller revokes. */
/** Keeps only these parts of the pages (shares of the page, 0 to 1); `uncrop` shows them whole again. */
export const crop = (id: string, pages: { page: number; x: number; y: number; w: number; h: number }[]) =>
  json("POST", `/api/documents/${id}/crop`, { pages });
/** Takes these pages out; the original goes to the bin. */
export const removePages = (id: string, pages: number[]) => json("POST", `/api/documents/${id}/remove-pages`, { pages });
export const uncrop = (id: string) => json("DELETE", `/api/documents/${id}/crop`);

export const pagePicture = async (id: string, n: number, large = false) =>
  URL.createObjectURL(new Blob([(await call("GET", `/api/documents/${id}/pages/${n}${large ? "?large=true" : ""}`)) as Uint8Array<ArrayBuffer>], { type: "image/jpeg" }));

export interface Updates {
  version: string;
  commit: string | null;
  /** A numbered release; otherwise a state of `main`. */
  release: boolean;
  /** The last look at GitHub; `null`: never (switched off on the server). */
  found: { checked_at: number; error: string | null; version: string | null; behind: number; commits: string[] } | null;
  /** The helper on the server is there: updates can be started here. */
  helper: boolean;
  /** Sets the helper up, on the server. */
  command: string;
  job: { id: string; state: "waiting" | "running" | "done" | "rolledBack" | "failed"; reason: string; at: number } | null;
  log: string;
}
/** 404 for everybody but the admin. */
export const updates = () => json<Updates>("GET", "/api/updates");
export const checkUpdates = () => json<Updates>("POST", "/api/updates/check");
export const runUpdate = (password: string) => json<{ ok: boolean; error?: string }>("POST", "/api/updates/run", { password });

export interface Immich {
  url: string | null;
  connected: boolean;
  album: string;
}
export const immich = () => json<Immich>("GET", "/api/immich");
/** Tries address and key first: `ok: false` with the reason when Immich refuses. */
export const saveImmich = (url: string, key: string) =>
  json<{ ok: boolean; error?: string }>("PUT", "/api/immich", { url, key });
export const removeImmich = () => json("DELETE", "/api/immich");
export const retryImmich = () => json("POST", "/api/immich/retry");
/** Sends a photo scan that waits for the person (`photos.ask`). */
export const sendToImmich = (id: string) => json("POST", `/api/documents/${id}/immich`);

export interface Vehicle {
  id: string;
  name: string;
  /** Plates and FINs that are this car. */
  keys: string[];
}
export const vehicles = () => json<{ vehicles: Vehicle[] }>("GET", "/api/vehicles").then((r) => r.vehicles);
export const saveVehicles = (vehicles: Vehicle[]) => json("PUT", "/api/vehicles", { vehicles });
/** A new upload token for an agent (UwUMail, scanner) and the account's intake key. */
export const pairIntake = () => json<{ token: string; public_key: string }>("POST", "/api/intake/pair");
/** Every agent token stops working. */
export const revokeIntake = () => json("POST", "/api/intake/revoke");

export interface Imports {
  immich: { enabled: boolean; scanning: boolean; checked: number; total: number | null; imported: number; last_error: string | null };
  /** NAS folders, set in the server's environment. */
  folders: { path: string; checked: number; imported: number; last_error: string | null }[];
}
/** A photo from Immich or a NAS folder that looks like a document. */
export interface Suggestion {
  id: string;
  source: "immich" | "folder";
  thumb: boolean;
  reason: string;
  taken_at: string | null;
}
export const imports = () => json<Imports>("GET", "/api/imports");
/** Looks through the whole Immich library once. */
export const scanImmichLibrary = () => json("POST", "/api/imports/immich/library");
export const setImmichImport = (enabled: boolean) => json("PUT", "/api/imports/immich", { enabled });
export const suggestions = () => json<Suggestion[]>("GET", "/api/imports/suggestions");
/** The suggestion's picture as an object URL the caller revokes. */
export const suggestionPicture = async (id: string) =>
  URL.createObjectURL(new Blob([(await call("GET", `/api/imports/suggestions/${id}/picture`)) as Uint8Array<ArrayBuffer>], { type: "image/jpeg" }));
export const acceptSuggestion = (id: string) => json<{ id: string }>("POST", `/api/imports/suggestions/${id}/accept`).then((r) => r.id);
export const rejectSuggestion = (id: string) => json("POST", `/api/imports/suggestions/${id}/reject`);
export const intakeStatus = () => json<{ connections: number }>("GET", "/api/intake/status");
/** The pinned server key, as UwUMail pins it too. */
export const pinnedKey = () => localStorage.getItem(PIN_KEY);
/** Slices of a CT, MRI or X-ray study that belong together. */
export interface CtSeries {
  name: string;
  modality: string;
  /** They fill a body and can be cut in every direction. */
  volume: boolean;
  count: number;
  /** The axis they were taken along: 0 to the left side, 1 to the back, 2 to the head. */
  along: number;
  window: [number, number] | null;
  invert: boolean;
}
export const ct = (id: string) => json<{ series: CtSeries[] }>("GET", `/api/documents/${id}/ct`).then((r) => r.series);
/** A series as a volume, small enough for the browser. */
export async function ctVolume(id: string, series: number): Promise<Volume> {
  const [head, packed] = parts(await call("GET", `/api/documents/${id}/ct/${series}`));
  const raw = new Blob([packed as Uint8Array<ArrayBuffer>]).stream().pipeThrough(new DecompressionStream("deflate"));
  return { ...(JSON.parse(head) as Pick<Volume, "size" | "spacing">), data: new Int16Array(await new Response(raw).arrayBuffer()) };
}
/** One slice in full. */
export async function ctSlice(id: string, series: number, slice: number): Promise<Picture> {
  const [head, values] = parts(await call("GET", `/api/documents/${id}/ct/${series}/${slice}`));
  const [w, h] = (JSON.parse(head) as { size: [number, number] }).size;
  return { w, h, data: int16(values) };
}
export const download = (id: string) => call("GET", `/api/documents/${id}`);
/** Any document as a PDF the server makes of it (cached there). */
export const officePdf = (id: string) => call("GET", `/api/documents/${id}/pdf`);

/** How good a document's file is, to compare two of them. */
export interface Quality {
  /** Bytes. */
  size: number;
  sha256: string;
  /** Pixels of a photo or scan; none: a PDF made on a computer. */
  width: number | null;
  height: number | null;
  dpi: number | null;
  /** A PDF whose text can be searched and copied. */
  text: boolean;
}
export const quality = (id: string) => json<Quality>("GET", `/api/documents/${id}/quality`);

export interface Mail {
  subject: string | null;
  from: string | null;
  to: string[];
  cc: string[];
  /** RFC 3339. */
  date: string | null;
  /** Inline cid: pictures already data: URLs; not cleaned, so only ever shown in a sandboxed frame. */
  html: string | null;
  text: string | null;
  attachments: { index: number; name: string | null; content_type: string; size: number }[];
}
/** A mail document read apart. */
export const mail = (id: string) => json<Mail>("GET", `/api/documents/${id}/mail`);
export const mailAttachment = (id: string, index: number) => call("GET", `/api/documents/${id}/mail/${index}`);

const jsonBody = (body: unknown) => new TextEncoder().encode(JSON.stringify(body));

/** By hand, for good: the automatic guess no longer changes it. */
export async function setImportant(id: string, important: boolean) {
  await call("PUT", `/api/documents/${id}/important`, jsonBody({ important }), { "content-type": "application/json" });
}

/** PDFs and JPEGs of these documents (at most 200) as one PDF, in this order; `skipped` counts what was left out. */
export async function exportPdf(ids: string[]) {
  const { out, got } = await exchange("POST", "/api/export", jsonBody({ ids }), { "content-type": "application/json" }, "x-skipped");
  return { pdf: new Blob([out as Uint8Array<ArrayBuffer>], { type: "application/pdf" }), skipped: Number(got ?? 0) };
}

export async function upload(file: File) {
  const body = new Uint8Array(await file.arrayBuffer());
  await call("POST", "/api/documents", body, {
    "x-filename": encodeURIComponent(file.name),
    "content-type": file.type || "application/octet-stream",
  });
}
