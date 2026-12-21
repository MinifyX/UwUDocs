import { Button, Dialog, EmptyState, Tag } from "@uwusuite/design";
import { useEffect, useRef, useState } from "react";
import * as api from "../api";
import { useWorkspace } from "../context";
import { PageViewer, cutWhy } from "../document/PageViewer";
import { range, usePagePictures } from "../document/pages";
import { TextPage } from "../document/TextPage";
import { euro, isoToDe } from "../format";
import { label, subtitle, type InboxItem } from "../model";
import { toasts } from "../ui";
import { FactChips, ITEM_BADGE, ItemActions, RemoveOne, keepCopy, partRanges, useItemText } from "./items";
import { compareQuality, qualityText } from "./quality";

/** Everything that wants a look, at one place, each with its action and a way to tick it off. */
export function Inbox({ items, docs, suggestions }: { items: InboxItem[]; docs: api.Doc[]; suggestions: api.Suggestion[] }) {
  const w = useWorkspace();
  const fresh = items.filter((i) => i.kind === "new");
  const open = items.length + suggestions.length;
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
              {open === 0
                ? "Nichts offen."
                : newCount
                  ? `${newCount} ${newCount === 1 ? "neues Dokument" : "neue Dokumente"}. UwUDocs hat vorsortiert, du schaust nur noch drüber.`
                  : `${open} ${open === 1 ? "Sache" : "Sachen"} zum Abhaken.`}
            </p>
          </div>
          {fresh.length > 0 && (
            <Button variant="primary" onClick={() => w.ack(fresh.map((i) => i.key))}>
              {fresh.length === 1 ? "1 passendes ablegen" : `${fresh.length} passende ablegen`}
            </Button>
          )}
        </div>
        {open === 0 ? (
          <EmptyState title="Alles abgehakt" body="Neue Dokumente und Fragen landen hier." />
        ) : (
          <ul
            ref={list}
            className="flex flex-col gap-3"
            aria-label="Offen"
            onFocus={(e) => {
              // The list's own entry, not one of a list inside a card.
              const at = [...e.currentTarget.children].findIndex((c) => c.contains(e.target as Node));
              focusedAt.current = at >= 0 ? at : null;
            }}
          >
            {items.map((i) => (
              <li key={i.key}>
                {i.kind === "split" ? <SplitCard item={i} /> : i.kind === "purchase" ? <PurchaseCard item={i} /> : <ItemCard item={i} />}
              </li>
            ))}
            {suggestions.map((s) => (
              <li key={s.id}>
                <SuggestionCard s={s} />
              </li>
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
  // Copy or continuation: both shown, to decide without leaving the inbox.
  const merge = item.kind === "merge";
  const otherId = merge ? item.doc.merge_with : item.kind === "duplicate" ? item.doc.duplicate_of : undefined;
  const original = otherId ? w.find(otherId) : undefined;
  const names = merge ? ["Vorher", "Geht weiter"] : ["Original", "Diese Kopie"];
  const [compare, setCompare] = useState(false);
  const quality = useQuality(compare && original ? original.id : null, item.doc.id);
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
      {original && (
        <ul className="flex flex-wrap gap-3" aria-label={merge ? "Beide Teile" : "Beide Fassungen"}>
          {[
            [original, names[0]],
            [item.doc, names[1]],
          ].map(([d, what]) => (
            <li key={(d as api.Doc).id} className="flex flex-col gap-1">
              <Thumb doc={d as api.Doc} page={1} onOpen={() => setCompare(true)} />
              <span className="text-caption text-muted">{what as string}</span>
              {merge && <RemoveOne doc={d as api.Doc} />}
            </li>
          ))}
        </ul>
      )}
      <div className="flex flex-wrap gap-2">
        {original && (
          <Button size="sm" onClick={() => setCompare(true)}>
            Nebeneinander ansehen
          </Button>
        )}
        <ItemActions item={item} />
      </div>
      {compare && original && (
        <PageViewer
          title={merge ? "Beide Teile ansehen" : "Original und Kopie vergleichen"}
          docs={[original, item.doc]}
          captions={
            merge
              ? [original, item.doc].map((d, i) => <One key={d.id} doc={d} what={names[i]!} quality={quality?.[i]} onDone={() => setCompare(false)} />)
              : (["original", "copy"] as const).map((keep, i) => (
                  <Keep key={keep} item={item} original={original} keep={keep} quality={quality?.[i]} better={quality && compareQuality(quality[0], quality[1]) === "ab"[i]} onDone={() => setCompare(false)} />
                ))
          }
          footer={<ItemActions item={item} onDone={() => setCompare(false)} />}
          onClose={() => setCompare(false)}
        />
      )}
    </article>
  );
}

/** How good both versions are; `null` while loading, when not asked (`a` null) or when it cannot be told. */
function useQuality(a: string | null, b: string) {
  const [both, setBoth] = useState<{ key: string; q: [api.Quality, api.Quality] } | null>(null);
  const key = `${a}:${b}`;
  useEffect(() => {
    if (!a) return;
    let live = true;
    // Only extra information: without it the comparison still works.
    Promise.all([api.quality(a), api.quality(b)]).then(
      (q) => live && setBoth({ key: `${a}:${b}`, q }),
      () => undefined,
    );
    return () => {
      live = false;
    };
  }, [a, b]);
  return both?.key === key ? both.q : null;
}

/** Under one side of the comparison: what it is, how good it is, and a button to keep it (the other one goes to the bin). */
function Keep({
  item,
  original,
  keep,
  quality,
  better,
  onDone,
}: {
  item: InboxItem;
  original: api.Doc;
  keep: "original" | "copy";
  quality?: api.Quality;
  better: boolean | null;
  onDone: () => void;
}) {
  const w = useWorkspace();
  const [busy, setBusy] = useState(false);
  async function go() {
    setBusy(true);
    try {
      if (keep === "original") await api.remove(item.doc.id);
      else await keepCopy(item.doc, original);
      toasts.show(keep === "original" ? "Original behalten, die Kopie liegt im Papierkorb." : "Kopie behalten, das Original liegt im Papierkorb.", { tone: "success" });
      onDone();
      w.changed(keep === "original" ? item.doc.id : original.id);
    } catch (e) {
      w.fail(e);
    } finally {
      setBusy(false);
    }
  }
  return (
    <>
      <span className="flex w-full min-w-0 flex-col items-center text-center">
        <span className="max-w-full wrap-anywhere">
          <b>{keep === "original" ? "Original" : "Kopie"}</b>: {(keep === "original" ? original : item.doc).filename}
        </span>
        {quality && <span className="text-caption">{qualityText(quality)}</span>}
        {better && <span className="text-caption font-semibold text-success-ink">Bessere Qualität</span>}
      </span>
      <Button size="sm" variant="primary" busy={busy} onClick={() => void go()}>
        Dieses behalten
      </Button>
    </>
  );
}

/** Under one of several papers on show: which file it is, how good it is, and a button to delete only this one. */
function One({ doc, what, quality, better, onDone }: { doc: api.Doc; what?: string; quality?: api.Quality; better?: boolean | null; onDone: () => void }) {
  return (
    <>
      <span className="flex w-full min-w-0 flex-col items-center text-center">
        <span className="max-w-full wrap-anywhere">
          <b>{what ?? label(doc)}</b>: {doc.filename}
        </span>
        {quality && <span className="text-caption">{qualityText(quality)}</span>}
        {better && <span className="text-caption font-semibold text-success-ink">Bessere Qualität</span>}
      </span>
      <RemoveOne doc={doc} onDone={onDone} />
    </>
  );
}

/** A page picture big enough to recognise the paper; a click opens it at reading size. */
function Thumb({ doc, page, onOpen, size = "md" }: { doc: api.Doc; page: number; onOpen: () => void; size?: "md" | "lg" }) {
  const pics = usePagePictures(doc.id, [page], false, doc.content_type);
  const box = size === "lg" ? "h-44 w-31 sm:h-52 sm:w-37" : "h-36 w-26";
  return (
    <button
      type="button"
      onClick={onOpen}
      aria-label={`Seite ${page} von „${label(doc)}“ groß ansehen`}
      className={`${box} shrink-0 overflow-hidden rounded-md border border-hairline bg-white shadow-sm transition hover:border-accent hover:shadow-md focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent-solid`}
    >
      {pics[page] ? (
        <img src={pics[page]} alt="" className="size-full object-cover object-top" />
      ) : pics[page] === "" ? (
        <TextPage doc={doc} small />
      ) : (
        <span className="block size-full bg-elevated" />
      )}
    </button>
  );
}

/** Pages per part shown in the card; the viewer has them all. */
const SHOWN = 3;

/** "Ein Scan, zwei Dokumente": the first pages of each part, big enough to see what they are. */
function SplitCard({ item }: { item: InboxItem }) {
  const d = item.doc;
  // Set in the viewer; the card and its buttons follow.
  const [cuts, setCuts] = useState(d.split_at ?? []);
  const starts = [1, ...cuts];
  const ranges = partRanges(d.pages, cuts);
  const [viewAt, setViewAt] = useState<number | null>(null);
  const why = cuts.map((at) => [at, cutWhy(d, at)] as const).filter(([, r]) => r.length);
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
      <ol className="uwu-scroller flex items-stretch gap-3 max-sm:-mx-4 max-sm:overflow-x-auto max-sm:px-4 max-sm:pb-1 sm:flex-wrap" aria-label="Teile">
        {starts.map((p, i) => {
          const end = (starts[i + 1] ?? d.pages + 1) - 1;
          const pages = range(end - p + 1).map((k) => p + k - 1);
          return (
            <li key={p} className="flex shrink-0 flex-col gap-2 rounded-xl bg-elevated p-3">
              <span className="flex items-baseline gap-2">
                <b className="text-pink-ink">Teil {i + 1}</b>
                <span className="text-meta text-muted">Seite {ranges[i]}</span>
              </span>
              <span className="flex gap-2">
                {pages.slice(0, SHOWN).map((n) => (
                  <Thumb key={n} doc={d} page={n} onOpen={() => setViewAt(n)} />
                ))}
                {pages.length > SHOWN && (
                  <button
                    type="button"
                    onClick={() => setViewAt(pages[SHOWN]!)}
                    className="grid h-36 w-16 place-items-center rounded-md border border-dashed border-line text-meta text-muted hover:border-accent focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent-solid"
                  >
                    +{pages.length - SHOWN}
                    <span className="sr-only"> weitere Seiten ansehen</span>
                  </button>
                )}
              </span>
            </li>
          );
        })}
      </ol>
      {why.length ? (
        <div className="text-meta">
          <p className="font-semibold">Warum:</p>
          <ul className="mt-0.5 flex flex-col gap-0.5 text-muted">
            {why.map(([at, reasons]) => (
              <li key={at}>
                Ab Seite {at}: {reasons.join(", ")}
              </li>
            ))}
          </ul>
        </div>
      ) : (
        <p className="text-meta text-muted">Warum: anderer Absender, anderes Datum oder „Seite 1 von …“ beginnt neu.</p>
      )}
      <div className="flex flex-wrap gap-2">
        <Button size="sm" onClick={() => setViewAt(1)}>
          Seiten groß ansehen
        </Button>
        <ItemActions item={item} cuts={cuts} />
      </div>
      {viewAt !== null && (
        <PageViewer
          title={`Ein Scan, ${cuts.length + 1} Dokumente`}
          docs={[d]}
          start={viewAt}
          cuts={cuts}
          onCuts={setCuts}
          footer={<ItemActions item={item} cuts={cuts} onDone={() => setViewAt(null)} />}
          onClose={() => setViewAt(null)}
        />
      )}
    </article>
  );
}

/** Bill, payment receipt, order mail …: the papers of one purchase, side by side. */
function PurchaseCard({ item }: { item: InboxItem }) {
  const w = useWorkspace();
  const [viewing, setViewing] = useState(false);
  const [busy, setBusy] = useState(false);
  const all = [item.doc, ...(item.others ?? [])];
  const text = useItemText(item);
  const quality = useQuality(viewing && all.length === 2 ? all[0]!.id : null, all[1]?.id ?? "");
  async function notPart(d: api.Doc) {
    setBusy(true);
    try {
      await api.dismiss(d.id, "purchase");
      toasts.show("Gemerkt: gehört nicht dazu.", { tone: "success" });
      w.changed();
    } catch (e) {
      w.fail(e);
    } finally {
      setBusy(false);
    }
  }
  return (
    <article className={CARD} aria-labelledby={`in-${item.key}`}>
      <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
        <Badge item={item} />
        <h2 id={`in-${item.key}`} className="min-w-0 flex-1 text-section font-bold">
          Gehört zum selben Kauf
        </h2>
      </div>
      <p className="text-muted">{text}</p>
      <ul className="flex flex-col gap-2" aria-label="Belege">
        {all.map((d, i) => (
          <li key={d.id} className="flex items-center gap-3 rounded-xl bg-elevated p-2.5">
            <Thumb doc={d} page={1} onOpen={() => setViewing(true)} />
            <div className="flex min-w-0 flex-1 flex-col items-start gap-1">
              {i === 0 && <Tag tone="success">Betrag zählt hier</Tag>}
              <button
                type="button"
                onClick={() => w.open(d)}
                className="min-h-11 max-w-full truncate text-left font-semibold sm:min-h-0 hover:text-pink-ink focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent-solid"
              >
                {label(d)}
              </button>
              <span className="text-meta text-muted">
                {[subtitle(d), d.fields?.total_cents != null ? euro(d.fields.total_cents) : null].filter(Boolean).join(" · ")}
              </span>
              <span className="flex flex-wrap gap-2">
                <RemoveOne doc={d} />
                {i > 0 && all.length > 2 && (
                  <Button size="sm" variant="ghost" disabled={busy} onClick={() => void notPart(d)}>
                    Gehört nicht dazu
                  </Button>
                )}
              </span>
            </div>
          </li>
        ))}
      </ul>
      <div className="flex flex-wrap gap-2">
        <Button size="sm" onClick={() => setViewing(true)}>
          Nebeneinander ansehen
        </Button>
        <ItemActions item={item} />
      </div>
      {viewing && (
        <PageViewer
          title="Belege desselben Kaufs"
          docs={all}
          captions={all.map((d, i) => (
            <One key={d.id} doc={d} quality={quality?.[i]} better={quality && compareQuality(quality[0], quality[1]) === "ab"[i]} onDone={() => setViewing(false)} />
          ))}
          footer={<ItemActions item={item} onDone={() => setViewing(false)} />}
          onClose={() => setViewing(false)}
        />
      )}
    </article>
  );
}

/** A photo from Immich or the NAS that looks like a paper: take it as a document or not. */
function SuggestionCard({ s }: { s: api.Suggestion }) {
  const w = useWorkspace();
  const [pic, setPic] = useState("");
  const [big, setBig] = useState(false);
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    let url = "";
    let live = true;
    api
      .suggestionPicture(s.id)
      .then((u) => (live ? setPic((url = u)) : URL.revokeObjectURL(u)))
      .catch(() => undefined);
    return () => {
      live = false;
      if (url) URL.revokeObjectURL(url);
    };
  }, [s.id]);
  const from = s.source === "immich" ? "Immich" : "dem NAS-Ordner";
  async function act(accept: boolean) {
    setBusy(true);
    try {
      if (accept) await api.acceptSuggestion(s.id);
      else await api.rejectSuggestion(s.id);
      toasts.show(accept ? "Als Dokument übernommen. Es wird jetzt gelesen." : "Gemerkt: kein Dokument.", { tone: "success" });
      w.changed();
    } catch (e) {
      w.fail(e);
      setBusy(false);
    }
  }
  const alt = `Foto aus ${from}${s.taken_at ? ` vom ${isoToDe(s.taken_at.slice(0, 10))}` : ""}`;
  return (
    <article className={CARD} aria-labelledby={`sug-${s.id}`}>
      <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
        <span className="shrink-0 rounded-full bg-pink-tint px-2.5 py-0.5 text-caption font-bold text-pink-ink">Vorschlag</span>
        <h2 id={`sug-${s.id}`} className="min-w-0 flex-1 text-section font-bold">
          Aus {from} übernehmen?
        </h2>
        {s.taken_at && <span className="text-meta text-muted max-sm:basis-full">Aufgenommen {isoToDe(s.taken_at.slice(0, 10))}</span>}
      </div>
      <div className="flex flex-wrap items-start gap-4">
        <button
          type="button"
          onClick={() => setBig(true)}
          aria-label={`${alt} groß ansehen`}
          className="h-56 w-full max-w-60 shrink-0 overflow-hidden rounded-xl border border-hairline bg-elevated hover:border-accent focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent-solid sm:w-44"
        >
          {pic && <img src={pic} alt="" className="size-full object-cover" />}
        </button>
        <div className="flex min-w-56 flex-1 flex-col gap-3">
          <p className="text-muted">{s.reason}</p>
          <p className="text-meta text-muted">
            {s.source === "immich" ? "Übernommen wandert das Foto in Immich in den Papierkorb." : "Übernommen wandert die Datei im NAS-Ordner nach #recycle."}
          </p>
          <div className="flex flex-wrap gap-2">
            <Button size="sm" variant="primary" disabled={busy} onClick={() => void act(true)}>
              Übernehmen
            </Button>
            <Button size="sm" variant="ghost" disabled={busy} onClick={() => void act(false)}>
              Kein Dokument
            </Button>
          </div>
        </div>
      </div>
      <Dialog
        open={big}
        onClose={() => setBig(false)}
        title={`Aus ${from} übernehmen?`}
        width="viewer"
        className="max-sm:m-0 max-sm:h-dvh max-sm:max-h-none max-sm:w-screen max-sm:max-w-none max-sm:rounded-none"
        footer={
          // data-secondary: opening starts on the dialog, an Enter right away decides nothing.
          <div data-secondary className="flex w-full flex-wrap justify-end gap-2">
            <Button variant="ghost" disabled={busy} onClick={() => void act(false)}>
              Kein Dokument
            </Button>
            <Button variant="primary" disabled={busy} onClick={() => void act(true)}>
              Übernehmen
            </Button>
          </div>
        }
      >
        <div className="grid h-full min-h-0 place-items-center overflow-auto p-3">
          {pic && <img src={pic} alt={alt} className="max-h-full max-w-full rounded-md object-contain" />}
        </div>
      </Dialog>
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
    [recent.reduce((n, d) => n + ((d.lightened ?? d.enhanced)?.length ?? 0), 0), "blasse Seiten aufgebessert"],
    [recent.reduce((n, d) => n + (d.streaks?.length ?? 0), 0), "Seiten von Scanner-Streifen befreit"],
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
