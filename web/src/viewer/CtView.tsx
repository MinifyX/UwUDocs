import { Button, Select, Spinner } from "@uwusuite/design";
import { Files } from "lucide-react";
import { useEffect, useMemo, useRef, useState, type KeyboardEvent, type PointerEvent as ReactPointerEvent, type ReactNode } from "react";
import * as api from "../api";
import { message } from "../ui";
import { PLANES, cut, indexAt, pick, project, reach, shade, shareOf, spread, tissue, valueAt, type Picture, type Plane, type Vec, type View, type Volume } from "./ct";
import { Body3D } from "./ct3d";
import { EndTools, Toolbar, useSize, type Frame } from "./common";

type Window = [number, number];
type Colour = [number, number, number];
/** Brightness windows for CT: middle and width in Hounsfield units. */
const WINDOWS: [string, Window][] = [
  ["Weichteile", [40, 400]],
  ["Knochen", [500, 2000]],
  ["Lunge", [-600, 1500]],
  ["Gehirn", [40, 80]],
];
const BONE: Colour = [0.96, 0.91, 0.8];
const SKIN: Colour = [0.9, 0.7, 0.6];
/** What the 3D view shows of a CT: from which density on. */
const BODIES: [string, number][] = [
  ["Knochen", 250],
  ["Haut", -300],
];
const START: View = { yaw: 0.5, pitch: 0.15, zoom: 1 };
type Show = "all" | Plane["id"] | "3d";
const TABS: [Show, string][] = [["all", "Alle"], ...PLANES.map((p): [Show, string] => [p.id, p.label]), ["3d", "3D"]];

const clamp = (v: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, v));
const tilted = (v: View, yaw: number, pitch: number): View => ({ ...v, yaw: v.yaw + yaw, pitch: clamp(v.pitch + pitch, -1.57, 1.57) });
const zoomed = (v: View, by: number): View => ({ ...v, zoom: clamp(v.zoom * by, 0.5, 8) });

/** A CT, MRI or X-ray study: its series to scroll through, bodies from three sides and in 3D. */
export function CtView({ id, frame, onPages, onFail }: { id: string; frame: Frame; onPages: () => void; onFail: () => void }) {
  const [series, setSeries] = useState<api.CtSeries[] | null>(null);
  const [n, setN] = useState(0);
  const [round, setRound] = useState(0);
  const [loaded, setLoaded] = useState<{ key: string; vol?: Volume; error?: string } | null>(null);
  const failNow = useRef(onFail);
  useEffect(() => {
    failNow.current = onFail;
  });
  useEffect(() => {
    let live = true;
    api.ct(id).then(
      (list) => {
        if (!live) return;
        // Colour pictures only (ultrasound): the pages show them.
        if (!list.length) return failNow.current();
        // The largest body first, not the overview pictures.
        const worth = (s: api.CtSeries) => (s.volume ? 1e6 : 0) + s.count;
        setN(list.reduce((best, s, i) => (worth(s) > worth(list[best]!) ? i : best), 0));
        setSeries(list);
      },
      () => live && failNow.current(),
    );
    return () => {
      live = false;
    };
  }, [id]);
  const ready = !!series;
  const key = `${n}:${round}`;
  useEffect(() => {
    if (!ready) return;
    let live = true;
    api.ctVolume(id, n).then(
      (vol) => live && setLoaded({ key, vol }),
      (e: unknown) => live && setLoaded({ key, error: message(e) }),
    );
    return () => {
      live = false;
    };
  }, [id, n, key, ready]);
  const now = loaded?.key === key ? loaded : null;
  const picker = series && series.length > 1 && (
    <Select aria-label="Serie" value={String(n)} onChange={(e) => setN(Number(e.target.value))} className="max-w-56 min-w-0">
      {series.map((s, i) => (
        <option key={i} value={i}>
          {s.name} ({s.count} {s.count === 1 ? "Bild" : "Bilder"})
        </option>
      ))}
    </Select>
  );
  if (series && now?.vol) return <Study key={key} id={id} n={n} series={series[n]!} vol={now.vol} frame={frame} picker={picker} onPages={onPages} />;
  return (
    <div className="flex h-full min-h-0 flex-col">
      <Toolbar label="Schichtbilder">
        {picker}
        <EndTools frame={frame} items={[{ label: "Als Seiten zeigen", icon: Files, onSelect: onPages }]} />
      </Toolbar>
      <div className="grid min-h-0 flex-1 place-items-center p-6 text-center">
        {now?.error ? (
          <span className="flex flex-col items-center gap-3">
            {now.error}
            <Button onClick={() => setRound((r) => r + 1)}>Noch einmal versuchen</Button>
          </span>
        ) : (
          <span role="status" className="flex flex-col items-center gap-2 text-muted">
            <Spinner />
            Schichten werden vorbereitet. Beim ersten Mal dauert das etwas …
          </span>
        )}
      </div>
    </div>
  );
}

