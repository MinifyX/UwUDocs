import {
  Button,
  Dialog,
  EmptyState,
  Field,
  Fingerprint,
  Hint,
  ICONS,
  IconButton,
  Pill,
  Menu,
  PasswordInput,
  SecretField,
  Select,
  Spinner,
  Tag,
  TextInput,
  Toaster,
  UploadButton,
  Wordmark,
  createToasts,
  useAppearance,
} from "@uwusuite/design";
import { useCallback, useEffect, useRef, useState, type FormEvent, type ReactNode } from "react";
import * as api from "./api";
import * as search from "./search";
import { euro, euroInput, isoToDe, keepTouched, pairingCode, parseEuro } from "./format";
import { cars, costs, upcoming, type Car } from "./vehicles";

const toasts = createToasts();
const message = (e: unknown) => (e instanceof Error ? e.message : String(e));

type Phase = "connecting" | "auth" | "docs" | { error: string } | { changed: string; pinned: string };

export function App() {
  useAppearance({ theme: "system" });
  const [phase, setPhase] = useState<Phase>("connecting");

  const connect = useCallback(() => {
    api
      .connect()
      .then((c) =>
        setPhase(c.state === "changed" ? { changed: c.key, pinned: c.pinned } : api.loggedIn() ? "docs" : "auth"),
      )
      .catch((e: unknown) => setPhase({ error: message(e) }));
  }, []);
  useEffect(connect, [connect]);

  let body: ReactNode;
  if (phase === "connecting") body = <Spinner />;
  else if (phase === "auth") body = <Auth onDone={() => setPhase("docs")} />;
  else if (phase === "docs") body = <Documents onLogout={() => setPhase("auth")} />;
  else if ("error" in phase)
    body = (
      <section className="mx-auto flex w-full max-w-md flex-col gap-4 pt-12">
        <Wordmark product="Docs" className="text-2xl" />
        <Hint tone="danger">{phase.error}</Hint>
        <Button
          variant="primary"
          onClick={() => {
            setPhase("connecting");
            connect();
          }}
        >
          Erneut versuchen
        </Button>
      </section>
    );
  else
    body = (
      <KeyChanged
        current={phase.changed}
        onAccept={() => {
          api.acceptKey(phase.changed);
          setPhase("auth");
        }}
      />
    );
  return (
    <>
      {/* With documents open, the page fits the window on large screens and the columns scroll. */}
      <main
        className={`flex min-h-dvh w-full flex-col gap-6 px-4 py-5 sm:px-6 ${phase === "docs" ? "lg:h-dvh lg:min-h-0" : ""}`}
      >
        {body}
      </main>
      <Toaster store={toasts} />
    </>
  );
}

function KeyChanged({ current, onAccept }: { current: string; onAccept: () => void }) {
  return (
    <section className="mx-auto flex max-w-lg flex-col gap-4 pt-12">
      <Wordmark product="Docs" className="text-2xl" />
      <Hint tone="danger">
        Der Schlüssel des Servers hat sich geändert. Das kann ein Angriff sein. Nimm den neuen Schlüssel nur an, wenn du
        den Server selbst neu aufgesetzt hast.
      </Hint>
      <Fingerprint value={current} state="changed" caption="Neuer Server-Schlüssel" />
      <Button variant="danger" onClick={onAccept}>
        Neuen Schlüssel annehmen
      </Button>
    </section>
  );
}

type AuthMode = "login" | "setup" | "recover";

function Auth({ onDone }: { onDone: () => void }) {
  const [mode, setMode] = useState<AuthMode>("login");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [recoveryKey, setRecoveryKey] = useState("");
  const [f, setF] = useState({
    name: "",
    password: "",
    repeat: "",
    code: "",
    key: "",
  });
  const set = (k: keyof typeof f) => (e: { target: { value: string } }) => setF({ ...f, [k]: e.target.value });

  async function submit(e: FormEvent) {
    e.preventDefault();
    setError("");
    if (mode !== "login" && f.password !== f.repeat) return setError("Die Passwörter stimmen nicht überein.");
    setBusy(true);
    try {
      if (mode === "login") {
        await api.login(f.name, f.password);
        onDone();
      } else if (mode === "recover") {
        await api.recover(f.name, f.key, f.password);
        onDone();
      } else {
        setRecoveryKey(await api.setup(f.name, f.password, f.code));
      }
    } catch (e) {
      setError(message(e));
    } finally {
      setBusy(false);
    }
  }

  if (recoveryKey)
    return (
      <section className="mx-auto flex w-full max-w-md flex-col gap-4 pt-12">
        <Wordmark product="Docs" className="text-2xl" />
        <h1 className="text-xl font-bold">Dein Wiederherstellungsschlüssel</h1>
        <Hint tone="warning">
          Er wird nur dieses eine Mal angezeigt. Ohne Passwort und ohne diesen Schlüssel sind deine Dokumente verloren,
          auch für den Server. Speichere ihn in deinem Passwort-Manager oder drucke ihn aus.
        </Hint>
        <SecretField value={recoveryKey} label="Wiederherstellungsschlüssel" />
        <Button
          variant="primary"
          busy={busy}
          onClick={() => {
            setBusy(true);
            api
              .login(f.name, f.password)
              .then(onDone)
              .catch((e: unknown) => {
                setBusy(false);
                setRecoveryKey("");
                setMode("login");
                setError(message(e));
              });
          }}
        >
          Gespeichert, weiter
        </Button>
      </section>
    );

  const titles: Record<AuthMode, string> = {
    login: "Anmelden",
    setup: "Erstes Konto einrichten",
    recover: "Passwort mit Wiederherstellungsschlüssel neu setzen",
  };
  const newPassword = mode === "login" ? "Passwort" : "Neues Passwort";
  return (
    <form onSubmit={submit} className="mx-auto flex w-full max-w-md flex-col gap-4 pt-12">
      <Wordmark product="Docs" className="text-2xl" />
      <h1 className="text-xl font-bold">{titles[mode]}</h1>
      {mode === "setup" && (
        <Hint>
          Den Einrichtungscode schreibt der Server in sein Log, solange es noch kein Konto gibt:{" "}
          <code>docker logs uwudocs | grep &quot;setup code&quot;</code>
        </Hint>
      )}
      <Field label="Name">
        {(id) => <TextInput id={id} required autoComplete="username" value={f.name} onChange={set("name")} />}
      </Field>
      {mode === "recover" && (
        <Field label="Wiederherstellungsschlüssel">
          {(id) => (
            <TextInput id={id} required autoComplete="off" spellCheck={false} value={f.key} onChange={set("key")} />
          )}
        </Field>
      )}
      <Field label={newPassword}>
        {(id) => (
          <PasswordInput
            id={id}
            required
            autoComplete={mode === "login" ? "current-password" : "new-password"}
            value={f.password}
            onChange={set("password")}
          />
        )}
      </Field>
      {mode !== "login" && (
        <Field label={`${newPassword} wiederholen`}>
          {(id) => (
            <PasswordInput id={id} required autoComplete="new-password" value={f.repeat} onChange={set("repeat")} />
          )}
        </Field>
      )}
      {mode === "setup" && (
        <Field label="Einrichtungscode">
          {(id) => (
            <TextInput id={id} required autoComplete="off" spellCheck={false} value={f.code} onChange={set("code")} />
          )}
        </Field>
      )}
      {error && <Hint tone="danger">{error}</Hint>}
      <Button type="submit" variant="primary" busy={busy}>
        {mode === "login" ? "Anmelden" : mode === "setup" ? "Konto anlegen" : "Passwort setzen"}
      </Button>
      <div className="flex flex-wrap gap-2">
        {(["login", "recover", "setup"] as const)
          .filter((m) => m !== mode)
          .map((m) => (
            <Button
              key={m}
              variant="ghost"
              size="sm"
              onClick={() => {
                setError("");
                setMode(m);
              }}
            >
              {m === "login"
                ? "Zurück zur Anmeldung"
                : m === "recover"
                  ? "Passwort vergessen?"
                  : "Erstes Konto einrichten"}
            </Button>
          ))}
      </div>
    </form>
  );
}

const KINDS: Record<api.Kind, string> = {
  medical_invoice: "Arztrechnung",
  medical_report: "Arzt-Unterlagen",
  invoice: "Rechnung",
  payslip: "Lohnabrechnung",
  tax: "Steuer",
  contract: "Vertrag & Vollmacht",
  insurance: "Versicherung",
  certificate: "Bescheinigung",
  vehicle: "Fahrzeug",
  other: "Sonstiges",
};

// Opened in a tab only as types the browser shows without running anything; the rest is saved.
// A blob URL has this page's origin, so an HTML or SVG document must never be opened inline.
const INLINE_TYPES = ["application/pdf", "image/png", "image/jpeg", "image/gif", "image/webp", "text/plain"];

