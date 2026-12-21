// One inbox entry in words and its buttons. Used on the inbox page and as the note block of a document.
import { Button } from "@uwusuite/design";
import { useState } from "react";
import * as api from "../api";
import { useWorkspace } from "../context";
import { euro, isoToDe } from "../format";
import { deadlineText, KINDS, label, type InboxItem } from "../model";
import { toasts } from "../ui";

export const ITEM_BADGE: Record<InboxItem["kind"], string> = {
  split: "Aufteilen?",
  duplicate: "Doppelt",
  purchase: "Gleicher Kauf",
  merge: "Zusammenführen?",
  quality: "Schwer lesbar",
  unreadable: "Nicht lesbar",
  photo: "Fotos",
  due: "Frist",
  check: "Prüfen",
  new: "Neu",
};

/** Page ranges of the parts, e.g. ["1–2", "3", "4–6"]. */
export function partRanges(pages: number, cuts: number[]) {
  const starts = [1, ...cuts];
  return starts.map((a, i) => {
    const b = (starts[i + 1] ?? pages + 1) - 1;
    return a === b ? `${a}` : `${a}–${b}`;
  });
}

/** What the entry is about, in one sentence. */
export function useItemText(item: InboxItem): string {
  const w = useWorkspace();
  const d = item.doc;
  switch (item.kind) {
    case "split": {
      const cuts = d.split_at ?? [];
      return `Enthält wohl ${cuts.length + 1} Dokumente: Seite ${partRanges(d.pages, cuts).join(" · Seite ")}.`;
    }
    case "duplicate": {
      const o = d.duplicate_of ? w.find(d.duplicate_of) : undefined;
      return `Gleicher Inhalt wie „${o ? label(o) : "ein anderes Dokument"}“. Die besser lesbare Fassung bleibt.`;
    }
    case "purchase": {
      const n = (item.others?.length ?? 0) + 1;
      const money = d.fields?.total_cents != null ? ` über ${euro(d.fields.total_cents)}` : "";
      return `${n} Belege gehören wohl zum selben Kauf${money}${d.paid ? ", schon bezahlt" : ""}. Der Betrag zählt nur einmal, bei „${label(d)}“.`;
    }
    case "merge": {
      const o = d.merge_with ? w.find(d.merge_with) : undefined;
      return `Geht wohl weiter von „${o ? label(o) : "einem anderen Dokument"}“. Zu einer PDF zusammenführen?`;
    }
    case "quality":
      return `Schwer lesbar: ${d.quality.join("; ")}. Am besten neu scannen.`;
    case "unreadable":
      return "Der Server konnte keinen Text darin lesen.";
    case "photo":
      if (d.photos?.ask)
        return `${d.photos.count === 1 ? "Ein Bild" : `${d.photos.count} Bilder`} erkannt, vielleicht medizinisch (z. B. CT oder Röntgen). Nach Immich geht nichts davon, solange du es nicht sagst.`;
      return d.photos?.error
        ? `${d.photos.count === 1 ? "Ein Foto" : `${d.photos?.count} Fotos`} erkannt, nach Immich ging es nicht: ${d.photos.error}`
        : `${d.photos?.count === 1 ? "Ein Foto" : `${d.photos?.count} Fotos`} erkannt. Verbinde Immich, dann gehen sie dorthin.`;
    case "due": {
      const dl = item.deadline!;
      const money = dl.what === "due" && d.fields?.total_cents != null ? `${euro(d.fields.total_cents)} ` : "";
      return dl.what === "due"
        ? `${money}${deadlineText(dl)}${d.fields?.iban ? ` an ${d.fields.iban}` : ""}.`
        : `Kündigung muss bis ${isoToDe(dl.date)} angekommen sein.`;
    }
    case "check":
      return `Nicht sicher erkannt: ${item.missing?.join(", ")}.`;
    case "new":
      return "Neu abgelegt. Passt alles?";
  }
}

/** The facts of a new document as small chips: Art, Bereich, Betrag, Fällig. */
export function FactChips({ doc }: { doc: api.Doc }) {
  const w = useWorkspace();
  const f = doc.fields;
  const chips: [string, string][] = [];
  if (f?.kind) chips.push(["Art", KINDS[f.kind]]);
  const areas = w.areas.filter((a) => doc.areas.includes(a.id)).map((a) => a.name);
  if (areas.length) chips.push(["Bereich", areas.join(", ")]);
  if (f?.total_cents != null) chips.push(["Betrag", euro(f.total_cents)]);
  if (f?.due) chips.push(["Fällig", isoToDe(f.due)]);
  if (f?.cancel_by) chips.push(["Kündbar bis", isoToDe(f.cancel_by)]);
  if (f?.plate) chips.push(["Kennzeichen", f.plate]);
  if (!chips.length) return null;
  return (
    <ul className="flex flex-wrap gap-1.5" aria-label="Erkannt">
      {chips.map(([k, v]) => (
        <li key={k} className="rounded-full border border-hairline bg-surface px-2.5 py-0.5 text-meta">
          <span className="text-muted">{k}</span> {v}
        </li>
      ))}
    </ul>
  );
}

