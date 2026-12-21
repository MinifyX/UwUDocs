// The legacy build: the modern one needs functions only the newest browsers have, and shows nothing
// at all in the others.
import { GlobalWorkerOptions, TextLayer, getDocument } from "pdfjs-dist/legacy/build/pdf.mjs";
import workerUrl from "pdfjs-dist/legacy/build/pdf.worker.min.mjs?url";

GlobalWorkerOptions.workerSrc = workerUrl;

// Copied next to the app by vite.config.ts (pdfjsAssets).
const base = `${import.meta.env.BASE_URL}pdfjs/`;

/** Opens decrypted PDF bytes (`.promise`; `.destroy()` closes). pdf.js takes the buffer over, so it gets a copy. */
export function openPdf(bytes: Uint8Array) {
  return getDocument({
    data: bytes.slice(),
    cMapUrl: `${base}cmaps/`,
    standardFontDataUrl: `${base}standard_fonts/`,
    wasmUrl: `${base}wasm/`,
    iccUrl: `${base}iccs/`,
    // Forms (XFA) stay drawn as plain pages.
    enableXfa: false,
  });
}

export { TextLayer };
export type { PDFDocumentProxy, PDFPageProxy, RenderTask } from "pdfjs-dist";
