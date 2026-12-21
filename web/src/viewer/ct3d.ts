import { camera, halfSize, reach, type View, type Volume } from "./ct";

const VERTEX = `#version 300 es
out vec2 at;
void main() {
  at = vec2((gl_VertexID << 1) & 2, gl_VertexID & 2) * 2.0 - 1.0;
  gl_Position = vec4(at, 0.0, 1.0);
}`;

// Along the line of sight to the first place as dense as asked for, lit from where one looks.
const FRAGMENT = `#version 300 es
precision highp float;
precision highp sampler3D;
in vec2 at;
out vec4 colour;
uniform sampler3D body;
uniform vec3 right, up, into, halfSize, texel, tint;
uniform vec2 scale, window;
uniform float least, clip, stepBy, far;
float dense(vec3 p) { return texture(body, p / halfSize * 0.5 + 0.5).r; }
void main() {
  vec3 o = right * at.x * scale.x + up * at.y * scale.y;
  vec3 dir = into + vec3(equal(into, vec3(0.0))) * 1e-6;
  vec3 a = (-halfSize - o) / dir, b = (halfSize - o) / dir;
  vec3 lo = min(a, b), hi = max(a, b);
  float start = max(max(lo.x, lo.y), lo.z), end = min(min(hi.x, hi.y), hi.z);
  bool open = clip > start;
  start = max(start, clip);
  colour = vec4(0.0);
  if (start >= end) return;
  float first = dense(o + dir * start);
  if (open && first >= least) {
    // Cut open: the values themselves, as in the slices.
    colour = vec4(vec3(clamp((first - window.x) / (window.y - window.x), 0.0, 1.0)), 1.0);
    return;
  }
  for (float t = start; t < end; t += stepBy) {
    if (dense(o + dir * t) < least) continue;
    float near = t - stepBy, there = t;
    for (int i = 0; i < 5; i++) {
      float mid = (near + there) * 0.5;
      if (dense(o + dir * mid) < least) near = mid; else there = mid;
    }
    vec3 p = o + dir * there;
    vec3 n = vec3(
      dense(p + vec3(texel.x, 0, 0)) - dense(p - vec3(texel.x, 0, 0)),
      dense(p + vec3(0, texel.y, 0)) - dense(p - vec3(0, texel.y, 0)),
      dense(p + vec3(0, 0, texel.z)) - dense(p - vec3(0, 0, texel.z))) / texel;
    float light = length(n) > 0.0 ? max(dot(normalize(n), normalize(into - up * 0.35 + right * 0.2)), 0.0) : 0.5;
    float depth = 1.0 - 0.35 * (there + far) / (2.0 * far);
    colour = vec4(tint * (0.16 + 0.84 * light) * depth + pow(light, 24.0) * 0.12, 1.0);
    return;
  }
}`;

export interface Look {
  view: View;
  /** The least value shown. */
  from: number;
  /** Everything nearer than this (millimetres from the middle) is cut away. */
  clip: number | null;
  window: [number, number];
  tint: [number, number, number];
}

/** The volume as a body, drawn by the graphics card. Throws where that is not possible. */
export class Body3D {
  private readonly gl: WebGL2RenderingContext;
  private readonly program: WebGLProgram;
  private readonly texture: WebGLTexture;
  private readonly canvas: HTMLCanvasElement;
  private readonly vol: Volume;
  private readonly range: [number, number];
  private readonly places = new Map<string, WebGLUniformLocation | null>();

  /** `range`: the values told apart; those outside count as the nearest. */
  constructor(canvas: HTMLCanvasElement, vol: Volume, range: [number, number]) {
    const gl = canvas.getContext("webgl2", { antialias: false });
    if (!gl) throw new Error("no WebGL 2");
    if (Math.max(...vol.size) > (gl.getParameter(gl.MAX_3D_TEXTURE_SIZE) as number)) throw new Error("too large for this graphics card");
    this.gl = gl;
    this.canvas = canvas;
    this.vol = vol;
    this.range = range;
    const shader = (type: number, text: string) => {
      const s = gl.createShader(type)!;
      gl.shaderSource(s, text);
      gl.compileShader(s);
      if (!gl.getShaderParameter(s, gl.COMPILE_STATUS) && !gl.isContextLost()) throw new Error(gl.getShaderInfoLog(s) ?? "shader");
      return s;
    };
    this.program = gl.createProgram();
    gl.attachShader(this.program, shader(gl.VERTEX_SHADER, VERTEX));
    gl.attachShader(this.program, shader(gl.FRAGMENT_SHADER, FRAGMENT));
    gl.linkProgram(this.program);
    this.texture = gl.createTexture();
    gl.bindTexture(gl.TEXTURE_3D, this.texture);
    for (const wrap of [gl.TEXTURE_WRAP_S, gl.TEXTURE_WRAP_T, gl.TEXTURE_WRAP_R]) gl.texParameteri(gl.TEXTURE_3D, wrap, gl.CLAMP_TO_EDGE);
    for (const filter of [gl.TEXTURE_MIN_FILTER, gl.TEXTURE_MAG_FILTER]) gl.texParameteri(gl.TEXTURE_3D, filter, gl.LINEAR);
    gl.pixelStorei(gl.UNPACK_ALIGNMENT, 1);
    const by = 255 / (range[1] - range[0]);
    const bytes = new Uint8Array(vol.data.length);
    for (let i = 0; i < bytes.length; i++) bytes[i] = Math.min(255, Math.max(0, (vol.data[i]! - range[0]) * by));
    gl.texImage3D(gl.TEXTURE_3D, 0, gl.R8, vol.size[0], vol.size[1], vol.size[2], 0, gl.RED, gl.UNSIGNED_BYTE, bytes);
    if (gl.getError() === gl.OUT_OF_MEMORY) throw new Error("not enough graphics memory");
  }

  draw({ view, from, clip, window: [centre, width], tint }: Look) {
    const { gl, vol, canvas } = this;
    const share = (v: number) => (v - this.range[0]) / (this.range[1] - this.range[0]);
    const at = (name: string) => {
      if (!this.places.has(name)) this.places.set(name, gl.getUniformLocation(this.program, name));
      return this.places.get(name)!;
    };
    gl.viewport(0, 0, canvas.width, canvas.height);
    gl.clearColor(0, 0, 0, 0);
    gl.clear(gl.COLOR_BUFFER_BIT);
    gl.useProgram(this.program);
    const [right, up, into] = camera(view);
    const half = halfSize(vol);
    const far = Math.hypot(...half);
    const mm = reach(vol) / view.zoom / Math.min(canvas.width, canvas.height);
    gl.uniform3fv(at("right"), right);
    gl.uniform3fv(at("up"), up);
    gl.uniform3fv(at("into"), into);
    gl.uniform3fv(at("halfSize"), half);
    gl.uniform3fv(at("texel"), vol.spacing);
    gl.uniform3fv(at("tint"), tint);
    gl.uniform2f(at("scale"), canvas.width * mm, canvas.height * mm);
    gl.uniform2f(at("window"), share(centre - width / 2), share(centre + width / 2));
    gl.uniform1f(at("least"), Math.max(share(from), 0.004));
    gl.uniform1f(at("clip"), clip ?? -far * 2);
    gl.uniform1f(at("stepBy"), Math.min(...vol.spacing) * 0.8);
    gl.uniform1f(at("far"), far);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
  }

  free() {
    this.gl.deleteTexture(this.texture);
    this.gl.deleteProgram(this.program);
  }
}