/** Keeps the copy instead of the original: no longer a duplicate, the original goes to the bin. */
export async function keepCopy(copy: api.Doc, original: api.Doc) {
  await api.dismiss(copy.id, "duplicate");
  await api.remove(original.id);
}

/** Picks this one paper of several to go; the comparison then shows what goes and what stays. */
export function RemoveOne({ doc, onPick }: { doc: api.Doc; onPick: (bin: string) => void }) {
  return (
    <Button size="sm" onClick={() => onPick(doc.id)} aria-label={`Nur „${label(doc)}“ (${doc.filename}) löschen`}>
      Nur dieses löschen
    </Button>
  );
}

/** Only PDFs and JPEG pictures can be put into one PDF (the server refuses the rest). */
export const mergeable = (d: api.Doc) => d.content_type === "application/pdf" || d.content_type === "image/jpeg";

/** Appends every side paper to the main paper, one after the other (each merge makes a new document). */
export async function mergePurchase(main: api.Doc, others: api.Doc[]) {
  let into = main.id;
  for (const o of others) into = await api.merge(o.id, into);
  return into;
}

/**
 * The buttons for one entry. `onEdit`: shown in the open document, which opens its form itself, so
 * "Öffnen" is left out. `onDone`: after an action went through (a viewer around it closes).
 * `onPick`: which of two versions goes is shown first, side by side. `compared`: already side by
 * side, each version has its own button.
 */
