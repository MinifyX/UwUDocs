import { ICONS, IconButton, Menu, Pill, TextInput, startDrag } from "@uwusuite/design";
import { memo, useCallback, useEffect, useRef, useState, type KeyboardEvent, type MouseEvent, type ReactNode } from "react";
import type * as api from "../api";
import { useWorkspace } from "../context";
import { euro } from "../format";
import { clickSelect, label, subtitle } from "../model";
import * as search from "../search";

export type Quick = "all" | "open" | "amount" | "year";
const QUICK: [Quick, string][] = [
  ["all", "Alle"],
  ["open", "Offen"],
  ["amount", "Mit Betrag"],
  ["year", "Dieses Jahr"],
];

export interface Mark {
  text: string;
  tone: "warn" | "ok" | "quiet";
}

export interface Selection {
  ids: Set<string>;
  anchor: string | null;
}

const DOT: Record<Mark["tone"], string> = { warn: "bg-warning", ok: "bg-success", quiet: "bg-faint" };
const INK: Record<Mark["tone"], string> = { warn: "text-warning-ink", ok: "text-success-ink", quiet: "text-muted" };

/** The middle column: search, quick filters, the documents by group, with selection and dragging. */
export function DocList({
  title,
  actions,
  top,
  query,
  onQuery,
  quick,
  onQuick,
  groups,
  mark,
  openId,
  onOpen,
  selection,
  onSelection,
  empty,
}: {
  title: string;
  /** Buttons beside the title (e.g. the export of important papers). */
  actions?: ReactNode;
  /** Above the groups (the next deadlines on phones). */
  top?: ReactNode;
  query: string;
  onQuery: (q: string) => void;
  quick: Quick;
  onQuick: (q: Quick) => void;
  groups: [string, api.Doc[]][];
  mark: (d: api.Doc) => Mark | null;
  openId: string | null;
  onOpen: (d: api.Doc) => void;
  selection: Selection;
  onSelection: (s: Selection) => void;
  empty: string;
}) {
  const w = useWorkspace();
  const searchRef = useRef<HTMLInputElement>(null);
  const ids = groups.flatMap(([, docs]) => docs.map((d) => d.id));
  const count = ids.length;
  const chips = search.chips(query, w.areas);
  // Touch screens have no hover to reveal the boxes: this button shows them.
  const [picking, setPicking] = useState(false);
  const selecting = picking || selection.ids.size > 0;

  const pick = (id: string, range: boolean) => {
    const r = clickSelect(ids, selection.ids, selection.anchor, id, range);
    onSelection({ ids: r.selected, anchor: r.anchor });
  };
  // In selection mode a tap on the row picks it: touch screens have no modifier keys.
  const rowClick = (e: MouseEvent, d: api.Doc) => {
    if (selecting || e.shiftKey || e.metaKey || e.ctrlKey) {
      e.preventDefault();
      pick(d.id, e.shiftKey);
    } else onOpen(d);
  };
  // Rows get handlers that never change, so React.memo skips the rows that did not change.
  const latest = useRef({ pick, rowClick, selection });
  useEffect(() => {
    latest.current = { pick, rowClick, selection };
  });
  const onRowCheck = useCallback((id: string, range: boolean) => latest.current.pick(id, range), []);
  const onRowClick = useCallback((e: MouseEvent, d: api.Doc) => latest.current.rowClick(e, d), []);
  const rowDragIds = useCallback((id: string) => {
    const ids = latest.current.selection.ids;
    return ids.has(id) ? [...ids] : [id];
  }, []);
  const keys = (e: KeyboardEvent) => {
    if ((e.target as HTMLElement).closest("input[type=search], textarea")) return;
    if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "a") {
      e.preventDefault();
      onSelection({ ids: new Set(ids), anchor: selection.anchor });
    } else if (e.key === "Escape" && selecting) {
      onSelection({ ids: new Set(), anchor: null });
      setPicking(false);
    }
  };

  return (
    <section aria-label="Dokumente" className="flex min-h-0 flex-col gap-3" onKeyDown={keys}>
      <div className="flex flex-wrap items-baseline gap-x-3 gap-y-2 px-1">
        <h1 className="min-w-0 flex-1 truncate text-[34px] leading-tight font-bold tracking-tight md:text-title">{title}</h1>
        <span className="text-meta tabular-nums text-muted">
          {count}
          <span className="sr-only"> Dokumente</span>
        </span>
        {actions && <div className="max-md:order-last max-md:basis-full">{actions}</div>}
        <IconButton
          icon={ICONS.select}
          label={selecting ? "Auswahl beenden" : "Auswählen"}
          active={selecting}
          aria-pressed={selecting}
          onClick={() => {
            if (selecting) onSelection({ ids: new Set(), anchor: null });
            setPicking(!selecting);
          }}
        />
      </div>
      <div role="search" className="flex items-center gap-2">
        <TextInput
          ref={searchRef}
          type="search"
          aria-label="Suchen"
          aria-describedby={chips.length ? "search-chips" : undefined}
          placeholder="Suchen: Absender, Betrag, Text …"
          value={query}
          onChange={(e) => onQuery(e.target.value)}
        />
        <SearchMenu
          onAdd={(term, block) => {
            onQuery(block ? search.addBlock(query, term) : search.append(query, term));
            searchRef.current?.focus();
          }}
        />
      </div>
      {chips.length > 0 && (
        <ul id="search-chips" aria-label="Aktive Suchfilter" className="flex flex-wrap gap-1.5">
          {chips.map((c) => (
            <li key={c.term.from}>
              <button
                type="button"
                onClick={() => onQuery(search.without(query, c.term))}
                aria-label={`${c.label} entfernen`}
                className="inline-flex items-center gap-1 rounded-full bg-accent-tint px-3 py-1 text-meta font-semibold text-accent-ink hover:bg-accent-tint/70 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent-solid"
              >
                {c.label}
                <span aria-hidden="true">×</span>
              </button>
            </li>
          ))}
        </ul>
      )}
      <div role="group" aria-label="Schnellfilter" className="uwu-scroller flex gap-1.5">
        {QUICK.map(([q, text]) => (
          <Pill key={q} active={quick === q} aria-pressed={quick === q} onClick={() => onQuick(q)}>
            {text}
          </Pill>
        ))}
      </div>
      {top}
      <div className="flex min-h-0 flex-col gap-1 md:-mx-2 md:flex-1 md:overflow-y-auto md:px-2 md:pb-4">
        {groups.map(([heading, docs]) => (
          <section key={heading} aria-label={heading} className="flex flex-col gap-0.5">
            <h2 className="mx-1 mt-2 mb-1 text-caption font-bold tracking-wide text-muted uppercase">{heading}</h2>
            <ul className="flex flex-col gap-0.5 max-md:overflow-hidden max-md:rounded-[26px] max-md:bg-surface md:gap-0.5">
              {docs.map((d) => {
                const m = mark(d);
                return (
                  <Row
                    key={d.id}
                    doc={d}
                    markText={m?.text}
                    markTone={m?.tone}
                    current={d.id === openId}
                    checked={selection.ids.has(d.id)}
                    selecting={selecting}
                    onCheck={onRowCheck}
                    onClick={onRowClick}
                    dragIds={rowDragIds}
                  />
                );
              })}
            </ul>
          </section>
        ))}
        {count === 0 && <p className="px-1 py-6 text-muted">{empty}</p>}
      </div>
    </section>
  );
}