function Documents({ onLogout }: { onLogout: () => void }) {
  const [query, setQuery] = useState("");
  const [docs, setDocs] = useState<api.Doc[] | null>(null);
  // Kept apart from the list, so a search that leaves it out does not close it.
  const [open, setOpen] = useState<api.Doc | null>(null);
  const [kind, setKind] = useState<api.Kind | "all">("all");
  const [areas, setAreas] = useState<api.Area[]>([]);
  // "all", "none" (in no area) or an area id.
  const [area, setArea] = useState("all");
  const [editAreas, setEditAreas] = useState(false);
  const [link, setLink] = useState<"pair" | "revoke" | "immich" | null>(null);
  const [immich, setImmich] = useState<api.Immich | null>(null);
  const [view, setView] = useState<"vehicles" | "due" | "trash" | null>(null);
  const [uploading, setUploading] = useState<{
    name: string;
    done: number;
    total: number;
  } | null>(null);
  const [uploadError, setUploadError] = useState("");
  const [dragging, setDragging] = useState(false);
  const loadId = useRef(0);
  const searchRef = useRef<HTMLInputElement>(null);
  const queryChips = search.chips(query, areas);
  const uploadBusy = useRef(false);
  // List entry to focus again after Back.
  const backTo = useRef<string | null>(null);

  const fail = useCallback(
    (e: unknown) => {
      if (e instanceof api.ApiError && e.status === 401) return onLogout();
      toasts.show(message(e), { tone: "error" });
    },
    [onLogout],
  );

  const load = useCallback(() => {
    const id = ++loadId.current;
    api
      .documents(query)
      .then((d) => id === loadId.current && setDocs(d))
      .catch(fail);
  }, [query, fail]);
  // After an await or a timer, reload with the query of now, not the one from when it started.
  const loadRef = useRef(load);
  useEffect(() => {
    loadRef.current = load;
  }, [load]);

  const loadImmich = useCallback(() => {
    api.immich().then(setImmich).catch(fail);
  }, [fail]);
  useEffect(loadImmich, [loadImmich]);

  const loadAreas = useCallback(() => {
    api.areas().then(setAreas).catch(fail);
  }, [fail]);
  useEffect(loadAreas, [loadAreas]);

  // Search as the person types, a moment after the last key.
  useEffect(() => {
    const t = setTimeout(load, query ? 300 : 0);
    return () => clearTimeout(t);
  }, [load, query]);

  // While the server still reads a document, ask again now and then.
  const pending = docs?.some((d) => d.status === "pending");
  useEffect(() => {
    if (!pending) return;
    const t = setInterval(load, 3000);
    return () => clearInterval(t);
  }, [pending, load]);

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
        break;
      }
    }
    uploadBusy.current = false;
    setUploading(null);
    loadRef.current();
  }

  // Files dropped anywhere on the page.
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
      if (files.length) void uploadFiles(files);
    };
    window.addEventListener("dragover", over);
    window.addEventListener("dragleave", leave);
    window.addEventListener("drop", drop);
    return () => {
      window.removeEventListener("dragover", over);
      window.removeEventListener("dragleave", leave);
      window.removeEventListener("drop", drop);
    };
  });

  // Areas removed since do not count; without any the document is in "none".
  const areasOf = (d: api.Doc) => {
    const mine = (d.areas ?? []).filter((id) => areas.some((a) => a.id === id));
    return mine.length ? mine : ["none"];
  };
  const areaCounts = new Map<string, number>([["all", docs?.length ?? 0]]);
  for (const d of docs ?? []) for (const a of areasOf(d)) areaCounts.set(a, (areaCounts.get(a) ?? 0) + 1);
  // A filter whose button is gone (area removed, nothing left after a search) falls back to all.
  const activeArea = areas.length && areaCounts.get(area) ? area : "all";
  const inArea = (docs ?? []).filter((d) => activeArea === "all" || areasOf(d).includes(activeArea));
  const counts = new Map<api.Kind | "all", number>([["all", inArea.length]]);
  for (const d of inArea) {
    const k = d.fields?.kind ?? "other";
    counts.set(k, (counts.get(k) ?? 0) + 1);
  }
  const activeKind = counts.get(kind) ? kind : "all";
  const shown = inArea.filter((d) => activeKind === "all" || (d.fields?.kind ?? "other") === activeKind);
  const groups = groupByMonth(shown);
  // The fresh copy from the list if it is there, else the one that was opened.
  const selected = docs?.find((d) => d.id === open?.id) ?? open;

  // Deep link `#/d/<id>` (e.g. from UwUMail) opens that document once it is in the list.
  const [linked, setLinked] = useState(linkedId);
  useEffect(() => {
    const onHash = () => setLinked(linkedId());
    addEventListener("hashchange", onHash);
    return () => removeEventListener("hashchange", onHash);
  }, []);
  useEffect(() => {
    if (!linked || !docs) return;
    const doc = docs.find((d) => d.id === linked);
    // A search may hide it: wait until the list is unfiltered before saying it is gone.
    if (!doc && query) return;
    // Syncs from the URL hash, an outside source, once per link.
    // eslint-disable-next-line react-hooks/set-state-in-effect
    if (doc) setOpen(doc);
    else toasts.show("Dokument nicht gefunden.", { tone: "error" });
    setLinked(null);
    // Cleared, so the same link opens it again later.
    history.replaceState(null, "", location.pathname + location.search);
  }, [linked, docs, query]);
  const reading = shown.filter((d) => d.status === "pending").length;

  useEffect(() => {
    if (selected || !backTo.current) return;
    document.getElementById(`doc-${backTo.current}`)?.focus();
    backTo.current = null;
  }, [selected]);

  return (
    <>
      <header className="flex flex-wrap items-center gap-3">
        <Wordmark product="Docs" className="text-xl" />
        <div className="flex min-w-[200px] flex-1 items-center gap-2">
          <TextInput
            ref={searchRef}
            type="search"
            aria-label="Suchen"
            aria-describedby={queryChips.length ? "search-chips" : undefined}
            placeholder="Suchen, z. B. telekom art:rechnung jahr:2025"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            className="w-full"
          />
          <SearchMenus
            onAdd={(term, block) => {
              setQuery((q) => (block ? search.addBlock(q, term) : search.append(q, term)));
              searchRef.current?.focus();
            }}
          />
        </div>
        <UploadButton
          multiple
          onFiles={(files) => void uploadFiles(files)}
          status={uploading ? "uploading" : uploadError ? "error" : "idle"}
          fileName={uploading?.name}
          progress={uploading ? uploading.done / uploading.total : undefined}
          error={uploadError}
          label="Dokument ablegen"
        />
        <Menu
          align="end"
          label="Übersichten"
          trigger={(p) => <IconButton icon={ICONS.more} label="Übersichten" {...p} onClick={p.toggle} />}
          items={[
            { label: "Fahrzeuge", icon: ICONS.card, onSelect: () => setView("vehicles") },
            { label: "Fristen", icon: ICONS.reminder, onSelect: () => setView("due") },
            { label: "Papierkorb", icon: ICONS.delete, onSelect: () => setView("trash") },
          ]}
        />
        <Menu
          align="end"
          label="Verbindungen"
          trigger={(p) => <IconButton icon={ICONS.connect} label="Verbindungen" {...p} onClick={p.toggle} />}
          items={[
            { label: "Mit UwUMail verbinden", icon: ICONS.mail, onSelect: () => setLink("pair") },
            {
              label: immich?.connected ? "Immich-Verbindung" : "Mit Immich verbinden",
              icon: ICONS.image,
              onSelect: () => setLink("immich"),
            },
            { label: "Verbindungen trennen", icon: ICONS.disconnect, danger: true, onSelect: () => setLink("revoke") },
          ]}
        />
        <IconButton
          icon={ICONS.signOut}
          label="Abmelden"
          onClick={() =>
            void api
              .logout()
              .catch(() => undefined)
              .finally(onLogout)
          }
        />
      </header>
      {queryChips.length > 0 && (
        <ul id="search-chips" aria-label="Aktive Suchfilter" className="-mt-1 flex flex-wrap gap-2">
          {queryChips.map((c) => (
            <li key={c.term.from}>
              <button
                type="button"
                onClick={() => setQuery((q) => search.without(q, c.term))}
                aria-label={`${c.label} entfernen`}
                className="inline-flex items-center gap-1 rounded-full bg-accent-tint px-3 py-1 text-meta font-semibold text-accent-ink hover:bg-accent-tint/70 focus-visible:outline-2 focus-visible:outline-accent"
              >
                {c.label}
                <span aria-hidden="true">×</span>
              </button>
            </li>
          ))}
        </ul>
      )}
      {dragging && (
        <div className="pointer-events-none fixed inset-3 z-50 grid place-items-center rounded-card border-2 border-dashed border-accent bg-accent-tint/70 text-lg font-bold text-accent-ink">
          Loslassen zum Hochladen
        </div>
      )}
      <p role="status" className="sr-only">
        {docs === null
          ? ""
          : shown.length === 0
            ? query || docs.length
              ? "Nichts gefunden"
              : "Noch keine Dokumente"
            : `${shown.length} ${shown.length === 1 ? "Dokument" : "Dokumente"}${reading ? `, ${reading} werden noch gelesen` : ""}`}
      </p>
      {docs === null ? (
        <Spinner />
      ) : docs.length === 0 && !selected ? (
        <EmptyState
          title={query ? "Nichts gefunden" : "Noch keine Dokumente"}
          body={
            query
              ? "Kein Dokument passt zu allen Suchwörtern und Filtern."
              : "Zieh eine PDF oder ein Foto hierher, oder lege es oben ab."
          }
        />
      ) : (
        <div className="grid min-h-0 flex-1 gap-4 lg:grid-cols-[minmax(340px,1fr)_2fr] 2xl:grid-cols-[minmax(420px,1fr)_3fr]">
          {/* On small screens the list and the open document take turns. */}
          <section
            aria-label="Dokumente"
            className={`flex min-h-0 min-w-0 flex-col gap-3 ${selected ? "max-lg:hidden" : ""}`}
          >
            <div role="group" aria-label="Nach Bereich filtern" className="flex flex-wrap items-center gap-2">
              {areas.length > 0 &&
                [{ id: "all", name: "Alle Bereiche" }, ...areas, { id: "none", name: "Ohne Bereich" }]
                  .filter((a) => a.id === "all" || areaCounts.get(a.id))
                  .map((a) => (
                    <Button
                      key={a.id}
                      size="sm"
                      variant={activeArea === a.id ? "secondary" : "ghost"}
                      aria-pressed={activeArea === a.id}
                      onClick={() => setArea(a.id)}
                    >
                      {a.name} <span className="tabular-nums opacity-70">{areaCounts.get(a.id) ?? 0}</span>
                    </Button>
                  ))}
              <Button size="sm" variant="ghost" icon={ICONS.folder} onClick={() => setEditAreas(true)}>
                {areas.length ? "Bereiche bearbeiten" : "Bereiche anlegen"}
              </Button>
            </div>
            <div role="group" aria-label="Nach Art filtern" className="flex flex-wrap gap-2">
              {(["all", ...Object.keys(KINDS)] as const)
                .filter((k) => counts.get(k as api.Kind | "all"))
                .map((k) => (
                  <Button
                    key={k}
                    size="sm"
                    variant={activeKind === k ? "primary" : "ghost"}
                    aria-pressed={activeKind === k}
                    onClick={() => setKind(k as api.Kind | "all")}
                  >
                    {k === "all" ? "Alle" : KINDS[k as api.Kind]}{" "}
                    <span className="tabular-nums opacity-70">{counts.get(k as api.Kind | "all")}</span>
                  </Button>
                ))}
            </div>
            <div className="flex min-h-0 flex-col gap-4 pb-2 lg:flex-1 lg:overflow-y-auto">
              {groups.map(([month, items]) => (
                <section key={month} aria-label={month}>
                  <h2 className="mb-1 px-1 text-meta font-semibold text-muted">{month}</h2>
                  <ul className="flex flex-col divide-y divide-hairline rounded-card border border-hairline bg-surface">
                    {items.map((d) => (
                      <li key={d.id}>
                        <button
                          type="button"
                          id={`doc-${d.id}`}
                          aria-current={d.id === selected?.id || undefined}
                          onClick={() => setOpen(d)}
                          className="flex w-full items-center gap-3 px-3 py-2.5 text-left hover:bg-elevated focus-visible:outline-2 focus-visible:outline-accent aria-[current=true]:bg-accent-tint"
                        >
                          <span className="flex min-w-0 flex-1 flex-col">
                            <span className="truncate font-semibold">{label(d)}</span>
                            <span className="truncate text-meta text-muted">{subtitle(d)}</span>
                            {d.match && (
                              <span className="truncate text-meta">
                                Gefunden: <mark className="rounded bg-accent-tint px-1 text-ink">{d.match}</mark>
                              </span>
                            )}
                          </span>
                          <span className="flex shrink-0 flex-col items-end gap-1">
                            {d.fields?.total_cents != null && (
                              <span className="tabular-nums text-meta font-semibold">{euro(d.fields.total_cents)}</span>
                            )}
                            <span className="flex flex-wrap justify-end gap-1">
                              {activeArea === "all" &&
                                areas
                                  .filter((a) => d.areas?.includes(a.id))
                                  .map((a) => <Tag key={a.id}>{a.name}</Tag>)}
                              {d.status === "pending" && <Tag>wird gelesen</Tag>}
                              {d.status === "unreadable" && <Tag tone="warning">nicht lesbar</Tag>}
                              {d.quality.length > 0 && <Tag tone="warning">schlechte Qualität</Tag>}
                              {d.duplicate_of && <Tag tone="warning">doppelt</Tag>}
                              {d.merge_with && <Tag>zusammenführen?</Tag>}
                              {(d.split_at?.length ?? 0) > 0 && <Tag>aufteilen?</Tag>}
                              {d.photos && (
                                <Tag tone={d.photos.error ? "warning" : "pink"}>
                                  {d.photos.error ? "Foto: Fehler" : d.photos.count === 1 ? "Foto" : `${d.photos.count} Fotos`}
                                </Tag>
                              )}
                              {d.enhanced && d.enhanced.length > 0 && <Tag>aufgebessert</Tag>}
                              {d.status === "done" && d.fields?.kind && d.fields.kind !== "other" && (
                                <Tag tone="pink">{KINDS[d.fields.kind]}</Tag>
                              )}
                            </span>
                          </span>
                        </button>
                      </li>
                    ))}
                  </ul>
                </section>
              ))}
              {shown.length === 0 && <p className="text-muted">Nichts gefunden.</p>}
            </div>
          </section>
          {selected ? (
            <DocumentPanel
              key={selected.id}
              doc={selected}
              areas={areas}
              find={(id) => docs?.find((d) => d.id === id)}
              immich={immich}
              onImmich={() => setLink("immich")}
              onOpen={setOpen}
              onClose={() => {
                backTo.current = selected.id;
                setOpen(null);
              }}
              onChanged={(deleted) => {
                if (deleted) setOpen(null);
                loadRef.current();
              }}
              onError={fail}
            />
          ) : (
            <div className="hidden place-items-center rounded-card border border-dashed border-hairline text-muted lg:grid">
              Wähle links ein Dokument für die Vorschau.
            </div>
          )}
        </div>
      )}
      {editAreas && (
        <AreasDialog
          areas={areas}
          onClose={() => setEditAreas(false)}
          onSaved={() => {
            setEditAreas(false);
            loadAreas();
            // The server sorts again in the background.
            setTimeout(() => loadRef.current(), 1500);
          }}
          onError={fail}
        />
      )}
      {link === "pair" && <PairDialog onClose={() => setLink(null)} onError={fail} />}
      {link === "revoke" && <RevokeDialog onClose={() => setLink(null)} onError={fail} />}
      {link === "immich" && (
        <ImmichDialog
          current={immich}
          onClose={() => setLink(null)}
          onSaved={() => {
            setLink(null);
            loadImmich();
            setTimeout(() => loadRef.current(), 3000);
          }}
          onError={fail}
        />
      )}
      {view === "trash" && (
        <TrashDialog
          onClose={() => setView(null)}
          onChanged={() => loadRef.current()}
          onError={fail}
        />
      )}
      {(view === "vehicles" || view === "due") && (
        <OverviewDialog
          view={view}
          onClose={() => setView(null)}
          onOpen={(d) => {
            setView(null);
            setOpen(d);
          }}
          onError={fail}
        />
      )}
    </>
  );
}

