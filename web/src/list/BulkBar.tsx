import { Button, Dialog, ICONS, IconButton, Menu } from "@uwusuite/design";
import { useState, type ReactNode } from "react";
import type * as api from "../api";
import { useWorkspace } from "../context";
import { KINDS } from "../model";

export interface BulkActions {
  area: (area: string, on: boolean) => Promise<void>;
  kind: (kind: api.Kind) => Promise<void>;
  important: (on: boolean) => Promise<void>;
  export: () => Promise<void>;
  remove: () => Promise<void>;
}

const CHIP =
  "rounded-full border border-toast-ink/35 px-3 py-1 text-meta hover:bg-toast-ink/10 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-toast-accent disabled:opacity-50";

/** What to do with the selected documents: one bar, every action visible. */
export function BulkBar({ docs, run, onClear }: { docs: api.Doc[]; run: BulkActions; onClear: () => void }) {
  const w = useWorkspace();
  const [busy, setBusy] = useState(false);
  const [sure, setSure] = useState(false);
  const n = docs.length;
  const go = (f: () => Promise<void>) => async () => {
    setBusy(true);
    try {
      await f();
    } finally {
      setBusy(false);
    }
  };
  const allImportant = docs.every((d) => d.important);
  const chip = (key: string, text: ReactNode, onClick: () => void, pressed?: boolean, extra = "") => (
    <button
      key={key}
      type="button"
      disabled={busy}
      aria-pressed={pressed}
      onClick={onClick}
      className={`${CHIP} ${pressed ? "border-transparent bg-toast-accent font-semibold text-toast" : ""} ${extra}`}
    >
      {pressed && <span aria-hidden="true">✓ </span>}
      {text}
    </button>
  );
  return (
    <div
      role="toolbar"
      aria-label={`${n} ausgewählt`}
      className="flex flex-col gap-2.5 rounded-card bg-toast px-3.5 py-3 text-toast-ink shadow-[0_12px_32px_rgb(28_20_32/0.18)]"
    >
      <div className="flex items-center gap-2">
        <b className="flex-1" aria-live="polite">
          {n} ausgewählt
        </b>
        <IconButton icon={ICONS.close} label="Auswahl aufheben" size="sm" onClick={onClear} className="text-toast-ink" />
      </div>
      <div role="group" aria-label="Bereich" className="flex flex-wrap items-center gap-1.5">
        <span className="text-meta opacity-80">Bereich</span>
        {w.areas.map((a) => {
          const on = docs.every((d) => d.areas.includes(a.id));
          return chip(a.id, a.name, () => void go(() => run.area(a.id, !on))(), on);
        })}
        {chip("new", "+ neu", w.editAreas, undefined, "border-dashed")}
      </div>
      <div className="flex flex-wrap gap-1.5">
        <Menu
          label="Art ändern"
          trigger={({ toggle, open: _open, ...aria }) => (
            <button type="button" className={CHIP} disabled={busy} {...aria} onClick={toggle}>
              Art ändern
            </button>
          )}
          items={(Object.keys(KINDS) as api.Kind[]).map((k) => ({ label: KINDS[k], onSelect: () => void go(() => run.kind(k))() }))}
        />
        {chip("imp", allImportant ? "Nicht mehr wichtig" : "Wichtig", () => void go(() => run.important(!allImportant))())}
        {chip("exp", "Als PDF exportieren", () => void go(run.export)())}
        {chip("del", "Löschen", () => setSure(true), undefined, "text-toast-danger")}
      </div>
      <Dialog
        open={sure}
        onClose={() => setSure(false)}
        title={`${n} ${n === 1 ? "Dokument" : "Dokumente"} löschen?`}
        width="sm"
        tone="warning"
        padded
        footer={
          <div className="flex w-full justify-end gap-2">
            <Button onClick={() => setSure(false)}>Abbrechen</Button>
            <Button
              variant="danger"
              busy={busy}
              onClick={() =>
                void go(async () => {
                  await run.remove();
                  setSure(false);
                })()
              }
            >
              In den Papierkorb
            </Button>
          </div>
        }
      >
        Sie kommen in den Papierkorb. Dort kannst du sie 30 Tage lang zurückholen.
      </Dialog>
    </div>
  );
}
