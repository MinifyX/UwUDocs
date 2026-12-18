import { Spinner } from "@uwusuite/design";
import type * as api from "../api";
import { useDocText } from "./pages";

/**
 * A page for a document without page pictures (a mail, an office file, a PDF the server cannot
 * render): the text read from it, on paper. `small` for thumbnails.
 */
export function TextPage({ doc, small = false }: { doc: api.Doc; small?: boolean }) {
  const text = useDocText(doc.id, true);
  if (text === null) return small ? <span className="block size-full bg-elevated" /> : <Spinner />;
  if (!text.trim())
    return (
      <span className={`grid size-full place-items-center p-2 text-center text-muted ${small ? "text-caption" : ""}`}>
        {small ? "Kein Text" : "Keine Vorschau und kein Text gelesen. Lade die Datei herunter, um sie zu öffnen."}
      </span>
    );
  return (
    <span
      className={`block size-full overflow-hidden bg-white text-left whitespace-pre-wrap text-neutral-800 ${small ? "p-1.5 text-[5px] leading-[1.3]" : "overflow-y-auto p-4 text-meta sm:p-6"}`}
    >
      {small ? text.slice(0, 600) : text}
    </span>
  );
}
