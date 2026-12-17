import { Button, EmptyState } from "@uwusuite/design";
import { useEffect, useRef, useState } from "react";
import type * as api from "../api";
import { useWorkspace } from "../context";
import { usePagePictures } from "../document/pages";
import { label, subtitle, type InboxItem } from "../model";
import { FactChips, ITEM_BADGE, ItemActions, partRanges, useItemText } from "./items";

/** Everything that wants a look, at one place, each with its action and a way to tick it off. */
export function Inbox({ items, docs }: { items: InboxItem[]; docs: api.Doc[] }) {
  const w = useWorkspace();
  const fresh = items.filter((i) => i.kind === "new");
  const newCount = new Set(items.filter((i) => i.kind === "new" || i.kind === "check").map((i) => i.doc.id)).size;
  // A ticked-off card takes its focused button with it: on to the card now in its place, or the heading.
  const heading = useRef<HTMLHeadingElement>(null);
  const list = useRef<HTMLUListElement>(null);
  const focusedAt = useRef<number | null>(null);
  useEffect(() => {
    const at = focusedAt.current;
    if (at === null || (document.activeElement && document.activeElement !== document.body)) return;
    focusedAt.current = null;
    const card = list.current?.children[Math.min(at, items.length - 1)];
    (card?.querySelector<HTMLElement>("h2 button, button") ?? heading.current)?.focus();
  }, [items]);
  return (
    <div className="flex flex-wrap items-start gap-6 px-4 pt-5 pb-28 md:px-8 md:pt-6 md:pb-10">
      <div className="flex min-w-0 max-w-[860px] flex-[999_1_560px] flex-col gap-4">
        <div className="flex flex-wrap items-end gap-3">
          <div className="min-w-60 flex-1">
            <h1 ref={heading} tabIndex={-1} className="text-title font-bold focus:outline-none">
              Eingang
            </h1>
            <p className="text-muted">
              {items.length === 0
                ? "Nichts offen."
                : newCount
                  ? `${newCount} ${newCount === 1 ? "neues Dokument" : "neue Dokumente"}. UwUDocs hat vorsortiert, du schaust nur noch drüber.`
                  : `${items.length} ${items.length === 1 ? "Sache" : "Sachen"} zum Abhaken.`}
            </p>
          </div>
          {fresh.length > 0 && (
            <Button variant="primary" onClick={() => w.ack(fresh.map((i) => i.key))}>
              {fresh.length === 1 ? "1 passendes ablegen" : `${fresh.length} passende ablegen`}
            </Button>
          )}
        </div>
        {items.length === 0 ? (
          <EmptyState title="Alles abgehakt" body="Neue Dokumente und Fragen landen hier." />
        ) : (
          <ul
            ref={list}
            className="flex flex-col gap-3"
            aria-label="Offen"
            onFocus={(e) => {
              const li = (e.target as HTMLElement).closest("ul > li");
              focusedAt.current = li ? [...e.currentTarget.children].indexOf(li) : null;
            }}
          >
            {items.map((i) => (
              <li key={i.key}>{i.kind === "split" ? <SplitCard item={i} /> : <ItemCard item={i} />}</li>
            ))}
          </ul>
        )}
      </div>
      <Automatic docs={docs} />
    </div>
  );
}

const CARD = "flex flex-col gap-3 rounded-card border border-hairline bg-surface p-4 md:px-5";

function Badge({ item }: { item: InboxItem }) {
  const quiet = item.kind === "new";
  return (
    <span
      className={`shrink-0 rounded-full px-2.5 py-0.5 text-caption font-bold ${quiet ? "bg-pink-tint text-pink-ink" : "bg-warning-tint text-warning-ink"}`}
    >
      {ITEM_BADGE[item.kind]}
    </span>
  );
}

function ItemCard({ item }: { item: InboxItem }) {
  const w = useWorkspace();
  const text = useItemText(item);
  return (
    <article className={CARD} aria-labelledby={`in-${item.key}`}>
      <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
        <Badge item={item} />
        <h2 id={`in-${item.key}`} className="min-w-0 flex-1 text-section font-bold">
          <button
            type="button"
            className="max-w-full truncate text-left hover:text-pink-ink focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent-solid"
            onClick={() => w.open(item.doc)}
          >
            {label(item.doc)}
          </button>
        </h2>
        <span className="text-meta text-muted max-sm:basis-full">{subtitle(item.doc)}</span>
      </div>
      <p className="text-muted">{text}</p>
      {(item.kind === "new" || item.kind === "check") && <FactChips doc={item.doc} />}
      <ItemActions item={item} />
    </article>
  );
}

