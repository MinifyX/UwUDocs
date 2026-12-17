import { createToasts } from "@uwusuite/design";

export const toasts = createToasts();
export const message = (e: unknown) => (e instanceof Error ? e.message : String(e));

// Opened in a tab only as types the browser shows without running anything; the rest is saved.
// A blob URL has this page's origin, so an HTML or SVG document must never be opened inline.
export const INLINE_TYPES = ["application/pdf", "image/png", "image/jpeg", "image/gif", "image/webp", "text/plain"];

/** Hands a blob to the browser as a download. */
export function saveBlob(blob: Blob, name: string) {
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = name;
  a.click();
  setTimeout(() => URL.revokeObjectURL(url), 10_000);
}
