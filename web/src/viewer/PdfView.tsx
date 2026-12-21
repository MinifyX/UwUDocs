import { Button, Field, IconButton, PasswordInput, Spinner } from "@uwusuite/design";
import { ChevronDown, ChevronUp, MoveHorizontal, PanelLeft, Printer, RotateCw, Scan, Search, X } from "lucide-react";
import { createContext, useCallback, useContext, useEffect, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent } from "react";
import { range } from "../document/pages";
import { EndTools, Sep, Toolbar, WIDE, ZoomTools, clampZoom, step, useSize, useVisible, useZoomGestures, usePrefs, zoomOf, type Frame } from "./common";
import { findHits, marksOf, normalize, pageText, type Mark, type PageText } from "./find";
import { TextLayer, openPdf, type PDFDocumentProxy, type RenderTask } from "./pdfjs";

/** 100 % is the paper's real size: PDF points are 1/72 inch, CSS pixels 1/96. */
const CSS_UNITS = 96 / 72;
/** Canvas pixels per page at most; more and iOS Safari draws nothing. */
const MAX_PIXELS = 16_000_000;

type Size = { w: number; h: number };

/** A4, for a page whose size cannot be read. */
const A4: Size = { w: 794, h: 1123 };

/** The server's picture of a page (a blob URL), for pages pdf.js cannot draw. */
export const ServerPages = createContext<((n: number) => Promise<string>) | null>(null);

/** Whether nothing was drawn: all of it one colour. */
function isBlank(canvas: HTMLCanvasElement) {
  const small = document.createElement("canvas");
  small.width = small.height = 64;
  const ctx = small.getContext("2d")!;
  ctx.drawImage(canvas, 0, 0, 64, 64);
  const d = ctx.getImageData(0, 0, 64, 64).data;
  return d.every((v, i) => Math.abs(v - d[i % 4]!) < 4);
}

/** The server's picture of a page as a canvas of this size, turned like the page. */
async function drawPicture(url: string, width: number, height: number, turn: number) {
  try {
    const img = new Image();
    img.src = url;
    await img.decode();
    const canvas = document.createElement("canvas");
    canvas.width = width;
    canvas.height = height;
    const ctx = canvas.getContext("2d")!;
    ctx.fillStyle = "#fff";
    ctx.fillRect(0, 0, width, height);
    ctx.translate(width / 2, height / 2);
    ctx.rotate((turn * Math.PI) / 180);
    const [w, h] = turn % 180 ? [height, width] : [width, height];
    const scale = Math.min(w / img.naturalWidth, h / img.naturalHeight);
    ctx.drawImage(img, (-img.naturalWidth * scale) / 2, (-img.naturalHeight * scale) / 2, img.naturalWidth * scale, img.naturalHeight * scale);
    return canvas;
  } finally {
    URL.revokeObjectURL(url);
  }
}

/** A password-protected PDF waits for its password; `wrong`: the one given was not it. */
export interface PasswordAsk {
  wrong: boolean;
  answer: (password: string) => void;
}

/**
 * Opens PDF bytes; closed again when the bytes change or the view goes. A page that cannot be read
 * does not take the others with it. `canAsk`: a password may be asked for, else such a PDF is an error.
 */