/** A new pairing code for UwUMail, shown this once: UwUDocs keeps only the token's hash. */
function PairDialog({ onClose, onError }: { onClose: () => void; onError: (e: unknown) => void }) {
  const [code, setCode] = useState("");
  const started = useRef(false);
  useEffect(() => {
    // Once, also under StrictMode: every call makes another valid token.
    if (started.current) return;
    started.current = true;
    api
      .pairIntake()
      .then((r) => {
        const key = api.pinnedKey();
        if (!key) throw new Error("Nicht verbunden.");
        setCode(pairingCode({ url: location.origin, key, token: r.token, intake: r.public_key }));
      })
      .catch((e: unknown) => {
        onClose();
        onError(e);
      });
  }, [onClose, onError]);

  return (
    <Dialog
      open
      onClose={onClose}
      title="Mit UwUMail verbinden"
      width="md"
      padded
      footer={<Button onClick={onClose}>Fertig</Button>}
    >
      <div className="flex flex-col gap-4">
        <p className="text-muted">
          Füge diesen Code in UwUMail unter Einstellungen → UwUDocs ein. Danach kann UwUMail Mails und Anhänge hier
          ablegen, aber nichts lesen. Abgelegtes wird zum Dokument, sobald du hier angemeldet bist.
        </p>
        {code ? (
          <SecretField value={code} label="Verbindungscode" onCopied={(m) => toasts.show(m, { tone: "success" })} />
        ) : (
          <Spinner />
        )}
        <Hint>Der Code wird nur jetzt angezeigt. Wer ihn hat, kann Dateien in dein UwUDocs legen.</Hint>
      </div>
    </Dialog>
  );
}

