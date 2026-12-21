import { Dialog, ICONS, IconButton, Menu, type MenuItem } from "@uwusuite/design";
import { HelpCircle, Layers, Minimize2, PanelTopOpen, ZoomIn, ZoomOut } from "lucide-react";
import { useCallback, useEffect, useRef, useState, type KeyboardEvent, type ReactNode, type RefObject } from "react";

/** What the frame around every view offers: saving the original, full screen, the big view, help. */
export interface Frame {
  download: () => void;
  fullscreen: { can: boolean; on: boolean; toggle: () => void };
  /** Opens the big view; only in the small preview. */
  expand?: () => void;
  help: () => void;
  /** Back from the pages to the slices of a CT. */
  slices?: () => void;
}

export interface Prefs {
  /** Fit to the width or the whole page; null: `scale`. */
  fit: "width" | "page" | null;
  scale: number;
  /** The page strip beside a PDF. */
  thumbs: boolean;
}
const PREFS = "uwudocs.viewer";
const DEFAULTS: Prefs = { fit: "width", scale: 1, thumbs: true };

/** Zoom and the page strip, kept in localStorage for the next document. */
export function usePrefs() {
  const [prefs, set] = useState<Prefs>(() => {
    try {
      return { ...DEFAULTS, ...(JSON.parse(localStorage.getItem(PREFS) ?? "{}") as Partial<Prefs>) };
    } catch {
      return DEFAULTS;
    }
  });
  const update = useCallback((change: Partial<Prefs>) => {
    set((p) => {
      const next = { ...p, ...change };
      localStorage.setItem(PREFS, JSON.stringify(next));
      return next;
    });
  }, []);
  return [prefs, update] as const;
}

const STEPS = [0.25, 0.33, 0.5, 0.67, 0.75, 0.9, 1, 1.1, 1.25, 1.5, 1.75, 2, 2.5, 3, 4, 5];
export const MIN_ZOOM = STEPS[0]!;
export const MAX_ZOOM = STEPS.at(-1)!;
export const clampZoom = (z: number) => Math.min(MAX_ZOOM, Math.max(MIN_ZOOM, z));
/** The next zoom step up (`by` 1) or down (-1) from `z`. */
export const step = (z: number, by: 1 | -1) =>
  by > 0 ? (STEPS.find((s) => s > z * 1.01) ?? MAX_ZOOM) : (STEPS.findLast((s) => s < z * 0.99) ?? MIN_ZOOM);

/** The zoom shown: a fit computed from the box, or the fixed scale. `page` is the content at zoom 1. */
export function zoomOf(prefs: Prefs, box: { w: number; h: number }, page: { w: number; h: number } | null, pad = 32) {
  if (!prefs.fit || !page || !box.w) return prefs.scale;
  const w = (box.w - pad) / page.w;
  return clampZoom(prefs.fit === "width" ? w : Math.min(w, (box.h - pad) / page.h));
}

/** The element's inner size, kept up to date. */
export function useSize(el: HTMLElement | null) {
  const [size, setSize] = useState({ w: 0, h: 0 });
  useEffect(() => {
    if (!el) return;
    const ro = new ResizeObserver(() => setSize({ w: el.clientWidth, h: el.clientHeight }));
    ro.observe(el);
    return () => ro.disconnect();
  }, [el]);
  return size;
}

/** Whether the element is on screen or near it (within a screen's height of `root`). */
export function useVisible(el: HTMLElement | null, root: HTMLElement | null) {
  const [on, setOn] = useState(false);
  useEffect(() => {
    if (!el) return;
    const io = new IntersectionObserver(([e]) => setOn(!!e?.isIntersecting), { root, rootMargin: "100% 0px" });
    io.observe(el);
    return () => io.disconnect();
  }, [el, root]);
  return on;
}

/** Element full screen where the browser has it (not on iPhones: there the big view is the way). */
export function useFullscreen(root: RefObject<HTMLElement | null>) {
  const [on, setOn] = useState(false);
  useEffect(() => {
    const change = () => setOn(!!root.current && document.fullscreenElement === root.current);
    document.addEventListener("fullscreenchange", change);
    return () => document.removeEventListener("fullscreenchange", change);
  }, [root]);
  const toggle = useCallback(() => {
    if (document.fullscreenElement) void document.exitFullscreen();
    else void root.current?.requestFullscreen().catch(() => undefined);
  }, [root]);
  return { can: !!document.fullscreenEnabled, on, toggle };
}

