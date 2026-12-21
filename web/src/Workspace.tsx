import { Button, Spinner, TabBar } from "@uwusuite/design";
import { Car, Ellipsis, FileText, Inbox as InboxIcon, ScanLine } from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import * as api from "./api";
import { WorkspaceContext, type Workspace as Ctx } from "./context";
import { AreasDialog } from "./dialogs/AreasDialog";
import { ImmichDialog, PairDialog, RevokeDialog } from "./dialogs/Connections";
import { UpdateDialog } from "./dialogs/UpdateDialog";
import { DocumentPanel } from "./document/DocumentPanel";
import { CropDialog } from "./document/CropDialog";
import { RemovePagesDialog } from "./document/RemovePagesDialog";
import { SplitDialog } from "./document/SplitDialog";
import { euro } from "./format";
import { Inbox } from "./inbox/Inbox";
import { Sidebar, type Counts } from "./layout/Sidebar";
import { BulkBar, type BulkActions } from "./list/BulkBar";
import { DocList, type Quick, type Selection } from "./list/DocList";
import {
  addDays,
  deadlines,
  deadlineText,
  groupByMonth,
  inboxItems,
  KINDS,
  kindOf,
  label,
  markItems,
  rowMark,
  today,
  withMains,
  type Deadline,
} from "./model";
import { message, saveBlob, toasts } from "./ui";
import { Trash } from "./views/Trash";
import { Vehicles } from "./views/Vehicles";

export type View =
  | "inbox"
  | "all"
  | "due"
  | "important"
  | "vehicles"
  | "photos"
  | "trash"
  | "more"
  | `kind:${api.Kind}`
  | `area:${string}`;

const PAGES: View[] = ["inbox", "vehicles", "trash", "more"];

// shortcut: ticked-off inbox entries live in this browser only; move to the server if people use several devices.
const DONE_KEY = "uwudocs.inbox.done";
function loadDone(): Set<string> {
  try {
    return new Set(JSON.parse(localStorage.getItem(DONE_KEY) ?? "[]") as string[]);
  } catch {
    return new Set();
  }
}

/** The document id of a `#/d/<id>` deep link, if the hash is one. */
const linkedId = (): string | null => /^#\/d\/([0-9a-f]{64})$/.exec(location.hash)?.[1] ?? null;

const NO_SELECTION: Selection = { ids: new Set(), anchor: null };

