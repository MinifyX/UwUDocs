import { Button, EmptyState, Field, Menu, Pill, Spinner, TextInput } from "@uwusuite/design";
import { Car as CarIcon } from "lucide-react";
import { useEffect, useState } from "react";
import * as api from "../api";
import { useWorkspace } from "../context";
import { euro, isoToDe } from "../format";
import { addDays, countsMoney, deadlines, KINDS, kindOf, label, subtitle, today } from "../model";
import { cars, norm, type Car } from "../vehicles";

const isVin = (k: string) => norm(k).length === 17;
const shortVin = (k: string) => `${k.slice(0, 3)}…${k.slice(-4)}`;
const H2 = "text-caption font-bold tracking-wide text-muted uppercase";

/** The car file: each car with its deadlines, costs and papers. */
export function Vehicles({ docs }: { docs: api.Doc[] }) {
  const w = useWorkspace();
  const { fail } = w;
  const [vehicles, setVehicles] = useState<api.Vehicle[] | null>(null);
  const [pick, setPick] = useState(0);
  useEffect(() => {
    api.vehicles().then(setVehicles).catch(fail);
  }, [fail]);
  async function save(next: api.Vehicle[]) {
    try {
      await api.saveVehicles(next);
      setVehicles(next);
    } catch (e) {
      fail(e);
    }
  }
  if (!vehicles) return <Spinner />;
  const found = cars(docs, vehicles);
  const loose = docs.filter((d) => d.fields?.kind === "vehicle" && !d.fields.plate && !d.fields.vin);
  const car = found[Math.min(pick, found.length - 1)];
  const entry = (c: Car, name: string, keys = c.keys): api.Vehicle => ({
    id: c.vehicle?.id ?? crypto.randomUUID(),
    name: name.trim().slice(0, 40),
    keys: keys.slice(0, 20),
  });
  const others = (...gone: Car[]) => vehicles.filter((v) => !gone.some((c) => c.vehicle?.id === v.id));

  return (
    <div className="flex flex-col gap-4 px-4 pt-5 pb-28 md:px-8 md:pt-6 md:pb-10">
      {found.length === 0 ? (
        <>
          <h1 className="text-title font-bold">Fahrzeuge</h1>
          <EmptyState title="Noch keine Fahrzeuge" body="Ein Auto erscheint, sobald ein Dokument ein Kennzeichen oder eine FIN zeigt." />
        </>
      ) : (
        <>
          {found.length > 1 && (
            <div role="group" aria-label="Fahrzeug wählen" className="flex flex-wrap gap-2">
              {found.map((c, i) => (
                <Pill key={c.keys.join()} active={c === car} aria-pressed={c === car} onClick={() => setPick(i)}>
                  {c.name}
                </Pill>
              ))}
            </div>
          )}
          {car && (
            <CarFile
              key={car.keys.join()}
              car={car}
              others={found.filter((o) => o !== car)}
              onRename={(name) => void save([...others(car), entry(car, name)])}
              onJoin={(o) => void save([...others(car, o), entry(car, car.vehicle?.name || o.vehicle?.name || "", [...car.keys, ...o.keys])])}
              onSplit={() => void save(others(car))}
            />
          )}
        </>
      )}
      {loose.length > 0 && (
        <section aria-labelledby="loose" className="flex flex-col gap-1 rounded-card border border-hairline bg-surface px-3 py-4">
          <h2 id="loose" className={`${H2} px-2`}>
            Ohne Kennzeichen und FIN
          </h2>
          <DocLines docs={loose} />
        </section>
      )}
    </div>
  );
}