/** Ctrl + wheel and two-finger pinch zoom the view; the content grows from where the fingers are. */
export function useZoomGestures(scroller: HTMLElement | null, inner: RefObject<HTMLElement | null>, zoom: number, setZoom: (z: number) => void) {
  const now = useRef({ zoom, setZoom });
  useEffect(() => {
    now.current = { zoom, setZoom };
  });
  useEffect(() => {
    if (!scroller) return;
    const wheel = (e: WheelEvent) => {
      if (!e.ctrlKey && !e.metaKey) return;
      e.preventDefault();
      now.current.setZoom(clampZoom(now.current.zoom * Math.exp(-e.deltaY / 300)));
    };
    const touches = new Map<number, { x: number; y: number }>();
    let start: { d: number; zoom: number } | null = null;
    let ratio = 1;
    const dist = () => {
      const [a, b] = [...touches.values()];
      return a && b ? Math.hypot(a.x - b.x, a.y - b.y) : 0;
    };
    const down = (e: PointerEvent) => {
      if (e.pointerType !== "touch") return;
      touches.set(e.pointerId, { x: e.clientX, y: e.clientY });
      if (touches.size !== 2) return;
      start = { d: dist(), zoom: now.current.zoom };
      const [a, b] = [...touches.values()];
      const r = inner.current?.getBoundingClientRect();
      if (r && a && b && inner.current) inner.current.style.transformOrigin = `${(a.x + b.x) / 2 - r.left}px ${(a.y + b.y) / 2 - r.top}px`;
    };
    const move = (e: PointerEvent) => {
      if (!touches.has(e.pointerId)) return;
      touches.set(e.pointerId, { x: e.clientX, y: e.clientY });
      if (!start || !inner.current) return;
      ratio = clampZoom(start.zoom * (dist() / start.d)) / start.zoom;
      inner.current.style.transform = `scale(${ratio})`;
    };
    const up = (e: PointerEvent) => {
      touches.delete(e.pointerId);
      if (!start) return;
      if (inner.current) inner.current.style.transform = "";
      now.current.setZoom(start.zoom * ratio);
      start = null;
      ratio = 1;
    };
    scroller.addEventListener("wheel", wheel, { passive: false });
    scroller.addEventListener("pointerdown", down);
    scroller.addEventListener("pointermove", move);
    scroller.addEventListener("pointerup", up);
    scroller.addEventListener("pointercancel", up);
    return () => {
      scroller.removeEventListener("wheel", wheel);
      scroller.removeEventListener("pointerdown", down);
      scroller.removeEventListener("pointermove", move);
      scroller.removeEventListener("pointerup", up);
      scroller.removeEventListener("pointercancel", up);
    };
  }, [scroller, inner]);
}

const visibleItems = (bar: HTMLElement) =>
  [...bar.querySelectorAll<HTMLElement>("button, input")].filter((e) => e.getClientRects().length > 0 && !e.closest("[hidden]"));

/**
 * A toolbar with one tab stop: arrow keys, Home and End move between its controls (a roving
 * tabindex, as `focusgroup` is not in every browser yet). Arrows inside a text field stay there.
 */
export function Toolbar({ label, children }: { label: string; children: ReactNode }) {
  const bar = useRef<HTMLDivElement>(null);
  const active = useRef<HTMLElement | null>(null);
  // After every render: controls come and go with the width and the view.
  useEffect(() => {
    if (!bar.current) return;
    const items = visibleItems(bar.current);
    const current = active.current && items.includes(active.current) ? active.current : items[0];
    for (const i of items) i.tabIndex = i === current ? 0 : -1;
  });
  const onKey = (e: KeyboardEvent<HTMLDivElement>) => {
    if (!bar.current || (e.target as HTMLElement).tagName === "INPUT" || e.altKey || e.ctrlKey || e.metaKey) return;
    const items = visibleItems(bar.current);
    const at = items.indexOf(e.target as HTMLElement);
    const to =
      e.key === "ArrowRight" ? (at + 1) % items.length : e.key === "ArrowLeft" ? (at - 1 + items.length) % items.length : e.key === "Home" ? 0 : e.key === "End" ? items.length - 1 : -1;
    if (at < 0 || to < 0) return;
    e.preventDefault();
    e.stopPropagation();
    items[to]?.focus();
  };
  return (
    <div
      ref={bar}
      role="toolbar"
      aria-label={label}
      {...{ focusgroup: "toolbar wrap nomemory" }}
      onKeyDown={onKey}
      onFocus={(e) => {
        if (e.target === bar.current) return;
        active.current = e.target as HTMLElement;
        for (const i of visibleItems(bar.current!)) i.tabIndex = i === e.target ? 0 : -1;
      }}
      className="flex shrink-0 items-center gap-0.5 border-b border-hairline bg-surface px-1.5 py-1"
    >
      {children}
    </div>
  );
}

