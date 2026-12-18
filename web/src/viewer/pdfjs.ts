import { GlobalWorkerOptions, getDocument } from "pdfjs-dist";
import workerUrl from "pdfjs-dist/build/pdf.worker.min.mjs?url";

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

export type { PDFDocumentProxy, PDFPageProxy } from "pdfjs-dist";
