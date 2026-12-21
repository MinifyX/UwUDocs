import { Button, Dialog, Field, Hint, PasswordInput, SecretField, Spinner } from "@uwusuite/design";
import { useEffect, useState, type FormEvent } from "react";
import * as api from "../api";
import { message, toasts } from "../ui";

const CHANGELOG = "https://github.com/MinifyX/UwUDocs/blob/main/CHANGELOG.md";

const RUNNING: Record<string, string> = {
  pull: "Die neue Version wird geladen …",
  restart: "UwUDocs startet neu …",
  rollback: "Die neue Version kommt nicht hoch. Die Version von vorher wird zurückgeholt …",
};
const FAILED: Record<string, string> = {
  helper: "Der Helfer auf dem Server meldet sich nicht. Richte ihn mit dem Befehl unten noch einmal ein.",
  stopped: "Das Update ist stehen geblieben. Lief der Server die ganze Zeit?",
  compose: "Der Helfer findet den Container nicht. UwUDocs muss über Docker Compose laufen.",
  fixed: "In der compose.yaml steht eine feste Version. Wie es geht, steht im Protokoll.",
  pull: "Die neue Version ließ sich nicht laden. Es läuft weiter die bisherige.",
  image: "Die laufende Version ließ sich nicht aufheben, darum wurde nichts geändert. Einmal von Hand aktualisieren, siehe Protokoll.",
  backup: "Die Datenbank ließ sich vor dem Update nicht sichern. Es läuft weiter die bisherige Version.",
  down: "Weder die neue noch die alte Version kommt hoch. Das Protokoll sagt, wo die Sicherung der Datenbank liegt.",
  old: "Der Auftrag kam zu spät beim Helfer an. Bitte noch einmal starten.",
};

export const hasUpdate = (u: api.Updates | null) => !!u?.found && (u.found.behind > 0 || !!u.found.version);
const isBusy = (u: api.Updates) => u.job?.state === "waiting" || u.job?.state === "running";