const Row = memo(function Row({
  doc,
  markText,
  markTone,
  current,
  checked,
  selecting,
  onCheck,
  onClick,
  dragIds,
}: {
  doc: api.Doc;
  markText?: string;
  markTone?: Mark["tone"];
  current: boolean;
  checked: boolean;
  selecting: boolean;
  onCheck: (id: string, range: boolean) => void;
  onClick: (e: MouseEvent, d: api.Doc) => void;
  dragIds: (id: string) => string[];
}) {
  const w = useWorkspace();
  const name = label(doc);
  const photo = !!doc.photos;
  // onClick sees Shift, onChange toggles; no preventDefault, or the box and the state drift apart.
  const shift = useRef(false);
  return (
    <li
      className={`group flex items-center gap-1 rounded-xl pl-2 [contain-intrinsic-size:auto_60px] [content-visibility:auto] max-md:rounded-none max-md:border-b max-md:border-hairline max-md:last:border-0 ${current ? "md:bg-pink-tint" : checked ? "bg-pink-tint/60" : "hover:bg-pink-tint/30"}`}
    >
      {/* The label is the touch target: 44px on phones around the small box. */}
      <label
        className={`grid shrink-0 cursor-pointer place-items-center transition-opacity max-md:-mx-2 max-md:size-11 ${checked || selecting ? "opacity-100" : "opacity-0 group-hover:opacity-100 has-[:focus-visible]:opacity-100 [@media(hover:none)]:hidden"}`}
      >
        <input
          type="checkbox"
          aria-label={`Auswählen: ${name}`}
          checked={checked}
          onClick={(e) => (shift.current = e.shiftKey)}
          onChange={() => {
            onCheck(doc.id, shift.current);
            shift.current = false;
          }}
          className="size-4.5 cursor-pointer"
        />
      </label>
      <button
        type="button"
        id={`doc-${doc.id}`}
        aria-current={current || undefined}
        draggable
        onDragStart={(e) => {
          const ids = dragIds(doc.id);
          const cards = ids
            .slice(0, 3)
            .map((id) => w.find(id))
            .filter((x): x is api.Doc => !!x)
            .map((x) => ({ title: label(x), detail: subtitle(x) }));
          startDrag(e.nativeEvent, { data: ids, cards, count: ids.length });
        }}
        onClick={(e) => onClick(e, doc)}
        className="flex min-w-0 flex-1 items-center gap-3 rounded-xl px-2 py-2 text-left focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent-solid max-md:min-h-15"
      >
        <span
          aria-hidden="true"
          className={`flex h-11.5 w-9 shrink-0 flex-col gap-[3px] rounded-[4px] border border-line px-[5px] py-1.5 ${photo ? "bg-pink-tint" : "bg-surface"}`}
        >
          <span className={`h-[3px] w-3/5 rounded-sm ${photo ? "bg-pink-tint-strong" : "bg-muted"}`} />
          <span className="h-0.5 w-4/5 rounded-sm bg-line" />
          <span className="h-0.5 w-[70%] rounded-sm bg-line" />
          <span className="h-0.5 w-1/2 rounded-sm bg-line" />
        </span>
        <span className="flex min-w-0 flex-1 flex-col">
          <span className="truncate font-semibold">
            {doc.important && <span className="sr-only">Wichtig: </span>}
            {name}
          </span>
          <span className="truncate text-meta text-muted">{subtitle(doc)}</span>
          {doc.match && (
            <span className="truncate text-meta">
              {doc.page ? `S. ${doc.page}: ` : "Gefunden: "}
              <mark className="rounded bg-accent-tint px-1 text-ink">{doc.match}</mark>
            </span>
          )}
        </span>
        <span className="flex shrink-0 flex-col items-end gap-0.5">
          {doc.fields?.total_cents != null && (
            <span className="text-meta font-semibold tabular-nums">{euro(doc.fields.total_cents)}</span>
          )}
          {markText && markTone && (
            // On the open row's pink the green ink is too faint: the text goes plain, the dot keeps the colour.
            <span className={`inline-flex items-center gap-1 text-caption ${INK[markTone]} ${current ? "md:text-ink" : ""}`}>
              <span aria-hidden="true" className={`size-1.5 rounded-full ${DOT[markTone]}`} />
              {markText}
            </span>
          )}
        </span>
      </button>
    </li>
  );
});

