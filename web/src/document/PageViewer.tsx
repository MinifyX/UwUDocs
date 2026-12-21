import { Button, Dialog, ICONS, IconButton, Spinner } from "@uwusuite/design";
import { Check, ChevronLeft, ChevronRight, Scissors, Trash2 } from "lucide-react";
import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import type * as api from "../api";
import { label } from "../model";
import { FitPage } from "../viewer";
import { viewKind } from "./kind";
import { range, usePagePictures } from "./pages";

/** Why the cut before page `at` is suggested, in words. */
export const cutWhy = (doc: api.Doc, at: number) => doc.split_why?.find((w) => w.at === at)?.reasons ?? [];

/**
 * Pages at reading size, one at a time: arrow keys, swipe or the buttons turn them. One document
 * (with its cuts marked) or several side by side to compare. Full screen on phones.
 */
export function PageViewer({
  title,
  docs,
  start = 1,
  cuts = [],
  onCuts,
  captions,
  fates,
  versions = false,
  footer,
  onClose,
}: {
  title: string;
  docs: api.Doc[];
  start?: number;
  /** Pages (from 1) where a new part begins. */
  cuts?: number[];
  /** Given: the cuts can be set and removed here (button above the page, gaps in the strip). */
  onCuts?: (cuts: number[]) => void;
  /** Under each page when comparing (default: the document's name), e.g. a button to keep it. */
  captions?: ReactNode[];
  /** What happens to each document: marked on its page. */
  fates?: ("keep" | "bin")[];
  /** Versions of one paper: says so when they do not have the same number of pages. */
  versions?: boolean;
  /** As a function: gets how many pages each document really has. */
  footer?: ReactNode | ((pages: number[]) => ReactNode);
  onClose: () => void;
}) {
  // Office files: the server's count may be 1; pdf.js tells the real one.
  const [counts, setCounts] = useState<Record<string, number>>({});
  const countOf = (d: api.Doc) => counts[d.id] ?? (paged(d) ? d.pages : 1);
  const pages = Math.max(1, ...docs.map(countOf));
  const onPages = useCallback((id: string, n: number) => setCounts((c) => (c[id] === n ? c : { ...c, [id]: n })), []);
  const [page, setPage] = useState(Math.min(Math.max(1, start), pages));
  const go = (n: number) => setPage(Math.min(Math.max(1, n), pages));
  // Arrow keys turn pages wherever focus is in the dialog, except in fields.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.defaultPrevented || (e.target as HTMLElement).closest("input, textarea, select, [role=menu]")) return;
      const by = e.key === "ArrowRight" ? 1 : e.key === "ArrowLeft" ? -1 : 0;
      if (!by) return;
      e.preventDefault();
      setPage((p) => Math.min(Math.max(1, p + by), pages));
    };
    addEventListener("keydown", onKey);
    return () => removeEventListener("keydown", onKey);
  }, [pages]);
  const swipe = useRef<{ x: number; y: number } | null>(null);

  const parts = [1, ...cuts];
  const part = parts.filter((p) => p <= page).length;
  const partEnd = (parts[part] ?? pages + 1) - 1;
  const cutHere = cuts.includes(page);
  const toggle = onCuts && ((n: number) => onCuts(cuts.includes(n) ? cuts.filter((c) => c !== n) : [...cuts, n].sort((a, b) => a - b)));
  const why = docs.length === 1 ? cutWhy(docs[0]!, page) : [];
  const where = cuts.length
    ? `Teil ${part} von ${parts.length}${partEnd > parts[part - 1]! ? ` (Seite ${parts[part - 1]}–${partEnd})` : ""} · Seite ${page} von ${pages}`
    : `Seite ${page} von ${pages}`;

  const several = docs.length > 1;
  const own = docs.map(countOf);
  const uneven = versions && several && Math.min(...own) < pages;

  return (
    <Dialog
      open
      onClose={onClose}
      title={title}
      width="viewer"
      className="max-sm:m-0 max-sm:h-dvh max-sm:max-h-none max-sm:w-screen max-sm:max-w-none max-sm:rounded-none max-sm:pb-[env(safe-area-inset-bottom,0px)]"
      footer={footer && <div className="flex w-full flex-wrap justify-end gap-2">{typeof footer === "function" ? footer(own) : footer}</div>}
    >
      <div className="flex h-full min-h-0 flex-col gap-3 px-3 pt-1 pb-3 sm:px-6">
        <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
          <p className="font-semibold">{where}</p>
          {several && pages > 1 && (
            <Button size="sm" onClick={() => go(page < pages ? page + 1 : 1)}>
              {page < pages ? (pages === 2 ? "Rückseite ansehen (Seite 2)" : `Seite ${page + 1} ansehen`) : "Zurück zu Seite 1"}
            </Button>
          )}
          {uneven && (
            <p className="rounded-full bg-warning-tint px-3 py-0.5 text-meta text-warning-ink">Nicht gleich viele Seiten: {own.join(" und ")}</p>
          )}
          {cutHere && (
            <p className="flex items-center gap-1.5 rounded-full bg-accent-tint px-3 py-0.5 text-meta text-accent-ink">
              <Scissors size={14} aria-hidden="true" />
              Hier beginnt Teil {part}
              {why.length > 0 && `: ${why.join(", ")}`}
            </p>
          )}
          {toggle && page > 1 && (
            <Button size="sm" icon={Scissors} aria-pressed={cutHere} className="ml-auto" onClick={() => toggle(page)}>
              {cutHere ? "Schnitt hier entfernen" : "Hier neues Dokument beginnen"}
            </Button>
          )}
        </div>
        <p role="status" className="sr-only">
          {where}
        </p>
        <div className="flex min-h-0 flex-1 items-center gap-2">
          <IconButton icon={ChevronLeft} label="Vorige Seite" aria-disabled={page <= 1} onClick={() => go(page - 1)} className="aria-disabled:opacity-40 max-sm:hidden" />
          <div
            className={`grid h-full min-h-0 flex-1 touch-pan-y touch-pinch-zoom gap-3 ${docs.length > 1 ? "grid-cols-2" : "grid-cols-1"}`}
            // Touch only: a mouse drag marks text.
            onPointerDown={(e) => (swipe.current = e.pointerType === "touch" ? { x: e.clientX, y: e.clientY } : null)}
            onPointerUp={(e) => {
              const s = swipe.current;
              swipe.current = null;
              if (!s) return;
              const dx = e.clientX - s.x;
              if (Math.abs(dx) > 50 && Math.abs(dx) > Math.abs(e.clientY - s.y)) go(page + (dx < 0 ? 1 : -1));
            }}
          >
            {docs.map((d, i) => (
              <Page key={d.id} doc={d} page={page} pages={countOf(d)} onPages={onPages} caption={captions?.[i] ?? (several ? label(d) : undefined)} fate={fates?.[i]} onPage={several && pages > 1 ? go : undefined} />
            ))}
          </div>
          <IconButton icon={ChevronRight} label="Nächste Seite" aria-disabled={page >= pages} onClick={() => go(page + 1)} className="aria-disabled:opacity-40 max-sm:hidden" />
        </div>
        {/* Phones: the buttons under the page, in thumb reach; swiping works too. */}
        <div className="flex items-center justify-between gap-2 sm:hidden">
          {/* aria-disabled, not disabled: focus stays on the button at the first and last page. */}
          <Button icon={ICONS.back} aria-disabled={page <= 1} className="aria-disabled:opacity-40" onClick={() => go(page - 1)}>
            Zurück
          </Button>
          <Button aria-disabled={page >= pages} className="aria-disabled:opacity-40" onClick={() => go(page + 1)}>
            Weiter
          </Button>
        </div>
        {toggle && pages > 1 && <p className="-mb-1.5 text-meta text-muted">Klick zwischen zwei Seiten setzt oder entfernt einen Schnitt.</p>}
        {docs.length === 1 && pages > 1 && !docs[0]!.dicom && <Strip doc={docs[0]!} pages={pages} page={page} cuts={cuts} onPage={go} onToggle={toggle} />}
      </div>
    </Dialog>
  );
}

