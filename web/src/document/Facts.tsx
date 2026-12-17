import { Button, Field, Select, Spinner, TextInput } from "@uwusuite/design";
import { useEffect, useRef, useState, type FormEvent } from "react";
import * as api from "../api";
import { useWorkspace } from "../context";
import { euro, euroInput, isoToDe, keepTouched, parseEuro } from "../format";
import { KINDS } from "../model";
import { toasts } from "../ui";

type Key = keyof api.Fields;
type Def = { key: Key; label: string; type?: "date" | "money" | "kind"; mono?: boolean };

const GROUPS: { title: string; when?: (f: api.Fields) => boolean; fields: Def[] }[] = [
  {
    title: "Allgemein",
    fields: [
      { key: "kind", label: "Art", type: "kind" },
      { key: "title", label: "Titel" },
      { key: "sender", label: "Absender" },
      { key: "date", label: "Datum", type: "date" },
    ],
  },
  {
    title: "Arzt",
    when: (f) => f.kind === "medical_invoice" || f.kind === "medical_report" || !!f.doctor,
    fields: [{ key: "doctor", label: "Arzt" }],
  },
  {
    title: "Zahlung",
    fields: [
      { key: "total_cents", label: "Betrag", type: "money" },
      { key: "due", label: "Fällig am", type: "date" },
      { key: "iban", label: "IBAN", mono: true },
      { key: "invoice_number", label: "Rechnungsnummer" },
    ],
  },
  {
    title: "Vertrag",
    when: (f) => f.kind === "contract" || f.kind === "insurance" || !!f.cancel_by,
    fields: [{ key: "cancel_by", label: "Kündbar bis", type: "date" }],
  },
  {
    title: "Fahrzeug",
    when: (f) => f.kind === "vehicle" || !!f.plate || !!f.vin,
    fields: [
      { key: "plate", label: "Kennzeichen" },
      { key: "vin", label: "FIN", mono: true },
    ],
  },
];

function shown(f: api.Fields, d: Def): string | null {
  const v = f[d.key];
  if (v == null || v === "") return null;
  if (d.type === "money") return euro(v as number);
  if (d.type === "date") return isoToDe(v as string);
  if (d.type === "kind") return KINDS[v as api.Kind];
  return String(v);
}

/** What was recognised, grouped; "Bearbeiten" turns the same groups into a form. */
export function Facts({
  doc,
  details,
  editing,
  onEditing,
  onSaved,
}: {
  doc: api.Doc;
  details: api.Details | null;
  editing: boolean;
  onEditing: (on: boolean) => void;
  onSaved: (fields: api.Fields) => void;
}) {
  const w = useWorkspace();
  const [fields, setFields] = useState<api.Fields | null>(null);
  const [total, setTotal] = useState("");
  const [busy, setBusy] = useState(false);
  // Fields the person changed; a reload (reading finished) keeps them.
  const touched = useRef(new Set<Key>());
  useEffect(() => {
    if (!details) return;
    // Follows the server's copy, keeping what the person is typing.
    setFields((f) => keepTouched(details.fields, f, touched.current));
    if (!touched.current.has("total_cents")) setTotal(euroInput(details.fields.total_cents));
  }, [details]);

  if (!details || !fields) return <Spinner />;
  const cents = parseEuro(total);
  const groups = GROUPS.filter((g) => !g.when || g.when(fields));

  async function save(e: FormEvent) {
    e.preventDefault();
    if (!fields || cents === undefined) return;
    setBusy(true);
    try {
      const saved = { ...fields, total_cents: cents };
      await api.saveFields(doc.id, saved);
      touched.current.clear();
      onSaved(saved);
      toasts.show("Gespeichert.", { tone: "success" });
      onEditing(false);
      w.changed();
    } catch (e) {
      w.fail(e);
    } finally {
      setBusy(false);
    }
  }

  const set = (k: Key, v: string | null) => {
    touched.current.add(k);
    setFields({ ...fields, [k]: v && v.trim() ? v : null });
  };

  if (!editing) {
    const rows = groups.flatMap((g) => g.fields.map((d) => [d, shown(fields, d)] as const)).filter(([, v]) => v);
    return (
      <section aria-labelledby={`facts-${doc.id}`} className="rounded-card border border-hairline bg-surface px-5 py-4">
        <div className="mb-2 flex items-center gap-2">
          <h3 id={`facts-${doc.id}`} className="flex-1 text-caption font-bold tracking-wide text-muted uppercase">
            {details.edited ? "Erkannt, von Hand korrigiert" : "Erkannt"}
          </h3>
          <Button size="sm" variant="ghost" disabled={details.status === "pending"} onClick={() => onEditing(true)}>
            Bearbeiten
          </Button>
        </div>
        {details.status === "pending" ? (
          <p className="text-muted">Der Server liest das Dokument noch.</p>
        ) : rows.length === 0 ? (
          <p className="text-muted">Noch nichts erkannt. Über „Bearbeiten“ trägst du es selbst ein.</p>
        ) : (
          <dl className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-4 gap-y-2">
            {rows.map(([d, v]) => (
              <div key={d.key} className="contents">
                <dt className="text-muted">{d.label}</dt>
                <dd className={`font-semibold tabular-nums break-words ${d.mono ? "font-mono text-meta" : ""}`}>{v}</dd>
              </div>
            ))}
          </dl>
        )}
      </section>
    );
  }

  return (
    <form onSubmit={save} className="flex flex-col gap-4 rounded-card border border-hairline bg-surface p-4" aria-label="Felder bearbeiten">
      {groups.map((g) => (
        <fieldset key={g.title} className="grid gap-3 sm:grid-cols-2">
          <legend className="mb-2 text-caption font-bold tracking-wide text-muted uppercase">{g.title}</legend>
          {g.fields.map((d) => (
            <Field key={d.key} label={d.label} error={d.type === "money" && cents === undefined ? "Zum Beispiel 123,45" : undefined}>
              {(id) =>
                d.type === "kind" ? (
                  <Select id={id} value={fields.kind ?? ""} onChange={(e) => set("kind", e.target.value)}>
                    <option value="">Unbekannt</option>
                    {Object.entries(KINDS).map(([k, v]) => (
                      <option key={k} value={k}>
                        {v}
                      </option>
                    ))}
                  </Select>
                ) : d.type === "money" ? (
                  <TextInput
                    id={id}
                    inputMode="decimal"
                    value={total}
                    onChange={(e) => {
                      touched.current.add("total_cents");
                      setTotal(e.target.value);
                    }}
                  />
                ) : (
                  <TextInput
                    id={id}
                    type={d.type === "date" ? "date" : "text"}
                    maxLength={200}
                    value={(fields[d.key] as string | null | undefined) ?? ""}
                    onChange={(e) => set(d.key, e.target.value)}
                  />
                )
              }
            </Field>
          ))}
        </fieldset>
      ))}
      <div className="flex flex-wrap justify-end gap-2">
        <Button
          onClick={() => {
            touched.current.clear();
            setFields(details.fields);
            setTotal(euroInput(details.fields.total_cents));
            onEditing(false);
          }}
        >
          Abbrechen
        </Button>
        <Button type="submit" variant="primary" busy={busy} disabled={cents === undefined}>
          Speichern
        </Button>
      </div>
    </form>
  );
}