/** Every agent token stops working: UwUMail and the scanner/NAS agent alike. */
function RevokeDialog({ onClose, onError }: { onClose: () => void; onError: (e: unknown) => void }) {
  const [busy, setBusy] = useState(false);
  async function revoke() {
    setBusy(true);
    try {
      await api.revokeIntake();
      toasts.show("Alle Verbindungen getrennt.", { tone: "success" });
      onClose();
    } catch (e) {
      onError(e);
      setBusy(false);
    }
  }
  return (
    <Dialog
      open
      onClose={onClose}
      title="Verbindungen trennen?"
      tone="warning"
      width="sm"
      padded
      footer={
        <div className="flex w-full justify-end gap-2">
          <Button onClick={onClose}>Abbrechen</Button>
          <Button variant="danger" busy={busy} onClick={() => void revoke()}>
            Trennen
          </Button>
        </div>
      }
    >
      <p>
        UwUMail und der Eingangs-Agent (Scanner, NAS) können danach nichts mehr ablegen. Zum erneuten Verbinden brauchst
        du für jeden einen neuen Code.
      </p>
    </Dialog>
  );
}

/** Add, rename and remove areas and their words. */
function AreasDialog({
  areas,
  onClose,
  onSaved,
  onError,
}: {
  areas: api.Area[];
  onClose: () => void;
  onSaved: () => void;
  onError: (e: unknown) => void;
}) {
  // Words edited as one comma-separated line.
  const [rows, setRows] = useState(areas.map((a) => ({ ...a, line: a.words.join(", ") })));
  const [busy, setBusy] = useState(false);
  const set = (i: number, k: "name" | "line", v: string) =>
    setRows(rows.map((r, j) => (j === i ? { ...r, [k]: v } : r)));
  const filled = rows.filter((r) => r.name.trim());

  async function save(e: FormEvent) {
    e.preventDefault();
    setBusy(true);
    try {
      await api.saveAreas(
        filled.map((r) => ({
          id: r.id,
          name: r.name.trim(),
          words: r.line
            .split(",")
            .map((w) => w.trim())
            .filter(Boolean),
        })),
      );
      toasts.show("Bereiche gespeichert. Dokumente werden neu einsortiert.", {
        tone: "success",
      });
      onSaved();
    } catch (e) {
      onError(e);
      setBusy(false);
    }
  }

  return (
    <Dialog
      open
      onClose={onClose}
      title="Bereiche"
      width="md"
      padded
      footer={
        <div className="flex w-full justify-end gap-2">
          <Button onClick={onClose}>Abbrechen</Button>
          <Button type="submit" form="areas-form" variant="primary" busy={busy}>
            Speichern
          </Button>
        </div>
      }
    >
      <form id="areas-form" onSubmit={save} className="flex flex-col gap-4">
        <p className="text-muted">
          Ein Dokument kann in keinem, einem oder mehreren Bereichen liegen. Von Hand wählst du sie im Dokument, automatisch kommt es in einen: erst nach den
          Wörtern des Bereichs, dann wie deine von Hand einsortierten Dokumente vom selben Absender oder mit ähnlichem
          Text.
        </p>
        {rows.map((r, i) => (
          <fieldset
            key={r.id}
            className="grid gap-3 rounded-card border border-hairline p-3 sm:grid-cols-[1fr_2fr_auto]"
          >
            <legend className="sr-only">
              Bereich {i + 1}
              {r.name && `: ${r.name}`}
            </legend>
            <Field label="Name">
              {(id) => (
                <TextInput id={id} maxLength={40} value={r.name} onChange={(e) => set(i, "name", e.target.value)} />
              )}
            </Field>
            <Field label="Wörter, mit Komma getrennt">
              {(id) => (
                <TextInput
                  id={id}
                  placeholder="z. B. Twitch, Steuernummer 12/345"
                  value={r.line}
                  onChange={(e) => set(i, "line", e.target.value)}
                />
              )}
            </Field>
            <IconButton
              icon={ICONS.delete}
              label={r.name ? `Bereich „${r.name}“ entfernen` : `Bereich ${i + 1} entfernen`}
              className="self-end"
              onClick={() => setRows(rows.filter((_, j) => j !== i))}
            />
          </fieldset>
        ))}
        <Button
          icon={ICONS.add}
          disabled={rows.length >= 50}
          onClick={() => setRows([...rows, { id: crypto.randomUUID(), name: "", words: [], line: "" }])}
        >
          Bereich hinzufügen
        </Button>
        {rows.length > filled.length && <Hint>Bereiche ohne Namen werden nicht gespeichert.</Hint>}
      </form>
    </Dialog>
  );
}

const MONTH = new Intl.DateTimeFormat("de-DE", {
  month: "long",
  year: "numeric",
});

/** The document id of a `#/d/<id>` deep link, if the hash is one. */
function linkedId(): string | null {
  return /^#\/d\/([0-9a-f]{64})$/.exec(location.hash)?.[1] ?? null;
}

/** Newest first, as the server sends them; one group per month the document was filed. */
function groupByMonth(docs: api.Doc[]): [string, api.Doc[]][] {
  const groups = new Map<string, api.Doc[]>();
  for (const d of docs) {
    const m = MONTH.format(new Date(d.created_at * 1000));
    groups.set(m, [...(groups.get(m) ?? []), d]);
  }
  return [...groups];
}

// Without readable text the recognised title is only a placeholder; the file name says more.
const label = (d: api.Doc) => (d.status === "done" && d.fields?.title) || d.filename;

