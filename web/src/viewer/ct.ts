/** CT and MRI volumes as the server sends them, in the patient's axes: x to the left side, y to the
 * back, z to the head. All pure, so it can be tested without a canvas. */

export type Vec = [number, number, number];

export interface Volume {
  /** Values along x, y and z; x runs fastest. */
  size: Vec;
  /** Millimetres from one to the next. */
  spacing: Vec;
  data: Int16Array;
}

/** A slice in full, across the two axes the slices were not taken along. */
export interface Picture {
  w: number;
  h: number;
  data: Int16Array;
}

export interface Plane {
  id: "across" | "front" | "side";
  label: string;
  /** The axis one goes along, and those shown to the right and downwards. */
  axis: 0 | 1 | 2;
  u: 0 | 1;
  v: 1 | 2;
  /** The head is up: z runs upwards on the screen. */
  up: boolean;
  /** What lies at the left, right, upper and lower edge; R and L are the patient's own sides. */
  edges: [string, string, string, string];
}

export const PLANES: [Plane, Plane, Plane] = [
  { id: "across", label: "Quer", axis: 2, u: 0, v: 1, up: false, edges: ["R", "L", "vorne", "hinten"] },
  { id: "front", label: "Von vorne", axis: 1, u: 0, v: 2, up: true, edges: ["R", "L", "oben", "unten"] },
  { id: "side", label: "Von der Seite", axis: 0, u: 1, v: 2, up: true, edges: ["vorne", "hinten", "oben", "unten"] },
];

/** Which value lies at `f` (0 to 1) of `n`. */
export const indexAt = (f: number, n: number) => Math.min(n - 1, Math.max(0, Math.floor(f * n)));
/** The middle of value `i` of `n`, as a share. */
export const shareOf = (i: number, n: number) => (i + 0.5) / n;

/** The two parts of an answer: length-prefixed, the first JSON. */
export function parts(b: Uint8Array): [string, Uint8Array] {
  const view = new DataView(b.buffer, b.byteOffset, b.byteLength);
  const n = view.getUint32(0, true);
  return [new TextDecoder().decode(b.subarray(4, 4 + n)), b.subarray(8 + n, 8 + n + view.getUint32(4 + n, true))];
}

/** Little-endian 16-bit values; copied, as they need an even address. */
export const int16 = (b: Uint8Array) => new Int16Array(b.slice().buffer);

/** The value at a place given in shares. */
export function valueAt(vol: Volume, at: Vec): number {
  const [i, j, k] = [indexAt(at[0], vol.size[0]), indexAt(at[1], vol.size[1]), indexAt(at[2], vol.size[2])];
  return vol.data[(k * vol.size[1] + j) * vol.size[0] + i]!;
}

/** The values of one cut through the volume. */
export function cut(vol: Volume, p: Plane, i: number): Picture {
  const strides: Vec = [1, vol.size[0], vol.size[0] * vol.size[1]];
  const [w, h] = [vol.size[p.u], vol.size[p.v]];
  const data = new Int16Array(w * h);
  const [su, sv, start] = [strides[p.u], strides[p.v], strides[p.axis] * i];
  for (let y = 0, o = 0; y < h; y++) for (let x = 0, at = start + y * sv; x < w; x++, at += su) data[o++] = vol.data[at]!;
  return { w, h, data };
}

/** Values as gray: `centre` ± half the `width` runs from black to white. */
export function shade(pic: Picture, [centre, width]: [number, number], invert: boolean, up: boolean): Uint8ClampedArray<ArrayBuffer> {
  const out = new Uint8ClampedArray(pic.w * pic.h * 4);
  const by = 255 / Math.max(1, width);
  const low = centre - width / 2;
  for (let y = 0; y < pic.h; y++) {
    let at = (up ? pic.h - 1 - y : y) * pic.w;
    for (let o = y * pic.w * 4, end = o + pic.w * 4; o < end; o += 4) {
      const v = Math.min(255, Math.max(0, (pic.data[at++]! - low) * by));
      out[o] = out[o + 1] = out[o + 2] = invert ? 255 - v : v;
      out[o + 3] = 255;
    }
  }
  return out;
}

