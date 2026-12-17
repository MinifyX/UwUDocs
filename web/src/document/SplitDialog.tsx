import { Button, Dialog } from "@uwusuite/design";
import { Scissors } from "lucide-react";
import { useState } from "react";
import * as api from "../api";
import { partRanges } from "../inbox/items";
import { label } from "../model";
import { range, usePagePictures } from "./pages";

/** Choose where a PDF is cut: a click between two pages sets or takes away a cut. */
export function SplitDialog({
  doc,
  initial,
  onClose,
  onDone,
  onError,
}: {
  doc: api.Doc;
  initial: number[];
  onClose: () => void;
  onDone: (parts: number) => void;
  onError: (e: unknown) => void;
}) {
  const [cuts, setCuts] = useState(initial);
  const [busy, setBusy] = useState(false);
  const pages = range(doc.pages);
  const pics = usePagePictures(doc.id, pages);
  const toggle = (n: number) =>
    setCuts((c) => (c.includes(n) ? c.filter((x) => x !== n) : [...c, n].sort((a, b) => a - b)));
  const parts = cuts.length + 1;
  async function go() {
    setBusy(true);
    try {
      await api.split(doc.id, cuts);
      onDone(parts);
    } catch (e) {
      onError(e);
      setBusy(false);
    }
  }
  return (
    <Dialog
      open
      onClose={onClose}
      title={`Aufteilen: ${label(doc)}`}
      width="lg"
      padded
      footer={
        <div className="flex w-full justify-end gap-2">
          <Button onClick={onClose}>Abbrechen</Button>
          <Button variant="primary" busy={busy} disabled={cuts.length === 0} onClick={() => void go()}>
            {cuts.length ? `In ${parts} Dokumente aufteilen` : "Erst einen Schnitt setzen"}
          </Button>
        </div>
      }
    >
      <p className="text-muted">
        Klick zwischen zwei Seiten setzt oder entfernt einen Schnitt.
        {initial.length > 0 && ` UwUDocs hat ${initial.length === 1 ? "einen Schnitt" : `${initial.length} Schnitte`} vorgeschlagen.`}
      </p>
      <ol aria-label="Seiten" className="uwu-scroller mt-4 flex items-center pb-2">
        {pages.map((n) => {
          const cut = cuts.includes(n + 1);
          return (
            <li key={n} className="flex shrink-0 items-center">
              <figure className="flex flex-col items-center gap-1.5">
                {pics[n] ? (
                  <img src={pics[n]} alt="" className="h-28 w-21 rounded-[4px] border border-line bg-surface object-contain" />
                ) : (
                  <span className="grid h-28 w-21 place-items-center rounded-[4px] border border-line bg-elevated text-meta text-muted">
                    {n}
                  </span>
                )}
                <figcaption className="text-caption text-muted">Seite {n}</figcaption>
              </figure>
              {n < doc.pages && (
                <button
                  type="button"
                  aria-pressed={cut}
                  aria-label={cut ? `Schnitt nach Seite ${n} entfernen` : `Nach Seite ${n} schneiden`}
                  onClick={() => toggle(n + 1)}
                  className="group relative grid h-30 w-9 place-items-center rounded-full hover:bg-accent-tint focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent-solid"
                >
                  <span
                    aria-hidden="true"
                    className={cut ? "h-27 border-l-2 border-dashed border-accent-solid" : "h-15 w-px bg-line group-hover:bg-accent"}
                  />
                  {cut && (
                    <span aria-hidden="true" className="absolute top-1/2 left-1/2 grid size-7 -translate-1/2 place-items-center rounded-full bg-accent-solid text-on-accent">
                      <Scissors size={14} strokeWidth={2.2} />
                    </span>
                  )}
                </button>
              )}
            </li>
          );
        })}
      </ol>
      <ol aria-label="Teile" className="mt-4 flex flex-col gap-2">
        {partRanges(doc.pages, cuts).map((r, i) => (
          <li key={r} className="flex items-center gap-3 rounded-xl bg-elevated px-3.5 py-2.5">
            <b className="min-w-16 text-pink-ink">Teil {i + 1}</b>
            <span>Seite {r}</span>
          </li>
        ))}
      </ol>
      <p role="status" className="mt-3 text-meta text-muted">
        {cuts.length
          ? `Wird zu ${parts} Dokumenten. Leere Seiten fallen weg, das Original bleibt 30 Tage im Papierkorb.`
          : "Noch kein Schnitt gesetzt."}
      </p>
    </Dialog>
  );
}