export const Sep = () => <span role="separator" aria-orientation="vertical" className="mx-1 h-5 border-l border-hairline @max-2xl:hidden" />;
/** Shown only where the viewer is wide; narrow, the same is in the "Mehr" menu. */
export const WIDE = "@max-2xl:hidden";

/** − 100 % +: in every view that zooms. */
export function ZoomTools({ zoom, onZoom }: { zoom: number; onZoom: (by: 1 | -1) => void }) {
  return (
    <div role="group" aria-label="Zoom" className="flex items-center">
      <IconButton icon={ZoomOut} label="Verkleinern (−)" aria-disabled={zoom <= MIN_ZOOM} onClick={() => onZoom(-1)} className="aria-disabled:opacity-40" />
      <span className="min-w-12 text-center text-meta tabular-nums">{Math.round(zoom * 100)} %</span>
      <IconButton icon={ZoomIn} label="Vergrößern (+)" aria-disabled={zoom >= MAX_ZOOM} onClick={() => onZoom(1)} className="aria-disabled:opacity-40" />
    </div>
  );
}

/**
 * The end of every toolbar: the view's own extras (`items`, e.g. print), download, full screen,
 * the big view and help; narrow, all of it in one "Mehr" menu.
 */
export function EndTools({ frame, items = [] }: { frame: Frame; items?: (MenuItem & { icon: NonNullable<MenuItem["icon"]>; pressed?: boolean })[] }) {
  const all: (MenuItem & { icon: NonNullable<MenuItem["icon"]>; pressed?: boolean })[] = [
    ...items,
    ...(frame.slices ? [{ label: "Schichten und 3D zeigen", icon: Layers, onSelect: frame.slices }] : []),
    { label: "Herunterladen", icon: ICONS.download, onSelect: frame.download },
    ...(frame.fullscreen.can
      ? [{ label: frame.fullscreen.on ? "Vollbild beenden (F)" : "Vollbild (F)", icon: frame.fullscreen.on ? Minimize2 : ICONS.fullscreen, onSelect: frame.fullscreen.toggle }]
      : []),
    ...(frame.expand ? [{ label: "Groß ansehen", icon: PanelTopOpen, onSelect: frame.expand }] : []),
    { label: "Tastenkürzel (?)", icon: HelpCircle, onSelect: frame.help },
  ];
  return (
    <div role="group" aria-label="Datei und Ansicht" className="ml-auto flex items-center">
      {all.map((i) => (
        <IconButton key={String(i.label)} icon={i.icon} label={String(i.label)} active={i.pressed} onClick={i.onSelect} className={WIDE} />
      ))}
      <span className="@2xl:hidden">
        <Menu
          align="end"
          label="Mehr"
          trigger={({ toggle, open: _open, ...aria }) => <IconButton icon={ICONS.more} label="Mehr" {...aria} onClick={toggle} />}
          items={all.map(({ pressed, ...i }) => (pressed === undefined ? i : { ...i, checked: pressed }))}
        />
      </span>
    </div>
  );
}

const KEYS: [string, string][] = [
  ["← → · Bild ↑ ↓", "Vorige / nächste Seite"],
  ["Pos1 · Ende", "Erste / letzte Seite"],
  ["+ · − · 0", "Vergrößern / verkleinern / Seitenbreite"],
  ["Strg + Mausrad", "Zoomen"],
  ["Strg + F · ⌘ F", "Im Dokument suchen"],
  ["Enter · Umschalt + Enter", "Nächster / voriger Treffer"],
  ["F", "Vollbild an und aus"],
  ["?", "Diese Hilfe"],
];

export function HelpDialog({ open, onClose }: { open: boolean; onClose: () => void }) {
  return (
    <Dialog open={open} onClose={onClose} title="Tastenkürzel" width="sm" padded closeOnOutsideClick>
      <dl className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-2">
        {KEYS.map(([k, what]) => (
          <div key={k} className="contents">
            <dt>
              <kbd className="rounded-md border border-hairline bg-elevated px-1.5 py-0.5 font-mono text-meta whitespace-nowrap">{k}</kbd>
            </dt>
            <dd className="text-meta">{what}</dd>
          </div>
        ))}
      </dl>
      <p className="mt-3 text-meta text-muted">Die Kürzel wirken, wenn das Dokument angeklickt ist.</p>
    </Dialog>
  );
}