/** Adds filters and building blocks to the search text, so nobody has to know the syntax. */
function SearchMenus({ onAdd }: { onAdd: (term: string, block?: boolean) => void }) {
  const year = new Date().getFullYear();
  return (
    <>
      <Menu
        align="end"
        trigger={(p) => (
          <Button variant="secondary" {...p} onClick={p.toggle}>
            Filter
          </Button>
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
          { note: "Art und Bereich wählst du links über die Knöpfe, oder per art:rechnung und bereich:privat." },
        ]}
      />
      <Menu
        align="end"
        trigger={(p) => (
          <Button variant="secondary" {...p} onClick={p.toggle}>
            Bausteine
          </Button>
        )}
        items={[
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
    </>
  );
}

const subtitle = (d: api.Doc) =>
  [d.fields?.sender || d.fields?.doctor, d.fields?.date ? isoToDe(d.fields.date) : null].filter(Boolean).join(" · ") ||
  new Date(d.created_at * 1000).toLocaleDateString("de-DE");

const TEXT_FIELDS = [
  ["title", "Titel"],
  ["sender", "Absender"],
  ["doctor", "Arzt"],
  ["invoice_number", "Rechnungsnummer"],
  ["iban", "IBAN"],
  ["plate", "Kennzeichen"],
  ["vin", "FIN"],
] as const;
// Only shown for cars, or where the server found one.
const CAR_FIELDS: readonly string[] = ["plate", "vin"];

function DocumentPanel({
  doc,
  areas,
  find,
  immich,
  onImmich,
  onOpen,
  onClose,
  onChanged,
  onError,
}: {
  doc: api.Doc;
  areas: api.Area[];
  find: (id: string) => api.Doc | undefined;
  immich: api.Immich | null;
  onImmich: () => void;
  onOpen: (doc: api.Doc) => void;
  onClose: () => void;
  onChanged: (deleted: boolean) => void;
  onError: (e: unknown) => void;
}) {
  const [details, setDetails] = useState<api.Details | null>(null);
  const [related, setRelated] = useState<(api.Doc & { reason: string })[]>([]);
  const [fields, setFields] = useState<api.Fields | null>(null);
  const [total, setTotal] = useState("");
  const [busy, setBusy] = useState<"" | "save" | "delete" | "note">("");
  const [confirmDelete, setConfirmDelete] = useState(false);
  // Shown at once; the list brings the server's answer later.
  const [areaPick, setAreaPick] = useState<string[] | null>(null);
  // Fields the person changed; a reload (reading finished) keeps them.
  const touched = useRef(new Set<keyof api.Fields>());
  const heading = useRef<HTMLHeadingElement>(null);
  // The decrypted file, once, for the preview and for opening or saving it.
  const [file, setFile] = useState<{ url: string; text?: string } | null>(null);
  const inline = INLINE_TYPES.includes(doc.content_type);

  // Where the list was hidden or the opening button removed, focus would fall to the page.
  useEffect(() => {
    const lost = !document.activeElement || document.activeElement === document.body;
    if (lost || !window.matchMedia("(min-width: 64rem)").matches) heading.current?.focus();
  }, []);

  useEffect(() => {
    let cancelled = false;
    api
      .details(doc.id)
      .then((d) => {
        if (cancelled) return;
        setDetails(d);
        setFields((f) => keepTouched(d.fields, f, touched.current));
        if (!touched.current.has("total_cents")) setTotal(euroInput(d.fields.total_cents));
      })
      .catch(onError);
    return () => {
      cancelled = true;
    };
  }, [doc.id, doc.status, onError]);

  useEffect(() => {
    let url = "";
    let cancelled = false;
    api
      .download(doc.id)
      .then((bytes) => {
        if (cancelled) return;
        // A blob URL has this page's origin: only types the browser shows without running anything.
        const blob = new Blob([bytes as Uint8Array<ArrayBuffer>], {
          type: inline ? doc.content_type : "application/octet-stream",
        });
        url = URL.createObjectURL(blob);
        const text = doc.content_type === "text/plain" ? new TextDecoder().decode(bytes) : undefined;
        setFile({ url, text });
      })
      .catch(onError);
    // The decrypted copy goes away with the panel.
    return () => {
      cancelled = true;
      if (url) URL.revokeObjectURL(url);
    };
  }, [doc.id, doc.content_type, inline, onError]);

  useEffect(() => {
    if (doc.status === "pending") return;
    api.related(doc.id).then(setRelated).catch(onError);
  }, [doc.id, doc.status, onError]);

  const cents = parseEuro(total);

  function saveFile() {
    if (!file) return;
    const a = document.createElement("a");
    a.href = file.url;
    a.download = doc.filename;
    a.click();
  }

  async function save(e: FormEvent) {
    e.preventDefault();
    if (!fields || cents === undefined) return;
    setBusy("save");
    try {
      await api.saveFields(doc.id, { ...fields, total_cents: cents });
      touched.current.clear();
      setDetails((d) => d && { ...d, edited: true });
      toasts.show("Gespeichert.", { tone: "success" });
      onChanged(false);
    } catch (e) {
      onError(e);
    } finally {
      setBusy("");
    }
  }

  async function del() {
    setBusy("delete");
    try {
      await api.remove(doc.id);
      toasts.show(`„${doc.filename}“ gelöscht.`, { tone: "success" });
      onChanged(true);
    } catch (e) {
      onError(e);
      setBusy("");
      setConfirmDelete(false);
    }
  }

  /** One click on a note: the server call, what to say, and whether this document is gone. */
  async function act(call: () => Promise<unknown>, done: string, gone: boolean) {
    setBusy("note");
    try {
      await call();
      toasts.show(done, { tone: "success" });
      onChanged(gone);
    } catch (e) {
      onError(e);
    } finally {
      setBusy("");
    }
  }
  const original = doc.duplicate_of ? find(doc.duplicate_of) : undefined;
  const before = doc.merge_with ? find(doc.merge_with) : undefined;
  const noteBusy = busy !== "";
  // The cuts the split dialog opens with; null: closed.
  const [splitting, setSplitting] = useState<number[] | null>(null);
  const splitAt = doc.split_at ?? [];
  const canSplit = doc.status === "done" && doc.pages > 1 && doc.content_type === "application/pdf";

  const shownAreas = areaPick ?? doc.areas ?? [];
  async function moveTo(next: string[] | null) {
    setAreaPick(next);
    try {
      await api.setAreas(doc.id, next);
      onChanged(false);
    } catch (e) {
      setAreaPick(null);
      onError(e);
    }
  }

  const text = (k: (typeof TEXT_FIELDS)[number][0]) => fields?.[k] ?? "";
  const setText = (k: keyof api.Fields) => (e: { target: { value: string } }) => {
    touched.current.add(k);
    if (fields)
      setFields({
        ...fields,
        [k]: e.target.value.trim() ? e.target.value : null,
      });
  };

  return (
    <section aria-label={doc.filename} className="flex min-h-0 min-w-0 flex-col gap-4 pb-2 lg:overflow-y-auto">
      <div className="flex flex-wrap items-center gap-2">
        <IconButton icon={ICONS.back} label="Zurück zur Liste" onClick={onClose} className="lg:hidden" />
        <h1 ref={heading} tabIndex={-1} className="min-w-0 flex-1 truncate text-lg font-bold" title={doc.filename}>
          {label(doc)}
        </h1>
        {inline && (
          <IconButton
            icon={ICONS.openExternal}
            label="In neuem Tab öffnen"
            disabled={!file}
            onClick={() => file && window.open(file.url, "_blank", "noopener")}
          />
        )}
        {canSplit && (
          <IconButton icon={ICONS.files} label="Aufteilen" disabled={busy !== ""} onClick={() => setSplitting(splitAt)} />
        )}
        <IconButton icon={ICONS.download} label="Herunterladen" disabled={!file} onClick={saveFile} />
        <IconButton icon={ICONS.delete} label="Löschen" disabled={busy !== ""} onClick={() => setConfirmDelete(true)} />
      </div>
      {areas.length > 0 && doc.status !== "pending" && (
        <div role="group" aria-labelledby={`areas-${doc.id}`} className="flex flex-wrap items-center gap-2">
          <span id={`areas-${doc.id}`} className="text-meta font-semibold text-muted">
            Bereiche
          </span>
          {areas.map((a) => {
            const on = shownAreas.includes(a.id);
            return (
              <Pill
                key={a.id}
                active={on}
                aria-pressed={on}
                onClick={() => void moveTo(on ? shownAreas.filter((x) => x !== a.id) : [...shownAreas, a.id])}
              >
                {a.name}
              </Pill>
            );
          })}
          <span className="text-meta text-muted">
            {areaPick !== null || doc.area_by_hand ? (
              <>
                {shownAreas.length ? "von Hand" : "von Hand in keinem"} ·{" "}
                <button
                  type="button"
                  onClick={() => void moveTo(null)}
                  className="underline hover:text-ink focus-visible:outline-2 focus-visible:outline-accent"
                >
                  wieder automatisch
                </button>
              </>
            ) : (
              "automatisch"
            )}
          </span>
        </div>
      )}
      {related.length > 0 && (
        <section aria-label="Verknüpfte Dokumente" className="flex flex-col gap-1">
          <h2 className="px-1 text-meta font-semibold text-muted">Verknüpfte Dokumente</h2>
          <ul className="flex flex-col divide-y divide-hairline rounded-card border border-hairline bg-surface">
            {related.map((r) => (
              <li key={r.id}>
                <button
                  type="button"
                  onClick={() => onOpen(r)}
                  className="flex w-full items-center gap-3 px-3 py-2 text-left hover:bg-elevated focus-visible:outline-2 focus-visible:outline-accent"
                >
                  <span className="flex min-w-0 flex-1 flex-col">
                    <span className="truncate font-semibold">{label(r)}</span>
                    <span className="truncate text-meta text-muted">
                      {subtitle(r)} · {r.reason}
                    </span>
                  </span>
                  {r.fields?.total_cents != null && (
                    <span className="shrink-0 tabular-nums text-meta font-semibold">{euro(r.fields.total_cents)}</span>
                  )}
                </button>
              </li>
            ))}
          </ul>
        </section>
      )}
      {doc.quality.length > 0 && (
        <Hint tone="warning">
          <p>Schwer lesbar: {doc.quality.join("; ")}. Am besten neu scannen.</p>
          <Note>
            <Button size="sm" disabled={noteBusy} onClick={() => void act(() => api.dismiss(doc.id, "quality"), "Wird nicht mehr gemeldet.", false)}>
              Nicht mehr melden
            </Button>
          </Note>
        </Hint>
      )}
      {doc.duplicate_of && (
        <Hint tone="warning">
          <p>
            Doppelt: Das ist eine Kopie von „{original ? label(original) : "einem anderen Dokument"}“. Die besser lesbare
            Fassung bleibt.
          </p>
          <Note>
            <Button size="sm" variant="danger" disabled={noteBusy} onClick={() => void act(() => api.remove(doc.id), "Kopie in den Papierkorb gelegt.", true)}>
              Diese Kopie löschen
            </Button>
            <Button size="sm" disabled={noteBusy} onClick={() => void act(() => api.dismiss(doc.id, "duplicate"), "Gemerkt: kein Duplikat.", false)}>
              Ist kein Duplikat
            </Button>
            {original && (
              <Button size="sm" variant="ghost" onClick={() => onOpen(original)}>
                Original öffnen
              </Button>
            )}
          </Note>
        </Hint>
      )}
      {splitAt.length > 0 && canSplit && (
        <Hint>
          <p>
            Enthält wohl {splitAt.length + 1} Dokumente: ein neues beginnt auf Seite {splitAt.join(", ")}.
          </p>
          <Note>
            <Button size="sm" variant="primary" disabled={noteBusy} onClick={() => setSplitting(splitAt)}>
              Ansehen und aufteilen
            </Button>
            <Button size="sm" disabled={noteBusy} onClick={() => void act(() => api.dismiss(doc.id, "split"), "Gemerkt: ist ein Dokument.", false)}>
              Ist ein Dokument
            </Button>
          </Note>
        </Hint>
      )}
      {doc.merge_with && (
        <Hint>
          <p>Geht wohl weiter von „{before ? label(before) : "einem anderen Dokument"}“. Zu einer PDF zusammenführen?</p>
          <Note>
            <Button size="sm" variant="primary" disabled={noteBusy} onClick={() => void act(() => api.merge(doc.id), "Zusammengeführt. Die beiden Teile liegen im Papierkorb.", true)}>
              Zusammenführen
            </Button>
            <Button size="sm" disabled={noteBusy} onClick={() => void act(() => api.dismiss(doc.id, "merge"), "Gemerkt: gehört nicht zusammen.", false)}>
              Nein
            </Button>
            {before && (
              <Button size="sm" variant="ghost" onClick={() => onOpen(before)}>
                Anderes öffnen
              </Button>
            )}
          </Note>
        </Hint>
      )}
      {doc.photos && !doc.photos.done && (
        <Hint tone={doc.photos.error ? "warning" : "info"}>
          <p>
            {doc.photos.count === 1 ? "Ein Foto erkannt" : `${doc.photos.count} Fotos erkannt`}, zugeschnitten und
            gedreht.{" "}
            {doc.photos.error
              ? `Nach Immich ging es nicht: ${doc.photos.error}`
              : immich?.connected
                ? `Es geht nach Immich ins Album „${immich.album}“, danach liegt der Scan im Papierkorb.`
                : "Verbinde Immich, dann geht es dorthin und der Scan in den Papierkorb."}
          </p>
          {(doc.photos.note || doc.photos.date) && (
            <p className="mt-1 text-meta">
              Rückseite: {[doc.photos.note, doc.photos.date].filter(Boolean).join(" · ")}
            </p>
          )}
          <Note>
            {!immich?.connected ? (
              <Button size="sm" variant="primary" onClick={onImmich}>
                Mit Immich verbinden
              </Button>
            ) : (
              doc.photos.error && (
                <Button
                  size="sm"
                  variant="primary"
                  disabled={noteBusy}
                  onClick={() => void act(api.retryImmich, "Wird erneut gesendet.", false)}
                >
                  Erneut versuchen
                </Button>
              )
            )}
            <Button
              size="sm"
              disabled={noteBusy}
              onClick={() => void act(() => api.dismiss(doc.id, "photo"), "Gemerkt: kein Foto.", false)}
            >
              Ist kein Foto
            </Button>
          </Note>
        </Hint>
      )}
      {doc.enhanced && doc.enhanced.length > 0 && (
        <Hint>
          <p>
            {doc.enhanced.length === 1 ? `Seite ${doc.enhanced[0]}` : `Seiten ${doc.enhanced.join(", ")}`} aufgebessert
            (Hintergrund aufgehellt, Schrift dunkler und schärfer). Das Original liegt im Papierkorb.
          </p>
          <Note>
            <Button
              size="sm"
              disabled={noteBusy}
              onClick={() => void act(() => api.undo(doc.id), "Original wiederhergestellt.", false)}
            >
              Aufbessern rückgängig
            </Button>
          </Note>
        </Hint>
      )}
      {(doc.split_from || doc.merged) && (
        <Hint>
          <p>
            {doc.split_from
              ? "Aus einer PDF mit mehreren Dokumenten herausgetrennt."
              : "Aus zwei Dokumenten zusammengeführt."}
          </p>
          <Note>
            <Button size="sm" disabled={noteBusy} onClick={() => void act(() => api.undo(doc.id), "Rückgängig gemacht.", true)}>
              {doc.split_from ? "Aufteilen rückgängig" : "Zusammenführen rückgängig"}
            </Button>
          </Note>
        </Hint>
      )}
      <Preview doc={doc} file={file} />
      {!fields ? (
        <Spinner />
      ) : (
        <form onSubmit={save} className="flex flex-col gap-4 rounded-card border border-hairline bg-surface p-4">
          {details?.status === "pending" && <Hint>Der Server liest das Dokument noch. Felder gibt es gleich.</Hint>}
          {details?.status === "unreadable" && <Hint tone="warning">Der Server konnte keinen Text darin lesen.</Hint>}
          <div className="grid gap-3 sm:grid-cols-2">
            <Field label="Art">
              {(id) => (
                <Select
                  id={id}
                  value={fields.kind ?? ""}
                  onChange={(e) => {
                    touched.current.add("kind");
                    setFields({
                      ...fields,
                      kind: (e.target.value || null) as api.Kind | null,
                    });
                  }}
                >
                  <option value="">Unbekannt</option>
                  {Object.entries(KINDS).map(([k, v]) => (
                    <option key={k} value={k}>
                      {v}
                    </option>
                  ))}
                </Select>
              )}
            </Field>
            {TEXT_FIELDS.filter(([k]) => !CAR_FIELDS.includes(k) || fields.kind === "vehicle" || fields[k]).map(([k, label]) => (
              <Field key={k} label={label}>
                {(id) => <TextInput id={id} maxLength={200} value={text(k)} onChange={setText(k)} />}
              </Field>
            ))}
            <Field label="Datum">
              {(id) => <TextInput id={id} type="date" value={fields.date ?? ""} onChange={setText("date")} />}
            </Field>
            <Field label="Fällig am">
              {(id) => <TextInput id={id} type="date" value={fields.due ?? ""} onChange={setText("due")} />}
            </Field>
            <Field label="Betrag" error={cents === undefined ? "Zum Beispiel 123,45" : undefined}>
              {(id) => (
                <TextInput
                  id={id}
                  inputMode="decimal"
                  value={total}
                  onChange={(e) => {
                    touched.current.add("total_cents");
                    setTotal(e.target.value);
                  }}
                />
              )}
            </Field>
          </div>
          <div className="flex flex-wrap items-center gap-3">
            {details?.edited && <span className="text-meta text-muted">Von Hand korrigiert.</span>}
            <span className="flex-1" />
            <Button
              type="submit"
              variant="primary"
              busy={busy === "save"}
              disabled={details?.status === "pending" || cents === undefined}
            >
              Speichern
            </Button>
          </div>
          {details?.text && (
            <details className="uwu-disclosure">
              <summary className="cursor-pointer font-semibold">Erkannter Text</summary>
              <pre className="mt-2 max-h-80 overflow-auto whitespace-pre-wrap rounded-control bg-elevated p-3 text-meta">
                {details.text}
              </pre>
            </details>
          )}
        </form>
      )}
      {splitting && (
        <SplitDialog
          doc={doc}
          initial={splitting}
          onClose={() => setSplitting(null)}
          onDone={(parts) => {
            setSplitting(null);
            toasts.show(`In ${parts} Dokumente aufgeteilt. Das Original liegt im Papierkorb.`, { tone: "success" });
            onChanged(true);
          }}
          onError={onError}
        />
      )}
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
            <Button
              variant="danger"
              busy={busy === "delete"}
              onClick={() => void del()}
            >
              In den Papierkorb
            </Button>
          </div>
        }
      >
        „{doc.filename}“ kommt in den Papierkorb. Dort kannst du es 30 Tage lang zurückholen.
      </Dialog>
    </section>
  );
}

/** Page ranges of the parts, e.g. "Seite 1–2, Seite 3, Seite 4–6". */
function partRanges(pages: number, cuts: number[]) {
  const starts = [1, ...cuts];
  return starts
    .map((a, i) => {
      const b = (starts[i + 1] ?? pages + 1) - 1;
      return a === b ? `Seite ${a}` : `Seite ${a}–${b}`;
    })
    .join(", ");
}

/** Choose where a PDF is cut: a click between two pages sets or takes away a cut. */
function SplitDialog({
  doc,
  initial,
  onClose,
  onDone,
  onError,
}: {
  doc: api.Doc;
  initial: number[];
  onClose: () => void;
  onDone: (parts: number) => void;
  onError: (e: unknown) => void;
}) {
  const [cuts, setCuts] = useState(initial);
  const [pics, setPics] = useState<Record<number, string>>({});
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    let live = true;
    const urls: string[] = [];
    void (async () => {
      // One after the other: each page is a decrypt and a render on the server.
      for (let n = 1; n <= doc.pages && live; n++) {
        const url = await api.pagePicture(doc.id, n).catch(() => null);
        if (!url) continue;
        urls.push(url);
        if (live) setPics((p) => ({ ...p, [n]: url }));
      }
    })();
    return () => {
      live = false;
      urls.forEach((u) => URL.revokeObjectURL(u));
    };
  }, [doc.id, doc.pages]);
  const toggle = (n: number) =>
    setCuts((c) => (c.includes(n) ? c.filter((x) => x !== n) : [...c, n].sort((a, b) => a - b)));
  const parts = cuts.length + 1;
  async function go() {
    setBusy(true);
    try {
      await api.split(doc.id, cuts);
      onDone(parts);
    } catch (e) {
      onError(e);
      setBusy(false);
    }
  }
  const pages = Array.from({ length: doc.pages }, (_, i) => i + 1);
  return (
    <Dialog
      open
      onClose={onClose}
      title="Aufteilen"
      width="lg"
      padded
      footer={
        <div className="flex w-full justify-end gap-2">
          <Button onClick={onClose}>Abbrechen</Button>
          <Button variant="primary" busy={busy} disabled={cuts.length === 0} onClick={() => void go()}>
            {cuts.length ? `In ${parts} Dokumente aufteilen` : "Erst einen Schnitt setzen"}
          </Button>
        </div>
      }
    >
      <p className="text-muted">
        Klick zwischen zwei Seiten setzt oder entfernt einen Schnitt. Leere Seiten fallen weg, das Original bleibt 30
        Tage im Papierkorb.
      </p>
      <ol aria-label="Seiten" className="mt-4 flex flex-wrap items-center gap-y-4">
        {pages.map((n) => {
          const cut = cuts.includes(n + 1);
          return (
            <li key={n} className="flex items-center">
              <figure className="flex flex-col items-center gap-1">
                {pics[n] ? (
                  <img
                    src={pics[n]}
                    alt={`Seite ${n}`}
                    className="h-32 w-24 rounded-lg border border-line bg-surface object-contain"
                  />
                ) : (
                  <span className="grid h-32 w-24 place-items-center rounded-lg border border-line bg-elevated text-meta text-muted">
                    {n}
                  </span>
                )}
                <figcaption className="text-caption text-muted">Seite {n}</figcaption>
              </figure>
              {n < doc.pages && (
                <button
                  type="button"
                  aria-pressed={cut}
                  aria-label={cut ? `Schnitt vor Seite ${n + 1} entfernen` : `Vor Seite ${n + 1} schneiden`}
                  onClick={() => toggle(n + 1)}
                  className="group mx-1 flex h-32 w-8 items-center justify-center rounded-full hover:bg-accent-tint focus-visible:outline-2 focus-visible:outline-accent aria-pressed:bg-accent-tint"
                >
                  <span
                    aria-hidden="true"
                    className={
                      cut ? "h-28 border-l-2 border-dashed border-accent-solid" : "h-16 w-px bg-line group-hover:bg-accent"
                    }
                  />
                </button>
              )}
            </li>
          );
        })}
      </ol>
      <p role="status" className="mt-4 text-meta">
        {cuts.length ? `Wird zu ${parts} Dokumenten: ${partRanges(doc.pages, cuts)}.` : "Noch kein Schnitt gesetzt."}
      </p>
    </Dialog>
  );
}

