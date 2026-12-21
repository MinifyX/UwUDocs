import { Button, Dialog, ICONS, IconButton, Menu, Pill, Tag } from "@uwusuite/design";
import { ChevronDown, ChevronUp, Crop, FileMinus, Star } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import * as api from "../api";
import { useWorkspace } from "../context";
import { euro, isoToDe } from "../format";
import { ITEM_BADGE, ItemActions, useItemText } from "../inbox/items";
import { KINDS, label, subtitle, type InboxItem } from "../model";
import { INLINE_TYPES, toasts } from "../ui";
import { Facts } from "./Facts";
import { enhancedText } from "./kind";
import { Preview, type Decrypted } from "./Preview";

/** One document: head with its actions, the open questions as one block, preview and facts. */
export function DocumentPanel({
  doc,
  items,
  edit,
  backLabel,
  backAlways,
  onClose,
  around,
}: {
  doc: api.Doc;
  /** Its open inbox entries. */
  items: InboxItem[];
  /** Open with the facts as a form. */
  edit: boolean;
  backLabel: string;
  /** The back button on every width, not only where the list is hidden. */
  backAlways: boolean;
  onClose: () => void;
  /** Its place in the list it was opened from, and the way to its neighbours. */
  around: { at: number; of: number; step: (by: 1 | -1) => void } | null;
}) {
  const w = useWorkspace();
  const [details, setDetails] = useState<api.Details | null>(null);
  const [related, setRelated] = useState<(api.Doc & { reason: string })[]>([]);
  const [file, setFile] = useState<Decrypted | null>(null);
  const [editing, setEditing] = useState(edit);
  const [busy, setBusy] = useState(false);
  const [confirmDelete, setConfirmDelete] = useState(false);
  // Shown at once; the list brings the server's answer later. Each holds the server value it was
  // made on (`base`), so any newer server value, ours or from elsewhere, wins over it.
  const [areaPick, setAreaPick] = useState<{ value: string[] | null; base: string } | null>(null);
  const [important, setImportant] = useState<{ value: boolean; base: boolean } | null>(null);
  const heading = useRef<HTMLHeadingElement>(null);
  const inline = INLINE_TYPES.includes(doc.content_type);
  const { fail } = w;

  // Where the list was hidden or the opening button removed, focus would fall to the page.
  useEffect(() => {
    const lost = !document.activeElement || document.activeElement === document.body;
    if (lost || !window.matchMedia("(min-width: 64rem)").matches) heading.current?.focus();
  }, []);

  // A note ticked off takes its focused button with it: back to the heading.
  const noteCount = items.length;
  useEffect(() => {
    if (!document.activeElement || document.activeElement === document.body) heading.current?.focus();
  }, [noteCount]);

  // Fields changed elsewhere (bulk "Art ändern", a background re-read, another tab): fetch again,
  // so a later save does not write the old copy back. Facts keeps what the person is typing.
  const fieldsVersion = JSON.stringify(doc.fields ?? null);
  useEffect(() => {
    let live = true;
    api
      .details(doc.id)
      .then((d) => live && setDetails(d))
      .catch(fail);
    return () => {
      live = false;
    };
  }, [doc.id, doc.status, fieldsVersion, fail]);

  // Undoing an enhancement, cropping and taking pages out keep the id but change the file.
  const version = `${doc.enhanced?.join() ?? ""}|${doc.cropped?.length || doc.removed?.length ? doc.file : ""}`;
  useEffect(() => {
    let url = "";
    let live = true;
    api
      .download(doc.id)
      .then((bytes) => {
        if (!live) return;
        // A blob URL has this page's origin: only types the browser shows without running anything.
        url = URL.createObjectURL(new Blob([bytes as Uint8Array<ArrayBuffer>], { type: inline ? doc.content_type : "application/octet-stream" }));
        setFile({ url, bytes });
      })
      .catch(fail);
    // The decrypted copy goes away with the panel.
    return () => {
      live = false;
      if (url) URL.revokeObjectURL(url);
    };
  }, [doc.id, doc.content_type, inline, fail, version]);

  useEffect(() => {
    if (doc.status === "pending") return;
    api.related(doc.id).then(setRelated).catch(fail);
  }, [doc.id, doc.status, fail]);

  async function act(call: () => Promise<unknown>, done: string, gone: boolean) {
    setBusy(true);
    try {
      await call();
      toasts.show(done, { tone: "success" });
      w.changed(gone ? doc.id : undefined);
    } catch (e) {
      fail(e);
    } finally {
      setBusy(false);
    }
  }

  function saveFile() {
    if (!file) return;
    const a = document.createElement("a");
    a.href = file.url;
    a.download = doc.filename;
    a.click();
  }

  const areasNow = (doc.areas ?? []).join();
  const pick = areaPick?.base === areasNow ? areaPick : null;
  const shownAreas = (pick ? pick.value : null) ?? doc.areas ?? [];
  async function moveTo(next: string[] | null) {
    setAreaPick({ value: next, base: areasNow });
    try {
      await api.setAreas(doc.id, next);
      w.changed();
    } catch (e) {
      setAreaPick(null);
      fail(e);
    }
  }
  const star = important?.base === !!doc.important ? important.value : !!doc.important;
  async function toggleImportant() {
    setImportant({ value: !star, base: !!doc.important });
    try {
      await api.setImportant(doc.id, !star);
      w.changed();
    } catch (e) {
      setImportant(null);
      fail(e);
    }
  }

  const main = doc.same_purchase ? w.find(doc.same_purchase) : undefined;
  const canCrop = doc.status !== "pending" && doc.content_type === "application/pdf";
  const canSplit = doc.status === "done" && doc.pages > 1 && doc.content_type === "application/pdf";
  const f = doc.fields;
  const head = [
    f?.sender || f?.doctor,
    f?.date ? isoToDe(f.date) : null,
    doc.pages > 1 ? `${doc.pages} ${doc.dicom ? "Bilder" : "Seiten"}` : null,
    f?.total_cents != null ? euro(f.total_cents) : null,
  ].filter(Boolean);
  // Cut out or merged, and on top of that pages enhanced: each can be undone on its own.
  const history = [
    doc.split_from
      ? { text: "Aus einer PDF mit mehreren Dokumenten herausgetrennt.", undo: "Aufteilen rückgängig", call: (id: string) => api.undo(id, "made"), gone: true }
      : doc.merged
        ? { text: "Aus zwei Dokumenten zusammengeführt.", undo: "Zusammenführen rückgängig", call: (id: string) => api.undo(id, "made"), gone: true }
        : null,
    doc.enhanced?.length || doc.removed?.length
      ? {
          text: enhancedText(doc),
          undo: "Original-Seiten wiederherstellen",
          call: (id: string) => api.undo(id, "pages"),
          gone: false,
        }
      : null,
    doc.cropped?.length
      ? {
          text: doc.pages > 1 ? `Zugeschnitten: ${doc.cropped.length === 1 ? "Seite" : "Seiten"} ${doc.cropped.join(", ")}.` : "Zugeschnitten.",
          undo: "Zuschneiden rückgängig",
          call: api.uncrop,
          gone: false,
        }
      : null,
  ].filter((h) => h !== null);

  return (
    <article aria-labelledby={`doc-title-${doc.id}`} className="flex min-w-0 flex-col gap-4 px-4 pt-4 pb-28 md:px-7 md:pt-5 md:pb-8">
      <div className="flex flex-wrap items-start gap-3">
        <Button variant="ghost" size="sm" icon={ICONS.back} onClick={onClose} className={`-ml-2 basis-full justify-start sm:basis-auto ${backAlways ? "" : "lg:hidden"}`}>
          {backLabel}
        </Button>
        {around && (
          <nav aria-label="In der Liste blättern" className="ml-auto flex items-center gap-1 sm:order-last sm:ml-0 sm:basis-full sm:justify-end lg:order-none lg:ml-0 lg:basis-auto">
            <span className="mr-1 text-meta tabular-nums text-muted">
              {around.at + 1} von {around.of}
            </span>
            <IconButton icon={ChevronUp} label="Vorheriges Dokument (K)" aria-keyshortcuts="K" disabled={around.at === 0} onClick={() => around.step(-1)} />
            <IconButton icon={ChevronDown} label="Nächstes Dokument (J)" aria-keyshortcuts="J" disabled={around.at === around.of - 1} onClick={() => around.step(1)} />
          </nav>
        )}
        <div className="flex min-w-64 flex-1 flex-col gap-1">
          <span className="flex flex-wrap gap-1.5">
            {f?.kind && <Tag tone="pink">{KINDS[f.kind]}</Tag>}
            {star && <Tag tone="warning">Wichtig</Tag>}
            {doc.paid && <Tag tone="success">Bezahlt</Tag>}
            {w.areas
              .filter((a) => shownAreas.includes(a.id))
              .map((a) => (
                <Tag key={a.id}>{a.name}</Tag>
              ))}
          </span>
          <h2 ref={heading} id={`doc-title-${doc.id}`} tabIndex={-1} className="text-title leading-tight font-bold tracking-tight focus:outline-none" title={doc.filename}>
            {label(doc)}
          </h2>
          <span className="text-muted">{head.length ? head.join(" · ") : subtitle(doc)}</span>
          {main && (
            <p className="flex flex-wrap items-center gap-x-2 text-meta text-muted">
              <span>
                Gehört zu{" "}
                <button type="button" onClick={() => w.open(main)} className="font-semibold text-pink-ink underline hover:text-ink focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent-solid">
                  {label(main)}
                </button>
                , der Betrag zählt dort.
              </span>
              <button
                type="button"
                disabled={busy}
                onClick={() => void act(() => api.dismiss(doc.id, "purchase"), "Gemerkt: gehört nicht dazu.", false)}
                className="min-h-11 underline hover:text-ink focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent-solid sm:min-h-0"
              >
                Gehört nicht dazu
              </button>
            </p>
          )}
        </div>
        <div className="flex flex-wrap gap-2">
          {/* On phones the buttons keep one row: icons, the words for screen readers. */}
          <Button icon={ICONS.download} disabled={!file} onClick={saveFile}>
            <span className="max-sm:sr-only">Herunterladen</span>
          </Button>
          {canCrop && (
            <Button icon={Crop} disabled={busy} onClick={() => w.crop(doc)}>
              <span className="max-sm:sr-only">Zuschneiden</span>
            </Button>
          )}
          {canSplit && (
            <Button icon={ICONS.files} disabled={busy} onClick={() => w.split(doc, doc.split_at ?? [])}>
              <span className="max-sm:sr-only">Aufteilen</span>
            </Button>
          )}
          <IconButton icon={Star} label={star ? "Nicht mehr wichtig" : "Als wichtig markieren"} active={star} aria-pressed={star} onClick={() => void toggleImportant()} />
          <Menu
            align="end"
            label="Mehr"
            trigger={({ toggle, open: _open, ...aria }) => <IconButton icon={ICONS.more} label="Mehr" {...aria} onClick={toggle} />}
            items={[
              { label: "Bearbeiten", icon: ICONS.edit, onSelect: () => setEditing(true) },
              ...(canCrop && doc.pages > 1 ? [{ label: "Seiten entfernen", icon: FileMinus, onSelect: () => w.removePages(doc) }] : []),
              ...(inline ? [{ label: "In neuem Tab öffnen", icon: ICONS.openExternal, onSelect: () => file && window.open(file.url, "_blank", "noopener") }] : []),
              ...history.map((h) => ({ label: h.undo, icon: ICONS.undo, onSelect: () => void act(() => h.call(doc.id), "Rückgängig gemacht.", h.gone) })),
              "separator" as const,
              { label: "Löschen", icon: ICONS.delete, danger: true, onSelect: () => setConfirmDelete(true) },
            ]}
          />
        </div>
      </div>

      {items.length > 0 && (
        <section aria-label="Zu tun" className="flex flex-col gap-3 rounded-card bg-warning-tint px-5 py-4">
          {items.map((i) => (
            <Note key={i.key} item={i} onEdit={() => setEditing(true)} />
          ))}
        </section>
      )}

      <div className="flex flex-wrap items-start gap-4">
        <div className="min-w-0 flex-[1_1_340px]">
          <Preview key={doc.id} doc={doc} file={file} />
        </div>
        <div className="flex min-w-0 flex-[1_1_280px] flex-col gap-4">
          <Facts
            key={doc.id}
            doc={doc}
            details={details}
            editing={editing}
            onEditing={setEditing}
            onSaved={(fields) => setDetails((d) => d && { ...d, fields, edited: true })}
          />
          {doc.status !== "pending" && (
            <section aria-labelledby={`areas-${doc.id}`} className="flex flex-col gap-2 rounded-card border border-hairline bg-surface px-5 py-4">
              <h3 id={`areas-${doc.id}`} className="text-caption font-bold tracking-wide text-muted uppercase">
                Bereiche
              </h3>
              <div className="flex flex-wrap gap-1.5">
                {w.areas.map((a) => {
                  const on = shownAreas.includes(a.id);
                  return (
                    <Pill key={a.id} active={on} aria-pressed={on} onClick={() => void moveTo(on ? shownAreas.filter((x) => x !== a.id) : [...shownAreas, a.id])}>
                      {a.name}
                    </Pill>
                  );
                })}
                <Pill onClick={w.editAreas}>{w.areas.length ? "Bearbeiten" : "+ Bereich"}</Pill>
              </div>
              {w.areas.length > 0 && (
                <p className="text-meta text-muted">
                  {(pick ? pick.value !== null : doc.area_by_hand) ? (
                    <>
                      Von Hand zugewiesen ·{" "}
                      <button type="button" onClick={() => void moveTo(null)} className="underline hover:text-ink focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent-solid">
                        wieder automatisch
                      </button>
                    </>
                  ) : (
                    "Automatisch zugewiesen"
                  )}
                </p>
              )}
            </section>
          )}
          {related.length > 0 && (
            <section aria-labelledby={`rel-${doc.id}`} className="flex flex-col gap-1 rounded-card border border-hairline bg-surface px-3 py-4">
              <h3 id={`rel-${doc.id}`} className="px-2 text-caption font-bold tracking-wide text-muted uppercase">
                Dazu passend
              </h3>
              <ul className="flex flex-col">
                {related.map((r) => (
                  <li key={r.id}>
                    <button
                      type="button"
                      onClick={() => w.open(r)}
                      className="flex w-full items-center gap-3 rounded-xl px-2 py-1.5 text-left hover:bg-pink-tint/45 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent-solid"
                    >
                      <span className="flex min-w-0 flex-1 flex-col">
                        <span className="truncate font-semibold">{label(r)}</span>
                        <span className="truncate text-meta text-muted">
                          {subtitle(r)} · {r.reason}
                        </span>
                      </span>
                      {r.fields?.total_cents != null && <span className="shrink-0 text-meta font-semibold tabular-nums">{euro(r.fields.total_cents)}</span>}
                    </button>
                  </li>
                ))}
              </ul>
            </section>
          )}
          {history.map((h) => (
            <p key={h.undo} className="flex flex-wrap items-center gap-2 text-meta text-muted">
              <span aria-hidden="true" className="size-2 rounded-full bg-success" />
              {h.text}
              <button
                type="button"
                disabled={busy}
                onClick={() => void act(() => h.call(doc.id), "Rückgängig gemacht.", h.gone)}
                className="font-semibold text-pink-ink underline hover:text-ink focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent-solid"
              >
                {h.undo}
              </button>
            </p>
          ))}
          {details?.text && (
            <details className="uwu-disclosure rounded-card border border-hairline bg-surface">
              <summary className="min-h-11 cursor-pointer px-5 py-3 font-semibold">Erkannter Text</summary>
              <pre className="mx-5 mb-3 max-h-80 overflow-auto rounded-control bg-elevated p-3 text-meta whitespace-pre-wrap">{details.text}</pre>
            </details>
          )}
        </div>
      </div>

      <Dialog
        open={confirmDelete}
        onClose={() => setConfirmDelete(false)}
        title="Dokument löschen?"
        width="sm"
        tone="warning"
        padded
        footer={
          <div className="flex w-full justify-end gap-2">
            <Button onClick={() => setConfirmDelete(false)}>Abbrechen</Button>
            <Button variant="danger" busy={busy} onClick={() => void act(() => api.remove(doc.id), `„${label(doc)}“ in den Papierkorb gelegt.`, true)}>
              In den Papierkorb
            </Button>
          </div>
        }
      >
        „{label(doc)}“ kommt in den Papierkorb. Dort kannst du es 30 Tage lang zurückholen.
      </Dialog>
    </article>
  );
}

function Note({ item, onEdit }: { item: InboxItem; onEdit: () => void }) {
  const text = useItemText(item);
  return (
    <div className="flex flex-wrap items-center gap-x-4 gap-y-2">
      <p className="min-w-56 flex-1">
        <b className="text-warning-ink">{ITEM_BADGE[item.kind]}</b> <span>{text}</span>
      </p>
      <ItemActions item={item} onEdit={onEdit} />
    </div>
  );
}
