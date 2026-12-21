import { INLINE_TYPES } from "../ui";

export type ViewKind = "pdf" | "image" | "mail" | "office" | "text";

const ext = (name: string) => name.toLowerCase().match(/\.([a-z0-9]+)$/)?.[1] ?? "";

/** How the viewer shows a document, from its type and, failing that, its file name. "office": as the PDF
 * the server makes of it (GET …/pdf), which it can of every file. */
export function viewKind(d: { content_type: string; filename: string; dicom?: boolean }): ViewKind {
  if (d.dicom) return "office";
  const type = d.content_type.toLowerCase().split(";")[0]!.trim();
  const e = ext(d.filename);
  if (type === "application/pdf" || e === "pdf") return "pdf";
  if (type === "message/rfc822" || e === "eml") return "mail";
  if (showsImage(type)) return "image";
  if (type === "text/plain" || e === "txt") return "text";
  return "office";
}

/** Pictures the browser shows itself. */
export const showsImage = (type: string) => INLINE_TYPES.includes(type) && type.startsWith("image/");

/** Text in UTF-8 or, from older Windows programs, Windows-1252. */
export function decodeText(bytes: Uint8Array) {
  const [a, b] = bytes;
  if ((a === 0xff && b === 0xfe) || (a === 0xfe && b === 0xff)) return new TextDecoder(a === 0xff ? "utf-16le" : "utf-16be").decode(bytes);
  try {
    return new TextDecoder("utf-8", { fatal: true }).decode(bytes);
  } catch {
    return new TextDecoder("windows-1252").decode(bytes);
  }
}

const pagesWord = (ns: readonly number[]) => (ns.length === 1 ? `Seite ${ns[0]}` : `Seiten ${ns.join(", ")}`);

/** What the server did to which pages on its own, in words: "Seite 3: Scanner-Streifen entfernt, das Original liegt im Papierkorb." */
export function enhancedText(d: { enhanced?: number[]; lightened?: number[]; streaks?: number[]; straightened?: number[]; removed?: number[] }): string {
  const pages = d.enhanced ?? [];
  const streaks = d.streaks ?? [];
  const straight = d.straightened ?? [];
  const removed = d.removed ?? [];
  // From an older server: every page listed was made lighter.
  const lightened = d.lightened ?? pages;
  const groups = new Map<string, number[]>();
  for (const n of pages) {
    const what = [straight.includes(n) && "gerade gerückt", streaks.includes(n) && "Scanner-Streifen entfernt", lightened.includes(n) && "aufgebessert"].filter(Boolean).join(", ").replace(/, ([^,]*)$/, " und $1");
    groups.set(what, [...(groups.get(what) ?? []), n]);
  }
  const done = [...groups].map(([what, ns]) => (what === "aufgebessert" || what === "gerade gerückt" ? `${pagesWord(ns)} ${what}` : `${pagesWord(ns)}: ${what}`));
  if (removed.length) done.push(`${pagesWord(removed)} vom Original weggelassen`);
  return `${done.join("; ")}, das Original liegt im Papierkorb.`;
}