function Preview({ doc, file }: { doc: api.Doc; file: { url: string; text?: string } | null }) {
  const box = "h-[60dvh] min-h-80 lg:h-[72dvh] w-full shrink-0 rounded-card border border-hairline bg-elevated";
  if (!file)
    return (
      <div className={`${box} grid place-items-center`}>
        <Spinner />
      </div>
    );
  if (doc.content_type === "application/pdf")
    return <iframe src={file.url} title={`Vorschau: ${doc.filename}`} className={box} />;
  if (doc.content_type.startsWith("image/") && INLINE_TYPES.includes(doc.content_type))
    return (
      <div className={`${box} overflow-hidden`}>
        {/* The server turns PDFs for good; pictures stay as taken and are only shown upright. */}
        <img
          src={file.url}
          alt={`Vorschau: ${doc.filename}`}
          className="size-full object-contain"
          style={doc.turned ? { rotate: `${doc.turned}deg` } : undefined}
        />
      </div>
    );
  if (file.text !== undefined)
    return <pre className={`${box} overflow-auto whitespace-pre-wrap p-3 text-meta`}>{file.text}</pre>;
  return (
    <div className={`${box} grid place-items-center p-4 text-center text-muted`}>
      Für diesen Dateityp gibt es keine Vorschau. Lade ihn herunter, um ihn zu öffnen.
    </div>
  );
}