function CarFile({
  car,
  others,
  onRename,
  onJoin,
  onSplit,
}: {
  car: Car;
  others: Car[];
  onRename: (name: string) => void;
  onJoin: (other: Car) => void;
  onSplit: () => void;
}) {
  const [name, setName] = useState(car.vehicle?.name ?? "");
  const from = today();
  const year = new Date().getFullYear();
  const plates = car.keys.filter((k) => !isVin(k));
  const vin = car.keys.find(isVin);
  const inYear = car.docs.filter((d) => (d.fields?.date ? Number(d.fields.date.slice(0, 4)) : new Date(d.created_at * 1000).getFullYear()) === year);
  const byKind = new Map<string, number>();
  for (const d of inYear) {
    const c = d.fields?.total_cents;
    if (c != null && countsMoney(d)) byKind.set(KINDS[kindOf(d)], (byKind.get(KINDS[kindOf(d)]) ?? 0) + c);
  }
  const total = [...byKind.values()].reduce((a, b) => a + b, 0);
  const max = Math.max(1, ...byKind.values());
  const perMonth = Math.round(total / (new Date().getMonth() + 1));
  const due = deadlines(car.docs, from).slice(0, 4);
  const akte = [...car.docs].sort((a, b) => (b.fields?.date ?? "").localeCompare(a.fields?.date ?? ""));
  const line = [
    // The list is newest first, so the first plate seen is the current one.
    plates.length ? `Kennzeichen ${plates[0]}${plates.length > 1 ? ` (vorher ${plates.slice(1).join(", ")})` : ""}` : null,
    vin ? `FIN ${shortVin(vin)}` : null,
    `${car.docs.length} ${car.docs.length === 1 ? "Dokument" : "Dokumente"}`,
  ].filter(Boolean);

  return (
    <>
      <section aria-labelledby="car-name" className="flex flex-wrap items-center gap-6 rounded-card border border-hairline bg-surface px-6 py-5">
        <span aria-hidden="true" className="grid size-16 place-items-center rounded-card bg-avatar-sky text-avatar-sky-ink">
          <CarIcon size={32} strokeWidth={1.6} />
        </span>
        <div className="min-w-60 flex-1">
          <h1 id="car-name" className="text-title font-bold">
            {car.name}
          </h1>
          <p className="text-muted">{line.join(" · ")}</p>
        </div>
        <dl className="flex flex-wrap gap-6">
          <div>
            <dt className="text-caption text-muted">Kosten {year}</dt>
            <dd className="text-title font-bold tabular-nums">{euro(total)}</dd>
          </div>
          <div>
            <dt className="text-caption text-muted">pro Monat</dt>
            <dd className="text-title font-bold tabular-nums">{euro(perMonth)}</dd>
          </div>
        </dl>
      </section>

      {due.length > 0 && (
        <ul aria-label="Fristen" className="grid grid-cols-[repeat(auto-fit,minmax(200px,1fr))] gap-3">
          {due.map((d) => {
            const warn = d.date <= addDays(from, 30);
            return (
              <li key={`${d.doc.id}${d.what}`} className={`flex flex-col gap-0.5 rounded-card px-4 py-3.5 ${warn ? "bg-warning-tint" : "border border-hairline bg-surface"}`}>
                <span className={`${H2} ${warn ? "text-warning-ink" : ""}`}>{KINDS[kindOf(d.doc)]}</span>
                <b className="text-section">
                  {d.what === "due" ? "fällig" : "kündbar bis"} {isoToDe(d.date)}
                </b>
                <span className="truncate text-meta text-muted">
                  {label(d.doc)}
                  {d.doc.fields?.total_cents != null && ` · ${euro(d.doc.fields.total_cents)}`}
                </span>
              </li>
            );
          })}
        </ul>
      )}

      <div className="flex flex-wrap items-start gap-4">
        <section aria-labelledby="car-costs" className="flex flex-[1_1_300px] flex-col gap-2.5 rounded-card border border-hairline bg-surface px-5 py-4">
          <h2 id="car-costs" className={H2}>
            Kosten {year} nach Art
          </h2>
          {byKind.size === 0 ? (
            <p className="text-muted">Keine Beträge in diesem Jahr.</p>
          ) : (
            [...byKind].map(([k, c]) => (
              <div key={k} className="grid grid-cols-[110px_minmax(0,1fr)_80px] items-center gap-2.5">
                <span className="truncate">{k}</span>
                <span aria-hidden="true" className="h-2.5 overflow-hidden rounded-full bg-hairline">
                  <span className="block h-full rounded-full bg-accent-solid" style={{ width: `${(c / max) * 100}%` }} />
                </span>
                <span className="text-right font-semibold tabular-nums">{euro(c)}</span>
              </div>
            ))
          )}
        </section>
        <section aria-labelledby="car-akte" className="flex flex-[2_1_420px] flex-col gap-1 rounded-card border border-hairline bg-surface px-3 py-4">
          <h2 id="car-akte" className={`${H2} px-2 pb-1`}>
            Akte
          </h2>
          <DocLines docs={akte} dated />
        </section>
      </div>

      <details className="uwu-disclosure rounded-card border border-hairline bg-surface">
        <summary className="min-h-11 cursor-pointer px-5 py-3 font-semibold">Fahrzeug bearbeiten</summary>
        <div className="flex flex-col gap-3 px-5 pb-3">
          <p className="text-meta text-muted">
            Ein Auto erkennt UwUDocs an der FIN. Ein früheres Kennzeichen gehört dazu, sobald ein Dokument beide zeigt; sonst legst du zwei Einträge hier zusammen.
          </p>
          <form
            className="flex flex-wrap items-end gap-2"
            onSubmit={(e) => {
              e.preventDefault();
              onRename(name);
            }}
          >
            <Field label="Name">
              {(id) => <TextInput id={id} maxLength={40} placeholder="z. B. Kombi" value={name} onChange={(e) => setName(e.target.value)} className="w-60" />}
            </Field>
            <Button type="submit">Speichern</Button>
          </form>
          <div className="flex flex-wrap gap-2">
            {others.length > 0 && (
              <Menu
                label="Zusammenlegen"
                trigger={({ toggle, open: _open, ...aria }) => (
                  <Button {...aria} onClick={toggle}>
                    Ist dasselbe Auto wie …
                  </Button>
                )}
                items={others.map((o) => ({ label: `${o.name} (${o.keys.join(", ")})`, onSelect: () => onJoin(o) }))}
              />
            )}
            {car.vehicle && car.vehicle.keys.length > 1 && (
              <Button variant="ghost" onClick={onSplit}>
                Zusammenlegung lösen
              </Button>
            )}
          </div>
        </div>
      </details>
    </>
  );
}

function DocLines({ docs, dated = false }: { docs: api.Doc[]; dated?: boolean }) {
  const w = useWorkspace();
  return (
    <ul className="flex flex-col">
      {docs.map((d) => (
        <li key={d.id}>
          <button
            type="button"
            onClick={() => w.open(d)}
            className={`grid w-full items-center gap-3 rounded-xl px-2 py-2 text-left hover:bg-pink-tint/45 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent-solid ${dated ? "grid-cols-[76px_minmax(0,1fr)_auto]" : "grid-cols-[minmax(0,1fr)_auto]"}`}
          >
            {dated && <span className="text-meta text-muted tabular-nums">{d.fields?.date ? isoToDe(d.fields.date) : ""}</span>}
            <span className="min-w-0">
              <b className="block truncate">{label(d)}</b>
              <span className="block truncate text-meta text-muted">{dated ? d.fields?.sender || subtitle(d) : subtitle(d)}</span>
            </span>
            <span className="text-meta font-semibold tabular-nums">{d.fields?.total_cents != null ? euro(d.fields.total_cents) : ""}</span>
          </button>
        </li>
      ))}
    </ul>
  );
}