export function Workspace({ onLogout }: { onLogout: () => void }) {
  const [view, setView] = useState<View>("all");
  const [query, setQuery] = useState("");
  const [quick, setQuick] = useState<Quick>("all");
  const [all, setAll] = useState<api.Doc[] | null>(null);
  const [hits, setHits] = useState<api.Doc[] | null>(null);
  const [areas, setAreas] = useState<api.Area[]>([]);
  const [immich, setImmich] = useState<api.Immich | null>(null);
  const [intake, setIntake] = useState<number | null>(null);
  const [suggestions, setSuggestions] = useState<api.Suggestion[]>([]);
  // Kept apart from the list, so a search that leaves it out does not close it.
  const [open, setOpen] = useState<{ doc: api.Doc; edit: boolean } | null>(null);
  // The list as it was when the open document was last in it: ticking it off must not lose the way on.
  const [trail, setTrail] = useState<string[]>([]);
  const [selection, setSelection] = useState<Selection>(NO_SELECTION);
  const [removing, setRemoving] = useState<api.Doc | null>(null);
  const [cropping, setCropping] = useState<api.Doc | null>(null);
  const [splitting, setSplitting] = useState<{ doc: api.Doc; cuts: number[] } | null>(null);
  const [link, setLink] = useState<"pair" | "revoke" | "immich" | "update" | null>(null);
  const [updates, setUpdates] = useState<api.Updates | null>(null);
  useEffect(() => {
    // Only the admin gets an answer; nobody misses it otherwise.
    api.updates().then(setUpdates, () => undefined);
  }, []);
  const [editAreas, setEditAreas] = useState(false);
  const [uploading, setUploading] = useState<{ name: string; done: number; total: number } | null>(null);
  const [uploadError, setUploadError] = useState("");
  const [dragging, setDragging] = useState(false);
  const [done, setDone] = useState(loadDone);
  const loadId = useRef(0);
  const allId = useRef(0);
  const uploadBusy = useRef(false);
  const scanInput = useRef<HTMLInputElement>(null);
  // List entry to focus again after Back.
  const backTo = useRef<string | null>(null);

  const fail = useCallback(
    (e: unknown) => {
      if (e instanceof api.ApiError && e.status === 401) return onLogout();
      toasts.show(message(e), { tone: "error" });
    },
    [onLogout],
  );

  const loadAll = useCallback(() => {
    // A slower answer from before (a poll) must not bring back what was just deleted.
    const id = ++allId.current;
    return api
      .documents("")
      .then((d) => {
        if (id === allId.current) setAll(withMains(d));
      })
      .catch(fail);
  }, [fail]);
  // Photos from Immich or the NAS that look like papers. A server without importers answers 404: none.
  const loadSuggestions = useCallback(() => {
    api.suggestions().then(setSuggestions, () => setSuggestions([]));
  }, []);
  const loadHits = useCallback(() => {
    const id = ++loadId.current;
    if (!query.trim()) return setHits(null);
    api
      .documents(query)
      .then((d) => id === loadId.current && setHits(d))
      .catch(fail);
  }, [query, fail]);
  const queryNow = useRef(query);
  useEffect(() => {
    queryNow.current = query;
  }, [query]);
  // After an await or a timer, reload with the query of now, not the one from when it started.
  const reload = useRef(() => {});
  useEffect(() => {
    reload.current = () => {
      loadAll();
      loadHits();
      loadSuggestions();
    };
  }, [loadAll, loadHits, loadSuggestions]);

  useEffect(() => void loadAll(), [loadAll]);
  useEffect(loadSuggestions, [loadSuggestions]);
  // Search as the person types, a moment after the last key.
  useEffect(() => {
    const t = setTimeout(loadHits, query ? 300 : 0);
    return () => clearTimeout(t);
  }, [loadHits, query]);

  const loadImmich = useCallback(() => {
    api.immich().then(setImmich).catch(fail);
  }, [fail]);
  useEffect(loadImmich, [loadImmich]);
  const loadIntake = useCallback(() => {
    api.intakeStatus().then((s) => setIntake(s.connections)).catch(fail);
  }, [fail]);
  useEffect(loadIntake, [loadIntake]);
  const loadAreas = useCallback(() => {
    api.areas().then(setAreas).catch(fail);
  }, [fail]);
  useEffect(loadAreas, [loadAreas]);

  // While the server still reads a document, ask again now and then: the next ask only after the
  // answer, slower the longer it takes (a big pile can take hours), and not while the tab is hidden.
  // Only the list; the search follows once reading is over.
  const pending = all?.some((d) => d.status === "pending");
  const hitsRef = useRef(loadHits);
  useEffect(() => {
    hitsRef.current = loadHits;
  }, [loadHits]);
  useEffect(() => {
    if (!pending) return;
    let live = true;
    let wait = 3000;
    let t: ReturnType<typeof setTimeout>;
    const tick = async () => {
      if (!document.hidden) {
        await loadAll();
        wait = Math.min(wait * 1.5, 30_000);
      }
      if (live) t = setTimeout(tick, wait);
    };
    t = setTimeout(tick, wait);
    return () => {
      live = false;
      clearTimeout(t);
      hitsRef.current();
    };
  }, [pending, loadAll]);

  async function uploadFiles(files: File[]) {
    if (uploadBusy.current) return toasts.show("Bitte warten, bis der Upload fertig ist.", { tone: "info" });
    uploadBusy.current = true;
    setUploadError("");
    for (const [i, file] of files.entries()) {
      setUploading({ name: file.name, done: i, total: files.length });
      try {
        await api.upload(file);
      } catch (e) {
        setUploadError(`${file.name}: ${message(e)}`);
        // The sidebar with the upload button is hidden on phones: tell it where everyone sees it.
        toasts.show(`${file.name}: ${message(e)}`, { tone: "error" });
        break;
      }
    }
    uploadBusy.current = false;
    setUploading(null);
    reload.current();
  }
  const uploadRef = useRef(uploadFiles);
  useEffect(() => {
    uploadRef.current = uploadFiles;
  });

  // Files dropped anywhere on the page; dragged rows carry no files and are left alone.
  useEffect(() => {
    const hasFiles = (e: DragEvent) => e.dataTransfer?.types.includes("Files");
    const over = (e: DragEvent) => {
      if (!hasFiles(e)) return;
      e.preventDefault();
      setDragging(true);
    };
    const leave = (e: DragEvent) => !e.relatedTarget && setDragging(false);
    const drop = (e: DragEvent) => {
      if (!hasFiles(e)) return;
      e.preventDefault();
      setDragging(false);
      const files = Array.from(e.dataTransfer?.files ?? []);
      if (files.length) void uploadRef.current(files);
    };
    addEventListener("dragover", over);
    addEventListener("dragleave", leave);
    addEventListener("drop", drop);
    return () => {
      removeEventListener("dragover", over);
      removeEventListener("dragleave", leave);
      removeEventListener("drop", drop);
    };
  }, []);

  const ack = useCallback((keys: string[]) => {
    setDone((prev) => {
      const next = new Set([...prev, ...keys]);
      localStorage.setItem(DONE_KEY, JSON.stringify([...next].slice(-2000)));
      return next;
    });
  }, []);

  // Through a ref, so the context (and with it every list row) stays the same when the lists reload.
  const lists = useRef({ all, hits });
  useEffect(() => {
    lists.current = { all, hits };
  }, [all, hits]);
  const find = useCallback(
    (id: string) => lists.current.all?.find((d) => d.id === id) ?? lists.current.hits?.find((d) => d.id === id),
    [],
  );
  const openDoc = useCallback((doc: api.Doc, edit = false) => {
    setOpen({ doc, edit });
    scrollTo({ top: 0 });
  }, []);
  const changed = useCallback((gone?: string) => {
    if (gone) setOpen((o) => (o?.doc.id === gone ? null : o));
    reload.current();
  }, []);

  const ctx: Ctx = useMemo(
    () => ({
      areas,
      immich,
      updates,
      intake,
      find,
      open: openDoc,
      split: (doc, cuts) => setSplitting({ doc, cuts }),
      crop: setCropping,
      removePages: setRemoving,
      ack,
      changed,
      fail,
      query: () => queryNow.current,
      connectImmich: () => setLink("immich"),
      editAreas: () => setEditAreas(true),
    }),
    [areas, immich, updates, intake, find, openDoc, ack, changed, fail],
  );

  // Deep link `#/d/<id>` (e.g. from UwUMail) opens that document once it is in the list.
  const [linked, setLinked] = useState(linkedId);
  useEffect(() => {
    const onHash = () => setLinked(linkedId());
    addEventListener("hashchange", onHash);
    return () => removeEventListener("hashchange", onHash);
  }, []);
  useEffect(() => {
    if (!linked || !all) return;
    const doc = all.find((d) => d.id === linked);
    // Syncs from the URL hash, an outside source, once per link.
    // eslint-disable-next-line react-hooks/set-state-in-effect
    if (doc) setOpen({ doc, edit: false });
    else toasts.show("Dokument nicht gefunden.", { tone: "error" });
    setLinked(null);
    // Cleared, so the same link opens it again later.
    history.replaceState(null, "", location.pathname + location.search);
  }, [linked, all]);

  const page = PAGES.includes(view);
  const from = today();
  const items = useMemo(
    () => inboxItems(all ?? [], { done, now: new Date(), immich: !!immich?.connected }),
    [all, done, immich],
  );
  // The fresh copy if it is there (a search hit keeps its page), else the one that was opened.
  const listed = open ? (all?.find((d) => d.id === open.doc.id) ?? null) : null;
  const fresh = open ? (hits?.find((d) => d.id === open.doc.id) ?? listed) : null;
  const selected = open ? (fresh ?? open.doc) : null;
  // Listed once and now gone: the server put it in the bin (split it on its own, sent it to Immich).
  const wasListed = useRef<string | null>(null);
  useEffect(() => {
    if (!open) return;
    if (listed) wasListed.current = open.doc.id;
    else if (all && wasListed.current === open.doc.id) {
      wasListed.current = null;
      setOpen(null);
      toasts.show("Das Dokument wurde aufgeteilt oder liegt jetzt im Papierkorb.", { tone: "info" });
    }
  }, [open, listed, all]);

  useEffect(() => {
    if (selected || !backTo.current) return;
    document.getElementById(`doc-${backTo.current}`)?.focus();
    backTo.current = null;
  }, [selected]);

  const soonest = addDays(from, 30);
  // Every open deadline once; the counts, the "Fristen" view and the rows read from it.
  const allDeadlines = useMemo(() => deadlines(all ?? [], from, done), [all, from, done]);
  const withDeadline = useMemo(() => new Set(allDeadlines.map((d) => d.doc.id)), [allDeadlines]);
  const counts: Counts = useMemo(() => {
    const kinds = new Map<api.Kind, number>();
    for (const d of all ?? []) kinds.set(kindOf(d), (kinds.get(kindOf(d)) ?? 0) + 1);
    return {
      inbox: items.length + suggestions.length,
      due: allDeadlines.filter((d) => d.date <= soonest).length,
      all: all?.length ?? 0,
      important: all?.filter((d) => d.important).length ?? 0,
      photos: all?.filter((d) => d.photos).length ?? 0,
      kinds,
    };
  }, [all, items, suggestions, allDeadlines, soonest]);

  function go(v: View) {
    setView(v);
    setOpen(null);
    setSelection(NO_SELECTION);
    setQuick("all");
  }

  // The list of the current view; typing in the search box alone does not compute it again.
  const searching = !!query.trim();
  const base = useMemo(() => (searching ? hits : all) ?? [], [searching, hits, all]);
  const inView = useMemo(
    () =>
      base.filter((d) => {
        if (view === "important") return d.important;
        if (view === "photos") return !!d.photos;
        if (view === "due") return withDeadline.has(d.id);
        if (view.startsWith("kind:")) return kindOf(d) === view.slice(5);
        if (view.startsWith("area:")) return d.areas.includes(view.slice(5));
        return true;
      }),
    [base, view, withDeadline],
  );
  const shown = useMemo(() => {
    const year = Number(from.slice(0, 4));
    return inView.filter((d) => {
      if (quick === "open") return withDeadline.has(d.id);
      if (quick === "amount") return d.fields?.total_cents != null;
      if (quick === "year") return (d.fields?.date ? Number(d.fields.date.slice(0, 4)) : new Date(d.created_at * 1000).getFullYear()) === year;
      return true;
    });
  }, [inView, quick, withDeadline, from]);
  const due = useMemo(() => (view === "due" ? firstDeadlines(shown, allDeadlines) : null), [view, shown, allDeadlines]);
  const groups = useMemo<[string, api.Doc[]][]>(() => (due ? groupDeadlines(due, from) : groupByMonth(shown)), [due, shown, from]);
  const marked = useMemo(() => markItems(items), [items]);
  const mark = (d: api.Doc) => {
    const dl = due?.get(d.id);
    const main = d.same_purchase ? find(d.same_purchase) : undefined;
    if (main && !dl) return { text: `gehört zu ${label(main)}`, tone: "quiet" as const };
    return dl ? { text: deadlineText(dl), tone: dl.date <= soonest ? ("warn" as const) : ("quiet" as const) } : rowMark(d, from, marked.get(d.id), done, soonest);
  };
  const title =
    view === "due"
      ? "Fristen"
      : view === "important"
        ? "Wichtige Papiere"
        : view === "photos"
          ? "Fotos"
          : view.startsWith("kind:")
            ? KINDS[view.slice(5) as api.Kind]
            : view.startsWith("area:")
              ? (areas.find((a) => a.id === view.slice(5))?.name ?? "Bereich")
              : "Alle Dokumente";
  // Only what is visible: a search or filter that hides a picked one leaves it out of the actions.
  const picked = shown.filter((d) => selection.ids.has(d.id));

  async function exportDocs(docs: api.Doc[], name: string) {
    const ids = docs.slice(0, 200).map((d) => d.id);
    try {
      const { pdf, skipped } = await api.exportPdf(ids);
      saveBlob(pdf, name);
      toasts.show(
        skipped ? `Exportiert. ${skipped} ${skipped === 1 ? "Datei fehlt" : "Dateien fehlen"} darin (kein PDF oder JPEG, oder nicht mehr vorhanden).` : "Exportiert.",
        { tone: skipped ? "info" : "success" },
      );
      if (docs.length > 200) toasts.show("Nur die ersten 200 Dokumente sind in der PDF.", { tone: "info" });
    } catch (e) {
      fail(e);
    }
  }

  /** One call per document; stops at the first error and loads again either way. */
  async function each(docs: api.Doc[], call: (d: api.Doc) => Promise<unknown>, done: string, after?: () => void) {
    try {
      for (const d of docs) await call(d);
      toasts.show(done, { tone: "success" });
      after?.();
    } catch (e) {
      fail(e);
    } finally {
      reload.current();
    }
  }
  const n = (k: number) => (k === 1 ? "1 Dokument" : `${k} Dokumente`);
  const bulk: BulkActions = {
    area: (area, on) =>
      each(
        picked,
        (d) => api.setAreas(d.id, on ? [...new Set([...d.areas, area])] : d.areas.filter((a) => a !== area)),
        `${n(picked.length)} ${on ? "zugewiesen" : "herausgenommen"}.`,
      ),
    kind: (kind) =>
      each(picked, async (d) => api.saveFields(d.id, { ...(await api.details(d.id)).fields, kind }), `${n(picked.length)}: ${KINDS[kind]}.`),
    important: (on) => each(picked, (d) => api.setImportant(d.id, on), on ? "Als wichtig markiert." : "Nicht mehr wichtig."),
    export: () => exportDocs(picked, "UwUDocs-Auswahl.pdf"),
    remove: () =>
      each(picked, (d) => api.remove(d.id), `${n(picked.length)} in den Papierkorb gelegt.`, () => {
        if (open && picked.some((d) => d.id === open.doc.id)) setOpen(null);
        setSelection(NO_SELECTION);
      }),
  };
  const assign = (area: string, ids: string[]) => {
    const docs = (all ?? []).filter((d) => ids.includes(d.id) && !d.areas.includes(area));
    const name = areas.find((a) => a.id === area)?.name ?? "Bereich";
    if (!docs.length) return toasts.show(`Schon in „${name}“.`, { tone: "info" });
    void each(docs, (d) => api.setAreas(d.id, [...d.areas, area]), `${n(docs.length)} nach „${name}“.`);
  };

  // The documents in the order of the view, for going on to the next one.
  const order = useMemo(
    () => (view === "inbox" ? [...new Set(items.map((i) => i.doc.id))] : page ? [] : groups.flatMap(([, docs]) => docs.map((d) => d.id))),
    [view, items, page, groups],
  );
  const openId = open?.doc.id;
  if (openId && order.includes(openId) && order !== trail) setTrail(order);
  const way = trail.includes(openId ?? "") ? trail.filter((id) => id === openId || order.includes(id)) : [];
  const at = way.indexOf(openId ?? "");
  const step = (by: 1 | -1) => {
    const next = all?.find((d) => d.id === way[at + by]) ?? hits?.find((d) => d.id === way[at + by]);
    if (!next) return;
    openDoc(next);
    // The list beside it follows.
    document.getElementById(`doc-${next.id}`)?.scrollIntoView({ block: "nearest" });
  };
  const stepNow = useRef(step);
  useEffect(() => {
    stepNow.current = step;
  });
  useEffect(() => {
    if (!openId) return;
    const onKey = (e: KeyboardEvent) => {
      const by = e.key.toLowerCase() === "j" ? 1 : e.key.toLowerCase() === "k" ? -1 : 0;
      if (!by || e.ctrlKey || e.metaKey || e.altKey || e.defaultPrevented) return;
      if ((e.target as HTMLElement).closest("input, textarea, select, [contenteditable], [role=dialog], [role=menu]") || document.querySelector("dialog[open], [role=dialog]")) return;
      e.preventDefault();
      stepNow.current(by);
    };
    addEventListener("keydown", onKey);
    return () => removeEventListener("keydown", onKey);
  }, [openId]);

  const close = () => {
    if (open) backTo.current = open.doc.id;
    setOpen(null);
  };
  const upload = { onFiles: (f: File[]) => void uploadFiles(f), uploading, error: uploadError };
  const panel = selected && (
    <DocumentPanel
      key={selected.id}
      doc={selected}
      items={items.filter((i) => i.doc.id === selected.id)}
      edit={open?.edit ?? false}
      backLabel={view === "inbox" ? "Eingang" : view === "vehicles" ? "Fahrzeuge" : view === "more" || view === "trash" ? "Zurück" : title}
      backAlways={page}
      onClose={close}
      around={way.length > 1 ? { at, of: way.length, step } : null}
    />
  );
  const tab = view === "inbox" ? "inbox" : view === "vehicles" ? "vehicles" : view === "all" ? "docs" : "more";
  const soon = allDeadlines.slice(0, 2);

  let content;
  if (!all) content = <div className="grid flex-1 place-items-center"><Spinner /></div>;
  else if (page && selected) content = <div className="min-w-0 flex-1 md:overflow-y-auto">{panel}</div>;
  else if (view === "inbox") content = <div className="min-w-0 flex-1 md:overflow-y-auto"><Inbox items={items} docs={all} suggestions={suggestions} /></div>;
  else if (view === "vehicles") content = <div className="min-w-0 flex-1 md:overflow-y-auto"><Vehicles docs={all} /></div>;
  else if (view === "trash") content = <div className="min-w-0 flex-1 md:overflow-y-auto"><Trash /></div>;
  else if (view === "more")
    content = (
      <Sidebar
        view={view}
        onView={go}
        counts={counts}
        upload={upload}
        onAssign={assign}
        onLink={setLink}
        onLogout={() => void api.logout().catch(() => undefined).finally(onLogout)}
        className="min-h-dvh w-full pb-28"
      />
    );
  else
    content = (
      <div className="flex min-w-0 flex-1 md:min-h-0">
        <div
          className={`relative min-h-0 w-full flex-col gap-3 px-4 pt-5 ${picked.length ? "max-md:pb-80" : "pb-28"} md:bg-surface md:pb-0 lg:w-[400px] lg:min-w-80 lg:shrink lg:border-r lg:border-hairline ${selected ? "hidden lg:flex" : "flex"}`}
        >
          <DocList
            title={title}
            actions={
              view === "important" &&
              inView.length > 0 && (
                <Button size="sm" variant="secondary" onClick={() => void exportDocs(inView, "Notfallmappe.pdf")}>
                  Als Notfallmappe exportieren
                </Button>
              )
            }
            top={
              view === "all" &&
              !query &&
              soon.length > 0 && (
                <section aria-labelledby="soon" className="flex flex-col gap-2 md:hidden">
                  <h2 id="soon" className="mx-1 mt-2 text-caption font-bold tracking-wide text-muted uppercase">
                    Zu erledigen
                  </h2>
                  <ul className="flex gap-2.5">
                    {soon.map((d) => (
                      <li key={d.doc.id + d.what} className="min-w-0 flex-1">
                        <button type="button" onClick={() => openDoc(d.doc)} className="flex w-full flex-col rounded-card bg-warning-tint p-3 text-left focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent-solid">
                          <b className="text-warning-ink">{deadlineText(d)}</b>
                          <span className="truncate">
                            {label(d.doc)}
                            {d.doc.fields?.total_cents != null && ` · ${euro(d.doc.fields.total_cents)}`}
                          </span>
                        </button>
                      </li>
                    ))}
                  </ul>
                </section>
              )
            }
            query={query}
            onQuery={setQuery}
            quick={quick}
            onQuick={setQuick}
            groups={groups}
            mark={mark}
            openId={selected?.id ?? null}
            onOpen={(d) => openDoc(d)}
            selection={selection}
            onSelection={setSelection}
            empty={query ? "Kein Dokument passt zu allen Suchwörtern und Filtern." : all.length ? "Hier liegt nichts." : "Zieh eine PDF oder ein Foto hierher, oder lege es über „Hochladen“ ab."}
          />
          {picked.length > 0 && (
            <div className="z-40 max-md:fixed max-md:right-[calc(env(safe-area-inset-right,0px)+0.75rem)] max-md:bottom-24 max-md:left-[calc(env(safe-area-inset-left,0px)+0.75rem)] md:sticky md:bottom-3">
              <BulkBar docs={picked} run={bulk} onClear={() => setSelection(NO_SELECTION)} />
            </div>
          )}
        </div>
        <div className={`min-w-0 flex-1 md:overflow-y-auto ${selected ? "" : "hidden lg:grid lg:place-items-center"}`}>
          {panel || <p className="text-muted">Wähle links ein Dokument.</p>}
        </div>
      </div>
    );

  return (
    <WorkspaceContext.Provider value={ctx}>
      {/* viewport-fit=cover: in landscape the notch sits beside the content. */}
      <div className="flex min-h-dvh bg-canvas pr-[env(safe-area-inset-right,0px)] pl-[env(safe-area-inset-left,0px)] md:h-dvh">
        <Sidebar
          view={view}
          onView={go}
          counts={counts}
          upload={upload}
          onAssign={assign}
          onLink={setLink}
          onLogout={() => void api.logout().catch(() => undefined).finally(onLogout)}
          className="hidden w-64 shrink-0 overflow-y-auto md:flex"
        />
        <main className="flex min-w-0 flex-1 md:border-l md:border-hairline">{content}</main>
      </div>
      <p role="status" className="sr-only">
        {all === null ? "" : `${shown.length} ${shown.length === 1 ? "Dokument" : "Dokumente"}`}
      </p>
      <TabBar
        platform="ios"
        label="Bereiche der App"
        className="fixed! md:hidden"
        tabs={[
          { id: "inbox", label: "Eingang", icon: InboxIcon, badge: items.length + suggestions.length },
          { id: "docs", label: "Ablage", icon: FileText },
          { id: "scan", label: "Scannen", icon: ScanLine },
          { id: "vehicles", label: "Autos", icon: Car },
          { id: "more", label: "Mehr", icon: Ellipsis },
        ]}
        value={tab}
        onChange={(id) => {
          if (id === "scan") return scanInput.current?.click();
          go(id === "docs" ? "all" : (id as View));
        }}
      />
      <input
        ref={scanInput}
        type="file"
        accept="application/pdf,image/*,.zip,.dcm,.dicom,.xml,.json"
        multiple
        hidden
        onChange={(e) => {
          const files = Array.from(e.target.files ?? []);
          e.target.value = "";
          if (files.length) void uploadFiles(files);
        }}
      />
      {dragging && (
        <div className="pointer-events-none fixed inset-3 z-50 grid place-items-center rounded-card border-2 border-dashed border-accent bg-accent-tint/70 text-lg font-bold text-accent-ink">
          Loslassen zum Hochladen
        </div>
      )}
      {removing && (
        <RemovePagesDialog
          doc={removing}
          onClose={() => setRemoving(null)}
          onDone={(count) => {
            const id = removing.id;
            setRemoving(null);
            toasts.show(`${count === 1 ? "1 Seite" : `${count} Seiten`} entfernt. Das Original liegt im Papierkorb.`, {
              tone: "success",
              action: { label: "Rückgängig", run: () => void api.undo(id, "pages").then(() => reload.current(), fail) },
            });
            reload.current();
          }}
          onError={fail}
        />
      )}
      {cropping && (
        <CropDialog
          doc={cropping}
          onClose={() => setCropping(null)}
          onDone={() => {
            const id = cropping.id;
            setCropping(null);
            toasts.show("Zugeschnitten. Der Text wird neu gelesen.", {
              tone: "success",
              action: { label: "Rückgängig", run: () => void api.uncrop(id).then(() => changed(), fail) },
            });
            changed();
          }}
          onError={fail}
        />
      )}
      {splitting && (
        <SplitDialog
          doc={splitting.doc}
          initial={splitting.cuts}
          onClose={() => setSplitting(null)}
          onDone={(parts) => {
            const id = splitting.doc.id;
            setSplitting(null);
            toasts.show(`In ${parts} Dokumente aufgeteilt. Das Original liegt im Papierkorb.`, { tone: "success" });
            changed(id);
          }}
          onError={fail}
        />
      )}
      {editAreas && (
        <AreasDialog
          areas={areas}
          onClose={() => setEditAreas(false)}
          onSaved={() => {
            setEditAreas(false);
            loadAreas();
            // The server sorts again in the background.
            setTimeout(() => reload.current(), 1500);
          }}
          onError={fail}
        />
      )}
      {link === "pair" && (
        <PairDialog
          onClose={() => {
            setLink(null);
            loadIntake();
          }}
          onError={fail}
        />
      )}
      {link === "revoke" && (
        <RevokeDialog
          onClose={() => {
            setLink(null);
            loadIntake();
          }}
          onError={fail}
        />
      )}
      {link === "update" && updates && <UpdateDialog updates={updates} onChange={setUpdates} onClose={() => setLink(null)} />}
      {link === "immich" && (
        <ImmichDialog
          current={immich}
          onClose={() => setLink(null)}
          onSaved={() => {
            setLink(null);
            loadImmich();
            setTimeout(() => reload.current(), 3000);
          }}
          onError={fail}
        />
      )}
    </WorkspaceContext.Provider>
  );
}

/** Each of these documents once, at its next deadline, in deadline order. */
function firstDeadlines(docs: api.Doc[], all: Deadline[]) {
  // The shown copy: a search hit carries its page.
  const byId = new Map(docs.map((d) => [d.id, d]));
  const out = new Map<string, Deadline>();
  for (const d of all) {
    const doc = byId.get(d.doc.id);
    if (doc && !out.has(doc.id)) out.set(doc.id, { ...d, doc });
  }
  return out;
}

function groupDeadlines(due: Map<string, Deadline>, from: string): [string, api.Doc[]][] {
  const groups: [string, api.Doc[]][] = [
    ["Überfällig", []],
    ["Nächste 7 Tage", []],
    ["Nächste 30 Tage", []],
    ["Später", []],
  ];
  const week = addDays(from, 7);
  const month = addDays(from, 30);
  for (const d of due.values()) groups[d.late ? 0 : d.date <= week ? 1 : d.date <= month ? 2 : 3]![1].push(d.doc);
  return groups.filter(([, docs]) => docs.length);
}