const Note = ({ children }: { children: ReactNode }) => <div className="mt-2 flex flex-wrap gap-2">{children}</div>;

/** A document as one line in a dialog's list. */
function DocLine({ doc, extra, onOpen }: { doc: api.Doc; extra?: ReactNode; onOpen?: () => void }) {
  const body = (
    <>
      <span className="flex min-w-0 flex-1 flex-col">
        <span className="truncate font-semibold">{label(doc)}</span>
        <span className="truncate text-meta text-muted">{subtitle(doc)}</span>
      </span>
      {doc.fields?.total_cents != null && (
        <span className="shrink-0 tabular-nums text-meta font-semibold">{euro(doc.fields.total_cents)}</span>
      )}
    </>
  );
  return (
    <li className="flex items-center gap-2 px-3 py-2">
      {onOpen ? (
        <button
          type="button"
          onClick={onOpen}
          className="flex min-w-0 flex-1 items-center gap-3 text-left hover:text-accent-ink focus-visible:outline-2 focus-visible:outline-accent"
        >
          {body}
        </button>
      ) : (
        <span className="flex min-w-0 flex-1 items-center gap-3">{body}</span>
      )}
      {extra}
    </li>
  );
}

const LIST = "flex flex-col divide-y divide-hairline rounded-card border border-hairline bg-surface";

/** What was deleted, split or merged: back, or gone for good. */
function TrashDialog({
  onClose,
  onChanged,
  onError,
}: {
  onClose: () => void;
  onChanged: () => void;
  onError: (e: unknown) => void;
}) {
  const [bin, setBin] = useState<{ documents: api.Doc[]; keep_days: number } | null>(null);
  const [sure, setSure] = useState<string | null>(null);
  const load = useCallback(() => {
    api.trash().then(setBin).catch(onError);
  }, [onError]);
  useEffect(load, [load]);
  async function act(call: Promise<unknown>) {
    try {
      await call;
      setSure(null);
      load();
      onChanged();
    } catch (e) {
      onError(e);
    }
  }
  return (
    <Dialog open onClose={onClose} title="Papierkorb" width="lg" padded footer={<Button onClick={onClose}>Fertig</Button>}>
      {!bin ? (
        <Spinner />
      ) : bin.documents.length === 0 ? (
        <p className="text-muted">Der Papierkorb ist leer.</p>
      ) : (
        <div className="flex flex-col gap-3">
          <p className="text-muted">
            Gelöschte Dokumente, aufgeteilte PDFs und zusammengeführte Teile. Nach {bin.keep_days} Tagen werden sie
            endgültig gelöscht.
          </p>
          <ul className={LIST}>
            {bin.documents.map((d) => (
              <DocLine
                key={d.id}
                doc={d}
                extra={
                  <span className="flex shrink-0 gap-1">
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
                  </span>
                }
              />
            ))}
          </ul>
        </div>
      )}
    </Dialog>
  );
}

const today = () => new Date().toLocaleDateString("sv-SE");

/** Cars with their papers, costs and deadlines; or everything that falls due. */
function OverviewDialog({
  view,
  onClose,
  onOpen,
  onError,
}: {
  view: "vehicles" | "due";
  onClose: () => void;
  onOpen: (d: api.Doc) => void;
  onError: (e: unknown) => void;
}) {
  const [docs, setDocs] = useState<api.Doc[] | null>(null);
  const [vehicles, setVehicles] = useState<api.Vehicle[]>([]);
  useEffect(() => {
    Promise.all([api.documents(""), api.vehicles()])
      .then(([d, v]) => {
        setDocs(d);
        setVehicles(v);
      })
      .catch(onError);
  }, [onError]);
  async function saveVehicles(next: api.Vehicle[]) {
    try {
      await api.saveVehicles(next);
      setVehicles(next);
    } catch (e) {
      onError(e);
    }
  }
  const from = today();
  return (
    <Dialog
      open
      onClose={onClose}
      title={view === "vehicles" ? "Fahrzeuge" : "Fristen"}
      width="lg"
      padded
      footer={<Button onClick={onClose}>Fertig</Button>}
    >
      {!docs ? (
        <Spinner />
      ) : view === "due" ? (
        <DueList docs={upcoming(docs, from)} onOpen={onOpen} />
      ) : (
        <Vehicles docs={docs} vehicles={vehicles} from={from} onSave={saveVehicles} onOpen={onOpen} />
      )}
    </Dialog>
  );
}

