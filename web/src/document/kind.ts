import { INLINE_TYPES } from "../ui";

export type ViewKind = "pdf" | "image" | "mail" | "office" | "text" | "other";

/** Office files the server turns into a PDF for viewing (GET …/pdf). */
const OFFICE_EXT = ["doc", "docx", "odt", "rtf", "xls", "xlsx", "ods", "csv", "ppt", "pptx", "odp"];
const OFFICE_TYPES = [
  "application/msword",
  "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
  "application/vnd.oasis.opendocument.text",
  "application/rtf",
  "text/rtf",
  "application/vnd.ms-excel",
  "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
  "application/vnd.oasis.opendocument.spreadsheet",
  "text/csv",
  "application/vnd.ms-powerpoint",
  "application/vnd.openxmlformats-officedocument.presentationml.presentation",
  "application/vnd.oasis.opendocument.presentation",
];

const ext = (name: string) => name.toLowerCase().match(/\.([a-z0-9]+)$/)?.[1] ?? "";

/** How the viewer shows a document, from its type and, failing that, its file name. */
export function viewKind(d: { content_type: string; filename: string; dicom?: boolean }): ViewKind {
  if (d.dicom) return "office";
  const type = d.content_type.toLowerCase().split(";")[0]!.trim();
  const e = ext(d.filename);
  if (type === "application/pdf" || e === "pdf") return "pdf";
  if (type === "message/rfc822" || e === "eml") return "mail";
  if (OFFICE_TYPES.includes(type) || OFFICE_EXT.includes(e)) return "office";
  if (type.startsWith("image/")) return "image";
  if (type === "text/plain" || e === "txt") return "text";
  return "other";
}

/** Pictures the browser shows itself; others (HEIC, TIFF) only download. */
export const showsImage = (type: string) => INLINE_TYPES.includes(type) && type.startsWith("image/");

const pagesWord = (ns: readonly number[]) => (ns.length === 1 ? `Seite ${ns[0]}` : `Seiten ${ns.join(", ")}`);

/** What the server did to which pages on its own, in words: "Seite 3: Scanner-Streifen entfernt, das Original liegt im Papierkorb." */
export function enhancedText(d: { enhanced?: number[]; lightened?: number[]; streaks?: number[] }): string {
  const pages = d.enhanced ?? [];
  const streaks = d.streaks ?? [];
  // From an older server: every page listed was made lighter.
  const lightened = d.lightened ?? pages;
  const groups = new Map<string, number[]>();
  for (const n of pages) {
    const what = [streaks.includes(n) && "Scanner-Streifen entfernt", lightened.includes(n) && "aufgebessert"].filter(Boolean).join(" und ");
    groups.set(what, [...(groups.get(what) ?? []), n]);
  }
  const done = [...groups].map(([what, ns]) => (what === "aufgebessert" ? `${pagesWord(ns)} aufgebessert` : `${pagesWord(ns)}: ${what}`));
  return `${done.join("; ")}, das Original liegt im Papierkorb.`;
}