interface Shared {
  id: string;
  n: number;
  series: api.CtSeries;
  vol: Volume;
  window: Window;
  /** The place looked at, in shares of the volume; the same in every view. */
  point: Vec;
  setPoint: (change: (p: Vec) => Vec) => void;
}

function Study({ id, n, series, vol, frame, picker, onPages }: Pick<Shared, "id" | "n" | "series" | "vol"> & { frame: Frame; picker: ReactNode; onPages: () => void }) {
  const ct = series.modality === "CT";
  const range = useMemo(() => spread(vol.data), [vol]);
  const [preset, setPreset] = useState("");
  const window = useMemo<Window>(() => {
    const all: Window = [(range[0] + range[1]) / 2, range[1] - range[0]];
    return WINDOWS.find((w) => w[0] === preset)?.[1] ?? (preset ? all : (series.window ?? all));
  }, [preset, range, series.window]);
  const [point, setPoint] = useState<Vec>([0.5, 0.5, 0.5]);
  const [box, setBox] = useState<HTMLDivElement | null>(null);
  const size = useSize(box);
  const [chosen, setChosen] = useState<Show | null>(null);
  // Four views at once need room.
  const show: Show = !series.volume ? "across" : (chosen ?? (size.w < 560 ? "across" : "all"));
  const value = valueAt(vol, point);

  const onKey = (e: KeyboardEvent) => {
    if (e.altKey || e.ctrlKey || e.metaKey || (e.target as HTMLElement).closest("select, [role=menu]")) return;
    const run = ({ f: frame.fullscreen.toggle, "?": frame.help } as Record<string, () => void>)[e.key];
    if (!run) return;
    e.preventDefault();
    run();
  };
  const shared: Shared = { id, n, series, vol, window, point, setPoint };
  return (
    <div className="flex h-full min-h-0 flex-col" onKeyDown={onKey}>
      <Toolbar label="Schichtbilder">
        {picker}
        <Select aria-label="Helligkeit" value={preset} onChange={(e) => setPreset(e.target.value)} className="max-w-44 min-w-0">
          <option value="">Wie aufgenommen</option>
          {ct && WINDOWS.map(([name]) => <option key={name}>{name}</option>)}
          <option value="auto">Alles sichtbar</option>
        </Select>
        <EndTools frame={frame} items={[{ label: "Als Seiten zeigen", icon: Files, onSelect: onPages }]} />
      </Toolbar>
      {series.volume && (
        <div role="group" aria-label="Ansicht" className="uwu-scroller flex shrink-0 gap-1 overflow-x-auto border-b border-hairline bg-surface px-2 py-1.5">
          {TABS.map(([k, name]) => (
            <button
              key={k}
              type="button"
              aria-pressed={show === k}
              onClick={() => setChosen(k)}
              className={`min-h-8 shrink-0 rounded-full px-3 text-meta font-semibold focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent-solid ${show === k ? "bg-accent-tint text-accent-ink" : "text-muted hover:bg-elevated hover:text-ink"}`}
            >
              {name}
            </button>
          ))}
        </div>
      )}
      <div ref={setBox} className={`grid min-h-0 flex-1 gap-px bg-neutral-700 ${show === "all" ? "grid-cols-2 grid-rows-2" : "grid-cols-1 grid-rows-1"}`}>
        {PLANES.filter((p) => show === "all" || show === p.id).map((p) => (
          <Pane key={p.id} plane={p} {...shared} />
        ))}
        {(show === "all" || show === "3d") && <Body {...shared} ct={ct} range={range} />}
      </div>
      <p className="shrink-0 border-t border-hairline bg-surface px-3 py-1.5 text-caption text-muted">
        {ct && (
          <>
            Am Punkt: <b className="tabular-nums text-ink">{value} HU</b>, typisch für {tissue(value)}.{" "}
          </>
        )}
        Zum Anschauen, nicht für eine Diagnose.
      </p>
    </div>
  );
}

