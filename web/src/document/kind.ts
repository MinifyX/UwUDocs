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
export function viewKind(d: { content_type: string; filename: string }): ViewKind {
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