function DueList({ docs, onOpen }: { docs: api.Doc[]; onOpen: (d: api.Doc) => void }) {
  if (!docs.length) return <p className="text-muted">Nichts fällig.</p>;
  return (
    <ul className={LIST}>
      {docs.map((d) => (
        <DocLine
          key={d.id}
          doc={d}
          onOpen={() => onOpen(d)}
          extra={<span className="shrink-0 tabular-nums text-meta">fällig {isoToDe(d.fields!.due!)}</span>}
        />
      ))}
    </ul>
  );
}

function Vehicles({
  docs,
  vehicles,
  from,
  onSave,
  onOpen,
}: {
  docs: api.Doc[];
  vehicles: api.Vehicle[];
  from: string;
  onSave: (v: api.Vehicle[]) => Promise<void>;
  onOpen: (d: api.Doc) => void;
}) {
  const found = cars(docs, vehicles);
  const loose = docs.filter((d) => d.fields?.kind === "vehicle" && !d.fields.plate && !d.fields.vin);
  // The person's entry for a car: its name and every plate and FIN that is it.
  const entry = (c: Car, name: string, keys = c.keys): api.Vehicle => ({
    id: c.vehicle?.id ?? crypto.randomUUID(),
    name: name.trim().slice(0, 40),
    keys: keys.slice(0, 20),
  });
  const others = (...gone: Car[]) => vehicles.filter((v) => !gone.some((c) => c.vehicle?.id === v.id));
  if (!found.length && !loose.length)
    return <p className="text-muted">Noch keine Fahrzeug-Unterlagen mit Kennzeichen oder FIN.</p>;
  return (
    <div className="flex flex-col gap-6">
      <p className="text-muted">
        Ein Auto erkennt UwUDocs an der FIN. Ein früheres Kennzeichen gehört dazu, sobald ein Dokument beide zeigt; sonst
        legst du zwei Einträge hier selbst zusammen.
      </p>
      {found.map((c) => (
        <CarCard
          key={c.keys.join()}
          car={c}
          others={found.filter((o) => o !== c)}
          from={from}
          onOpen={onOpen}
          onRename={(name) => void onSave([...others(c), entry(c, name)])}
          onJoin={(o) => void onSave([...others(c, o), entry(c, c.vehicle?.name || o.vehicle?.name || "", [...c.keys, ...o.keys])])}
          onSplit={() => void onSave(others(c))}
        />
      ))}
      {loose.length > 0 && (
        <section className="flex flex-col gap-2">
          <h2 className="font-semibold">Ohne Kennzeichen und FIN</h2>
          <ul className={LIST}>
            {loose.map((d) => (
              <DocLine key={d.id} doc={d} onOpen={() => onOpen(d)} />
            ))}
          </ul>
        </section>
      )}
    </div>
  );
}

function CarCard({
  car,
  others,
  from,
  onOpen,
  onRename,
  onJoin,
  onSplit,
}: {
  car: Car;
  others: Car[];
  from: string;
  onOpen: (d: api.Doc) => void;
  onRename: (name: string) => void;
  onJoin: (other: Car) => void;
  onSplit: () => void;
}) {
  const [name, setName] = useState(car.vehicle?.name ?? "");
  const next = upcoming(car.docs, from)[0];
  const money = costs(car.docs);
  return (
    <section aria-label={car.name} className="flex flex-col gap-3 rounded-card border border-hairline p-3">
      <div className="flex flex-wrap items-end gap-2">
        <h2 className="min-w-0 flex-1 truncate text-lg font-bold">{car.name}</h2>
        <form
          className="flex items-end gap-2"
          onSubmit={(e) => {
            e.preventDefault();
            onRename(name);
          }}
        >
          <Field label="Name">
            {(id) => (
              <TextInput id={id} maxLength={40} placeholder="z. B. Golf" value={name} onChange={(e) => setName(e.target.value)} />
            )}
          </Field>
          <Button type="submit" size="sm">
            Speichern
          </Button>
        </form>
      </div>
      <p className="flex flex-wrap gap-1">
        {car.keys.map((k) => (
          <Tag key={k}>{k}</Tag>
        ))}
      </p>
      {next?.fields?.due && (
        <p>
          Nächste Frist: <strong>{isoToDe(next.fields.due)}</strong> ({label(next)})
        </p>
      )}
      {money.length > 0 && (
        <p className="text-meta">
          Kosten:{" "}
          {money.map(([y, c], i) => (
            <span key={y} className="tabular-nums">
              {i > 0 && " · "}
              {y}: {euro(c)}
            </span>
          ))}
        </p>
      )}
      <ul className={LIST}>
        {car.docs.map((d) => (
          <DocLine key={d.id} doc={d} onOpen={() => onOpen(d)} />
        ))}
      </ul>
      <div className="flex flex-wrap gap-2">
        {others.length > 0 && (
          <Menu
            label="Zusammenlegen"
            trigger={(p) => (
              <Button size="sm" {...p} onClick={p.toggle}>
                Ist dasselbe Auto wie …
              </Button>
            )}
            items={others.map((o) => ({ label: `${o.name} (${o.keys.join(", ")})`, onSelect: () => onJoin(o) }))}
          />
        )}
        {car.vehicle && car.vehicle.keys.length > 1 && (
          <Button size="sm" variant="ghost" onClick={onSplit}>
            Zusammenlegung lösen
          </Button>
        )}
      </div>
    </section>
  );
}

/** Immich address and API key; the server tries them before keeping them. */
function ImmichDialog({
  current,
  onClose,
  onSaved,
  onError,
}: {
  current: api.Immich | null;
  onClose: () => void;
  onSaved: () => void;
  onError: (e: unknown) => void;
}) {
  const [url, setUrl] = useState(current?.url ?? "");
  const [key, setKey] = useState("");
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState("");
  async function save(e: FormEvent) {
    e.preventDefault();
    setBusy(true);
    setProblem("");
    try {
      const r = await api.saveImmich(url.trim(), key.trim());
      if (r.ok) {
        toasts.show("Immich verbunden. Erkannte Fotos gehen jetzt dorthin.", { tone: "success" });
        onSaved();
      } else setProblem(r.error ?? "Immich lehnt ab.");
    } catch (e) {
      onError(e);
    } finally {
      setBusy(false);
    }
  }
  async function disconnect() {
    try {
      await api.removeImmich();
      toasts.show("Immich getrennt.", { tone: "success" });
      onSaved();
    } catch (e) {
      onError(e);
    }
  }
  return (
    <Dialog
      open
      onClose={onClose}
      title="Mit Immich verbinden"
      width="md"
      padded
      footer={
        <div className="flex w-full flex-wrap justify-end gap-2">
          {current?.connected && (
            <Button variant="danger" onClick={() => void disconnect()}>
              Trennen
            </Button>
          )}
          <span className="flex-1" />
          <Button onClick={onClose}>Abbrechen</Button>
          <Button type="submit" form="immich-form" variant="primary" busy={busy}>
            Prüfen und speichern
          </Button>
        </div>
      }
    >
      <form id="immich-form" onSubmit={save} className="flex flex-col gap-4">
        <p className="text-muted">
          Gescannte Fotos (Abzüge auf dem Scanner) schneidet UwUDocs aus, dreht sie richtig herum und legt sie in deinem
          Immich ins Album „{current?.album ?? "Gescannte Fotos"}“. Der Scan kommt danach in den Papierkorb.
        </p>
        <Field label="Adresse">
          {(id) => (
            <TextInput
              id={id}
              type="url"
              required
              placeholder="https://immich.example.com"
              value={url}
              onChange={(e) => setUrl(e.target.value)}
            />
          )}
        </Field>
        <Field label={current?.connected ? "API-Schlüssel (leer lassen: bleibt)" : "API-Schlüssel"}>
          {(id) => (
            <PasswordInput
              id={id}
              required={!current?.connected}
              autoComplete="off"
              value={key}
              onChange={(e) => setKey(e.target.value)}
            />
          )}
        </Field>
        <Hint>
          In Immich unter Kontoeinstellungen → API-Schlüssel anlegen, mit den Rechten asset.upload, asset.update,
          album.read, album.create und albumAsset.create.
        </Hint>
        {problem && <Hint tone="danger">{problem}</Hint>}
      </form>
    </Dialog>
  );
}
