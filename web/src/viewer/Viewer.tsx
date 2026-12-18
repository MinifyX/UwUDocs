import { Button, ICONS, IconButton, Spinner } from "@uwusuite/design";
import { MoveHorizontal, RotateCw, Scan } from "lucide-react";
import { useEffect, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import * as api from "../api";
import { showsImage, viewKind } from "../document/kind";
import { TextPage } from "../document/TextPage";
import { message, saveBlob, toasts } from "../ui";
import { EndTools, HelpDialog, Toolbar, WIDE, ZoomTools, clampZoom, step, useFullscreen, usePrefs, useSize, useZoomGestures, zoomOf, type Frame } from "./common";
import { MailView } from "./MailView";
import { PdfPage, PdfView, usePdf } from "./PdfView";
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

/**
 * The document viewer: PDFs and office files (as the PDF the server makes of them) page by page,
 * pictures, mails, plain text; anything else as the text read from it. One frame and toolbar for all.
 */
export default function Viewer({ doc, file, page, query, onExpand, className = "" }: ViewerProps) {
  const kind = viewKind(doc);
  const root = useRef<HTMLDivElement>(null);
  const fullscreen = useFullscreen(root);
  const [help, setHelp] = useState(false);
  const version = doc.enhanced?.join() ?? "";
  const loaded = useBytes(
    kind === "office" ? () => api.officePdf(doc.id) : kind === "mail" || kind === "other" || file ? null : () => api.download(doc.id),
    `${doc.id}:${kind}:${version}`,
  );
  const bytes = kind === "office" ? loaded?.bytes : (file ?? loaded?.bytes);

  const frame: Frame = {
    download: () => {
      void (async () => {
        try {
          const original = (kind !== "office" && bytes) || (await api.download(doc.id));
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
  if (kind === "mail") body = <MailView id={doc.id} frame={frame} />;
  else if (kind === "other") body = <Plain frame={frame}><TextPage doc={doc} /></Plain>;
  else if (loaded?.error)
    body = (
      <Plain frame={frame}>
        <div className="flex flex-col items-center gap-3 p-6 text-center">
          <p>{kind === "office" ? `Die Datei lässt sich nicht umwandeln: ${message(loaded.error)}` : message(loaded.error)}</p>
          <Button icon={ICONS.download} onClick={frame.download}>
            Herunterladen
          </Button>
        </div>
      </Plain>
    );
  else if (!bytes)
    body = (
      <div className="grid h-full place-items-center">
        <span className="flex flex-col items-center gap-2 text-muted">
          <Spinner />
          {kind === "office" && "Wird umgewandelt …"}
        </span>
      </div>
    );
  else if (kind === "pdf" || kind === "office") body = <PdfView bytes={bytes} name={doc.filename} frame={frame} startPage={page} startQuery={query || undefined} />;
  else if (kind === "image") body = <ImageView bytes={bytes} type={doc.content_type} name={doc.filename} turned={doc.turned} frame={frame} />;
  else body = <Plain frame={frame}><pre className="min-h-full w-full max-w-[80ch] bg-white p-6 font-mono text-meta whitespace-pre-wrap text-neutral-800 shadow-sm">{new TextDecoder().decode(bytes)}</pre></Plain>;

  return (
    <div ref={root} className={`@container flex min-h-0 flex-col overflow-hidden rounded-card border border-hairline bg-surface ${fullscreen.on ? "rounded-none" : ""} ${className}`}>
      {body}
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

/** A picture: zoom, turn, full screen; stood upright by `turned` first. */
function ImageView({ bytes, type, name, turned, frame }: { bytes: Uint8Array; type: string; name: string; turned: number; frame: Frame }) {
  const [url, setUrl] = useState("");
  const [natural, setNatural] = useState<{ w: number; h: number } | null>(null);
  const [broken, setBroken] = useState(false);
  const [prefs, setPrefs] = usePrefs();
  const [turn, setTurn] = useState(0);
  const [scroller, setScroller] = useState<HTMLDivElement | null>(null);
  const inner = useRef<HTMLDivElement>(null);
  const box = useSize(scroller);
  const ok = showsImage(type);
  useEffect(() => {
    if (!ok) return;
    // A blob URL has this page's origin: only picture types the browser shows without running anything.
    const u = URL.createObjectURL(new Blob([bytes as Uint8Array<ArrayBuffer>], { type }));
    // eslint-disable-next-line react-hooks/set-state-in-effect -- a blob URL lives with the effect
    setUrl(u);
    return () => URL.revokeObjectURL(u);
  }, [bytes, type, ok]);
  const angle = (turned + turn) % 360;
  const sideways = angle % 180 !== 0;
  const shown = natural && (sideways ? { w: natural.h, h: natural.w } : natural);
  const zoom = zoomOf(prefs, box, shown);
  const setZoom = (z: number) => setPrefs({ fit: null, scale: clampZoom(z) });
  useZoomGestures(scroller, inner, zoom, setZoom);

  if (!ok || broken)
    return (
      <Plain frame={frame}>
        <div className="flex flex-col items-center gap-3 p-6 text-center">
          <p>Dieses Bildformat zeigt der Browser nicht an.</p>
          <Button icon={ICONS.download} onClick={frame.download}>
            Herunterladen
          </Button>
        </div>
      </Plain>
    );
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
              onError={() => setBroken(true)}
              className="absolute top-1/2 left-1/2 max-w-none bg-white shadow-sm"
              style={natural ? { width: natural.w * zoom, height: natural.h * zoom, transform: `translate(-50%, -50%) rotate(${angle}deg)` } : { visibility: "hidden" }}
            />
          )}
        </div>
      </div>
    </div>
  );
}

/**
 * One page of a PDF or office file, as large as fits its box: for the inbox's page viewer. Fetches
 * the file itself; `onPages` tells how many pages it has.
 */
export function FitPage({ doc, page, onPages, label }: { doc: api.Doc; page: number; onPages?: (n: number) => void; label: string }) {
  const kind = viewKind(doc);
  const version = doc.enhanced?.join() ?? "";
  const loaded = useBytes(() => (kind === "office" ? api.officePdf(doc.id) : api.download(doc.id)), `${doc.id}:${version}`);
  const { pdf, error } = usePdf(loaded?.bytes ?? null);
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
      {loaded?.error || error ? (
        <p className="p-4 text-center text-muted">{loaded?.error ? message(loaded.error) : "Diese Seite lässt sich nicht anzeigen."}</p>
      ) : pdf && s && zoom > 0 ? (
        <PdfPage doc={pdf.doc} n={page} size={s} zoom={zoom} root={null} label={label} />
      ) : (
        <Spinner />
      )}
    </div>
  );
}