/** Filters and building blocks for the search text, so nobody has to know the syntax. */
function SearchMenu({ onAdd }: { onAdd: (term: string, block?: boolean) => void }) {
  const year = new Date().getFullYear();
  return (
    <Menu
      align="end"
      label="Filter und Bausteine"
      trigger={({ toggle, open: _open, ...aria }) => (
        <IconButton icon={ICONS.filter} label="Filter und Bausteine" {...aria} onClick={toggle} />
      )}
      items={[
        { heading: "Zeitraum" },
        { label: `Dieses Jahr (${year})`, onSelect: () => onAdd(`jahr:${year}`) },
        { label: `Letztes Jahr (${year - 1})`, onSelect: () => onAdd(`jahr:${year - 1}`) },
        { label: "Ab Datum …", onSelect: () => onAdd("ab:") },
        { label: "Bis Datum …", onSelect: () => onAdd("bis:") },
        { heading: "Betrag" },
        { label: "Über 100 €", onSelect: () => onAdd("betrag:>100") },
        { label: "Unter 50 €", onSelect: () => onAdd("betrag:<50") },
        { label: "Genauer Betrag …", onSelect: () => onAdd("betrag:") },
        { heading: "Sonst" },
        { label: "Von Absender …", onSelect: () => onAdd("von:") },
        { label: "Wort ausschließen …", onSelect: () => onAdd("-") },
        { heading: "Bausteine" },
        ...search.BLOCKS.map((b) => ({
          label: (
            <span className="flex flex-col">
              <span>{b.name}</span>
              <span className="text-meta text-muted">{b.hint}</span>
            </span>
          ),
          onSelect: () => onAdd(b.insert, true),
        })),
        { note: 'Erst Wörter tippen, dann den Baustein: "Kundennummer {Zahl}" findet jede Kundennummer.' },
      ]}
    />
  );
}
