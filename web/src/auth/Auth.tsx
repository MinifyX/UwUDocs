import { Button, Field, Fingerprint, Hint, PasswordInput, SecretField, TextInput, Wordmark } from "@uwusuite/design";
import { useState, type FormEvent } from "react";
import * as api from "../api";
import { message } from "../ui";

export function KeyChanged({ current, onAccept }: { current: string; onAccept: () => void }) {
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

export function Auth({ onDone }: { onDone: () => void }) {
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
        {(id) => <TextInput id={id} required autoComplete="username" autoCapitalize="none" autoCorrect="off" spellCheck={false} enterKeyHint="next" value={f.name} onChange={set("name")} />}
      </Field>
      {mode === "recover" && (
        <Field label="Wiederherstellungsschlüssel">
          {(id) => (
            <TextInput id={id} required autoComplete="off" autoCapitalize="none" autoCorrect="off" spellCheck={false} value={f.key} onChange={set("key")} />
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
            <TextInput id={id} required autoComplete="off" autoCapitalize="none" autoCorrect="off" spellCheck={false} value={f.code} onChange={set("code")} />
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