export function ItemActions({
  item,
  onEdit,
  onDone,
  onPick,
  compared = false,
  cuts: edited,
}: {
  item: InboxItem;
  onEdit?: () => void;
  onDone?: () => void;
  onPick?: (bin: string) => void;
  compared?: boolean;
  cuts?: number[];
}) {
  const inDoc = !!onEdit;
  const w = useWorkspace();
  const [busy, setBusy] = useState(false);
  const d = item.doc;
  async function act(call: () => Promise<unknown>, done: string, gone = false) {
    setBusy(true);
    try {
      await call();
      toasts.show(done, { tone: "success" });
      onDone?.();
      w.changed(gone ? d.id : undefined);
    } catch (e) {
      w.fail(e);
    } finally {
      setBusy(false);
    }
  }
  const tick = (label = "Erledigt") => (
    <Button size="sm" variant="ghost" onClick={() => w.ack([item.key])}>
      {label}
    </Button>
  );
  const open = !inDoc && (
    <Button
      size="sm"
      onClick={() => {
        onDone?.();
        w.open(d);
      }}
    >
      Öffnen
    </Button>
  );
  const other = (id: string | null, text: string) => {
    const o = id ? w.find(id) : undefined;
    return (
      o && (
        <Button
          size="sm"
          variant="ghost"
          onClick={() => {
            onDone?.();
            w.open(o);
          }}
        >
          {text}
        </Button>
      )
    );
  };
  let buttons;
  switch (item.kind) {
    case "split": {
      const cuts = edited ?? d.split_at ?? [];
      buttons = (
        <>
          <Button
            size="sm"
            variant="primary"
            disabled={busy || cuts.length === 0}
            onClick={() => void act(() => api.split(d.id, edited), `In ${cuts.length + 1} Dokumente aufgeteilt. Das Original liegt im Papierkorb.`, true)}
          >
            {cuts.length ? `In ${cuts.length + 1} Dokumente aufteilen` : "Erst einen Schnitt setzen"}
          </Button>
          <Button
            size="sm"
            disabled={busy}
            onClick={() => {
              onDone?.();
              w.split(d, cuts);
            }}
          >
            Schnitte ändern
          </Button>
          <Button size="sm" variant="ghost" disabled={busy} onClick={() => void act(() => api.dismiss(d.id, "split"), "Gemerkt: ist ein Dokument.")}>
            Ist ein Dokument
          </Button>
        </>
      );
      break;
    }
    case "duplicate": {
      const o = d.duplicate_of ? w.find(d.duplicate_of) : undefined;
      buttons = (
        <>
          {!compared && (
            <Button
              size="sm"
              variant="primary"
              disabled={busy}
              onClick={() => (o && onPick ? onPick(d.id) : void act(() => api.remove(d.id), "Kopie in den Papierkorb gelegt, das Original bleibt.", true))}
            >
              {inDoc && o ? "Diese Kopie löschen, Original behalten" : o ? "Original behalten" : "Diese Kopie löschen"}
            </Button>
          )}
          {o && !compared && (
            <Button
              size="sm"
              disabled={busy}
              onClick={() => (onPick ? onPick(o.id) : void act(() => keepCopy(d, o), "Original in den Papierkorb gelegt, die Kopie bleibt.", true))}
            >
              {inDoc ? "Diese Kopie behalten, Original löschen" : "Kopie behalten"}
            </Button>
          )}
          <Button size="sm" disabled={busy} onClick={() => void act(() => api.dismiss(d.id, "duplicate"), "Gemerkt: kein Duplikat.")}>
            Beide behalten
          </Button>
          {other(d.duplicate_of, "Original öffnen")}
        </>
      );
      break;
    }
    case "purchase": {
      const others = item.others ?? [];
      buttons = (
        <>
          {[d, ...others].every(mergeable) && (
            <Button
              size="sm"
              variant="primary"
              disabled={busy}
              onClick={() => void act(() => mergePurchase(d, others), "Zu einem Dokument zusammengelegt. Die Einzelteile liegen im Papierkorb.", true)}
            >
              Zu einem Dokument zusammenlegen
            </Button>
          )}
          {others.length === 1 && (
            <Button size="sm" disabled={busy} onClick={() => void act(() => api.dismiss(others[0]!.id, "purchase"), "Gemerkt: gehört nicht dazu.")}>
              Gehört nicht dazu
            </Button>
          )}
          {open}
        </>
      );
      break;
    }
    case "merge":
      buttons = (
        <>
          <Button size="sm" variant="primary" disabled={busy} onClick={() => void act(() => api.merge(d.id), "Zusammengeführt. Die beiden Teile liegen im Papierkorb.", true)}>
            Zusammenführen
          </Button>
          <Button size="sm" disabled={busy} onClick={() => void act(() => api.dismiss(d.id, "merge"), "Gemerkt: gehört nicht zusammen.")}>
            Gehört nicht zusammen
          </Button>
          {other(d.merge_with, "Anderes öffnen")}
        </>
      );
      break;
    case "quality":
      buttons = (
        <>
          {open}
          <Button size="sm" variant="ghost" disabled={busy} onClick={() => void act(() => api.dismiss(d.id, "quality"), "Wird nicht mehr gemeldet.")}>
            Nicht mehr melden
          </Button>
        </>
      );
      break;
    case "unreadable":
      buttons = (
        <>
          {open}
          <Button size="sm" disabled={busy} onClick={() => void act(() => api.remove(d.id), "In den Papierkorb gelegt.", true)}>
            Löschen
          </Button>
          {tick("Behalten")}
        </>
      );
      break;
    case "photo":
      if (d.photos?.ask) {
        buttons = (
          <>
            <Button size="sm" variant="primary" disabled={busy} onClick={() => void act(() => api.dismiss(d.id, "photo"), "Bleibt nur in UwUDocs.")}>
              Hier behalten
            </Button>
            {w.immich?.connected && (
              <Button size="sm" disabled={busy} onClick={() => void act(() => api.sendToImmich(d.id), "Geht nach Immich.")}>
                Nach Immich
              </Button>
            )}
            {open}
          </>
        );
        break;
      }
      buttons = (
        <>
          {!w.immich?.connected ? (
            <Button size="sm" variant="primary" onClick={w.connectImmich}>
              Mit Immich verbinden
            </Button>
          ) : (
            <Button size="sm" variant="primary" disabled={busy} onClick={() => void act(api.retryImmich, "Wird erneut gesendet.")}>
              Erneut senden
            </Button>
          )}
          <Button size="sm" variant="ghost" disabled={busy} onClick={() => void act(() => api.dismiss(d.id, "photo"), "Gemerkt: kein Foto.")}>
            Ist kein Foto
          </Button>
        </>
      );
      break;
    case "due":
      buttons = (
        <>
          {open}
          {item.deadline?.what === "due" && d.fields?.iban && (
            <Button
              size="sm"
              onClick={() =>
                void navigator.clipboard
                  .writeText(d.fields!.iban!.replace(/\s/g, ""))
                  .then(() => toasts.show("IBAN kopiert.", { tone: "success" }), w.fail)
              }
            >
              IBAN kopieren
            </Button>
          )}
          <Button size="sm" variant="primary" onClick={() => w.ack([item.key])}>
            {item.deadline?.what === "due" ? "Als bezahlt abhaken" : "Erledigt"}
          </Button>
        </>
      );
      break;
    case "check":
      buttons = (
        <>
          <Button size="sm" variant="primary" onClick={() => (onEdit ? onEdit() : w.open(d, true))}>
            Ergänzen
          </Button>
          {tick("Passt so")}
        </>
      );
      break;
    case "new":
      buttons = (
        <>
          {open}
          <Button size="sm" variant="primary" onClick={() => w.ack([item.key])}>
            Passt, ablegen
          </Button>
        </>
      );
      break;
  }
  // Anything in the inbox can go: these two say it already. With several papers on show each has
  // its own button (`RemoveOne`), so nobody has to guess which one goes.
  const several = !inDoc && (item.kind === "purchase" || item.kind === "merge");
  const trash = !several && item.kind !== "duplicate" && item.kind !== "unreadable" && (
    <Button size="sm" variant="ghost" disabled={busy} onClick={() => void act(() => api.remove(d.id), "In den Papierkorb gelegt.", true)}>
      In den Papierkorb
    </Button>
  );
  return (
    <div className="flex flex-wrap gap-2">
      {buttons}
      {trash}
    </div>
  );
}