/** Darkest and brightest values that matter: without the outermost 0.5 %. */
export function spread(data: Int16Array): [number, number] {
  const hist = new Uint32Array(65536);
  const step = Math.max(1, Math.floor(data.length / 500_000));
  let n = 0;
  for (let i = 0; i < data.length; i += step, n++) hist[data[i]! + 32768]!++;
  const at = (q: number) => {
    let seen = 0;
    for (let v = 0; v < 65536; v++) if ((seen += hist[v]!) >= q * n) return v - 32768;
    return 32767;
  };
  const [lo, hi] = [at(0.005), at(0.995)];
  return [lo, Math.max(lo + 1, hi)];
}

/** What a CT value is typical of; only a hint. */
export function tissue(hu: number): string {
  if (hu < -900) return "Luft";
  if (hu < -300) return "Lunge oder viel Luft";
  if (hu < -30) return "Fett";
  if (hu < 20) return "Wasser oder Flüssigkeit";
  if (hu < 100) return "Weichteile, zum Beispiel Muskel oder Organ";
  if (hu < 300) return "Kontrastmittel, Kalk oder weichen Knochen";
  if (hu < 2500) return "Knochen";
  return "Metall";
}

/** How the 3D view is looked at: turned around the body and tilted, both in radians. */
export interface View {
  yaw: number;
  pitch: number;
  zoom: number;
}

/** Right, up and into the screen, in the patient's axes. */
export function camera({ yaw, pitch }: View): [Vec, Vec, Vec] {
  const [sy, cy, sp, cp] = [Math.sin(yaw), Math.cos(yaw), Math.sin(pitch), Math.cos(pitch)];
  return [
    [cy, sy, 0],
    [-sy * sp, cy * sp, cp],
    [-sy * cp, cy * cp, -sp],
  ];
}

/** Half the body in millimetres along each axis. */
export const halfSize = (v: Volume): Vec => [(v.size[0] * v.spacing[0]) / 2, (v.size[1] * v.spacing[1]) / 2, (v.size[2] * v.spacing[2]) / 2];
/** What the 3D view shows from its middle to its nearer edge at zoom 1, in millimetres. */
export const reach = (v: Volume) => Math.hypot(...halfSize(v)) * 0.8;

/**
 * The first place along the line of sight at screen point (`x`, `y`), in millimetres from the
 * middle, that is at least as dense as `from`; in shares. `clip`: nothing nearer than this.
 */
export function pick(vol: Volume, view: View, x: number, y: number, from: number, clip: number | null): Vec | null {
  const [r, u, f] = camera(view);
  const half = halfSize(vol);
  const far = Math.hypot(...half);
  const step = Math.min(...vol.spacing) / 2;
  const share = (a: 0 | 1 | 2, t: number) => ((r[a] * x + u[a] * y + f[a] * t) / half[a] + 1) / 2;
  for (let t = Math.max(-far, clip ?? -far); t < far; t += step) {
    const at: Vec = [share(0, t), share(1, t), share(2, t)];
    if (at.some((s) => s < 0 || s >= 1)) continue;
    if (valueAt(vol, at) >= from) return at;
  }
  return null;
}

/** Where a place of the volume is seen: right, up and depth in millimetres from the middle. */
export function project(vol: Volume, view: View, at: Vec): Vec {
  const half = halfSize(vol);
  const p = [(at[0] * 2 - 1) * half[0], (at[1] * 2 - 1) * half[1], (at[2] * 2 - 1) * half[2]] as const;
  const [r, u, f] = camera(view);
  const along = (d: Vec) => d[0] * p[0] + d[1] * p[1] + d[2] * p[2];
  return [along(r), along(u), along(f)];
}