/** Which version runs, what is newer, and the button that installs it. */
export function UpdateDialog({ updates, onChange, onClose }: { updates: api.Updates; onChange: (u: api.Updates) => void; onClose: () => void }) {
  const [password, setPassword] = useState("");
  const [busy, setBusy] = useState<"check" | "run" | null>(null);
  const [problem, setProblem] = useState("");
  /** The job started here: when it is done, the page of the new version is loaded. */
  const [started, setStarted] = useState(false);
  const running = isBusy(updates);
  const { found, job } = updates;

  useEffect(() => {
    if (!running) return;
    let live = true;
    let timer = 0;
    const look = () => {
      // The server is away for a moment while it is replaced: keep asking.
      api
        .updates()
        .then((u) => {
          if (!live) return;
          onChange(u);
          if (started && u.job?.state === "done" && u.job.reason !== "current") location.reload();
        })
        .catch(() => undefined)
        .finally(() => {
          if (live) timer = window.setTimeout(look, 2000);
        });
    };
    timer = window.setTimeout(look, 1000);
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, [running, started, onChange]);

  async function check() {
    setBusy("check");
    setProblem("");
    try {
      const u = await api.checkUpdates();
      onChange(u);
      if (!u.found?.error && !hasUpdate(u)) toasts.show("Du hast die neueste Version.", { tone: "success" });
    } catch (e) {
      setProblem(message(e));
    } finally {
      setBusy(null);
    }
  }

  async function run(e: FormEvent) {
    e.preventDefault();
    if (!password) return;
    setBusy("run");
    setProblem("");
    try {
      const r = await api.runUpdate(password);
      if (!r.ok) return setProblem(r.error ?? "Das Update ließ sich nicht starten.");
      setPassword("");
      setStarted(true);
      onChange(await api.updates());
    } catch (e) {
      setProblem(message(e));
    } finally {
      setBusy(null);
    }
  }

  const build = `UwUDocs ${updates.version}${updates.release || !updates.commit ? "" : ` (${updates.commit})`}`;
  const available = hasUpdate(updates);
  return (
    <Dialog
      open
      onClose={onClose}
      title="Version und Updates"
      width="md"
      padded
      footer={
        <div className="flex w-full flex-wrap justify-end gap-2">
          <Button busy={busy === "check"} disabled={running} onClick={() => void check()}>
            Nach Updates suchen
          </Button>
          <span className="flex-1" />
          <Button onClick={onClose}>Schließen</Button>
        </div>
      }
    >
      <div className="flex flex-col gap-4">
        <p>
          Es läuft <b>{build}</b>.{" "}
          {running
            ? null
            : found?.error
              ? found.error
              : available
                ? found!.version
                  ? `Neu ist Version ${found!.version}.`
                  : `Es gibt ${found!.behind === 1 ? "eine neuere Änderung" : `${found!.behind} neuere Änderungen`}.`
                : found && "Das ist die neueste Version."}
        </p>

        {!running && available && (
          <div className="flex flex-col gap-2">
            <div className="uwu-scroller max-h-48 overflow-y-auto">
              <ul className="list-disc pl-5 text-meta">
              {found!.commits.map((c, i) => (
                <li key={i} className="wrap-anywhere">
                  {c}
                </li>
              ))}
              </ul>
            </div>
            <a href={CHANGELOG} target="_blank" rel="noreferrer" className="self-start text-meta text-accent-ink underline">
              Alle Neuerungen
            </a>
          </div>
        )}

        <div role="status">
          {running && (
            <p className="flex items-center gap-2">
              <Spinner /> {job!.state === "waiting" ? "Der Helfer wird benachrichtigt …" : (RUNNING[job!.reason] ?? "Das Update läuft …")}
            </p>
          )}
          {job?.state === "done" && job.reason === "current" && !running && available && (
            <p>Das Image der neuen Version ist noch nicht fertig gebaut. Versuch es in ein paar Minuten noch einmal.</p>
          )}
          {job?.state === "rolledBack" && <p>Das letzte Update hat nicht geklappt: Die neue Version kam nicht hoch. Es läuft wieder die Version von vorher, mit ihrer Datenbank.</p>}
          {job?.state === "failed" && <p>{FAILED[job.reason] ?? "Das letzte Update ist fehlgeschlagen."}</p>}
        </div>
        {updates.log && job && (job.state === "failed" || job.state === "rolledBack" || running) && (
          <details>
            <summary className="cursor-pointer text-meta text-muted">Protokoll</summary>
            <pre className="uwu-scroller mt-2 max-h-56 overflow-auto rounded-xl bg-elevated p-3 text-caption whitespace-pre-wrap">{updates.log}</pre>
          </details>
        )}

        {!running && available && updates.helper && (
          <form onSubmit={run} className="flex flex-col gap-3">
            <Field label="Dein Passwort" error={problem || undefined}>
              {(id, describedBy) => <PasswordInput id={id} aria-describedby={describedBy} value={password} onChange={(e) => setPassword(e.target.value)} autoComplete="current-password" />}
            </Field>
            <Button type="submit" variant="primary" busy={busy === "run"} className="self-start">
              Jetzt aktualisieren
            </Button>
            <Hint>UwUDocs ist dabei kurz weg. Vorher wird die Datenbank gesichert. Kommt die neue Version nicht hoch, läuft danach wieder die alte.</Hint>
          </form>
        )}
        {problem && !(available && updates.helper) && <p className="text-danger-ink">{problem}</p>}

        {(!updates.helper || (job?.state === "failed" && job.reason === "helper")) && (
          <div className="flex flex-col gap-2">
            <p>Damit Updates von hier aus gehen, braucht der Server einmal einen kleinen Helfer. Führe dort diesen Befehl aus:</p>
            <SecretField value={updates.command} label="Befehl für den Server" onCopied={(m) => toasts.show(m, { tone: "success" })} />
            <Hint>UwUDocs startet dabei einmal neu. Der Container selbst bekommt keine Rechte auf dem Server: Er kann den Helfer nur um die neueste offizielle Version bitten.</Hint>
          </div>
        )}
      </div>
    </Dialog>
  );
}