export function usePdf(bytes: Uint8Array | null, canAsk = false) {
  const [pdf, setPdf] = useState<{ doc: PDFDocumentProxy; sizes: Size[] } | null>(null);
  const [error, setError] = useState(false);
  const [ask, setAsk] = useState<PasswordAsk | null>(null);
  useEffect(() => {
    if (!bytes) return;
    let live = true;
    const opening = openPdf(bytes);
    if (canAsk)
      opening.onPassword = (answer: (password: string) => void, reason: number) => {
        if (live) setAsk({ wrong: reason === 2, answer });
      };
    void opening.promise.then(
      async (doc) => {
        // Page sizes up front, so every page has its place before it is drawn.
        const sizes: Size[] = [];
        let read = 0;
        for (const n of range(doc.numPages)) {
          try {
            const v = (await doc.getPage(n)).getViewport({ scale: CSS_UNITS });
            sizes.push({ w: v.width, h: v.height });
            read++;
          } catch {
            sizes.push(sizes[0] ?? A4);
          }
          if (!live) return;
        }
        setAsk(null);
        if (read) setPdf({ doc, sizes });
        else setError(true);
      },
      () => live && setError(true),
    )
      // Closed while the sizes were read: getPage rejects then.
      .catch(() => live && setError(true));
    return () => {
      live = false;
      setPdf(null);
      setError(false);
      setAsk(null);
      void opening.destroy();
    };
  }, [bytes, canAsk]);
  return { pdf, error, ask };
}

/**
 * One page: canvas sharp at the screen's pixel ratio, with the text layer over it (marked hits),
 * drawn only near the screen. `zoom` 1 is the real size; `turn` adds to the page's own rotation.
 */
export function PdfPage({
  doc,
  n,
  size,
  zoom,
  turn = 0,
  root,
  text = true,
  marks,
  onCurrent,
  label,
}: {
  doc: PDFDocumentProxy;
  n: number;
  /** At zoom 1, turned. */
  size: Size;
  zoom: number;
  turn?: number;
  root: HTMLElement | null;
  text?: boolean;
  marks?: Map<number, Mark[]>;
  /** The current hit is on this page: its element, after marking. */
  onCurrent?: (el: HTMLElement) => void;
  /** "Seite 3 von 12"; empty for thumbnails. */
  label: string;
}) {
  const [box, setBox] = useState<HTMLDivElement | null>(null);
  const layer = useRef<HTMLDivElement>(null);
  const visible = useVisible(box, root);
  const [tl, setTl] = useState<TextLayer | null>(null);
  const serverPage = useContext(ServerPages);

  useEffect(() => {
    if (!visible || !box) return;
    let live = true;
    let task: RenderTask | undefined;
    let textLayer: TextLayer | undefined;
    const show = (canvas: HTMLCanvasElement) => {
      canvas.className = "absolute inset-0 size-full";
      // The old picture stays until the new one is drawn: no flash while zooming.
      box.querySelector("canvas")?.remove();
      box.prepend(canvas);
    };
    const fromServer = async () => {
      const url = await serverPage?.(n);
      if (!url) return null;
      const ratio = Math.min(devicePixelRatio || 1, Math.sqrt(MAX_PIXELS / (size.w * zoom * size.h * zoom)));
      return drawPicture(url, Math.max(1, Math.floor(size.w * zoom * ratio)), Math.max(1, Math.floor(size.h * zoom * ratio)), turn);
    };
    void (async () => {
      const page = await doc.getPage(n);
      if (!live) return;
      const viewport = page.getViewport({ scale: zoom * CSS_UNITS, rotation: (page.rotate + turn) % 360 });
      const ratio = Math.min(devicePixelRatio || 1, Math.sqrt(MAX_PIXELS / (viewport.width * viewport.height)));
      const canvas = document.createElement("canvas");
      canvas.width = Math.floor(viewport.width * ratio);
      canvas.height = Math.floor(viewport.height * ratio);
      task = page.render({ canvas, viewport, transform: ratio !== 1 ? [ratio, 0, 0, ratio, 0, 0] : undefined });
      await task.promise;
      if (!live) return;
      show(canvas);
      // pdf.js leaves out what it cannot decode, without an error: an empty page may not be one.
      if (isBlank(canvas)) {
        const other = await fromServer().catch(() => null);
        if (!live) return;
        if (other && !isBlank(other)) show(other);
      }
      if (!text || !layer.current) return;
      layer.current.replaceChildren();
      layer.current.style.setProperty("--total-scale-factor", String(viewport.scale));
      textLayer = new TextLayer({ textContentSource: page.streamTextContent(), container: layer.current, viewport });
      await textLayer.render();
      if (live) setTl(textLayer);
    })().catch(async () => {
      if (!live || box.querySelector("canvas")) return; // a cancelled render rejects
      const other = await fromServer().catch(() => null);
      if (live && other) show(other);
    });
    return () => {
      live = false;
      task?.cancel();
      textLayer?.cancel();
    };
  }, [visible, box, doc, n, zoom, turn, text, size.w, size.h, serverPage]);

  // Far away: the pixels go, the place stays.
  useEffect(() => {
    if (visible || !box) return;
    box.querySelector("canvas")?.remove();
    layer.current?.replaceChildren();
  }, [visible, box]);

  useEffect(() => {
    if (!tl) return;
    const strs = tl.textContentItemsStr;
    let current: HTMLElement | null = null;
    tl.textDivs.forEach((div, i) => {
      const m = marks?.get(i);
      if (!m && !div.dataset.marked) return;
      const s = strs[i] ?? "";
      if (!m) {
        div.textContent = s;
        delete div.dataset.marked;
        return;
      }
      const parts: (string | HTMLElement)[] = [];
      let at = 0;
      for (const r of m) {
        parts.push(s.slice(at, r.from));
        const mark = document.createElement("mark");
        mark.textContent = s.slice(r.from, r.to);
        if (r.current) {
          mark.dataset.current = "";
          current ??= mark;
        }
        parts.push(mark);
        at = r.to;
      }
      parts.push(s.slice(at));
      div.replaceChildren(...parts);
      div.dataset.marked = "";
    });
    if (current) onCurrent?.(current);
  }, [tl, marks, onCurrent]);

  return (
    <div
      ref={setBox}
      role={label ? "group" : undefined}
      aria-label={label || undefined}
      className="relative shrink-0 bg-white shadow-sm"
      style={{ width: Math.floor(size.w * zoom), height: Math.floor(size.h * zoom) }}
    >
      {text && <div ref={layer} className="textLayer" />}
    </div>
  );
}

