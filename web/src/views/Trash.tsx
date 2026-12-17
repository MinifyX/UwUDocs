import { Button, ICONS, IconButton, Spinner } from "@uwusuite/design";
import { useCallback, useEffect, useState } from "react";
import * as api from "../api";
import { useWorkspace } from "../context";
import { label, subtitle } from "../model";

/** What was deleted, split or merged: back, or gone for good. */
export function Trash() {
  const w = useWorkspace();
  const { fail } = w;
  const [bin, setBin] = useState<{ documents: api.Doc[]; keep_days: number } | null>(null);
  const [sure, setSure] = useState<string | null>(null);
  const load = useCallback(() => {
    api.trash().then(setBin).catch(fail);
  }, [fail]);
  useEffect(load, [load]);
  async function act(call: Promise<unknown>) {
    try {
      await call;
      setSure(null);
      load();
      w.changed();
    } catch (e) {
      fail(e);
    }
  }
  return (
    <div className="flex max-w-[860px] flex-col gap-4 px-4 pt-5 pb-28 md:px-8 md:pt-6 md:pb-10">
      <div>
        <h1 className="text-title font-bold">Papierkorb</h1>
        <p className="text-muted">
          Gelöschte Dokumente, aufgeteilte PDFs und zusammengeführte Teile
          {bin ? `. Nach ${bin.keep_days} Tagen werden sie endgültig gelöscht.` : "."}
        </p>
      </div>
      {!bin ? (
        <Spinner />
      ) : bin.documents.length === 0 ? (
        <p className="text-muted">Der Papierkorb ist leer.</p>
      ) : (
        <ul className="flex flex-col gap-0.5 rounded-card border border-hairline bg-surface p-2">
          {bin.documents.map((d) => (
            <li key={d.id} className="flex flex-wrap items-center gap-2 rounded-xl px-3 py-2 hover:bg-pink-tint/30">
              <span className="flex min-w-48 flex-1 flex-col">
                <span className="truncate font-semibold">{label(d)}</span>
                <span className="truncate text-meta text-muted">{subtitle(d)}</span>
              </span>
              <Button size="sm" icon={ICONS.restore} onClick={() => void act(api.restore(d.id))}>
                Zurückholen
              </Button>
              {sure === d.id ? (
                <Button size="sm" variant="danger" onClick={() => void act(api.purge(d.id))}>
                  Wirklich endgültig löschen
                </Button>
              ) : (
                <IconButton icon={ICONS.delete} label={`„${label(d)}“ endgültig löschen`} onClick={() => setSure(d.id)} />
              )}
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
