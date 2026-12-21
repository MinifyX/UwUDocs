import { Button, IconButton, Spinner } from "@uwusuite/design";
import { MoveHorizontal, RotateCw, Scan } from "lucide-react";
import { useCallback, useEffect, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import * as api from "../api";
import { decodeText, viewKind, type ViewKind } from "../document/kind";
import { range } from "../document/pages";
import { message, saveBlob, toasts } from "../ui";
import { EndTools, HelpDialog, Toolbar, WIDE, ZoomTools, clampZoom, step, useFullscreen, usePrefs, useSize, useZoomGestures, zoomOf, type Frame } from "./common";
import { CtView } from "./CtView";
import { MailView } from "./MailView";
import { PdfPage, PdfView, ServerPages, usePdf } from "./PdfView";
import "./viewer.css";

export interface ViewerProps {
  doc: api.Doc;
  /** The decrypted original, when the caller has it already; otherwise the viewer fetches it. */
  file?: Uint8Array | null;
  /** Start here (PDFs), e.g. the page of a search hit. */
  page?: number;
  /** Look for this right away (PDFs). */
  query?: string;
  /** Given: a button opens the big view. */
  onExpand?: () => void;
  className?: string;
}

/** Bytes from the server once per document; `null` while loading. */
function useBytes(load: (() => Promise<Uint8Array>) | null, key: string) {
  const [state, setState] = useState<{ key: string; bytes?: Uint8Array; error?: unknown } | null>(null);
  const loadRef = useRef(load);
  useEffect(() => {
    loadRef.current = load;
  });
  useEffect(() => {
    if (!loadRef.current) return;
    let live = true;
    loadRef.current().then(
      (bytes) => live && setState({ key, bytes }),
      (error: unknown) => live && setState({ key, error }),
    );
    return () => {
      live = false;
    };
  }, [key]);
  return state?.key === key ? state : null;
}

/** The ways to show a document, best first: as what it is, as the PDF the server makes of it (which it can of
 * every file), as the server's pictures of the pages (where the browser cannot draw PDFs). */
type Way = ViewKind | "pictures" | "ct";
const waysOf = (kind: ViewKind, ct: boolean): Way[] => (ct ? ["ct", "office", "pictures"] : kind === "office" ? ["office", "pictures"] : [kind, "office", "pictures"]);

/** `slices`: a CT or MRI may open in its own view. Which way is on; `next` after one failed, `again` starts over. */
function useWay(doc: api.Doc, slices = false) {
  const key = `${doc.id}:${doc.enhanced?.join() ?? ""}`;
  const [state, setState] = useState({ key, failed: 0, round: 0 });
  const now = state.key === key ? state : { key, failed: 0, round: 0 };
  const ways = waysOf(viewKind(doc), slices && !!doc.dicom);
  const way = ways[Math.min(now.failed, ways.length - 1)]!;
  const { failed, round } = now;
  const next = useCallback(() => setState({ key, failed: failed + 1, round }), [key, failed, round]);
  const again = useCallback(() => setState({ key, failed: 0, round: round + 1 }), [key, round]);
  return { way, key: `${key}:${way}:${round}`, next, again };
}

/**
 * The document viewer: PDFs page by page, pictures, mails, plain text; anything else as the PDF the
 * server makes of it. What cannot be shown one way is shown the next (see `Way`).
 */
export default function Viewer({ doc, file, page, query, onExpand, className = "" }: ViewerProps) {
  const { way, key, next, again } = useWay(doc, true);
  const root = useRef<HTMLDivElement>(null);
  const fullscreen = useFullscreen(root);
  const [help, setHelp] = useState(false);
  const loaded = useBytes(
    way === "office" ? () => api.officePdf(doc.id) : way === "mail" || way === "pictures" || way === "ct" || file ? null : () => api.download(doc.id),
    key,
  );
  const bytes = way === "office" ? loaded?.bytes : (file ?? loaded?.bytes);
  const serverPage = useCallback((n: number) => api.pagePicture(doc.id, n, true), [doc.id]);

  const frame: Frame = {
    slices: doc.dicom && way !== "ct" ? again : undefined,
    download: () => {
      void (async () => {
        try {
          const original = (way !== "office" && bytes) || (await api.download(doc.id));
          saveBlob(new Blob([original as Uint8Array<ArrayBuffer>], { type: "application/octet-stream" }), doc.filename);
        } catch (e) {
          toasts.show(message(e), { tone: "error" });
        }
      })();
    },
    fullscreen,
    expand: onExpand,
    help: () => setHelp(true),
  };

  let body;
  if (way === "mail") body = <MailView id={doc.id} frame={frame} onFail={next} />;
  else if (way === "ct") body = <CtView key={doc.id} id={doc.id} frame={frame} onPages={next} onFail={next} />;
  else if (way === "pictures") body = <Plain frame={frame}><Pictures doc={doc} again={again} /></Plain>;
  else if (loaded?.error)
    body = (
      <Plain frame={frame}>
        <Failed text={message(loaded.error)} again={again} />
      </Plain>
    );
  else if (!bytes)
    body = (
      <div className="grid h-full place-items-center">
        <span className="flex flex-col items-center gap-2 text-muted">
          <Spinner />
          {way === "office" && "Ansicht wird vorbereitet …"}
        </span>
      </div>
    );
  else if (way === "pdf" || way === "office") body = <PdfView bytes={bytes} name={doc.filename} frame={frame} startPage={page} startQuery={query || undefined} onFail={next} />;
  else if (way === "image") body = <ImageView bytes={bytes} type={doc.content_type} name={doc.filename} turned={doc.turned} frame={frame} onFail={next} />;
  else body = <Plain frame={frame}><pre className="min-h-full w-full max-w-[80ch] bg-white p-6 font-mono text-meta whitespace-pre-wrap text-neutral-800 shadow-sm">{decodeText(bytes)}</pre></Plain>;

  return (
    <div ref={root} className={`@container flex min-h-0 flex-col overflow-hidden rounded-card border border-hairline bg-surface ${fullscreen.on ? "rounded-none" : ""} ${className}`}>
      <ServerPages.Provider value={serverPage}>{body}</ServerPages.Provider>
      <HelpDialog open={help} onClose={() => setHelp(false)} />
    </div>
  );
}

/** A view with only the frame's tools: text, mails without pages, errors. */
function Plain({ frame, children }: { frame: Frame; children: ReactNode }) {
  return (
    <div className="flex h-full min-h-0 flex-col">
      <Toolbar label="Dokument">
        <EndTools frame={frame} />
      </Toolbar>
      <div className="uwu-scroller flex min-h-0 flex-1 justify-center overflow-auto bg-elevated p-3">{children}</div>
    </div>
  );
}

/** The server did not answer: nothing about the document itself. */
function Failed({ text, again }: { text: string; again: () => void }) {
  return (
    <div className="flex flex-col items-center gap-3 p-6 text-center">
      <p>{text}</p>
      <Button onClick={again}>Noch einmal versuchen</Button>
    </div>
  );
}

/** The pages as pictures the server drew. */
function Pictures({ doc, again }: { doc: api.Doc; again: () => void }) {
  const [state, setState] = useState<{ urls: string[]; done: boolean; error: string }>({ urls: [], done: false, error: "" });
  useEffect(() => {
    let live = true;
    const urls: string[] = [];
    void (async () => {
      for (const n of range(Math.max(1, doc.pages))) {
        try {
          const url = await api.pagePicture(doc.id, n, true);
          if (!live) return URL.revokeObjectURL(url);
          urls.push(url);
          setState({ urls: [...urls], done: false, error: "" });
        } catch (e) {
          if (live && !urls.length) setState({ urls, done: true, error: message(e) });
          break;
        }
      }
      if (live) setState((s) => ({ ...s, done: true }));
    })();
    return () => {
      live = false;
      urls.forEach((u) => URL.revokeObjectURL(u));
    };
  }, [doc.id, doc.pages]);
  if (state.error) return <Failed text={state.error} again={again} />;
  return (
    <div className="flex h-fit w-full flex-col items-center gap-3">
      {state.urls.map((u, i) => (
        <img key={u} src={u} alt={`Seite ${i + 1}`} className="w-full max-w-[80ch] bg-white shadow-sm" />
      ))}
      {!state.done && <Spinner />}
    </div>
  );
}

/** A picture: zoom, turn, full screen; stood upright by `turned` first. */
function ImageView({ bytes, type, name, turned, frame, onFail }: { bytes: Uint8Array; type: string; name: string; turned: number; frame: Frame; onFail: () => void }) {
  const [url, setUrl] = useState("");
  const [natural, setNatural] = useState<{ w: number; h: number } | null>(null);
  const [prefs, setPrefs] = usePrefs();
  const [turn, setTurn] = useState(0);
  const [scroller, setScroller] = useState<HTMLDivElement | null>(null);
  const inner = useRef<HTMLDivElement>(null);
  const box = useSize(scroller);
  useEffect(() => {
    // A blob URL has this page's origin: only picture types the browser shows without running anything.
    const u = URL.createObjectURL(new Blob([bytes as Uint8Array<ArrayBuffer>], { type }));
    // eslint-disable-next-line react-hooks/set-state-in-effect -- a blob URL lives with the effect
    setUrl(u);
    return () => URL.revokeObjectURL(u);
  }, [bytes, type]);
  const angle = (turned + turn) % 360;
  const sideways = angle % 180 !== 0;
  const shown = natural && (sideways ? { w: natural.h, h: natural.w } : natural);
  const zoom = zoomOf(prefs, box, shown);
  const setZoom = (z: number) => setPrefs({ fit: null, scale: clampZoom(z) });
  useZoomGestures(scroller, inner, zoom, setZoom);

  const onKey = (e: KeyboardEvent) => {
    if (e.altKey || e.ctrlKey || e.metaKey || (e.target as HTMLElement).closest("input, [role=menu]")) return;
    const run = ({ "+": () => setZoom(step(zoom, 1)), "=": () => setZoom(step(zoom, 1)), "-": () => setZoom(step(zoom, -1)), "0": () => setPrefs({ fit: "page" }), f: frame.fullscreen.toggle, "?": frame.help } as Record<string, () => void>)[e.key];
    if (!run) return;
    e.preventDefault();
    run();
  };
  const turnBy = () => setTurn((t) => (t + 90) % 360);
  return (
    <div className="flex h-full min-h-0 flex-col" onKeyDown={onKey}>
      <Toolbar label="Bild">
        <ZoomTools zoom={zoom} onZoom={(by) => setZoom(step(zoom, by))} />
        <div role="group" aria-label="Ansicht" className="flex items-center">
          <IconButton icon={MoveHorizontal} label="Breite" active={prefs.fit === "width"} onClick={() => setPrefs({ fit: "width" })} className={WIDE} />
          <IconButton icon={Scan} label="Ganzes Bild (0)" active={prefs.fit === "page"} onClick={() => setPrefs({ fit: "page" })} className={WIDE} />
        </div>
        <EndTools frame={frame} items={[{ label: "Drehen", icon: RotateCw, onSelect: turnBy }]} />
      </Toolbar>
      <div
        ref={setScroller}
        tabIndex={0}
        aria-label={name}
        className="flex min-h-0 flex-1 touch-pan-x touch-pan-y overflow-auto bg-elevated focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-accent-solid"
      >
        <div ref={inner} className="relative m-auto shrink-0" style={shown ? { width: shown.w * zoom, height: shown.h * zoom } : undefined}>
          {url && (
            <img
              src={url}
              alt={name}
              draggable={false}
              onLoad={(e) => setNatural({ w: e.currentTarget.naturalWidth, h: e.currentTarget.naturalHeight })}
              onError={onFail}
              className="absolute top-1/2 left-1/2 max-w-none bg-white shadow-sm"
              style={natural ? { width: natural.w * zoom, height: natural.h * zoom, transform: `translate(-50%, -50%) rotate(${angle}deg)` } : { visibility: "hidden" }}
            />
          )}
        </div>
      </div>
    </div>
  );
}

/** One page as the server draws it, as large as fits. */
function ServerPicture({ doc, page, label, again }: { doc: api.Doc; page: number; label: string; again: () => void }) {
  const [shown, setShown] = useState<{ page: number; url?: string; error?: string } | null>(null);
  useEffect(() => {
    let live = true;
    let url = "";
    api.pagePicture(doc.id, page, true).then(
      (u) => {
        if (!live) return URL.revokeObjectURL(u);
        url = u;
        setShown({ page, url });
      },
      (e: unknown) => live && setShown({ page, error: message(e) }),
    );
    return () => {
      live = false;
      if (url) URL.revokeObjectURL(url);
    };
  }, [doc.id, page]);
  if (shown?.page !== page) return <Spinner />;
  if (shown.error) return <Failed text={shown.error} again={again} />;
  return <img src={shown.url} alt={label} draggable={false} className="absolute inset-0 size-full object-contain p-2 drop-shadow-sm" />;
}

/**
 * One page of any document, as large as fits its box: for the inbox's page viewer. Fetches
 * the file itself; `onPages` tells how many pages it has.
 */
export function FitPage({ doc, page, onPages, label }: { doc: api.Doc; page: number; onPages?: (n: number) => void; label: string }) {
  const start = viewKind(doc);
  const { way, key, next, again } = useWay(doc);
  const own = way === "pdf" && start === "pdf";
  const pictures = way === "pictures";
  const loaded = useBytes(pictures ? null : () => (own ? api.download(doc.id) : api.officePdf(doc.id)), `${key}:${own ? "own" : "server"}`);
  const { pdf, error } = usePdf(loaded?.bytes ?? null);
  useEffect(() => {
    if (error) next();
  }, [error, next]);
  const serverPage = useCallback((n: number) => api.pagePicture(doc.id, n, true), [doc.id]);
  const [box, setBox] = useState<HTMLDivElement | null>(null);
  const size = useSize(box);
  const count = pdf?.doc.numPages;
  useEffect(() => {
    if (count) onPages?.(count);
  }, [count, onPages]);
  const s = pdf?.sizes[page - 1];
  const zoom = s && size.w ? Math.min((size.w - 16) / s.w, (size.h - 16) / s.h) : 0;
  return (
    <div ref={setBox} className="absolute inset-0 grid place-items-center overflow-hidden">
      {loaded?.error ? (
        <Failed text={message(loaded.error)} again={again} />
      ) : pictures ? (
        <ServerPicture doc={doc} page={page} label={label} again={again} />
      ) : pdf && s && zoom > 0 ? (
        <ServerPages.Provider value={serverPage}>
          <PdfPage doc={pdf.doc} n={page} size={s} zoom={zoom} root={null} label={label} />
        </ServerPages.Provider>
      ) : (
        <Spinner />
      )}
    </div>
  );
}