/** Prints the PDF in a hidden frame; false where the browser cannot (phones): the caller downloads instead. */
async function printPdf(bytes: Uint8Array) {
  const ios = /iP(hone|ad|od)/.test(navigator.userAgent) || (navigator.platform === "MacIntel" && navigator.maxTouchPoints > 1);
  if (ios || !navigator.pdfViewerEnabled) return false;
  const url = URL.createObjectURL(new Blob([bytes as Uint8Array<ArrayBuffer>], { type: "application/pdf" }));
  const frame = document.createElement("iframe");
  frame.title = "Drucken";
  frame.style.cssText = "position:fixed;right:0;bottom:0;width:1px;height:1px;border:0;opacity:0";
  frame.src = url;
  document.body.append(frame);
  const cleanup = () => setTimeout(() => (frame.remove(), URL.revokeObjectURL(url)), 60_000);
  try {
    await new Promise((resolve, reject) => {
      frame.onload = resolve;
      frame.onerror = reject;
    });
    frame.contentWindow!.focus();
    frame.contentWindow!.print();
    cleanup();
    return true;
  } catch {
    frame.remove();
    URL.revokeObjectURL(url);
    return false;
  }
}

/** "Diese PDF ist mit einem Passwort geschützt": the password stays in the browser. */
function PasswordForm({ ask }: { ask: PasswordAsk }) {
  const [password, setPassword] = useState("");
  return (
    <form
      className="m-auto flex w-full max-w-sm flex-col gap-3 p-6"
      onSubmit={(e) => {
        e.preventDefault();
        if (password) ask.answer(password);
      }}
    >
      <p>Diese PDF ist mit einem Passwort geschützt.</p>
      <Field label="Passwort der PDF" error={ask.wrong ? "Das Passwort stimmt nicht." : undefined}>
        {(id, describedBy) => <PasswordInput id={id} aria-describedby={describedBy} value={password} onChange={(e) => setPassword(e.target.value)} autoComplete="off" />}
      </Field>
      <Button type="submit" variant="primary">
        Öffnen
      </Button>
    </form>
  );
}

