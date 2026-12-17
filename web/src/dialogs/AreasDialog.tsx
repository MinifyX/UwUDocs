import { Button, Dialog, Field, Hint, ICONS, IconButton, TextInput } from "@uwusuite/design";
import { useState, type FormEvent } from "react";
import * as api from "../api";
import { toasts } from "../ui";

/** Add, rename and remove areas and their words. */
export function AreasDialog({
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