/** Drawn by the viewer, page by page: everything but photos. */
const paged = (d: api.Doc) => viewKind(d) !== "image";

function Page({
  doc,
  page,
  pages,
  onPages,
  caption,
  fate,
  onPage,
}: {
  doc: api.Doc;
  page: number;
  pages: number;
  onPages: (id: string, n: number) => void;
  caption?: ReactNode;
  fate?: "keep" | "bin";
  /** Given when comparing: this document's pages stand small under it. */
  onPage?: (n: number) => void;
}) {
  // Photos: the picture itself, unless the file is none after all.
  const pics = usePagePictures(doc.id, paged(doc) ? [] : [1], true, doc.content_type);
  const counted = useCallback((n: number) => onPages(doc.id, n), [onPages, doc.id]);
  const what = `Seite ${page} von „${label(doc)}“`;
  return (
    <figure className="flex min-h-0 min-w-0 flex-col items-center gap-1.5">
      {fate && (
        <p className={`flex items-center gap-1.5 rounded-full px-3 py-0.5 font-bold ${fate === "bin" ? "bg-danger-tint text-danger-ink" : "bg-success-tint text-success-ink"}`}>
          {fate === "bin" ? <Trash2 size={16} aria-hidden="true" /> : <Check size={16} aria-hidden="true" />}
          {fate === "bin" ? "Kommt weg" : "Bleibt"}
        </p>
      )}
      <div
        className={`relative grid min-h-0 w-full flex-1 place-items-center rounded-xl bg-elevated ${fate === "bin" ? "opacity-60 outline-3 outline-danger" : fate === "keep" ? "outline-3 outline-success" : ""}`}
      >
        {page > pages ? (
          <p className="p-3 text-center text-muted">
            Hier gibt es keine Seite {page}.
            <br />
            Dieses Dokument hat nur {pages === 1 ? "eine Seite" : `${pages} Seiten`}.
          </p>
        ) : paged(doc) || pics[1] === "" ? (
          <FitPage doc={doc} page={page} onPages={counted} label={what} />
        ) : pics[1] ? (
          <img
            src={pics[1]}
            alt={what}
            draggable={false}
            className="absolute inset-0 size-full object-contain p-2 drop-shadow-sm"
            style={doc.turned ? { rotate: `${doc.turned}deg` } : undefined}
          />
        ) : (
          <Spinner />
        )}
      </div>
      {onPage && (
        <div className="flex min-h-15 max-w-full items-center gap-2">
          <span className="shrink-0 text-meta font-semibold">{pages === 1 ? "Nur 1 Seite" : `${pages} Seiten:`}</span>
          {pages > 1 && !doc.dicom && <Strip doc={doc} pages={pages} page={page} cuts={[]} onPage={onPage} />}
        </div>
      )}
      {caption && <figcaption className="flex max-w-full flex-wrap items-center justify-center gap-2 text-meta text-muted">{caption}</figcaption>}
    </figure>
  );
}

