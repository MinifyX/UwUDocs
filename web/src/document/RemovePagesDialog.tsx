import { Button, Dialog } from "@uwusuite/design";
import { X } from "lucide-react";
import { useState } from "react";
import * as api from "../api";
import { label } from "../model";
import { range, usePagePictures } from "./pages";

/** Choose pages to take out of a PDF; at least one stays. */
export function RemovePagesDialog({ doc, onClose, onDone, onError }: { doc: api.Doc; onClose: () => void; onDone: (count: number) => void; onError: (e: unknown) => void }) {
  const [gone, setGone] = useState<number[]>([]);
  const [busy, setBusy] = useState(false);
  const pages = range(doc.pages);
  const pics = usePagePictures(doc.id, pages);
  const all = gone.length === doc.pages;
  const word = gone.length === 1 ? "1 Seite" : `${gone.length} Seiten`;
  async function go() {
    setBusy(true);
    try {
      await api.removePages(doc.id, gone);
      onDone(gone.length);
    } catch (e) {
      onError(e);
      setBusy(false);
    }
  }
  return (
    <Dialog
      open
      onClose={onClose}
      title={`Seiten entfernen: ${label(doc)}`}
      width="lg"
      padded
      footer={
        <div className="flex w-full justify-end gap-2">
          <Button onClick={onClose}>Abbrechen</Button>
          <Button variant="danger" busy={busy} disabled={!gone.length || all} onClick={() => void go()}>
            {gone.length ? `${word} entfernen` : "Erst Seiten wählen"}
          </Button>
        </div>
      }
    >
      <p className="text-muted">Klick auf die Seiten, die weg sollen.</p>
      <ol aria-label="Seiten" className="mt-4 grid grid-cols-[repeat(auto-fill,minmax(7.5rem,1fr))] gap-3">
        {pages.map((n) => {
          const off = gone.includes(n);
          return (
            <li key={n}>
              <button
                type="button"
                aria-pressed={off}
                aria-label={off ? `Seite ${n} doch behalten` : `Seite ${n} entfernen`}
                onClick={() => setGone((g) => (off ? g.filter((x) => x !== n) : [...g, n].sort((a, b) => a - b)))}
                className={`flex w-full flex-col items-center gap-1.5 rounded-xl border-2 p-2 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent-solid ${off ? "border-danger bg-danger-tint" : "border-transparent hover:bg-elevated"}`}
              >
                <span className="relative">
                  {pics[n] ? (
                    <img src={pics[n]} alt="" className={`h-40 w-28 rounded-[4px] border border-line bg-surface object-contain ${off ? "opacity-40" : ""}`} />
                  ) : (
                    <span className="grid h-40 w-28 place-items-center rounded-[4px] border border-line bg-elevated text-meta text-muted">{n}</span>
                  )}
                  {off && (
                    <span aria-hidden="true" className="absolute top-1/2 left-1/2 grid size-9 -translate-1/2 place-items-center rounded-full bg-danger text-on-accent">
                      <X size={20} strokeWidth={2.4} />
                    </span>
                  )}
                </span>
                <span className={`text-caption ${off ? "font-bold text-danger-ink" : "text-muted"}`}>
                  Seite {n}
                  {off && " kommt weg"}
                </span>
              </button>
            </li>
          );
        })}
      </ol>
      <p role="status" className="mt-3 text-meta text-muted">
        {all
          ? "Eine Seite muss bleiben. Soll alles weg, lösche das Dokument."
          : gone.length
            ? `${word} von ${doc.pages} ${gone.length === 1 ? "kommt" : "kommen"} weg. Das Original bleibt 30 Tage im Papierkorb.`
            : "Noch keine Seite gewählt."}
      </p>
    </Dialog>
  );
}