/** One direction: wheel, slider or a finger go through the slices, a click sets the point for all. */
function Pane({ plane, id, n, series, vol, window, point, setPoint }: Shared & { plane: Plane }) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const [box, setBox] = useState<HTMLDivElement | null>(null);
  const size = useSize(box);
  const own = series.along === plane.axis;
  // Along the way the slices were taken every single one counts, also where the volume is smaller.
  const steps = own ? series.count : vol.size[plane.axis];
  const at = indexAt(point[plane.axis], steps);
  const [full, setFull] = useState<{ at: number; pic: Picture } | null>(null);
  const small = useMemo(() => cut(vol, plane, indexAt(shareOf(at, steps), vol.size[plane.axis])), [vol, plane, at, steps]);
  const pic = own && full?.at === at ? full.pic : small;

  // Stopped at a slice: the same one in full.
  useEffect(() => {
    if (!own) return;
    let live = true;
    const t = setTimeout(() => {
      api.ctSlice(id, n, at).then(
        (p) => live && setFull({ at, pic: p }),
        () => undefined, // The smaller one stays.
      );
    }, 250);
    return () => {
      live = false;
      clearTimeout(t);
    };
  }, [own, id, n, at]);

  useEffect(() => {
    const c = canvas.current;
    if (!c) return;
    c.width = pic.w;
    c.height = pic.h;
    c.getContext("2d")?.putImageData(new ImageData(shade(pic, window, series.invert, plane.up), pic.w, pic.h), 0, 0);
  }, [pic, window, series.invert, plane]);

  const go = (by: number) =>
    setPoint((p) => {
      const next: Vec = [...p];
      next[plane.axis] = shareOf(clamp(indexAt(p[plane.axis], steps) + by, 0, steps - 1), steps);
      return next;
    });
  const goNow = useRef(go);
  useEffect(() => {
    goNow.current = go;
  });
  useEffect(() => {
    if (!box) return;
    let rest = 0;
    const wheel = (e: WheelEvent) => {
      if (e.ctrlKey || e.metaKey) return;
      e.preventDefault();
      // One notch of a mouse wheel (about 100) is one slice; a touchpad sends many small ones.
      rest += e.deltaMode === 1 ? e.deltaY * 33 : e.deltaY;
      const by = Math.abs(e.deltaY) >= 50 && e.deltaMode === 0 ? Math.sign(rest) * Math.max(1, Math.round(Math.abs(rest) / 120)) : Math.trunc(rest / 25);
      if (!by) return;
      rest = 0;
      goNow.current(by);
    };
    box.addEventListener("wheel", wheel, { passive: false });
    return () => box.removeEventListener("wheel", wheel);
  }, [box]);

  const [w, h] = [vol.size[plane.u] * vol.spacing[plane.u], vol.size[plane.v] * vol.spacing[plane.v]];
  const scale = Math.min(size.w / w, size.h / h);
  const mark = (e: ReactPointerEvent) => {
    const r = canvas.current!.getBoundingClientRect();
    const [x, y] = [clamp((e.clientX - r.left) / r.width, 0, 0.9999), clamp((e.clientY - r.top) / r.height, 0, 0.9999)];
    setPoint((p) => {
      const next: Vec = [...p];
      next[plane.u] = x;
      next[plane.v] = plane.up ? 1 - y : y;
      return next;
    });
  };
  // A finger moves through the slices, a tap sets the point; the mouse sets and drags the point.
  const touch = useRef<{ y: number; moved: boolean } | null>(null);
  const [x, y] = [point[plane.u], plane.up ? 1 - point[plane.v] : point[plane.v]];
  const edge = "pointer-events-none absolute text-caption text-neutral-400";
  return (
    <section aria-label={series.volume ? plane.label : "Bilder"} className="flex min-h-0 min-w-0 flex-col bg-black text-white">
      <div
        ref={setBox}
        className="relative grid min-h-0 flex-1 cursor-crosshair touch-none place-items-center overflow-hidden select-none"
        onPointerDown={(e) => {
          if (e.button !== 0) return;
          e.currentTarget.setPointerCapture(e.pointerId);
          if (e.pointerType === "touch") touch.current = { y: e.clientY, moved: false };
          else mark(e);
        }}
        onPointerMove={(e) => {
          if (!e.currentTarget.hasPointerCapture(e.pointerId)) return;
          if (e.pointerType !== "touch") return mark(e);
          const t = touch.current;
          if (!t || (!t.moved && Math.abs(e.clientY - t.y) < 8)) return;
          const by = Math.trunc((e.clientY - t.y) / clamp(size.h / steps, 3, 12));
          if (!by) return;
          touch.current = { y: e.clientY, moved: true };
          go(by);
        }}
        onPointerUp={(e) => {
          if (e.pointerType === "touch" && touch.current && !touch.current.moved) mark(e);
          touch.current = null;
        }}
        onPointerCancel={() => {
          touch.current = null;
        }}
      >
        <div className="relative" style={{ width: w * scale || 0, height: h * scale || 0 }}>
          <canvas ref={canvas} aria-hidden="true" className="absolute inset-0 size-full" />
          {series.volume && (
            <span aria-hidden="true" className="pointer-events-none absolute inset-0">
              <span className="absolute inset-y-0 w-px bg-accent/60" style={{ left: `${x * 100}%` }} />
              <span className="absolute inset-x-0 h-px bg-accent/60" style={{ top: `${y * 100}%` }} />
            </span>
          )}
        </div>
        {series.volume && (
          <span aria-hidden="true">
            <span className={`${edge} top-1/2 left-1.5`}>{plane.edges[0]}</span>
            <span className={`${edge} top-1/2 right-1.5`}>{plane.edges[1]}</span>
            <span className={`${edge} top-1 left-1/2 -translate-x-1/2`}>{plane.edges[2]}</span>
            <span className={`${edge} bottom-1 left-1/2 -translate-x-1/2`}>{plane.edges[3]}</span>
          </span>
        )}
      </div>
      <label className="flex shrink-0 items-center gap-2 px-2 py-1 text-caption text-neutral-300">
        <span className="shrink-0 tabular-nums">
          {series.volume ? plane.label : "Bild"} {at + 1}/{steps}
        </span>
        <input type="range" min={0} max={steps - 1} value={at} onChange={(e) => go(Number(e.target.value) - at)} className="h-6 min-w-0 flex-1 accent-accent-solid" />
      </label>
    </section>
  );
}