/** "Ein Scan, zwei Dokumente": the first page of each part, side by side. */
function SplitCard({ item }: { item: InboxItem }) {
  const d = item.doc;
  const cuts = d.split_at ?? [];
  const starts = [1, ...cuts];
  const pics = usePagePictures(d.id, starts);
  const ranges = partRanges(d.pages, cuts);
  return (
    <article className={CARD} aria-labelledby={`in-${item.key}`}>
      <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
        <Badge item={item} />
        <h2 id={`in-${item.key}`} className="min-w-0 flex-1 text-section font-bold">
          Ein Scan, {cuts.length + 1} Dokumente
        </h2>
        <span className="text-meta text-muted max-sm:basis-full">
          {label(d)} · {d.pages} Seiten
        </span>
      </div>
      <ol className="flex flex-wrap items-stretch gap-3" aria-label="Teile">
        {starts.map((p, i) => (
          <li key={p} className="flex min-w-40 flex-1 items-center gap-3 rounded-xl bg-elevated p-3">
            {pics[p] ? (
              <img src={pics[p]} alt="" className="h-14 w-10 shrink-0 rounded-sm border border-hairline bg-surface object-cover" />
            ) : (
              <span aria-hidden="true" className="h-14 w-10 shrink-0 rounded-sm border border-hairline bg-surface" />
            )}
            <span className="flex min-w-0 flex-col">
              <span className="text-caption text-muted">Teil {i + 1}</span>
              <b>Seite {ranges[i]}</b>
            </span>
          </li>
        ))}
      </ol>
      <p className="text-meta text-muted">Warum: anderer Absender, anderes Datum oder „Seite 1 von …“ beginnt neu.</p>
      <ItemActions item={item} />
    </article>
  );
}

/** What UwUDocs did on its own in the last week, so the person sees the work without being asked. */
function Automatic({ docs }: { docs: api.Doc[] }) {
  const w = useWorkspace();
  const [since] = useState(() => Date.now() / 1000 - 7 * 86400);
  const recent = docs.filter((d) => d.created_at >= since);
  const rows: [number, string][] = [
    [recent.filter((d) => d.turned).length, "Seiten gerade gedreht"],
    [recent.reduce((n, d) => n + (d.enhanced?.length ?? 0), 0), "blasse Seiten aufgebessert"],
    [recent.filter((d) => d.split_from).length, "Dokumente aus Sammelscans getrennt"],
    [recent.filter((d) => d.photos?.done).reduce((n, d) => n + (d.photos?.count ?? 0), 0), "Fotos nach Immich"],
  ];
  const shown = rows.filter(([n]) => n > 0);
  return (
    <aside aria-label="Automatisch erledigt" className="flex max-w-80 flex-[1_1_260px] flex-col gap-3">
      <section className="flex flex-col gap-2.5 rounded-card border border-hairline bg-surface px-5 py-4">
        <h2 className="text-caption font-bold tracking-wide text-muted uppercase">Diese Woche automatisch</h2>
        {shown.length ? (
          shown.map(([n, t]) => (
            <p key={t} className="flex items-baseline gap-2.5">
              <b className="min-w-6 text-right tabular-nums">{n}</b>
              <span>{t}</span>
            </p>
          ))
        ) : (
          <p className="text-muted">Noch nichts.</p>
        )}
      </section>
      <section className="flex flex-col gap-2 rounded-card border border-hairline bg-surface px-5 py-4">
        <h2 className="text-caption font-bold tracking-wide text-muted uppercase">Fotos nach Immich</h2>
        <p className="flex items-center gap-2 text-meta">
          <span aria-hidden="true" className={`size-2 rounded-full ${w.immich?.connected ? "bg-success" : "bg-faint"}`} />
          {w.immich?.connected ? `Verbunden, Album „${w.immich.album}“` : "Nicht verbunden"}
        </p>
        {!w.immich?.connected && (
          <Button size="sm" onClick={w.connectImmich}>
            Mit Immich verbinden
          </Button>
        )}
      </section>
    </aside>
  );
}
