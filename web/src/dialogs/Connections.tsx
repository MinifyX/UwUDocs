import { Button, Dialog, Field, Hint, PasswordInput, ProgressBar, SecretField, Spinner, TextInput, Toggle } from "@uwusuite/design";
import { useCallback, useEffect, useRef, useState, type FormEvent } from "react";
import * as api from "../api";
import { pairingCode } from "../format";
import { toasts } from "../ui";

/** A new pairing code for UwUMail, shown this once: UwUDocs keeps only the token's hash. */
export function PairDialog({ onClose, onError }: { onClose: () => void; onError: (e: unknown) => void }) {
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
          ablegen, aber nichts lesen. Abgelegtes wird sofort zum Dokument, auch wenn du nicht angemeldet bist.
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
export function RevokeDialog({ onClose, onError }: { onClose: () => void; onError: (e: unknown) => void }) {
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

/** Immich address and API key; the server tries them before keeping them. */
export function ImmichDialog({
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
          Von selbst gehen nur farbige Fotos mit Gesicht dorthin. Bei allem anderen, z. B. CT- oder Röntgenbildern, fragt der Eingang.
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
          album.read, album.create und albumAsset.create. Zum Übernehmen von Dokumenten aus Immich zusätzlich asset.read, asset.view,
          asset.download und asset.delete.
        </Hint>
        {problem && <Hint tone="danger">{problem}</Hint>}
      </form>
      {current?.connected && <Importers onError={onError} />}
    </Dialog>
  );
}

/** Papers photographed with the phone: from Immich (switch, one search through the library) and NAS folders (status only). */
function Importers({ onError }: { onError: (e: unknown) => void }) {
  const [state, setState] = useState<api.Imports | null>(null);
  const [busy, setBusy] = useState(false);
  const load = useCallback(() => {
    // A server without importers answers 404: the section stays away.
    api.imports().then(setState, () => setState(null));
  }, []);
  useEffect(load, [load]);
  const scanning = !!state?.immich.scanning;
  // While the library is searched, the progress every few seconds.
  useEffect(() => {
    if (!scanning) return;
    const t = setInterval(load, 3000);
    return () => clearInterval(t);
  }, [scanning, load]);
  if (!state) return null;
  const im = state.immich;
  async function run(call: () => Promise<unknown>) {
    setBusy(true);
    try {
      await call();
      load();
    } catch (e) {
      onError(e);
    } finally {
      setBusy(false);
    }
  }
  return (
    <section aria-labelledby="imports-h" className="mt-6 flex flex-col gap-3 border-t border-hairline pt-5">
      <h3 id="imports-h" className="font-bold">
        Dokumente aus Fotos
      </h3>
      <Toggle
        label="Dokumente aus Immich übernehmen"
        description="Klar erkannte Dokumente werden übernommen (das Foto kommt in den Immich-Papierkorb), unsichere erscheinen im Eingang als Vorschlag."
        checked={im.enabled}
        disabled={busy}
        onChange={(on) => void run(() => api.setImmichImport(on))}
      />
      <div className="flex flex-col gap-2">
        <div className="flex flex-wrap items-center gap-3">
          <Button size="sm" busy={busy} disabled={scanning || !im.enabled} onClick={() => void run(api.scanImmichLibrary)}>
            Ganze Bibliothek einmal durchsuchen
          </Button>
          {/* Live only for the result: the progress bar carries the counting while it runs. */}
          <span role={scanning ? undefined : "status"} className="text-meta text-muted">
            {scanning
              ? `Durchsucht: ${im.checked}${im.total != null ? ` von ${im.total}` : ""} Fotos, ${im.imported} gefunden`
              : im.checked
                ? `${im.checked} Fotos durchsucht, ${im.imported} übernommen`
                : ""}
          </span>
        </div>
        {scanning && <ProgressBar share={im.total ? im.checked / im.total : null} label="Bibliothek durchsuchen" />}
        {im.last_error && <Hint tone="danger">{im.last_error}</Hint>}
      </div>
      <Hint>Übernommene Fotos wandern in Immich in den Papierkorb, dort holst du sie 30 Tage lang zurück.</Hint>
      {state.folders.length > 0 && (
        <div className="flex flex-col gap-1.5">
          <h4 className="text-caption font-bold tracking-wide text-muted uppercase">NAS-Ordner</h4>
          <ul className="flex flex-col gap-1 text-meta">
            {state.folders.map((f) => (
              <li key={f.path} className="flex flex-wrap items-center gap-x-2">
                <span aria-hidden="true" className={`size-2 rounded-full ${f.last_error ? "bg-danger" : "bg-success"}`} />
                <code className="break-all">{f.path}</code>
                <span className="text-muted">
                  · {f.checked} geprüft, {f.imported} übernommen
                  {f.last_error && ` · Fehler: ${f.last_error}`}
                </span>
              </li>
            ))}
          </ul>
          <p className="text-meta text-muted">Welche Ordner das sind, legt die Server-Umgebung fest.</p>
        </div>
      )}
    </section>
  );
}
