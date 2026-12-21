import { Button, Dialog, ICONS, Spinner } from "@uwusuite/design";
import { useRef, useState, type KeyboardEvent, type PointerEvent } from "react";
import * as api from "../api";
import { label } from "../model";
import { drag, isWhole, printed, WHOLE, type Handle, type Part } from "./crop";
import { range, usePagePictures } from "./pages";

const HANDLES: { at: Exclude<Handle, "move">; name: string; place: string }[] = [
  { at: "nw", name: "Ecke oben links", place: "left-0 top-0 cursor-nwse-resize" },
  { at: "n", name: "Rand oben", place: "left-1/2 top-0 cursor-ns-resize" },
  { at: "ne", name: "Ecke oben rechts", place: "left-full top-0 cursor-nesw-resize" },
  { at: "e", name: "Rand rechts", place: "left-full top-1/2 cursor-ew-resize" },
  { at: "se", name: "Ecke unten rechts", place: "left-full top-full cursor-nwse-resize" },
  { at: "s", name: "Rand unten", place: "left-1/2 top-full cursor-ns-resize" },
  { at: "sw", name: "Ecke unten links", place: "left-0 top-full cursor-nesw-resize" },
  { at: "w", name: "Rand links", place: "left-0 top-1/2 cursor-ew-resize" },
];

const pct = (v: number) => `${v * 100}%`;

/** The printed part of a loaded page picture; `null` when it is all of it or nothing. */
function find(img: HTMLImageElement): Part | null {
  const scale = Math.min(1, 800 / img.naturalWidth);
  const canvas = document.createElement("canvas");
  canvas.width = Math.round(img.naturalWidth * scale);
  canvas.height = Math.round(img.naturalHeight * scale);
  const ctx = canvas.getContext("2d", { willReadFrequently: true });
  if (!ctx) return null;
  ctx.drawImage(img, 0, 0, canvas.width, canvas.height);
  const part = printed(ctx.getImageData(0, 0, canvas.width, canvas.height).data, canvas.width, canvas.height);
  return part && !isWhole(part) ? part : null;
}

