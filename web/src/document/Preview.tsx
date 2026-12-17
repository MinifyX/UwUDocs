import { Button, ICONS, Spinner } from "@uwusuite/design";
import { useRef, useState, useSyncExternalStore } from "react";
import type * as api from "../api";
import { INLINE_TYPES } from "../ui";
import { range, usePagePictures } from "./pages";

export interface Decrypted {
  url: string;
  text?: string;
}

// Touch browsers (iOS Safari, Android Chrome) show a PDF in an iframe as page 1 only, or not at all.
const TOUCH = "(pointer: coarse)";
const useTouch = () =>
  useSyncExternalStore(
    (on) => {
      const m = matchMedia(TOUCH);
      m.addEventListener("change", on);
      return () => m.removeEventListener("change", on);
    },
    () => matchMedia(TOUCH).matches,
  );

const BOX = "h-[60dvh] min-h-80 w-full rounded-card border border-hairline bg-elevated lg:h-[72dvh]";

/** The document itself; long PDFs get a strip of page pictures that jumps to a page. */
export function Preview({ doc, file }: { doc: api.Doc; file: Decrypted | null }) {
  const pdf = doc.content_type === "application/pdf";
  // A search hit starts on its page.
  const [page, setPage] = useState(doc.page ?? 1);
  const touch = useTouch();
  if (!file)
    return (
      <div className={`${BOX} grid place-items-center`}>
        <Spinner />
      </div>
    );
  if (pdf && touch) return <PagePictures doc={doc} url={file.url} />;
  if (pdf)
    return (
      <div className="flex flex-col gap-2">
        {/* A new src per page: the PDF viewer reads #page only when it loads. */}
        <iframe key={page} src={page > 1 ? `${file.url}#page=${page}` : file.url} title={`Vorschau: ${doc.filename}`} className={BOX} />
        {doc.pages > 2 && <Thumbs doc={doc} page={page} hit={doc.page ?? null} onPage={setPage} />}
      </div>
    );
  if (doc.content_type.startsWith("image/") && INLINE_TYPES.includes(doc.content_type))
    return (
      <div className={`${BOX} overflow-hidden`}>
        {/* The server turns PDFs for good; pictures stay as taken and are only shown upright. */}
        <img
          src={file.url}
          alt={`Vorschau: ${doc.filename}`}
          className="size-full object-contain"
          style={doc.turned ? { rotate: `${doc.turned}deg` } : undefined}
        />
      </div>
    );
  if (file.text !== undefined) return <pre className={`${BOX} overflow-auto p-3 text-meta whitespace-pre-wrap`}>{file.text}</pre>;
  return (
    <div className={`${BOX} grid place-items-center p-4 text-center text-muted`}>
      Für diesen Dateityp gibt es keine Vorschau. Lade ihn herunter, um ihn zu öffnen.
    </div>
  );
}

function Thumbs({ doc, page, hit, onPage }: { doc: api.Doc; page: number; hit: number | null; onPage: (n: number) => void }) {
  const pages = range(doc.pages);
  const pics = usePagePictures(doc.id, pages);
  return (
    <nav aria-label="Seiten" className="uwu-scroller">
      <ol className="flex gap-2 pb-1">
        {pages.map((n) => (
          <li key={n} className="shrink-0">
            <button
              type="button"
              aria-current={n === page ? "page" : undefined}
              aria-label={`Seite ${n}${n === hit ? ", Suchtreffer" : ""}`}
              onClick={() => onPage(n)}
              className="flex flex-col items-center gap-1 rounded-lg p-1 text-caption text-muted hover:bg-pink-tint/45 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent-solid aria-[current=page]:bg-pink-tint aria-[current=page]:font-semibold aria-[current=page]:text-pink-ink"
            >
              {pics[n] ? (
                <img src={pics[n]} alt="" className={`h-16 w-12 rounded-[3px] border bg-surface object-cover ${n === hit ? "border-2 border-accent-solid" : "border-line"}`} />
              ) : (
                <span aria-hidden="true" className={`h-16 w-12 rounded-[3px] border bg-surface ${n === hit ? "border-2 border-accent-solid" : "border-line"}`} />
              )}
              <span>
                {n}
                {n === hit && " · Treffer"}
              </span>
            </button>
          </li>
        ))}
      </ol>
    </nav>
  );
}

/** On touch screens: the pages as pictures to swipe through, and the PDF in the phone's own viewer. */
function PagePictures({ doc, url }: { doc: api.Doc; url: string }) {
  const pages = range(doc.pages);
  const pics = usePagePictures(doc.id, pages);
  // A search hit starts on its page, once; after that the person swipes.
  const shownHit = useRef(false);
  const toHit = (e: HTMLLIElement | null) => {
    if (!e || shownHit.current) return;
    shownHit.current = true;
    e.scrollIntoView({ block: "nearest", inline: "center" });
  };
  return (
    <div className="flex flex-col gap-3">
      {/* shortcut: page pictures come at thumbnail size (320px); ask the server for reading size once it offers one. */}
      <Button icon={ICONS.openExternal} onClick={() => window.open(url, "_blank", "noopener")} className="self-start">
        PDF öffnen
      </Button>
      {/* Side by side with a swipe, so the facts below stay near. */}
      <ol aria-label="Seiten" className="uwu-scroller flex snap-x snap-mandatory gap-3 pb-1">
        {pages.map((n) => (
          <li
            key={n}
            ref={n === doc.page && n > 1 && pics[n] ? toHit : undefined}
            className={`shrink-0 snap-center ${doc.pages > 1 ? "w-[85%]" : "w-full"}`}
          >
            {pics[n] ? (
              <img
                src={pics[n]}
                alt={`Seite ${n} von ${doc.pages}${n === doc.page ? ", Suchtreffer" : ""}`}
                className={`w-full rounded-card border bg-surface ${n === doc.page ? "border-2 border-accent-solid" : "border-hairline"}`}
              />
            ) : (
              <div className="grid aspect-[1/1.414] w-full place-items-center rounded-card border border-hairline bg-elevated">
                <Spinner />
              </div>
            )}
          </li>
        ))}
      </ol>
    </div>
  );
}