/** All pages small, with the cuts between them; a click jumps there. With `onToggle` a click on a gap cuts there. */
function Strip({
  doc,
  pages,
  page,
  cuts,
  onPage,
  onToggle,
}: {
  doc: api.Doc;
  pages: number;
  page: number;
  cuts: number[];
  onPage: (n: number) => void;
  onToggle?: (n: number) => void;
}) {
  const pics = usePagePictures(doc.id, range(pages), false, doc.content_type);
  return (
    <ol aria-label="Alle Seiten" className="uwu-scroller flex shrink-0 items-center gap-1.5 overflow-x-auto pb-1">
      {range(pages).map((n) => (
        <li key={n} className="flex shrink-0 items-center gap-1.5">
          {onToggle && n > 1 ? (
            <button
              type="button"
              aria-pressed={cuts.includes(n)}
              aria-label={`Schnitt vor Seite ${n}`}
              title={cuts.includes(n) ? "Schnitt entfernen" : "Hier schneiden"}
              onClick={() => onToggle(n)}
              className="group flex h-14 w-3 justify-center rounded-sm focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent-solid"
            >
              <span
                aria-hidden="true"
                className={`h-full border-l-2 border-dashed ${cuts.includes(n) ? "border-accent-solid" : "border-transparent group-hover:border-line"}`}
              />
            </button>
          ) : cuts.includes(n) && (
            <span title="Schnitt" className="flex h-14 items-center text-accent">
              <span className="sr-only">Schnitt, neuer Teil:</span>
              <span aria-hidden="true" className="h-full border-l-2 border-dashed border-accent-solid" />
            </span>
          )}
          <button
            type="button"
            aria-current={n === page ? "page" : undefined}
            aria-label={`Seite ${n}`}
            onClick={() => onPage(n)}
            className={`grid h-14 w-11 place-items-center overflow-hidden rounded-[4px] border bg-surface focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent-solid ${n === page ? "border-2 border-accent-solid" : "border-hairline"}`}
          >
            {pics[n] ? <img src={pics[n]} alt="" className="size-full object-cover" /> : <span className="text-caption text-muted">{n}</span>}
          </button>
        </li>
      ))}
    </ol>
  );
}
