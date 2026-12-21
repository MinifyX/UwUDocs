import { Button, ICONS } from "@uwusuite/design";
import { useEffect, useState } from "react";
import * as api from "../api";
import { useWorkspace } from "../context";
import { PageViewer } from "../document/PageViewer";
import { label, type InboxItem } from "../model";
import { toasts } from "../ui";
import { ItemActions, keepCopy } from "./items";
import { compareQuality, losesPages, qualityText } from "./quality";

/**
 * Several papers side by side. Nothing goes at the first click: it marks which paper goes and which
 * stays, the second click does it, and the message afterwards takes it back.
 */
export function Compare({
  title,
  item,
  docs,
  names,
  bin: start = null,
  onClose,
}: {
  title: string;
  item: InboxItem;
  docs: api.Doc[];
  /** What each one is ("Original", "Kopie"); without: its title. */
  names?: string[];
  /** Already marked to go when it opens. */
  bin?: string | null;
  onClose: () => void;
}) {
  const w = useWorkspace();
  const [bin, setBin] = useState<string | null>(start);
  const [busy, setBusy] = useState(false);
  const duplicate = item.kind === "duplicate";
  const two = docs.length === 2;
  const quality = useQuality(two ? docs[0]!.id : null, docs[1]?.id ?? "");
  // Two parts of a letter are different pages: neither is the better one.
  const better = quality && item.kind !== "merge" ? compareQuality(quality[0], quality[1]) : null;
  const nameOf = (d: api.Doc) => names?.[docs.indexOf(d)] ?? label(d);
  const going = docs.find((d) => d.id === bin);
  const staying = docs.filter((d) => d.id !== bin);

  async function remove(d: api.Doc) {
    setBusy(true);
    try {
      if (duplicate && d.id !== item.doc.id) await keepCopy(item.doc, d);
      else await api.remove(d.id);
      toasts.show(`„${d.filename}“ liegt im Papierkorb. ${staying.map((x) => `„${x.filename}“`).join(", ")} ${staying.length > 1 ? "bleiben" : "bleibt"}.`, {
        tone: "success",
        action: { label: "Rückgängig", run: () => void api.restore(d.id).then(() => w.changed(), w.fail) },
      });
      onClose();
      w.changed(d.id);
    } catch (e) {
      w.fail(e);
    } finally {
      setBusy(false);
    }
  }

  return (
    <PageViewer
      title={title}
      docs={docs}
      fates={going && docs.map((d) => (d === going ? "bin" : "keep"))}
      versions={duplicate}
      onClose={onClose}
      captions={docs.map((d, i) => (
        <div key={d.id} className="flex w-full min-w-0 flex-col items-center gap-1.5">
          <span className="flex w-full min-w-0 flex-col items-center text-center">
            <span className="max-w-full wrap-anywhere">
              <b>{nameOf(d)}</b>: {d.filename}
            </span>
            {quality?.[i] && <span className="text-caption">{qualityText(quality[i])}</span>}
            {better === "ab"[i] && <span className="text-caption font-semibold text-success-ink">Bessere Qualität</span>}
          </span>
          {!going && (
            <Button
              size="sm"
              variant={duplicate ? "primary" : undefined}
              onClick={() => setBin(duplicate && two ? docs[1 - i]!.id : d.id)}
              aria-label={duplicate ? `${nameOf(d)} (${d.filename}) behalten` : `Nur „${label(d)}“ (${d.filename}) löschen`}
            >
              {duplicate ? "Dieses behalten" : "Nur dieses löschen"}
            </Button>
          )}
        </div>
      ))}
      footer={(pages) => {
        const count = (d: api.Doc) => pages[docs.indexOf(d)] ?? d.pages;
        const many = (d: api.Doc) => (count(d) > 1 ? `${count(d)} Seiten` : "1 Seite");
        return going ? (
          <div className="flex w-full flex-wrap items-center justify-end gap-x-4 gap-y-2">
            <div role="status" className="min-w-0 flex-1 basis-72 wrap-anywhere">
              <p>
                <b className="text-danger-ink">Weg kommt:</b> {nameOf(going)} ({going.filename}, {many(going)})
              </p>
              <p>
                <b className="text-success-ink">Bleibt:</b> {staying.map((d) => `${nameOf(d)} (${d.filename}, ${many(d)})`).join(" · ")}
              </p>
              {duplicate && losesPages(count(going), staying.map(count)) && (
                <p className="font-semibold text-warning-ink">Achtung: Was wegkommt, hat mehr Seiten. Vielleicht fehlt sonst die Rückseite.</p>
              )}
            </div>
            <div className="flex flex-wrap gap-2">
              <Button size="sm" disabled={busy} onClick={() => setBin(null)}>
                Doch nicht
              </Button>
              <Button size="sm" variant="danger" icon={ICONS.delete} busy={busy} onClick={() => void remove(going)}>
                In den Papierkorb
              </Button>
            </div>
          </div>
        ) : (
          <ItemActions item={item} onDone={onClose} onPick={setBin} compared />
        );
      }}
    />
  );
}

/** How good both versions are; `null` while loading, when not asked (`a` null) or when it cannot be told. */
function useQuality(a: string | null, b: string) {
  const [both, setBoth] = useState<{ key: string; q: [api.Quality, api.Quality] } | null>(null);
  const key = `${a}:${b}`;
  useEffect(() => {
    if (!a) return;
    let live = true;
    // Only extra information: without it the comparison still works.
    Promise.all([api.quality(a), api.quality(b)]).then(
      (q) => live && setBoth({ key: `${a}:${b}`, q }),
      () => undefined,
    );
    return () => {
      live = false;
    };
  }, [a, b]);
  return both?.key === key ? both.q : null;
}