/** The body in 3D: turned by dragging, a click on it sets the point for the other views. */
function Body({ vol, window, point, setPoint, ct, range }: Shared & { ct: boolean; range: [number, number] }) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const [box, setBox] = useState<HTMLDivElement | null>(null);
  const size = useSize(box);
  const [view, setView] = useState(START);
  // The values told apart: of a CT from air to bone, else what there is.
  const [low, high] = ct ? [-1000, 2000] : range;
  const [from, setFrom] = useState(ct ? BODIES[0]![1] : Math.round(low + (high - low) * 0.25));
  const [open, setOpen] = useState(false);
  const [error, setError] = useState(false);
  const [moving, setMoving] = useState(false);
  const body = useRef<Body3D | null>(null);
  const [made, setMade] = useState(0);
  useEffect(() => {
    const c = canvas.current;
    if (!c) return;
    const make = () => {
      try {
        body.current = new Body3D(c, vol, [low, high]);
        setError(false);
        setMade((m) => m + 1);
      } catch (e) {
        console.warn("3D view:", e);
        setError(true);
      }
    };
    make();
    // The graphics card forgets everything when the device sleeps or runs short.
    const lost = (e: Event) => e.preventDefault();
    c.addEventListener("webglcontextlost", lost);
    c.addEventListener("webglcontextrestored", make);
    return () => {
      c.removeEventListener("webglcontextlost", lost);
      c.removeEventListener("webglcontextrestored", make);
      body.current?.free();
      body.current = null;
    };
  }, [vol, low, high]);

  const seen = project(vol, view, point);
  const clip = open ? seen[2] : null;
  const tint = !ct || from >= 100 ? BONE : SKIN;
  useEffect(() => {
    const c = canvas.current;
    if (!c || !size.w || !size.h) return;
    const t = requestAnimationFrame(() => {
      // Coarser while turning, so it stays smooth on small devices.
      const sharp = moving ? 0.6 : Math.min(2, devicePixelRatio);
      const [w, h] = [Math.max(1, Math.round(size.w * sharp)), Math.max(1, Math.round(size.h * sharp))];
      if (c.width !== w || c.height !== h) {
        c.width = w;
        c.height = h;
      }
      body.current?.draw({ view, from, clip, window, tint });
    });
    return () => cancelAnimationFrame(t);
  }, [view, from, clip, window, tint, size, moving, made]);

  useEffect(() => {
    if (!box) return;
    const wheel = (e: WheelEvent) => {
      e.preventDefault();
      setView((v) => zoomed(v, Math.exp(-e.deltaY / 500)));
    };
    box.addEventListener("wheel", wheel, { passive: false });
    return () => box.removeEventListener("wheel", wheel);
  }, [box]);

  // One pointer turns, two zoom.
  const fingers = useRef(new Map<number, { x: number; y: number }>());
  const drag = useRef({ moved: 0, apart: 0 });
  /** Millimetres in the body for a pixel on the screen. */
  const mm = (2 * reach(vol)) / view.zoom / Math.max(1, Math.min(size.w, size.h));
  const down = (e: ReactPointerEvent) => {
    if (e.button !== 0) return;
    e.currentTarget.setPointerCapture(e.pointerId);
    fingers.current.set(e.pointerId, { x: e.clientX, y: e.clientY });
    drag.current = { moved: fingers.current.size > 1 ? 99 : 0, apart: 0 };
  };
  const move = (e: ReactPointerEvent) => {
    const was = fingers.current.get(e.pointerId);
    if (!was) return;
    const [dx, dy] = [e.clientX - was.x, e.clientY - was.y];
    fingers.current.set(e.pointerId, { x: e.clientX, y: e.clientY });
    const [a, b] = [...fingers.current.values()];
    if (a && b) {
      const apart = Math.hypot(a.x - b.x, a.y - b.y);
      const by = drag.current.apart ? apart / drag.current.apart : 1;
      drag.current.apart = apart;
      return setView((v) => zoomed(v, by));
    }
    drag.current.moved += Math.abs(dx) + Math.abs(dy);
    if (drag.current.moved < 5) return;
    setMoving(true);
    setView((v) => tilted(v, -dx * 0.01, dy * 0.01));
  };
  const up = (e: ReactPointerEvent) => {
    if (!fingers.current.delete(e.pointerId)) return;
    setMoving(false);
    if (drag.current.moved >= 5 || e.type === "pointercancel") return;
    const r = e.currentTarget.getBoundingClientRect();
    const hit = pick(vol, view, (e.clientX - r.left - r.width / 2) * mm, (r.top + r.height / 2 - e.clientY) * mm, from, clip);
    if (hit) setPoint(() => hit);
  };
  const keys = (e: KeyboardEvent) => {
    const by = ({ ArrowLeft: [0.15, 0], ArrowRight: [-0.15, 0], ArrowUp: [0, -0.15], ArrowDown: [0, 0.15] } as Record<string, [number, number]>)[e.key];
    const zoom = ({ "+": 1.2, "-": 1 / 1.2 } as Record<string, number>)[e.key];
    if (!by && !zoom) return;
    e.preventDefault();
    setView((v) => (by ? tilted(v, ...by) : zoomed(v, zoom ?? 1)));
  };
  const button = (on: boolean) =>
    `min-h-6 shrink-0 rounded-full px-2 font-semibold focus-visible:outline-2 focus-visible:outline-accent-solid ${on ? "bg-white/20 text-white" : "hover:bg-white/10"}`;
  return (
    <section aria-label="3D" className="flex min-h-0 min-w-0 flex-col bg-black text-white">
      <div
        ref={setBox}
        role="group"
        tabIndex={0}
        aria-label="Körper in 3D, mit den Pfeiltasten drehen"
        onKeyDown={keys}
        onPointerDown={down}
        onPointerMove={move}
        onPointerUp={up}
        onPointerCancel={up}
        className="relative min-h-0 flex-1 cursor-grab touch-none overflow-hidden select-none focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-accent-solid active:cursor-grabbing"
      >
        <canvas ref={canvas} aria-hidden="true" className="absolute inset-0 size-full" />
        {error ? (
          <p className="absolute inset-0 grid place-items-center p-4 text-center text-meta text-neutral-300">Dieses Gerät kann die 3D-Ansicht nicht zeichnen.</p>
        ) : (
          <span
            aria-hidden="true"
            className="pointer-events-none absolute size-3 -translate-1/2 rounded-full border-2 border-accent"
            style={{ left: size.w / 2 + seen[0] / mm, top: size.h / 2 - seen[1] / mm }}
          />
        )}
      </div>
      {!error && (
        <div className="flex shrink-0 items-center gap-1.5 px-2 py-1 text-caption text-neutral-300">
          {ct &&
            BODIES.map(([name, v]) => (
              <button key={name} type="button" aria-pressed={from === v} onClick={() => setFrom(v)} className={button(from === v)}>
                {name}
              </button>
            ))}
          <input
            type="range"
            min={Math.round(low)}
            max={Math.round(high)}
            step={ct ? 10 : Math.max(1, Math.round((high - low) / 200))}
            value={from}
            aria-label="Zeigen ab Dichte"
            title="Zeigen ab Dichte"
            onChange={(e) => setFrom(Number(e.target.value))}
            className="h-6 min-w-0 flex-1 accent-accent-solid"
          />
          <button type="button" aria-pressed={open} title="Alles vor dem Punkt wegschneiden" onClick={() => setOpen((o) => !o)} className={button(open)}>
            Aufschneiden
          </button>
        </div>
      )}
    </section>
  );
}