/** Choose the part of each page to keep: drag the frame or its handles, or let it find the printed part. */
export function CropDialog({
  doc,
  onClose,
  onDone,
  onError,
}: {
  doc: api.Doc;
  onClose: () => void;
  onDone: () => void;
  onError: (e: unknown) => void;
}) {
  const [page, setPage] = useState(1);
  /** Only pages with a frame are cropped. */
  const [parts, setParts] = useState<Record<number, Part>>({});
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState("");
  const pics = usePagePictures(doc.id, [page], true);
  const pic = pics[page];
  const img = useRef<HTMLImageElement>(null);
  const from = useRef<{ handle: Handle; x: number; y: number; part: Part } | null>(null);
  const part = parts[page] ?? WHOLE;
  const set = (p: Part) => {
    setNote("");
    setParts((all) => ({ ...all, [page]: p }));
  };
  const cut = Object.entries(parts).filter(([, p]) => !isWhole(p));

  function suggest(byHand: boolean) {
    const found = img.current && find(img.current);
    if (found) set(found);
    if (found) setNote("Vorschlag: der bedruckte Teil der Seite. Ziehen ändert ihn.");
    else if (byHand) setNote("Hier ist kein leerer Rand zu erkennen. Zieh den Rahmen selbst.");
  }

  const down = (handle: Handle, e: PointerEvent<HTMLElement>) => {
    if (e.button !== 0) return;
    e.stopPropagation();
    e.currentTarget.setPointerCapture(e.pointerId);
    from.current = { handle, x: e.clientX, y: e.clientY, part };
  };
  const move = (e: PointerEvent) => {
    const f = from.current;
    const box = img.current?.getBoundingClientRect();
    if (!f || !box) return;
    set(drag(f.part, f.handle, (e.clientX - f.x) / box.width, (e.clientY - f.y) / box.height));
  };
  const up = () => (from.current = null);
  const key = (handle: Handle) => (e: KeyboardEvent) => {
    const step = e.shiftKey ? 0.05 : 0.01;
    const by = { ArrowLeft: [-step, 0], ArrowRight: [step, 0], ArrowUp: [0, -step], ArrowDown: [0, step] }[e.key];
    if (!by) return;
    e.preventDefault();
    e.stopPropagation();
    set(drag(part, handle, by[0]!, by[1]!));
  };
  const pointer = { onPointerMove: move, onPointerUp: up, onPointerCancel: up };

  async function go() {
    setBusy(true);
    try {
      await api.crop(doc.id, cut.map(([n, p]) => ({ page: Number(n), ...p })));
      onDone();
    } catch (e) {
      onError(e);
      setBusy(false);
    }
  }

  return (
    <Dialog
      open
      onClose={onClose}
      title={`Zuschneiden: ${label(doc)}`}
      width="viewer"
      className="max-sm:m-0 max-sm:h-dvh max-sm:max-h-none max-sm:w-screen max-sm:max-w-none max-sm:rounded-none max-sm:pb-[env(safe-area-inset-bottom,0px)]"
      footer={
        <div className="flex w-full flex-wrap items-center justify-end gap-2">
          <Button onClick={onClose}>Abbrechen</Button>
          <Button variant="primary" busy={busy} disabled={cut.length === 0} onClick={() => void go()}>
            {cut.length > 1 ? `${cut.length} Seiten zuschneiden` : cut.length ? (doc.pages > 1 ? `Seite ${cut[0]![0]} zuschneiden` : "Zuschneiden") : "Erst den Rahmen ziehen"}
          </Button>
        </div>
      }
    >
      <div className="flex h-full min-h-0 flex-col gap-3 px-3 pt-1 pb-3 sm:px-6">
        <p className="text-meta text-muted">
          Zieh den Rahmen um das, was bleiben soll. Rückgängig geht jederzeit: Der Rand wird nur ausgeblendet und steckt weiter in der Datei, auch wenn
          du sie weitergibst.
        </p>
        <div className="flex flex-wrap items-center gap-2">
          <Button size="sm" disabled={!pic} onClick={() => suggest(true)}>
            Rand automatisch erkennen
          </Button>
          <Button size="sm" disabled={isWhole(part)} onClick={() => set(WHOLE)}>
            Ganze Seite
          </Button>
          {doc.pages > 1 && !isWhole(part) && (
            <Button size="sm" onClick={() => setParts(Object.fromEntries(range(doc.pages).map((n) => [n, part])))}>
              Für alle {doc.pages} Seiten
            </Button>
          )}
          <p role="status" className="text-meta text-muted">
            {note}
          </p>
        </div>
        <div className="grid min-h-0 flex-1 place-items-center rounded-xl bg-elevated p-4">
          {pic ? (
            <div className="relative select-none">
              <img
                key={pic}
                ref={img}
                src={pic}
                alt={`Seite ${page}`}
                draggable={false}
                onLoad={() => page === 1 && !parts[1] && suggest(false)}
                className="block max-h-[calc(100dvh-24rem)] min-h-40 max-w-full max-sm:max-h-[calc(100dvh-32rem)]"
              />
              <div className="absolute inset-0 overflow-hidden">
                <div
                  aria-hidden="true"
                  className="absolute shadow-[0_0_0_200vmax_rgb(0_0_0/0.6)]"
                  style={{ left: pct(part.x), top: pct(part.y), width: pct(part.w), height: pct(part.h) }}
                />
              </div>
              <div className="absolute" style={{ left: pct(part.x), top: pct(part.y), width: pct(part.w), height: pct(part.h) }}>
                <button
                  type="button"
                  aria-label="Rahmen verschieben, mit den Pfeiltasten oder Ziehen"
                  onPointerDown={(e) => down("move", e)}
                  onKeyDown={key("move")}
                  {...pointer}
                  className="absolute inset-0 cursor-move touch-none outline-2 outline-accent-solid focus-visible:outline-4"
                />
                {HANDLES.map((h) => (
                  <button
                    key={h.at}
                    type="button"
                    aria-label={`${h.name} verschieben, mit den Pfeiltasten oder Ziehen`}
                    onPointerDown={(e) => down(h.at, e)}
                    onKeyDown={key(h.at)}
                    {...pointer}
                    className={`group absolute grid size-8 -translate-x-1/2 -translate-y-1/2 touch-none place-items-center focus-visible:outline-none ${h.place}`}
                  >
                    <span
                      aria-hidden="true"
                      className="size-3.5 rounded-full border-2 border-white bg-accent-solid shadow-sm group-focus-visible:outline-3 group-focus-visible:outline-offset-2 group-focus-visible:outline-accent-solid"
                    />
                  </button>
                ))}
              </div>
            </div>
          ) : pic === "" ? (
            <p className="text-muted">Diese Seite lässt sich nicht anzeigen.</p>
          ) : (
            <Spinner />
          )}
        </div>
        {doc.pages > 1 && (
          <div className="flex items-center justify-between gap-2">
            <Button size="sm" icon={ICONS.back} disabled={page <= 1} onClick={() => setPage(page - 1)}>
              Vorige
            </Button>
            <p className="font-semibold">
              Seite {page} von {doc.pages}
              {!isWhole(part) && " · wird zugeschnitten"}
            </p>
            <Button size="sm" disabled={page >= doc.pages} onClick={() => setPage(page + 1)}>
              Nächste
            </Button>
          </div>
        )}
      </div>
    </Dialog>
  );
}