/**
 * A PDF: every page one below the other, only those near the screen drawn; toolbar with pages,
 * zoom, fit, turning, search, page strip, print; text to mark and copy. Starts on `startPage` with
 * `startQuery` looked for, when given.
 */
export function PdfView({
  bytes,
  name,
  frame,
  startPage = 1,
  startQuery,
  onFail,
}: {
  bytes: Uint8Array;
  name: string;
  frame: Frame;
  startPage?: number;
  startQuery?: string;
  /** pdf.js cannot open it: show it another way. */
  onFail: () => void;
}) {
  const { pdf, error, ask } = usePdf(bytes, true);
  useEffect(() => {
    if (error) onFail();
  }, [error, onFail]);
  const [prefs, setPrefs] = usePrefs();
  const [scroller, setScrollerState] = useState<HTMLDivElement | null>(null);
  const scrollRef = useRef<HTMLDivElement | null>(null);
  const setScroller = useCallback((el: HTMLDivElement | null) => {
    scrollRef.current = el;
    setScrollerState(el);
  }, []);
  const [rootEl, setRootEl] = useState<HTMLDivElement | null>(null);
  const width = useSize(rootEl).w;
  const box = useSize(scroller);
  const inner = useRef<HTMLDivElement>(null);
  const pageEls = useRef<(HTMLElement | null)[]>([]);
  const [turn, setTurn] = useState(0);
  const [page, setPage] = useState(startPage);
  const [draft, setDraft] = useState<string | null>(null);
  const count = pdf?.doc.numPages ?? 0;
  const sizes = useMemo(() => (pdf?.sizes ?? []).map((s) => (turn % 180 ? { w: s.h, h: s.w } : s)), [pdf, turn]);
  // Fits go by the widest page, and for "whole page" by the first one's height.
  const widest = sizes.length ? { w: Math.max(...sizes.map((s) => s.w)), h: sizes[0]!.h } : null;
  const zoom = zoomOf(prefs, box, widest);
  const thumbs = prefs.thumbs && count > 1 && width >= 672;

  const setZoom = useCallback((z: number) => setPrefs({ fit: null, scale: clampZoom(z) }), [setPrefs]);
  useZoomGestures(scroller, inner, zoom, setZoom);

  // Where the reader is: page and how far into it, so zooming and turning keep the place.
  const anchor = useRef({ page: startPage, frac: 0 });
  const go = useCallback(
    (n: number) => {
      const to = Math.min(Math.max(1, n), count || 1);
      const el = pageEls.current[to];
      if (scrollRef.current && el) scrollRef.current.scrollTop = el.offsetTop - 12;
      anchor.current = { page: to, frac: 0 };
      setPage(to);
    },
    [count],
  );
  const onScroll = () => {
    const scroller = scrollRef.current;
    if (!scroller) return;
    const y = scroller.scrollTop + scroller.clientHeight / 2;
    let n = 1;
    for (let i = 1; i <= count; i++) if ((pageEls.current[i]?.offsetTop ?? Infinity) <= y) n = i;
    const el = pageEls.current[n];
    if (el) anchor.current = { page: n, frac: (scroller.scrollTop + 12 - el.offsetTop) / el.offsetHeight };
    setPage(n);
  };
  useLayoutEffect(() => {
    const el = pageEls.current[anchor.current.page];
    if (scrollRef.current && el) scrollRef.current.scrollTop = el.offsetTop - 12 + anchor.current.frac * el.offsetHeight;
  }, [zoom, turn, scroller, pdf]);

  // Search: every page's text is read once, then each query runs over all of it.
  const [search, setSearch] = useState<{ open: boolean; q: string; at: number }>({ open: !!startQuery, q: startQuery ?? "", at: -1 });
  const [texts, setTexts] = useState<(PageText | undefined)[]>([]);
  const searchInput = useRef<HTMLInputElement>(null);
  const wanted = search.open && !!normalize(search.q);
  useEffect(() => {
    if (!pdf || !wanted) return;
    let live = true;
    void (async () => {
      const all: PageText[] = [];
      for (const n of range(pdf.doc.numPages)) {
        all.push(pageText((await (await pdf.doc.getPage(n)).getTextContent()).items));
        if (!live) return;
      }
      setTexts(all);
    })().catch(() => undefined);
    return () => {
      live = false;
    };
  }, [pdf, wanted]);
  // A search from the list may not stand as one phrase in the text: then its longest word.
  const query = useMemo(() => {
    if (!search.open) return "";
    if (search.q !== startQuery || findHits(texts, search.q).length) return search.q;
    return [...search.q.split(/\s+/)].sort((a, b) => b.length - a.length)[0] ?? "";
  }, [search.open, search.q, startQuery, texts]);
  const hits = useMemo(() => findHits(texts, query), [texts, query]);
  const scrollToHit = useRef(false);
  // A new query starts at the first hit from the page being read on.
  useEffect(() => {
    // Follows the text read in the background (and each new query): no event to hang this on.
    // eslint-disable-next-line react-hooks/set-state-in-effect
    if (!hits.length) return setSearch((s) => (s.at === -1 ? s : { ...s, at: -1 }));
    const from = Math.max(0, hits.findIndex((h) => h.page >= anchor.current.page));
    scrollToHit.current = true;
    setSearch((s) => ({ ...s, at: from }));
    go(hits[from]!.page);
  }, [hits, go]);
  const jump = (by: 1 | -1) => {
    if (!hits.length) return;
    const at = (search.at + by + hits.length) % hits.length;
    scrollToHit.current = true;
    setSearch((s) => ({ ...s, at }));
    if (hits[at]!.page !== page) go(hits[at]!.page);
  };
  const marks = useMemo(() => {
    const per = new Map<number, Map<number, Mark[]>>();
    for (const p of new Set(hits.map((h) => h.page)))
      per.set(p, marksOf(texts[p - 1]!, hits.map((h, i) => ({ ...h, current: i === search.at })).filter((h) => h.page === p)));
    return per;
  }, [hits, texts, search.at]);
  const onCurrent = useCallback((el: HTMLElement) => {
    if (!scrollToHit.current) return;
    scrollToHit.current = false;
    // Only the viewer scrolls, not the page around it.
    const sc = scrollRef.current;
    if (!sc) return;
    const r = el.getBoundingClientRect();
    const box = sc.getBoundingClientRect();
    sc.scrollTop += r.top - box.top - sc.clientHeight / 2;
    sc.scrollLeft += Math.max(0, r.right - box.right + 24) - Math.max(0, box.left - r.left + 24);
  }, []);
  const openSearch = () => {
    setSearch((s) => ({ ...s, open: true }));
    requestAnimationFrame(() => searchInput.current?.select());
  };

  const [printing, setPrinting] = useState(false);
  const print = async () => {
    setPrinting(true);
    if (!(await printPdf(bytes))) frame.download();
    setPrinting(false);
  };

  const onKey = (e: KeyboardEvent) => {
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "f") {
      e.preventDefault();
      return openSearch();
    }
    if (e.defaultPrevented || e.altKey || e.ctrlKey || e.metaKey || (e.target as HTMLElement).closest("input, textarea, [role=menu]")) return;
    const keys: Record<string, () => void> = {
      ArrowLeft: () => go(page - 1),
      PageUp: () => go(page - 1),
      ArrowRight: () => go(page + 1),
      PageDown: () => go(page + 1),
      Home: () => go(1),
      End: () => go(count),
      "+": () => setZoom(step(zoom, 1)),
      "=": () => setZoom(step(zoom, 1)),
      "-": () => setZoom(step(zoom, -1)),
      "0": () => setPrefs({ fit: "width" }),
      f: frame.fullscreen.toggle,
      "?": frame.help,
    };
    const run = keys[e.key];
    if (!run) return;
    e.preventDefault();
    run();
  };

  // The thumbnail of the page being read stays in sight.
  const [strip, setStrip] = useState<HTMLElement | null>(null);
  useEffect(() => {
    strip?.querySelector("[aria-current=page]")?.scrollIntoView({ block: "nearest" });
  }, [strip, page]);

  const status = `Seite ${page} von ${count}${search.open && query ? ` · ${hits.length ? `Treffer ${search.at + 1} von ${hits.length}` : "Keine Treffer"}` : ""}`;

  if (ask) return <PasswordForm key={String(ask.wrong)} ask={ask} />;

  return (
    <div ref={setRootEl} className="flex h-full min-h-0 flex-col" onKeyDown={onKey}>
      <Toolbar label="Dokument">
        {count > 1 && (
          <IconButton icon={PanelLeft} label="Seitenleiste" active={prefs.thumbs} onClick={() => setPrefs({ thumbs: !prefs.thumbs })} className={WIDE} />
        )}
        {count > 1 && <Sep />}
        <div role="group" aria-label="Seiten" className="flex items-center">
          <IconButton icon={ChevronUp} label="Vorige Seite" aria-disabled={page <= 1} onClick={() => go(page - 1)} className="aria-disabled:opacity-40" />
          <label className="flex items-center gap-1 text-meta">
            <span className="sr-only">Seite</span>
            <input
              inputMode="numeric"
              value={draft ?? String(page)}
              onChange={(e) => setDraft(e.target.value.replace(/\D/g, ""))}
              onFocus={(e) => e.target.select()}
              onBlur={() => setDraft(null)}
              onKeyDown={(e) => {
                if (e.key !== "Enter") return;
                if (draft) go(Number(draft));
                setDraft(null);
              }}
              className="w-10 rounded-control border border-hairline bg-surface px-1 py-0.5 text-center tabular-nums focus-visible:outline-2 focus-visible:outline-accent-solid"
            />
            <span className="whitespace-nowrap text-muted tabular-nums">/ {count || "…"}</span>
          </label>
          <IconButton icon={ChevronDown} label="Nächste Seite" aria-disabled={page >= count} onClick={() => go(page + 1)} className="aria-disabled:opacity-40" />
        </div>
        <Sep />
        <ZoomTools zoom={zoom} onZoom={(by) => setZoom(step(zoom, by))} />
        <div role="group" aria-label="Ansicht" className="flex items-center">
          <IconButton icon={MoveHorizontal} label="Seitenbreite (0)" active={prefs.fit === "width"} onClick={() => setPrefs({ fit: "width" })} className={WIDE} />
          <IconButton icon={Scan} label="Ganze Seite" active={prefs.fit === "page"} onClick={() => setPrefs({ fit: "page" })} className={WIDE} />
          <IconButton icon={RotateCw} label="Drehen" onClick={() => setTurn((t) => (t + 90) % 360)} className={WIDE} />
          <IconButton icon={Search} label="Suchen (Strg+F)" active={search.open} onClick={() => (search.open ? setSearch((s) => ({ ...s, open: false })) : openSearch())} />
        </div>
        <EndTools
          frame={frame}
          items={[
            { label: printing ? "Wird gedruckt …" : "Drucken", icon: Printer, onSelect: () => void print() },
            ...(width < 672
              ? [
                  { label: "Seitenbreite", icon: MoveHorizontal, pressed: prefs.fit === "width", onSelect: () => setPrefs({ fit: "width" }) },
                  { label: "Ganze Seite", icon: Scan, pressed: prefs.fit === "page", onSelect: () => setPrefs({ fit: "page" }) },
                  { label: "Drehen", icon: RotateCw, onSelect: () => setTurn((t) => (t + 90) % 360) },
                ]
              : []),
          ]}
        />
      </Toolbar>
      {search.open && (
        <div role="search" className="flex shrink-0 items-center gap-1.5 border-b border-hairline bg-surface px-2 py-1.5">
          <input
            ref={searchInput}
            type="search"
            autoFocus={!startQuery}
            aria-label="Im Dokument suchen"
            placeholder="Im Dokument suchen"
            value={search.q}
            onChange={(e) => setSearch((s) => ({ ...s, q: e.target.value }))}
            onKeyDown={(e) => {
              if (e.key === "Enter" && !e.nativeEvent.isComposing) {
                e.preventDefault();
                jump(e.shiftKey ? -1 : 1);
              } else if (e.key === "Escape") {
                e.preventDefault();
                e.stopPropagation();
                setSearch((s) => ({ ...s, open: false }));
              }
            }}
            className="min-w-0 flex-1 rounded-control border border-hairline bg-surface px-2 py-1 focus-visible:outline-2 focus-visible:outline-accent-solid"
          />
          <span aria-hidden="true" className="shrink-0 text-meta text-muted tabular-nums">
            {!query ? "" : wanted && !texts.length ? "…" : hits.length ? `${search.at + 1} von ${hits.length}` : "Keine Treffer"}
          </span>
          <IconButton icon={ChevronUp} label="Voriger Treffer (Umschalt+Enter)" aria-disabled={!hits.length} onClick={() => jump(-1)} className="aria-disabled:opacity-40" />
          <IconButton icon={ChevronDown} label="Nächster Treffer (Enter)" aria-disabled={!hits.length} onClick={() => jump(1)} className="aria-disabled:opacity-40" />
          <IconButton icon={X} label="Suche schließen" onClick={() => setSearch((s) => ({ ...s, open: false }))} />
        </div>
      )}
      <div className="flex min-h-0 flex-1">
        {pdf && thumbs && (
          <nav ref={setStrip} aria-label="Seiten" className="uwu-scroller w-36 shrink-0 overflow-y-auto border-r border-hairline bg-surface p-2">
            <ol className="flex flex-col items-center gap-2">
              {range(count).map((n) => (
                <li key={n}>
                  <button
                    type="button"
                    aria-current={n === page ? "page" : undefined}
                    aria-label={`Seite ${n}`}
                    onClick={() => go(n)}
                    className="flex flex-col items-center gap-1 rounded-lg p-1 text-caption text-muted hover:bg-pink-tint/45 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent-solid aria-[current=page]:bg-pink-tint aria-[current=page]:font-semibold aria-[current=page]:text-pink-ink"
                  >
                    <PdfPage doc={pdf.doc} n={n} size={sizes[n - 1]!} zoom={96 / sizes[n - 1]!.w} turn={turn} root={strip} text={false} label="" />
                    {n}
                  </button>
                </li>
              ))}
            </ol>
          </nav>
        )}
        <div
          ref={setScroller}
          tabIndex={0}
          aria-label={`${name}, ${status}`}
          onScroll={onScroll}
          className="relative min-w-0 flex-1 touch-pan-x touch-pan-y overflow-auto bg-elevated focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-accent-solid"
        >
          {pdf ? (
            <div ref={inner} className="mx-auto flex w-max min-w-full flex-col items-center gap-3 p-4">
              {range(count).map((n) => (
                <div key={n} ref={(el) => void (pageEls.current[n] = el)}>
                  <PdfPage
                    doc={pdf.doc}
                    n={n}
                    size={sizes[n - 1]!}
                    zoom={zoom}
                    turn={turn}
                    root={scroller}
                    marks={marks.get(n)}
                    onCurrent={onCurrent}
                    label={`Seite ${n} von ${count}`}
                  />
                </div>
              ))}
            </div>
          ) : (
            <div className="grid h-full place-items-center">
              <Spinner />
            </div>
          )}
        </div>
      </div>
      <p role="status" className="sr-only">
        {status}
      </p>
    </div>
  );
}
