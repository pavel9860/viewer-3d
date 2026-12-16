// WebGL 2 renderer for prepared meshes (raster.js `prepare`): what one frame costs on an integrated GPU at 4K.
// - Indexed geometry; a vertex is shared only inside one B-rep face, so the face colour and the surface normal are
//   vertex attributes (the exact normals of the file; without them, flat shading from screen-space derivatives).
// - Closed meshes are drawn with back faces culled.
// - B-rep edges, never triangle edges: the file's edge polylines (tessellated finer than the surfaces) in one indexed
//   line draw. Sharp and boundary edges come first, tangent (smooth) edges after them, so hiding them is a shorter draw.
import { camera, hue, flatCornerNormals, closedShells } from './raster.js';

import { LOOK, SMOOTH_EDGES } from './look.js';
export { LOOK, SMOOTH_EDGES };
const rgb = c => c.map(x => x / 255);

// highlight of faces by their global id: the hovered range [hovR.x, hovR.y) and the selected faces (one texel per face id, nonzero = selected)
const FACEST = `
uniform uvec2 hovR; uniform uint fselOn; uniform highp usampler2D fsel;
float faceState(uint id) {
  if (id >= hovR.x && id < hovR.y) return 1.0;
  if (fselOn != 0u && id != 0xffffffffu && texelFetch(fsel, ivec2(int(id & 4095u), int(id >> 12)), 0).r != 0u) return 2.0;
  return 0.0;
}`;
const VS = `#version 300 es
in vec3 p; in vec3 col; in vec3 nrm; in uint lf; in vec4 fcol; uniform mat4 mv, proj; uniform float fileOn; uniform vec4 ov;
out vec3 vp; out vec3 vc; out vec3 vn; flat out float vh; flat out float vo; flat out float va;
${FACEST}
// colour: the override of the instance (ov.x >= 0), else the file's colour of the face (fcol, alpha 0: none), else the hue / part colour
void main() {
  vec4 q = mv * vec4(p, 1.0); vp = q.xyz;
  bool hf = fileOn > 0.5 && fcol.a > 0.0, ho = ov.x >= 0.0;
  vo = (ho || hf) ? 1.0 : 0.0; vc = ho ? ov.rgb : hf ? fcol.rgb : col; va = (hf ? fcol.a : 1.0) * ov.a;
  vn = mat3(mv) * nrm; vh = faceState(lf); gl_Position = proj * q;
}`;
// the section (clipping plane) in camera space: fragments with dot(vp, clipP.xyz) > clipP.w are cut away; compiled only into the CLIP variants of the programs, so a picture without a section runs the unchanged shaders
const CLIPU = `
#ifdef CLIP
uniform vec4 clipP;
#endif
`;
const FS = `#version 300 es
precision highp float; ${CLIPU} in vec3 vp; in vec3 vc; in vec3 vn; flat in float vh; flat in float vo; flat in float va; uniform float wire, hl, selMix, hovMix, pass; uniform vec3 plain, edgeCol, lightDir, selCol, hovCol; uniform float ambient, spec, shine; uniform bool faces, smooth_; out vec4 o;
void main() {
#ifdef CLIP
  if (dot(vp, clipP.xyz) > clipP.w) discard;
#endif
  // pass: -1 everything opaque; 0 the opaque pass (translucent fragments are left to the second pass); 1 the translucent pass. Edges are always opaque.
  float a = wire > 0.0 ? 1.0 : va;
  if (pass == 0.0 && a < 0.999) discard;
  if (pass == 1.0 && a >= 0.999) discard;
  float oa = pass == 1.0 ? a : 1.0;
  vec3 base = mix((faces || vo > 0.5) ? vc : plain, selCol, hl);
  // wire: how far the edge colour replaces the face colour (1: fully; a tangent edge shown half visible: half)
  if (wire > 0.0) { o = vec4(mix(base, edgeCol, wire), 1.0); return; }
  if (vh > 1.5) base = mix(base, selCol, selMix); else if (vh > 0.5) base = mix(base, hovCol, hovMix);
  vec3 n = smooth_ ? normalize(vn) : normalize(cross(dFdx(vp), dFdy(vp)));
  vec3 v = normalize(-vp);
  if (dot(n, v) < 0.0) n = -n; // two-sided
  vec3 l = normalize(lightDir);
  float d = ambient + (1.0 - ambient) * max(dot(n, l), 0.0);
  float h = spec * pow(max(dot(n, normalize(l + v)), 0.0), shine);
  o = vec4(base * d + h, oa);
}`;

// The instanced program: one geometry per part and level, drawn once per placement (drawElementsInstanced). Per placement: the
// 3x3 matrix and translation already scaled into the page's unit sphere, and the first face id, which with the vertex's face id
// within its part picks the colour from a palette texture (the colour the expanded mesh would give that face).
const VSI = `#version 300 es
in vec3 p; in uint lf; in vec3 nrm; in vec3 im0; in vec3 im1; in vec3 im2; in vec3 it; in float if0; in vec4 iov;
uniform mat4 mv, proj; uniform highp sampler2D pal; uniform highp sampler2D fpal; uniform float fileOn; uniform vec3 noFace; uniform bool faces; out vec3 vp; out vec3 vc; out vec3 vn; flat out float vh; flat out float vo; flat out float va;
${FACEST}
void main() {
  mat3 m = mat3(im0, im1, im2);
  vec4 q = mv * vec4(m * p + it, 1.0); vp = q.xyz;
  uint id = uint(if0) + lf;
  vh = lf == 0xffffffffu ? 0.0 : faceState(id);
  // the face colour is read only when it is shown (the fragment shader ignores it otherwise); iov: the instance's override (x >= 0) and opacity
  vec4 fc = (fileOn > 0.5 && lf != 0xffffffffu) ? texelFetch(fpal, ivec2(int(id & 4095u), int(id >> 12)), 0) : vec4(0.0);
  bool hf = fc.a > 0.0, ho = iov.x >= 0.0;
  vec3 hue = !faces ? vec3(0.0) : lf == 0xffffffffu ? noFace : texelFetch(pal, ivec2(int(id & 4095u), int(id >> 12)), 0).rgb;
  vo = (ho || hf) ? 1.0 : 0.0; vc = ho ? iov.rgb : hf ? fc.rgb : hue; va = (hf ? fc.a : 1.0) * iov.a;
  vn = mat3(mv) * (m * nrm); gl_Position = proj * q;
}`;

const BGVS = `#version 300 es
uniform vec2 ty; out float t; void main() { vec2 q = vec2((gl_VertexID << 1) & 2, gl_VertexID & 2); t = mix(ty.x, ty.y, q.y); gl_Position = vec4(q * 2.0 - 1.0, 1.0, 1.0); }`;
const BGFS = `#version 300 es
precision highp float; in float t; uniform vec3 top, bottom; out vec4 o; void main() { o = vec4(mix(bottom, top, t), 1.0); }`;

// The id pass (selection): the global id of the face under each pixel + 1 into an R32UI target, 0 for the background. The same
// vertices, matrices, culling and depth as the picture, so the id under a pixel is the face that pixel shows.
const VID = `#version 300 es
in vec3 p; in uint lf; in vec3 im0; in vec3 im1; in vec3 im2; in vec3 it; in float if0; uniform mat4 mv, proj; flat out uint fid;
#ifdef CLIP
out vec3 vp;
#endif
void main() { mat3 m = mat3(im0, im1, im2); fid = uint(if0) + lf; vec4 q = mv * vec4(m * p + it, 1.0);
#ifdef CLIP
  vp = q.xyz;
#endif
  gl_Position = proj * q; }`;
const VIDF = `#version 300 es
in vec3 p; in uint lf; uniform mat4 mv, proj; flat out uint fid;
#ifdef CLIP
out vec3 vp;
#endif
void main() { fid = lf; vec4 q = mv * vec4(p, 1.0);
#ifdef CLIP
  vp = q.xyz;
#endif
  gl_Position = proj * q; }`;
const FID = `#version 300 es
precision highp float; precision highp int; ${CLIPU}
#ifdef CLIP
in vec3 vp;
#endif
flat in uint fid; out uint o; void main() {
#ifdef CLIP
  if (dot(vp, clipP.xyz) > clipP.w) discard;
#endif
  o = fid + 1u; }`;
// the section's own drawing (caps, curves): model-space points, a flat colour; the id variant writes 0 (the cap is nothing that can be picked)
const SPVS = `#version 300 es
in vec3 p; uniform mat4 mv, proj; uniform float bias; void main() { vec4 c = proj * (mv * vec4(p, 1.0)); c.z -= bias * c.w; gl_Position = c; }`;
const SPFS = `#version 300 es
precision highp float; uniform vec3 col; out vec4 o; void main() { o = vec4(col, 1.0); }`;
const SPFI = `#version 300 es
precision highp float; precision highp int; out uint o; void main() { o = 0u; }`;

export function createGlRenderer(cv, { desynchronized = false, antialias = true, instanced = true } = {}) {
  const gl = cv.getContext('webgl2', { antialias, stencil: true, powerPreference: 'high-performance', desynchronized });
  if (!gl) return null;
  const sh = (t, src) => { const x = gl.createShader(t); gl.shaderSource(x, src); gl.compileShader(x); if (!gl.getShaderParameter(x, gl.COMPILE_STATUS)) throw gl.getShaderInfoLog(x); return x; };
  /** the programs of the picture and of the id pass; `clip`: the variants that cut away what lies beyond the section plane */
  const mkProgs = clip => {
    const def = clip ? '#define CLIP\n' : '', shd = (t, src) => sh(t, src.replace('#version 300 es\n', '#version 300 es\n' + def));
    const cu = clip ? ['clipP'] : [];
    const prog = gl.createProgram();
    gl.attachShader(prog, shd(gl.VERTEX_SHADER, VS)); gl.attachShader(prog, shd(gl.FRAGMENT_SHADER, FS));
    gl.bindAttribLocation(prog, 0, 'p'); gl.bindAttribLocation(prog, 1, 'col'); gl.bindAttribLocation(prog, 2, 'nrm'); gl.bindAttribLocation(prog, 3, 'lf'); gl.bindAttribLocation(prog, 4, 'fcol'); gl.linkProgram(prog);
    const prog2 = gl.createProgram();
    gl.attachShader(prog2, shd(gl.VERTEX_SHADER, VSI)); gl.attachShader(prog2, shd(gl.FRAGMENT_SHADER, FS));
    ['p', 'lf', 'nrm', 'im0', 'im1', 'im2', 'it', 'if0', 'iov'].forEach((n, i) => gl.bindAttribLocation(prog2, i, n)); gl.linkProgram(prog2);
    if (!gl.getProgramParameter(prog2, gl.LINK_STATUS)) throw gl.getProgramInfoLog(prog2);
    const progIdI = gl.createProgram(), progIdF = gl.createProgram();
    gl.attachShader(progIdI, shd(gl.VERTEX_SHADER, VID)); gl.attachShader(progIdI, shd(gl.FRAGMENT_SHADER, FID));
    ['p', 'lf', null, 'im0', 'im1', 'im2', 'it', 'if0'].forEach((n, i) => n && gl.bindAttribLocation(progIdI, i, n)); gl.linkProgram(progIdI);
    gl.attachShader(progIdF, shd(gl.VERTEX_SHADER, VIDF)); gl.attachShader(progIdF, shd(gl.FRAGMENT_SHADER, FID));
    gl.bindAttribLocation(progIdF, 0, 'p'); gl.bindAttribLocation(progIdF, 3, 'lf'); gl.linkProgram(progIdF);
    for (const x of [progIdI, progIdF]) if (!gl.getProgramParameter(x, gl.LINK_STATUS)) throw gl.getProgramInfoLog(x);
    const UID = [progIdI, progIdF].map(x => Object.fromEntries(['mv', 'proj', ...cu].map(n => [n, gl.getUniformLocation(x, n)])));
    const U0 = Object.fromEntries(['mv', 'proj', 'wire', 'plain', 'faces', 'smooth_', 'edgeCol', 'lightDir', 'ambient', 'spec', 'shine', 'hl', 'selCol', 'selMix', 'hovMix', 'hovCol', 'hovR', 'fselOn', 'fsel', 'fileOn', 'ov', 'pass', ...cu].map(n => [n, gl.getUniformLocation(prog, n)]));
    const UI = Object.fromEntries(['mv', 'proj', 'wire', 'plain', 'faces', 'smooth_', 'edgeCol', 'lightDir', 'ambient', 'spec', 'shine', 'hl', 'selCol', 'selMix', 'hovMix', 'hovCol', 'hovR', 'fselOn', 'fsel', 'pal', 'noFace', 'fpal', 'fileOn', 'pass', ...cu].map(n => [n, gl.getUniformLocation(prog2, n)]));
    return { prog, prog2, progIdI, progIdF, UID, U0, UI };
  };
  const P0 = mkProgs(false);
  gl.vertexAttrib4f(4, 0, 0, 0, 0); // no file colour for a vertex array that has none
  gl.vertexAttribI4ui(3, 0, 0, 0, 0); // the face id of a vertex array that has none (the edge lines): their fragments ignore it
  let P1 = null;
  const progsFor = clip => (clip ? (P1 || (P1 = mkProgs(true))) : P0);
  // the section's cap and curve programs
  const mkSp = fs => { const x = gl.createProgram(); gl.attachShader(x, sh(gl.VERTEX_SHADER, SPVS)); gl.attachShader(x, sh(gl.FRAGMENT_SHADER, fs)); gl.bindAttribLocation(x, 0, 'p'); gl.linkProgram(x); if (!gl.getProgramParameter(x, gl.LINK_STATUS)) throw gl.getProgramInfoLog(x); return { x, mv: gl.getUniformLocation(x, 'mv'), proj: gl.getUniformLocation(x, 'proj'), bias: gl.getUniformLocation(x, 'bias'), col: gl.getUniformLocation(x, 'col') }; };
  let SP = null, SPI = null;
  const bg = gl.createProgram();
  gl.attachShader(bg, sh(gl.VERTEX_SHADER, BGVS)); gl.attachShader(bg, sh(gl.FRAGMENT_SHADER, BGFS)); gl.linkProgram(bg);
  const vaoBg = gl.createVertexArray();
  let mesh = null;
  // the bytes of the buffers and textures this renderer holds
  const mem = { bytes: 0 };
  const buf = (target, data, usage = gl.STATIC_DRAW) => { const x = gl.createBuffer(); gl.bindBuffer(target, x); gl.bufferData(target, data, usage); x.size = data.byteLength; mem.bytes += x.size; return x; };
  const drop = b => { if (b) { mem.bytes -= b.size || 0; gl.deleteBuffer(b); } };

  /** the file's edges as indexed lines over their own points, sharp and boundary first; the colour is the first face's */
  function loadEdges(ed, bufs) {
    const { P, E, ne } = ed, kinds = { sharp: 0, boundary: 0, smooth: 0 };
    const big = ed.np > 65535, IX = big ? Uint32Array : Uint16Array;
    const colour = new Uint8Array(ed.np * 4);
    for (let e = 0; e < ne; e++) {
      const first = E[6 * e], n = E[6 * e + 1], kind = E[6 * e + 2];
      kinds[['sharp', 'smooth', 'boundary'][kind]]++;
      const c = hue(E[6 * e + 3]);
      for (let i = 0; i < n; i++) for (let k = 0; k < 3; k++) colour[4 * (first + i) + k] = Math.round(c[k] * 255);
    }
    const vao = gl.createVertexArray(); gl.bindVertexArray(vao);
    const bp = buf(gl.ARRAY_BUFFER, P); gl.enableVertexAttribArray(0); gl.vertexAttribPointer(0, 3, gl.FLOAT, false, 0, 0);
    const bc = buf(gl.ARRAY_BUFFER, colour); gl.enableVertexAttribArray(1); gl.vertexAttribPointer(1, 3, gl.UNSIGNED_BYTE, true, 4, 0);
    const bl = gl.createBuffer();
    gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, bl);
    gl.bindVertexArray(null);
    bufs.push(bp, bc, bl);
    const out = { vao, nSharp: 0, nSmooth: 0, type: big ? gl.UNSIGNED_INT : gl.UNSIGNED_SHORT, kinds, points: ed.np };
    // the line indices of the visible edges (`visible`: a flag per edge, or null for all): sharp and boundary first, then tangent
    out.rebuild = visible => {
      const cnt = [0, 0];
      for (let e = 0; e < ne; e++) if (!visible || visible[e]) cnt[E[6 * e + 2] === 1 ? 1 : 0] += E[6 * e + 1] - 1;
      const lines = new IX((cnt[0] + cnt[1]) * 2), at = [0, 2 * cnt[0]];
      for (let e = 0; e < ne; e++) {
        if (visible && !visible[e]) continue;
        const first = E[6 * e], n = E[6 * e + 1], g = E[6 * e + 2] === 1 ? 1 : 0;
        for (let i = 0; i + 1 < n; i++) { lines[at[g]++] = first + i; lines[at[g]++] = first + i + 1; }
      }
      gl.bindVertexArray(vao); gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, bl); gl.bufferData(gl.ELEMENT_ARRAY_BUFFER, lines, gl.STATIC_DRAW); mem.bytes += lines.byteLength - (bl.size || 0); bl.size = lines.byteLength; gl.bindVertexArray(null);
      out.nSharp = 2 * cnt[0]; out.nSmooth = 2 * cnt[1];
    };
    out.rebuild(null);
    return out;
  }

  /** one triangle set as a vertex array: split by face, with colours and the file's normals */
  function buildMesh(m) {
    const { nt, P: P0, org, sc, T, F, NC, closed } = m;
    const pal = new Map(), colour = f => { let h = pal.get(f); if (!h) pal.set(f, h = hue(f).map(Math.fround)); return h; };
    // split vertices by face: key (vertex, face) -> new index; the first corner's normal stands for the vertex
    const map = new Map(), P = [], col = [], nrm = [], lf = [], fc = [], tri = new Uint32Array(nt * 3), fileCol = mesh.source.colors || null;
    for (let t = 0; t < nt; t++) for (let k = 0; k < 3; k++) {
      const v = T[3 * t + k], key = v * 4294967296 + F[t];
      let i = map.get(key);
      if (i === undefined) {
        i = P.length / 3; map.set(key, i);
        P.push((P0[3 * v] - org[0]) * sc, (P0[3 * v + 1] - org[1]) * sc, (P0[3 * v + 2] - org[2]) * sc); col.push(...colour(F[t])); lf.push(F[t]);
        if (fileCol) { const c = F[t] < fileCol.length ? fileCol[F[t]] : 0; fc.push(c & 255, (c >>> 8) & 255, (c >>> 16) & 255, c >>> 24); }
        if (NC) nrm.push(NC[9 * t + 3 * k], NC[9 * t + 3 * k + 1], NC[9 * t + 3 * k + 2], 0);
      }
      tri[3 * t + k] = i;
    }
    const n = P.length / 3, big = n > 65535, IX = big ? Uint32Array : Uint16Array;
    const bufs = [];
    const vao = gl.createVertexArray(); gl.bindVertexArray(vao);
    const bp = buf(gl.ARRAY_BUFFER, new Float32Array(P)); gl.enableVertexAttribArray(0); gl.vertexAttribPointer(0, 3, gl.FLOAT, false, 0, 0);
    const bc = buf(gl.ARRAY_BUFFER, new Uint8Array(col.map(x => Math.round(x * 255)))); gl.enableVertexAttribArray(1); gl.vertexAttribPointer(1, 3, gl.UNSIGNED_BYTE, true, 0, 0);
    bufs.push(bp, bc);
    if (NC) { bufs.push(buf(gl.ARRAY_BUFFER, new Int16Array(nrm))); gl.enableVertexAttribArray(2); gl.vertexAttribPointer(2, 3, gl.SHORT, true, 8, 0); }
    bufs.push(buf(gl.ARRAY_BUFFER, new Uint32Array(lf))); gl.enableVertexAttribArray(3); gl.vertexAttribIPointer(3, 1, gl.UNSIGNED_INT, 0, 0);
    if (fileCol) { bufs.push(buf(gl.ARRAY_BUFFER, new Uint8Array(fc))); gl.enableVertexAttribArray(4); gl.vertexAttribPointer(4, 4, gl.UNSIGNED_BYTE, true, 0, 0); }
    bufs.push(buf(gl.ELEMENT_ARRAY_BUFFER, new IX(tri)));
    gl.bindVertexArray(null);
    return { vao, nt, vertices: n, type: big ? gl.UNSIGNED_INT : gl.UNSIGNED_SHORT, closed, bufs, smooth: !!NC };
  }

  // ---- instanced scenes: one geometry per part and level (keyed by its chunk in the file), drawn once per placement ------------------
  const IS = 72; // bytes per placement: 3 columns, translation, first face id (f32 each), one pad, the override colour (r < 0: none) and opacity
  /** one part level as a vertex array: split by face as `buildMesh` does, in the part's own coordinates, with its face ids */
  function buildPartGeom(L, hasNC) {
    const P0 = L.P, T = L.T, F = L.F, NC = hasNC ? (L.NC || flatCornerNormals(L)) : null, nt = L.nt;
    const map = new Map(), P = [], lf = [], nrm = [], tri = new Uint32Array(nt * 3);
    let nf = 0;
    for (let t = 0; t < nt; t++) for (let k = 0; k < 3; k++) {
      const v = T[3 * t + k], key = v * 4294967296 + F[t];
      let i = map.get(key);
      if (i === undefined) {
        i = P.length / 3; map.set(key, i);
        P.push(P0[3 * v], P0[3 * v + 1], P0[3 * v + 2]); lf.push(F[t]);
        if (NC) nrm.push(NC[9 * t + 3 * k], NC[9 * t + 3 * k + 1], NC[9 * t + 3 * k + 2], 0);
      }
      tri[3 * t + k] = i;
      if (F[t] >= nf) nf = F[t] + 1;
    }
    const n = P.length / 3, big = n > 65535, IX = big ? Uint32Array : Uint16Array, bufs = [];
    const vao = gl.createVertexArray(); gl.bindVertexArray(vao);
    bufs.push(buf(gl.ARRAY_BUFFER, new Float32Array(P))); gl.enableVertexAttribArray(0); gl.vertexAttribPointer(0, 3, gl.FLOAT, false, 0, 0);
    bufs.push(buf(gl.ARRAY_BUFFER, new Uint32Array(lf))); gl.enableVertexAttribArray(1); gl.vertexAttribIPointer(1, 1, gl.UNSIGNED_INT, 0, 0);
    if (NC) { bufs.push(buf(gl.ARRAY_BUFFER, new Int16Array(nrm))); gl.enableVertexAttribArray(2); gl.vertexAttribPointer(2, 3, gl.SHORT, true, 8, 0); }
    for (let a = 3; a <= 8; a++) { gl.enableVertexAttribArray(a); gl.vertexAttribDivisor(a, 1); }
    bufs.push(buf(gl.ELEMENT_ARRAY_BUFFER, new IX(tri)));
    gl.bindVertexArray(null);
    // the centre of the part's box (its own coordinates): the depth of a translucent placement
    const lo = [Infinity, Infinity, Infinity], hi = [-Infinity, -Infinity, -Infinity];
    for (let i = 0; i < P.length; i += 3) for (let k = 0; k < 3; k++) { if (P[i + k] < lo[k]) lo[k] = P[i + k]; if (P[i + k] > hi[k]) hi[k] = P[i + k]; }
    return { vao, ctr: lo.map((x, k) => (x + hi[k]) / 2), rad: Math.hypot(hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]) / 2, nt, vertices: n, nf, type: big ? gl.UNSIGNED_INT : gl.UNSIGNED_SHORT, bufs, closed: closedShells(L.T, L.nv, L.nt).closed };
  }
  /** the part's edges as indexed lines in its own coordinates, sharp and boundary first, tangent after (the first face id per point) */
  function buildPartEdges(ed) {
    const { P, E, ne } = ed, big = ed.np > 65535, IX = big ? Uint32Array : Uint16Array;
    const lf = new Uint32Array(ed.np), cnt = [0, 0], kinds = { sharp: 0, boundary: 0, smooth: 0 };
    for (let e = 0; e < ne; e++) {
      const first = E[6 * e], n = E[6 * e + 1], kind = E[6 * e + 2];
      kinds[['sharp', 'smooth', 'boundary'][kind]]++; cnt[kind === 1 ? 1 : 0] += n - 1;
      for (let i = 0; i < n; i++) lf[first + i] = E[6 * e + 3];
    }
    const lines = new IX((cnt[0] + cnt[1]) * 2), at = [0, 2 * cnt[0]];
    for (let e = 0; e < ne; e++) {
      const first = E[6 * e], n = E[6 * e + 1], g = E[6 * e + 2] === 1 ? 1 : 0;
      for (let i = 0; i + 1 < n; i++) { lines[at[g]++] = first + i; lines[at[g]++] = first + i + 1; }
    }
    const bufs = [], vao = gl.createVertexArray(); gl.bindVertexArray(vao);
    bufs.push(buf(gl.ARRAY_BUFFER, P)); gl.enableVertexAttribArray(0); gl.vertexAttribPointer(0, 3, gl.FLOAT, false, 0, 0);
    bufs.push(buf(gl.ARRAY_BUFFER, lf)); gl.enableVertexAttribArray(1); gl.vertexAttribIPointer(1, 1, gl.UNSIGNED_INT, 0, 0);
    for (let a = 3; a <= 8; a++) { gl.enableVertexAttribArray(a); gl.vertexAttribDivisor(a, 1); }
    bufs.push(buf(gl.ELEMENT_ARRAY_BUFFER, lines));
    gl.bindVertexArray(null);
    return { vao, nSharp: 2 * cnt[0], nSmooth: 2 * cnt[1], type: big ? gl.UNSIGNED_INT : gl.UNSIGNED_SHORT, bufs, kinds, np: ed.np };
  }
  /** the colour of every face id (the page's hues, as the expanded mesh bakes them) as a texture, `n` ids at least */
  function ensurePalette(n) {
    if (mesh.palN >= n) return;
    const w = 4096, h = Math.max(1, Math.ceil(n / w)), px = new Uint8Array(w * h * 4), pal = new Map();
    for (let i = 0; i < n; i++) { const c = hue(i); for (let k = 0; k < 3; k++) px[4 * i + k] = Math.round(c[k] * 255); px[4 * i + 3] = 255; }
    if (mesh.palTex) { mem.bytes -= mesh.palBytes; gl.deleteTexture(mesh.palTex); }
    const t = mesh.palTex = gl.createTexture(); gl.bindTexture(gl.TEXTURE_2D, t);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, w, h, 0, gl.RGBA, gl.UNSIGNED_BYTE, px);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST); gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
    mesh.palN = n; mesh.palBytes = px.length; mem.bytes += px.length;
    const nf = hue(4294967295).map(x => Math.round(x * 255) / 255); mesh.noFace = nf;
  }
  /** the colours the file states per face (r | g << 8 | b << 16 | alpha << 24, alpha 0: none) as a texture of the same layout as the hue palette; once per scene */
  function ensureFileColors() {
    const cols = mesh.scene && mesh.scene.colors;
    if (mesh.fileTex !== undefined || !cols) { if (mesh.fileTex === undefined) mesh.fileTex = null; return; }
    let any = false, tr = false; const nfc = cols.length;
    for (let i = 0; i < nfc; i++) { const a = cols[i] >>> 24; if (a) { any = true; if (a < 255) tr = true; } }
    if (!any) { mesh.fileTex = null; return; }
    const w = 4096, h = Math.max(1, Math.ceil(nfc / w)), px = new Uint32Array(w * h); px.set(cols);
    const t = mesh.fileTex = gl.createTexture(); gl.bindTexture(gl.TEXTURE_2D, t);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, w, h, 0, gl.RGBA, gl.UNSIGNED_BYTE, new Uint8Array(px.buffer));
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST); gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
    mem.bytes += px.byteLength; mesh.fileBytes = px.byteLength; mesh.fileAlpha = tr;
    // faces with a translucent colour up to each id: a part's translucent faces are the difference over its range
    const pre = mesh.fileAlphaPre = new Uint32Array(nfc + 1);
    for (let i = 0; i < nfc; i++) { const a = cols[i] >>> 24; pre[i + 1] = pre[i] + (a && a < 255 ? 1 : 0); }
  }
  /** a detail level of an instanced scene: the geometry of each used part (shared where the file shares the chunk) */
  function buildInstLevel(k) {
    const sc = mesh.scene, used = [...new Set(sc.inst.part)];
    const hasNC = used.some(p => sc.parts[p].levels[k].NC);
    const parts = new Map(); let closed = true, faces = sc.nfaces;
    for (const p of used) {
      const L = sc.parts[p].levels[k], key = `${L.at}:${hasNC ? 1 : 0}`;
      let g = mesh.geoms.get(key);
      if (!g) { g = buildPartGeom(L, hasNC); mesh.geoms.set(key, g); }
      parts.set(p, g); closed = closed && g.closed;
    }
    for (let i = 0; i < sc.ni; i++) faces = Math.max(faces, sc.inst.face0[i] + parts.get(sc.inst.part[i]).nf);
    ensurePalette(faces); ensureFileColors();
    return { instanced: true, parts, closed, smooth: hasNC };
  }
  /** the placements per part for the hidden and selected flags: [part, first, unselected, selected] in the instance buffer */
  function layoutOf(hidden, selected, style) {
    const sc = mesh.scene, L = mesh.layout, same = (a, b) => (a === b) || (a && b && a.length === b.length && a.every((x, i) => x === b[i]));
    const sk = style ? style.key : 0;
    // style undefined (the id pass): whatever style the picture was drawn with
    if (L && (style === undefined || L.styleKey === sk) && same(L.hidden, hidden) && same(L.selected, selected)) return L;
    const own = mesh.owner, ni = sc.ni, byPart = new Map();
    for (let j = 0; j < ni; j++) {
      const o = own[j];
      if (o >= 0 && hidden && hidden[o]) continue;
      const s = o >= 0 && selected && selected[o] ? 1 : 0, p = sc.inst.part[j];
      let g = byPart.get(p); if (!g) byPart.set(p, g = [[], []]);
      g[s].push(j);
    }
    let count = 0; for (const g of byPart.values()) count += g[0].length + g[1].length;
    const data = new Float32Array(count * 18), groups = [], { M, t, face0 } = sc.inst, s = sc.s, c = sc.c, slot = new Int32Array(ni).fill(-1), jOf = new Int32Array(count), ov = style && style.ov;
    let at = 0;
    for (const p of [...byPart.keys()].sort((a, b) => a - b)) {
      const g = byPart.get(p), first = at;
      for (const j of [...g[0], ...g[1]]) {
        slot[j] = at; jOf[at] = j; const o = 18 * at++;
        for (let b = 0; b < 3; b++) for (let a = 0; a < 3; a++) data[o + 3 * b + a] = s * M[9 * j + 3 * a + b];
        for (let a = 0; a < 3; a++) data[o + 9 + a] = (t[3 * j + a] - c[a]) * s;
        data[o + 12] = face0[j];
        const w = own[j];
        if (ov && w >= 0) { data[o + 14] = ov[4 * w]; data[o + 15] = ov[4 * w + 1]; data[o + 16] = ov[4 * w + 2]; data[o + 17] = ov[4 * w + 3]; } else { data[o + 14] = -1; data[o + 17] = 1; }
      }
      groups.push({ part: p, first, nUn: g[0].length, nSel: g[1].length });
    }
    if (L) drop(L.buf);
    const nl = { styleKey: sk, slot, jOf, data, hidden: hidden && hidden.slice(), selected: selected && selected.slice(), groups, buf: buf(gl.ARRAY_BUFFER, data, gl.DYNAMIC_DRAW), count };
    return (mesh.layout = nl);
  }
  /** bind the instance attributes of the placements from `first` on, on the bound vertex array */
  function instancePointers(b, first) {
    gl.bindBuffer(gl.ARRAY_BUFFER, b); const o = first * IS;
    gl.vertexAttribPointer(3, 3, gl.FLOAT, false, IS, o); gl.vertexAttribPointer(4, 3, gl.FLOAT, false, IS, o + 12); gl.vertexAttribPointer(5, 3, gl.FLOAT, false, IS, o + 24);
    gl.vertexAttribPointer(6, 3, gl.FLOAT, false, IS, o + 36); gl.vertexAttribPointer(7, 1, gl.FLOAT, false, IS, o + 48); gl.vertexAttribPointer(8, 4, gl.FLOAT, false, IS, o + 56);
  }

  /** the mesh to draw: nothing is decoded or built until a frame draws a level */
  function load(m) {
    if (mesh) {
      for (const b of [...mesh.levels.filter(Boolean).flatMap(l => l.bufs || []), ...(mesh.edges ? mesh.edges.bufs : [])]) drop(b);
      if (mesh.geoms) for (const g of mesh.geoms.values()) g.bufs.forEach(drop);
      if (mesh.edgeGeoms) for (const g of mesh.edgeGeoms.values()) if (g) g.bufs.forEach(drop);
      if (mesh.layout) drop(mesh.layout.buf);
      if (mesh.palTex) { mem.bytes -= mesh.palBytes; gl.deleteTexture(mesh.palTex); }
      if (mesh.fileTex) { mem.bytes -= mesh.fileBytes; gl.deleteTexture(mesh.fileTex); }
    }
    mesh = { levels: [], edges: null, source: m, scene: instanced && m.scene ? m.scene : null, geoms: new Map(), edgeGeoms: null, layout: null, owner: null, palN: 0 };
    return { normals: !!m.normals };
  }

  /** the edges of the loaded mesh (decoded when read): { kinds, points } or null when the file has none */
  function loadMeshEdges() {
    if (mesh && mesh.scene) {
      // an instanced scene: each used part's edges once; the counts are over the placements
      if (!mesh.edgeGeoms) {
        const sc = mesh.scene, geoms = new Map(), kinds = { sharp: 0, boundary: 0, smooth: 0 }; let points = 0, any = false;
        for (let j = 0; j < sc.ni; j++) {
          const p = sc.inst.part[j];
          if (!geoms.has(p)) { const ed = sc.parts[p].edges; geoms.set(p, ed ? buildPartEdges(ed) : null); }
          const g = geoms.get(p); if (!g) continue;
          any = true; points += g.np; for (const k in kinds) kinds[k] += g.kinds[k];
        }
        mesh.edgeGeoms = geoms; mesh.edgeInfo = any ? { kinds, points } : null;
        if (any) ensurePalette(Math.max(mesh.palN, sc.nfaces));
      }
      return mesh.edgeInfo;
    }
    if (!mesh || mesh.edges || !mesh.source.edges) return mesh && mesh.edges ? { kinds: mesh.edges.kinds, points: mesh.edges.points } : null;
    const bufs = [], edges = loadEdges(mesh.source.edges, bufs);
    edges.bufs = bufs; mesh.edges = edges; mesh.edgeKey = '';
    return { kinds: edges.kinds, points: edges.points };
  }

  /** the detail levels (m.levels): a coarser level is decoded and built the first time a frame draws it */
  const levelCount = () => (mesh ? mesh.source.levels.length : 0);
  const levelOf = k => {
    k = Math.min(k, levelCount() - 1);
    return mesh.levels[k] || (mesh.levels[k] = mesh.scene ? buildInstLevel(k) : buildMesh(mesh.source.levels[k]));
  };

  /**
   * The instances of the loaded mesh: `inst[i]` = { tri: [first, count], edge: [first, count] } ranges of the triangle
   * list and of the edge list. Hiding and highlighting work on them; they need the full mesh (level 0).
   */
  function setScene(inst) {
    if (!mesh) return;
    mesh.inst = inst; mesh.hidden = null; mesh.edgeKey = '';
    if (mesh.scene) {
      // the tree instance that owns each placement: the placements' triangles follow each other in the placed mesh
      const sc = mesh.scene, own = new Int32Array(sc.ni).fill(-1);
      let tri = 0, i = 0;
      for (let j = 0; j < sc.ni; j++) {
        while (i < inst.length && inst[i].tri[0] + inst[i].tri[1] <= tri) i++;
        if (i < inst.length && inst[i].tri[0] <= tri) own[j] = i;
        tri += sc.parts[sc.inst.part[j]].levels[0].nt;
      }
      mesh.owner = own; mesh.layout = null;
    }
  }
  /** hide the instances flagged in `hidden` (a Uint8Array per instance, or null): the triangles and edges are skipped */
  function setHidden(hidden) {
    if (mesh && mesh.scene) return; // the placements are filtered per frame
    if (!mesh || !mesh.edges) return;
    const key = hidden ? hidden.join('') : '';
    if (key === mesh.edgeKey) return;
    mesh.edgeKey = key;
    if (!hidden || !mesh.inst) { mesh.edges.rebuild(null); return; }
    const vis = new Uint8Array(mesh.source.edges.ne).fill(1);
    mesh.inst.forEach((x, i) => { if (hidden[i]) vis.fill(0, x.edge[0], x.edge[0] + x.edge[1]); });
    mesh.edges.rebuild(vis);
  }

  /**
   * One frame. `view`: { r: the 9 rows of the world -> camera rotation, t: camera-space position of the model's
   * centre (the origin) } and the model fits in a sphere of radius 1 about the origin.
   * opts: `fill` draw the triangles (false: only their depth, so edges are hidden-line); `edges` the B-rep edges;
   * `smooth` tangent edges, one of SMOOTH_EDGES' keys; `faces` per-face colours; `level` the detail level.
   */
  /** the model-view and projection matrices of `view` for a w x h target (`tile` { W, H, x, y, w, h }: the part (x, y from the bottom left) of a W x H picture) and the background's range */
  function viewMatrices(view, w, h, tile) {
    const r = view.r, t = view.t, tanHalf = view.tanHalf || Math.tan(0.4);
    const mv = new Float32Array([r[0], r[3], r[6], 0, r[1], r[4], r[7], 0, r[2], r[5], r[8], 0, t[0], t[1], t[2], 1]);
    const d0 = -t[2], f = 1 / tanHalf, a = tile ? tile.W / tile.H : w / h, fr = d0 + 1.1, nr = Math.max(d0 - 1.1, fr * 1e-4);
    const proj = new Float32Array([f / a, 0, 0, 0, 0, f, 0, 0, 0, 0, (fr + nr) / (nr - fr), -1, 0, 0, 2 * fr * nr / (nr - fr), 0]);
    let ty = [0, 1];
    if (tile) {
      // the clip window of the tile: x' = (x - cx w) W / tw, the same for y
      const cx = -1 + (2 * tile.x + tile.w) / tile.W, cy = -1 + (2 * tile.y + tile.h) / tile.H, sx = tile.W / tile.w, sy = tile.H / tile.h;
      for (const c of [0, 4, 8, 12]) { proj[c] = (proj[c] - cx * proj[c + 3]) * sx; proj[c + 1] = (proj[c + 1] - cy * proj[c + 3]) * sy; }
      ty = [tile.y / tile.H, (tile.y + tile.h) / tile.H];
    }
    return { mv, proj, ty };
  }
  function drawView(view, { edges = true, smooth = 'half', faces = false, fill = true, level = 0, hidden = null, selected = null, tile = null, hover = true, style = null, fileColors = true, section = null } = {}) {
    if (!mesh) return;
    const sec = section && section.on ? section : null, Pr = progsFor(!!sec), me = levelOf(level), U = me.instanced ? Pr.UI : Pr.U0;
    // the instances' own colour and opacity (`style`: { key, ov: r, g, b (r < 0: none), opacity per tree instance, active, alphaAny }) and the file's face colours
    const st = style && style.active ? style : null, fileCols = flatFileColors();
    const fileOn = fileColors && (me.instanced ? !!mesh.fileTex : fileCols.any), fileTr = fileOn && (me.instanced ? mesh.fileAlpha : fileCols.tr);
    const anyTrans = fileTr || !!(st && st.alphaAny);
    const w = tile ? tile.w : cv.width, h = tile ? tile.h : cv.height;
    const { mv, proj, ty } = viewMatrices(view, w, h, tile);
    gl.viewport(0, 0, w, h);
    gl.clear(gl.DEPTH_BUFFER_BIT);
    gl.disable(gl.DEPTH_TEST); gl.disable(gl.CULL_FACE); gl.useProgram(bg);
    gl.uniform2fv(gl.getUniformLocation(bg, 'ty'), ty); gl.uniform3fv(gl.getUniformLocation(bg, 'top'), rgb(LOOK.bgTop)); gl.uniform3fv(gl.getUniformLocation(bg, 'bottom'), rgb(LOOK.bgBottom));
    gl.bindVertexArray(vaoBg); gl.drawArrays(gl.TRIANGLES, 0, 3);
    gl.enable(gl.DEPTH_TEST);
    gl.useProgram(me.instanced ? Pr.prog2 : Pr.prog);
    gl.uniformMatrix4fv(U.mv, false, mv); gl.uniformMatrix4fv(U.proj, false, proj);
    if (sec) gl.uniform4fv(U.clipP, clipCam(sec, view));
    gl.uniform3fv(U.plain, rgb(LOOK.part)); gl.uniform3fv(U.selCol, rgb(LOOK.select)); gl.uniform1f(U.hl, 0); gl.uniform3fv(U.edgeCol, rgb(LOOK.edge)); gl.uniform3fv(U.lightDir, LOOK.light);
    gl.uniform1f(U.ambient, LOOK.ambient); gl.uniform1f(U.spec, LOOK.specular); gl.uniform1f(U.shine, LOOK.shininess); gl.uniform1i(U.faces, faces ? 1 : 0); gl.uniform1i(U.smooth_, me.smooth ? 1 : 0);
    // faces highlighted by id: the hovered range and the selected faces
    const hv = hover && hl.hov;
    gl.uniform1f(U.selMix, LOOK.selectMix); gl.uniform1f(U.hovMix, LOOK.hoverMix); gl.uniform3fv(U.hovCol, rgb(LOOK.hover));
    gl.uniform2ui(U.hovR, hv ? hv[0] : 0, hv ? hv[1] : 0); gl.uniform1ui(U.fselOn, hl.on ? 1 : 0);
    gl.activeTexture(gl.TEXTURE1); gl.bindTexture(gl.TEXTURE_2D, hl.tex); gl.uniform1i(U.fsel, 1); gl.activeTexture(gl.TEXTURE0);
    if (me.closed) gl.enable(gl.CULL_FACE); else gl.disable(gl.CULL_FACE);
    gl.enable(gl.POLYGON_OFFSET_FILL); gl.polygonOffset(1, 1);
    gl.uniform1f(U.wire, 0);
    gl.uniform1f(U.pass, anyTrans ? 0 : -1); gl.uniform1f(U.fileOn, fileOn ? 1 : 0);
    if (!me.instanced) gl.uniform4f(U.ov, -1, 0, 0, 1);
    if (!fill) gl.colorMask(false, false, false, false);
    if (me.instanced) {
      gl.activeTexture(gl.TEXTURE2); gl.bindTexture(gl.TEXTURE_2D, mesh.fileTex || dummyTex()); gl.uniform1i(U.fpal, 2); gl.activeTexture(gl.TEXTURE0);
      gl.activeTexture(gl.TEXTURE0); gl.bindTexture(gl.TEXTURE_2D, mesh.palTex); gl.uniform1i(U.pal, 0); gl.uniform3fv(U.noFace, mesh.noFace);
      const lay = layoutOf(hidden, selected, st);
      for (const pass of [0, 1]) {
        gl.uniform1f(U.hl, pass * LOOK.selectMix);
        for (const g of lay.groups) {
          const n = pass ? g.nSel : g.nUn; if (!n) continue;
          const pg = me.parts.get(g.part);
          gl.bindVertexArray(pg.vao); instancePointers(lay.buf, g.first + (pass ? g.nUn : 0));
          gl.drawElementsInstanced(gl.TRIANGLES, pg.nt * 3, pg.type, 0, n);
        }
      }
      gl.uniform1f(U.hl, 0);
      if (!fill) gl.colorMask(true, true, true, true);
      if (edges && mesh.edgeGeoms) {
        const half = SMOOTH_EDGES[smooth];
        for (const [on, wire, smoothPass] of [[true, 1, false], [half > 0, half, true]]) {
          if (!on) continue;
          gl.uniform1f(U.wire, wire);
          for (const g of lay.groups) {
            const eg = mesh.edgeGeoms.get(g.part), n = g.nUn + g.nSel;
            if (!eg || !n || (smoothPass ? !eg.nSmooth : !eg.nSharp)) continue;
            gl.bindVertexArray(eg.vao); instancePointers(lay.buf, g.first);
            if (smoothPass) gl.drawElementsInstanced(gl.LINES, eg.nSmooth, eg.type, eg.nSharp * (eg.type === gl.UNSIGNED_INT ? 4 : 2), n);
            else gl.drawElementsInstanced(gl.LINES, eg.nSharp, eg.type, 0, n);
          }
        }
      }
      if (sec) drawSection(sec, me, lay, level, hidden, st, mv, proj, view, { fill, faces, fileOn, useMain: () => { gl.useProgram(Pr.prog2); }, forId: false, U });
      if (anyTrans && fill) drawTranslucentPlacements(me, lay, mv, st, fileTr, selected, U);
      gl.bindVertexArray(null);
      return;
    }
    gl.bindVertexArray(me.vao);
    const ranges = mesh.inst && level === 0 && (hidden || selected || st);
    if (!ranges) gl.drawElements(gl.TRIANGLES, me.nt * 3, me.type, 0);
    else {
      // the visible instances' triangle ranges (adjacent ones merged), the selected ones highlighted
      const ib = me.type === gl.UNSIGNED_INT ? 4 : 2;
      for (const pass of [0, 1]) {
        gl.uniform1f(U.hl, pass * LOOK.selectMix);
        let from = -1, to = -1;
        const flush = () => { if (from >= 0) gl.drawElements(gl.TRIANGLES, (to - from) * 3, me.type, from * 3 * ib); from = -1; };
        mesh.inst.forEach((x, i) => {
          const on = !(hidden && hidden[i]) && (selected && selected[i] ? 1 : 0) === pass;
          if (!on) return;
          if (st && (st.ov[4 * i] >= 0 || st.ov[4 * i + 3] < 1)) {
            // an instance with its own colour or opacity: drawn alone with its values (a translucent one waits for the second pass)
            flush();
            if (st.ov[4 * i + 3] >= 1) { gl.uniform4f(U.ov, st.ov[4 * i], st.ov[4 * i + 1], st.ov[4 * i + 2], 1); gl.drawElements(gl.TRIANGLES, x.tri[1] * 3, me.type, x.tri[0] * 3 * ib); gl.uniform4f(U.ov, -1, 0, 0, 1); }
            return;
          }
          if (from >= 0 && to === x.tri[0]) to += x.tri[1]; else { flush(); from = x.tri[0]; to = from + x.tri[1]; }
        });
        flush();
      }
      gl.uniform1f(U.hl, 0);
    }
    if (!fill) gl.colorMask(true, true, true, true);
    const ed = mesh.edges;
    if (edges && ed) {
      gl.bindVertexArray(ed.vao);
      const ib = ed.type === gl.UNSIGNED_INT ? 4 : 2, half = SMOOTH_EDGES[smooth];
      gl.uniform1f(U.wire, 1); gl.drawElements(gl.LINES, ed.nSharp, ed.type, 0);
      if (half > 0 && ed.nSmooth) { gl.uniform1f(U.wire, half); gl.drawElements(gl.LINES, ed.nSmooth, ed.type, ed.nSharp * ib); }
    }
    if (sec) drawSection(sec, me, null, level, hidden, st, mv, proj, view, { fill, faces, fileOn, useMain: () => { gl.useProgram(Pr.prog); }, forId: false, U });
    if (anyTrans && fill) drawTranslucentRanges(me, level, mv, st, fileTr, hidden, selected, U);
    gl.bindVertexArray(null);
  }

  // ---- translucent instances: after everything opaque (edges included), back to front, depth tested but not written; a closed shell's back faces first ----
  let dummy = null;
  const dummyTex = () => dummy || (dummy = (() => { const t = gl.createTexture(); gl.bindTexture(gl.TEXTURE_2D, t); gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, 1, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE, new Uint8Array(4)); gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST); gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST); return t; })());
  /** the file's face colours of a flat (one part) mesh: whether any face has one and whether any is translucent */
  function flatFileColors() {
    if (!mesh || mesh.scene) return { any: false, tr: false };
    if (!mesh.flatCols) {
      let any = false, tr = false; const c = mesh.source.colors;
      if (c) for (let i = 0; i < c.length; i++) { const a = c[i] >>> 24; if (a) { any = true; if (a < 255) tr = true; } }
      mesh.flatCols = { any, tr };
    }
    return mesh.flatCols;
  }
  const blendOn = () => { gl.enable(gl.BLEND); gl.blendFuncSeparate(gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA, gl.ZERO, gl.ONE); gl.depthMask(false); };
  const blendOff = () => { gl.depthMask(true); gl.disable(gl.BLEND); gl.cullFace(gl.BACK); };
  /** draw with the closed shell's back faces first, then its front faces (or both sides at once when the shell is open) */
  function twoSided(closed, draw) {
    if (closed) { gl.enable(gl.CULL_FACE); gl.cullFace(gl.FRONT); draw(); gl.cullFace(gl.BACK); draw(); } else { gl.disable(gl.CULL_FACE); draw(); }
  }
  function drawTranslucentPlacements(me, lay, mv, st, fileTr, selected, U) {
    const sc = mesh.scene, own = mesh.owner, f0 = sc.inst.face0, pre = mesh.fileAlphaPre, list = [];
    for (const g of lay.groups) {
      const pg = me.parts.get(g.part), n = g.nUn + g.nSel;
      for (let k = 0; k < n; k++) {
        const slot = g.first + k, j = lay.jOf[slot], w = own[j];
        let tr = !!(st && w >= 0 && st.ov[4 * w + 3] < 1);
        if (!tr && fileTr) { const a = Math.min(f0[j], pre.length - 1), b = Math.min(f0[j] + pg.nf, pre.length - 1); tr = pre[b] > pre[a]; }
        if (!tr) continue;
        const o = 18 * slot, d = lay.data, [cx, cy, cz] = pg.ctr;
        const x = d[o] * cx + d[o + 3] * cy + d[o + 6] * cz + d[o + 9], y = d[o + 1] * cx + d[o + 4] * cy + d[o + 7] * cz + d[o + 10], z = d[o + 2] * cx + d[o + 5] * cy + d[o + 8] * cz + d[o + 11];
        list.push({ pg, slot, sel: selected && w >= 0 && selected[w] ? 1 : 0, z: mv[2] * x + mv[6] * y + mv[10] * z + mv[14] });
      }
    }
    list.sort((a, b) => a.z - b.z);   // the farthest (most negative view z) first
    gl.uniform1f(U.wire, 0); gl.uniform1f(U.pass, 1); blendOn();
    for (const it of list) {
      gl.uniform1f(U.hl, it.sel * LOOK.selectMix);
      gl.bindVertexArray(it.pg.vao); instancePointers(lay.buf, it.slot);
      twoSided(it.pg.closed, () => gl.drawElementsInstanced(gl.TRIANGLES, it.pg.nt * 3, it.pg.type, 0, 1));
    }
    blendOff(); gl.uniform1f(U.hl, 0); gl.uniform1f(U.pass, 0);
  }
  /** the instance's centre in the drawing's coordinates (its triangles' box), once */
  function flatCentre(i) {
    const c = mesh.flatCtr || (mesh.flatCtr = new Map());
    if (c.has(i)) return c.get(i);
    const L = mesh.source.levels[0], x = mesh.inst[i], T = L.T, P = L.P, lo = [Infinity, Infinity, Infinity], hi = [-Infinity, -Infinity, -Infinity];
    for (let t = x.tri[0]; t < x.tri[0] + x.tri[1]; t++) for (let k = 0; k < 3; k++) { const v = T[3 * t + k]; for (let a = 0; a < 3; a++) { const q = (P[3 * v + a] - L.org[a]) * L.sc; if (q < lo[a]) lo[a] = q; if (q > hi[a]) hi[a] = q; } }
    const r = lo.map((q, a) => (q + hi[a]) / 2); r.push(Math.hypot(hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]) / 2); c.set(i, r); return r;
  }
  function drawTranslucentRanges(me, level, mv, st, fileTr, hidden, selected, U) {
    const list = [], ib = me.type === gl.UNSIGNED_INT ? 4 : 2;
    if (mesh.inst && level === 0) {
      mesh.inst.forEach((x, i) => {
        if (hidden && hidden[i]) return;
        if (!(fileTr || (st && st.ov[4 * i + 3] < 1))) return;
        const c = flatCentre(i);
        list.push({ from: x.tri[0], n: x.tri[1], ov: st ? [st.ov[4 * i], st.ov[4 * i + 1], st.ov[4 * i + 2], st.ov[4 * i + 3]] : [-1, 0, 0, 1], sel: selected && selected[i] ? 1 : 0, z: mv[2] * c[0] + mv[6] * c[1] + mv[10] * c[2] + mv[14] });
      });
    } else if (fileTr) list.push({ from: 0, n: me.nt, ov: [-1, 0, 0, 1], sel: 0, z: 0 });
    list.sort((a, b) => a.z - b.z);
    gl.bindVertexArray(me.vao);   // the edges' array was bound last
    gl.uniform1f(U.wire, 0); gl.uniform1f(U.pass, 1); blendOn();
    for (const it of list) {
      gl.uniform1f(U.hl, it.sel * LOOK.selectMix); gl.uniform4f(U.ov, ...it.ov);
      twoSided(me.closed, () => gl.drawElements(gl.TRIANGLES, it.n * 3, me.type, it.from * 3 * ib));
    }
    blendOff(); gl.uniform1f(U.hl, 0); gl.uniform4f(U.ov, -1, 0, 0, 1); gl.uniform1f(U.pass, 0);
  }


  // ---- sections: a clipping plane, capped (stencil) and with its curves -----------------------------------------------------------
  // `sec`: { on, n: unit normal, d: offset (n . x <= d is kept, in the page's unit sphere), caps, curves, key }. The programs of a picture with a
  // section have the plane in them (the CLIP variants): a fragment beyond it is discarded, edges included; the id pass cuts the same way,
  // so the pointer sees only what is drawn. A cap is the plane's cut through a closed part: the part's clipped triangles are counted into
  // the stencil (back faces up, front faces down, depth test off), so it is nonzero exactly where the plane lies inside the solid; a quad
  // on the plane is drawn there (depth tested against the picture, so a part in front of it hides it). One pass per placement gives each
  // its own colour; more than CAP_SINGLE placements near the plane share one pass (one colour).
  const CAP_SINGLE = 1500, CURVE_BUDGET = 6e6;
  const secInfo = { segments: 0, incomplete: false, caps: 0, targets: 0 };
  let quadVao = null, quadBuf = null, curveVao = null, curveBuf = null, curveN = 0, layN = 0;
  /** the plane in camera space (keep dot(q, xyz) <= w) for the clip uniform */
  function clipCam(sec, view) {
    const r = view.r, t = view.t, n = sec.n;
    const c = [r[0] * n[0] + r[1] * n[1] + r[2] * n[2], r[3] * n[0] + r[4] * n[1] + r[5] * n[2], r[6] * n[0] + r[7] * n[1] + r[8] * n[2]];
    return [c[0], c[1], c[2], sec.d + c[0] * t[0] + c[1] * t[1] + c[2] * t[2]];
  }
  /** the placements (or instance ranges) the plane meets: { pg, slot, part, j } for an instanced scene, { i, from, n } for a flat mesh; `cap`: a closed, opaque one */
  function sectionTargets(me, lay, level, hidden, st, sec) {
    const n = sec.n, d = sec.d, out = [], ov = st && st.ov;
    if (me.instanced) {
      const dd = lay.data, own = mesh.owner;
      for (const g of lay.groups) {
        const pg = me.parts.get(g.part), cnt = g.nUn + g.nSel, [cx, cy, cz] = pg.ctr;
        for (let k = 0; k < cnt; k++) {
          const slot = g.first + k, o = 18 * slot, j = lay.jOf[slot];
          const x = dd[o] * cx + dd[o + 3] * cy + dd[o + 6] * cz + dd[o + 9], y = dd[o + 1] * cx + dd[o + 4] * cy + dd[o + 7] * cz + dd[o + 10], z = dd[o + 2] * cx + dd[o + 5] * cy + dd[o + 8] * cz + dd[o + 11];
          if (Math.abs(n[0] * x + n[1] * y + n[2] * z - d) > pg.rad * Math.hypot(dd[o], dd[o + 1], dd[o + 2]) * 1.001 + 1e-6) continue;
          const w = own[j];
          out.push({ pg, slot, part: g.part, j, w, cap: pg.closed && !(ov && w >= 0 && ov[4 * w + 3] < 1) });
        }
      }
    } else if (mesh.inst && level === 0) {
      mesh.inst.forEach((x, i) => {
        if (hidden && hidden[i]) return;
        const c = flatCentre(i);
        if (Math.abs(n[0] * c[0] + n[1] * c[1] + n[2] * c[2] - d) > c[3] * 1.001 + 1e-6) return;
        out.push({ i, w: i, from: x.tri[0], n: x.tri[1], cap: me.closed && !(ov && ov[4 * i + 3] < 1) });
      });
    } else out.push({ i: -1, w: -1, from: 0, n: me.nt, cap: me.closed });
    return out;
  }
  /** the cap colour of a target: its own colour, the file's colour of its first face, the face hue or the part colour, lit by the plane's normal */
  function capColour(t, me, st, o, nc) {
    const ov = st && st.ov; let c = null;
    if (ov && t.w >= 0 && ov[4 * t.w] >= 0) c = [ov[4 * t.w], ov[4 * t.w + 1], ov[4 * t.w + 2]];
    else if (me.instanced) {
      const f0 = mesh.scene.inst.face0[t.j], cols = mesh.scene.colors, v = cols && o.fileOn ? cols[f0] : 0;
      if (v >>> 24) c = [(v & 255) / 255, ((v >>> 8) & 255) / 255, ((v >>> 16) & 255) / 255]; else if (o.faces) c = hue(f0);
    }
    if (!c) c = rgb(LOOK.part);
    const l = LOOK.light, ll = Math.hypot(l[0], l[1], l[2]), nl = Math.abs(nc[0] * l[0] + nc[1] * l[1] + nc[2] * l[2]) / ll;
    const k = LOOK.ambient + (1 - LOOK.ambient) * nl;
    return c.map(x => Math.min(1, x * k));
  }
  function planeQuad(sec) {
    const n = sec.n, a = Math.abs(n[0]) < 0.7 ? [1, 0, 0] : [0, 1, 0];
    let u = [n[1] * a[2] - n[2] * a[1], n[2] * a[0] - n[0] * a[2], n[0] * a[1] - n[1] * a[0]]; const ul = Math.hypot(...u); u = u.map(x => x / ul);
    const v = [n[1] * u[2] - n[2] * u[1], n[2] * u[0] - n[0] * u[2], n[0] * u[1] - n[1] * u[0]], H = 2;
    const c = n.map(x => x * sec.d), q = [];
    for (const [a1, b1] of [[-1, -1], [1, -1], [-1, 1], [1, 1]]) for (let k = 0; k < 3; k++) q.push(c[k] + H * (a1 * u[k] + b1 * v[k]));
    if (!quadVao) { quadVao = gl.createVertexArray(); quadBuf = gl.createBuffer(); gl.bindVertexArray(quadVao); gl.bindBuffer(gl.ARRAY_BUFFER, quadBuf); gl.enableVertexAttribArray(0); gl.vertexAttribPointer(0, 3, gl.FLOAT, false, 0, 0); }
    gl.bindVertexArray(quadVao); gl.bindBuffer(gl.ARRAY_BUFFER, quadBuf); gl.bufferData(gl.ARRAY_BUFFER, new Float32Array(q), gl.DYNAMIC_DRAW);
  }
  /**
   * The caps of `caps` (targets): per target (or all at once when there are many) the stencil count with the program `useMain` selects, then
   * the quad of the plane where the count is nonzero, with `sp` (colour `colour(group)`).
   */
  function capPass(caps, drawT, useMain, sp, mv, proj, colour) {
    const cull = gl.isEnabled(gl.CULL_FACE);
    gl.enable(gl.STENCIL_TEST); gl.stencilMask(0xff); gl.disable(gl.CULL_FACE);
    const groups = caps.length > CAP_SINGLE ? [caps] : caps.map(x => [x]);
    for (const grp of groups) {
      gl.clear(gl.STENCIL_BUFFER_BIT);
      useMain(); gl.colorMask(false, false, false, false); gl.disable(gl.DEPTH_TEST);
      gl.stencilFunc(gl.ALWAYS, 0, 0xff); gl.stencilOpSeparate(gl.FRONT, gl.KEEP, gl.KEEP, gl.DECR_WRAP); gl.stencilOpSeparate(gl.BACK, gl.KEEP, gl.KEEP, gl.INCR_WRAP);
      for (const t of grp) drawT(t);
      gl.colorMask(true, true, true, true); gl.enable(gl.DEPTH_TEST);
      gl.stencilFunc(gl.NOTEQUAL, 0, 0xff); gl.stencilOp(gl.KEEP, gl.KEEP, gl.KEEP);
      gl.useProgram(sp.x); gl.uniformMatrix4fv(sp.mv, false, mv); gl.uniformMatrix4fv(sp.proj, false, proj); gl.uniform1f(sp.bias, 0);
      if (sp.col) gl.uniform3fv(sp.col, colour(grp.length === 1 ? grp[0] : null));
      gl.bindVertexArray(quadVao); gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
    }
    gl.disable(gl.STENCIL_TEST); useMain();
    if (cull) gl.enable(gl.CULL_FACE);
    return groups.length;
  }
  /** the segments where the plane cuts the triangles t0..t1 of (P, T), points through m (3 columns) and it; appended to `out` (6 numbers a segment) */
  function sliceTris(P, T, t0, t1, m, it, n, d, out) {
    const nx = n[0] * m[0] + n[1] * m[1] + n[2] * m[2], ny = n[0] * m[3] + n[1] * m[4] + n[2] * m[5], nz = n[0] * m[6] + n[1] * m[7] + n[2] * m[8], dp = d - (n[0] * it[0] + n[1] * it[1] + n[2] * it[2]);
    const f = [0, 0, 0], v = [0, 0, 0];
    const pt = (a, b) => {   // the point on the edge a-b (indices into v / f), mapped to the unit sphere
      const q = f[a] / (f[a] - f[b]), A = 3 * v[a], B = 3 * v[b];
      const x = P[A] + q * (P[B] - P[A]), y = P[A + 1] + q * (P[B + 1] - P[A + 1]), z = P[A + 2] + q * (P[B + 2] - P[A + 2]);
      out.push(m[0] * x + m[3] * y + m[6] * z + it[0], m[1] * x + m[4] * y + m[7] * z + it[1], m[2] * x + m[5] * y + m[8] * z + it[2]);
    };
    for (let t = t0; t < t1; t++) {
      for (let k = 0; k < 3; k++) { const i = T[3 * t + k]; v[k] = i; f[k] = nx * P[3 * i] + ny * P[3 * i + 1] + nz * P[3 * i + 2] - dp; }
      const s0 = f[0] > 0, s1 = f[1] > 0, s2 = f[2] > 0;
      if (s0 === s1 && s1 === s2) continue;
      const o = s1 === s2 ? 0 : s0 === s2 ? 1 : 2, a = (o + 1) % 3, b = (o + 2) % 3;
      pt(o, a); pt(o, b);
    }
  }
  /** the section curves of `targets` (all that meet the plane, closed or not) as segment points in the unit sphere; cached per plane, level and layout */
  function sectionCurves(targets, me, lay, level, hidden, sec) {
    const key = `${sec.key}|${sec.n}|${sec.d}|${level}|${me.instanced ? lay.id : (hidden ? hidden.join('') : '')}|${mesh.layout ? 1 : 0}`;
    if (mesh.secKey === key) return;
    mesh.secKey = key;
    const out = [], n = sec.n, d = sec.d; let budget = CURVE_BUDGET, incomplete = false;
    const kk = Math.min(level, levelCount() - 1);
    for (const t of targets) {
      if (me.instanced) {
        const L = mesh.scene.parts[t.part].levels[kk], o = 18 * t.slot, dd = lay.data;
        if (budget < L.nt) { incomplete = true; continue; }
        budget -= L.nt;
        sliceTris(L.P, L.T, 0, L.nt, dd.subarray(o, o + 9), dd.subarray(o + 9, o + 12), n, d, out);
      } else {
        const L = mesh.source.levels[kk], c = L.sc;
        if (budget < t.n) { incomplete = true; continue; }
        budget -= t.n;
        sliceTris(L.P, L.T, t.from, t.from + t.n, [c, 0, 0, 0, c, 0, 0, 0, c], [-L.org[0] * c, -L.org[1] * c, -L.org[2] * c], n, d, out);
      }
    }
    if (!curveVao) { curveVao = gl.createVertexArray(); curveBuf = gl.createBuffer(); gl.bindVertexArray(curveVao); gl.bindBuffer(gl.ARRAY_BUFFER, curveBuf); gl.enableVertexAttribArray(0); gl.vertexAttribPointer(0, 3, gl.FLOAT, false, 0, 0); }
    gl.bindVertexArray(curveVao); gl.bindBuffer(gl.ARRAY_BUFFER, curveBuf); gl.bufferData(gl.ARRAY_BUFFER, new Float32Array(out), gl.DYNAMIC_DRAW);
    curveN = out.length / 3; secInfo.segments = curveN / 2; secInfo.incomplete = incomplete;
  }
  function drawSection(sec, me, lay, level, hidden, st, mv, proj, view, o) {
    if (me.instanced && lay && !lay.id) lay.id = ++layN;
    const targets = sectionTargets(me, lay, level, hidden, st, sec), nc = clipCam(sec, view);
    secInfo.targets = targets.length; secInfo.caps = 0;
    if (!SP) SP = mkSp(SPFS);
    planeQuad(sec);
    const ib = me.type === gl.UNSIGNED_INT ? 4 : 2;
    const drawT = t => {
      if (t.pg) { gl.bindVertexArray(t.pg.vao); instancePointers(lay.buf, t.slot); gl.drawElementsInstanced(gl.TRIANGLES, t.pg.nt * 3, t.pg.type, 0, 1); }
      else { gl.bindVertexArray(me.vao); gl.drawElements(gl.TRIANGLES, t.n * 3, me.type, t.from * 3 * ib); }
    };
    if (sec.caps && o.fill) {
      const caps = targets.filter(t => t.cap);
      if (caps.length) { secInfo.caps = caps.length; capPass(caps, drawT, o.useMain, SP, mv, proj, t => (t ? capColour(t, me, st, o, nc) : rgb(LOOK.part).map(x => x * (LOOK.ambient + (1 - LOOK.ambient) * 0.8)))); }
    }
    if (sec.curves) {
      sectionCurves(targets, me, lay, level, hidden, sec);
      if (curveN) {
        gl.useProgram(SP.x); gl.uniformMatrix4fv(SP.mv, false, mv); gl.uniformMatrix4fv(SP.proj, false, proj); gl.uniform1f(SP.bias, 1e-4); gl.uniform3fv(SP.col, rgb(LOOK.section));
        gl.bindVertexArray(curveVao); gl.drawArrays(gl.LINES, 0, curveN); o.useMain();
      }
    }
  }
  const sectionInfo = () => ({ ...secInfo });

  // ---- highlight by face id and the id pass (selection) --------------------------------------------------------------------
  const hl = { hov: null, on: false, tex: gl.createTexture(), sized: false };
  gl.bindTexture(gl.TEXTURE_2D, hl.tex);
  gl.texImage2D(gl.TEXTURE_2D, 0, gl.R8UI, 1, 1, 0, gl.RED_INTEGER, gl.UNSIGNED_BYTE, new Uint8Array(1));
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST); gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
  /** the hovered faces' global ids [lo, hi) (or null); the caller redraws */
  function setHover(range) { hl.hov = range; }
  /** the selected faces: a set of global face ids (or null); drawn mixed with the selection colour. The picture is the same when both are empty */
  function setFaces(faces) {
    hl.on = !!(faces && faces.size);
    gl.bindTexture(gl.TEXTURE_2D, hl.tex);
    if (hl.on) {
      let top = 0; for (const f of faces) if (f > top) top = f;
      const tw = 4096, th = Math.ceil((top + 1) / tw), px = new Uint8Array(tw * th);
      for (const f of faces) px[f] = 1;
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.R8UI, tw, th, 0, gl.RED_INTEGER, gl.UNSIGNED_BYTE, px); hl.sized = true;
    } else if (hl.sized) { gl.texImage2D(gl.TEXTURE_2D, 0, gl.R8UI, 1, 1, 0, gl.RED_INTEGER, gl.UNSIGNED_BYTE, new Uint8Array(1)); hl.sized = false; }
  }
  // the id target: R32UI colour (face id + 1, 0 = background) and a depth renderbuffer, the size of the canvas, made on the first id pass
  const idt = { fb: null, tex: null, depth: null, w: 0, h: 0, bytes: 0 };
  function idTarget(w, h) {
    if (idt.fb && idt.w === w && idt.h === h) return true;
    if (idt.fb) { gl.deleteFramebuffer(idt.fb); gl.deleteTexture(idt.tex); gl.deleteRenderbuffer(idt.depth); mem.bytes -= idt.bytes; idt.fb = null; }
    const fb = gl.createFramebuffer(), tex = gl.createTexture(), depth = gl.createRenderbuffer();
    gl.bindTexture(gl.TEXTURE_2D, tex); gl.texStorage2D(gl.TEXTURE_2D, 1, gl.R32UI, w, h);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST); gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
    gl.bindRenderbuffer(gl.RENDERBUFFER, depth); gl.renderbufferStorage(gl.RENDERBUFFER, gl.DEPTH24_STENCIL8, w, h);
    gl.bindFramebuffer(gl.FRAMEBUFFER, fb);
    gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, tex, 0);
    gl.framebufferRenderbuffer(gl.FRAMEBUFFER, gl.DEPTH_STENCIL_ATTACHMENT, gl.RENDERBUFFER, depth);
    const ok = gl.checkFramebufferStatus(gl.FRAMEBUFFER) === gl.FRAMEBUFFER_COMPLETE;
    gl.bindFramebuffer(gl.FRAMEBUFFER, null);
    Object.assign(idt, { fb, tex, depth, w, h, bytes: 8 * w * h }); mem.bytes += idt.bytes;
    if (!ok) { idt.fb = null; return false; }
    return true;
  }
  /**
   * The id pass: the full mesh (level 0) drawn with the picture's camera and size into the id target: every pixel holds the global id
   * of the face it shows + 1. `hidden` and `selected` as for `drawView` (hidden instances are not drawn). False when the GPU cannot.
   */
  function drawIds(view, { hidden = null, selected = null, section = null } = {}) {
    if (!mesh) return false;
    const sec = section && section.on ? section : null, Pr = progsFor(!!sec);
    const w = cv.width, h = cv.height, me = levelOf(0);
    if (!idTarget(w, h)) return false;
    const { mv, proj } = viewMatrices(view, w, h, null);
    gl.bindFramebuffer(gl.FRAMEBUFFER, idt.fb); gl.viewport(0, 0, w, h);
    gl.clearBufferuiv(gl.COLOR, 0, new Uint32Array(4)); gl.depthMask(true); gl.clear(gl.DEPTH_BUFFER_BIT);
    gl.enable(gl.DEPTH_TEST); if (me.closed) gl.enable(gl.CULL_FACE); else gl.disable(gl.CULL_FACE);
    gl.enable(gl.POLYGON_OFFSET_FILL); gl.polygonOffset(1, 1);
    const k = me.instanced ? 0 : 1;
    const idProg = k ? Pr.progIdF : Pr.progIdI, idU = Pr.UID[k], useId = () => gl.useProgram(idProg);
    useId(); gl.uniformMatrix4fv(idU.mv, false, mv); gl.uniformMatrix4fv(idU.proj, false, proj);
    if (sec) gl.uniform4fv(idU.clipP, clipCam(sec, view));
    if (me.instanced) {
      const lay = layoutOf(hidden, selected);
      for (const g of lay.groups) {
        const n = g.nUn + g.nSel; if (!n) continue;
        const pg = me.parts.get(g.part);
        gl.bindVertexArray(pg.vao); instancePointers(lay.buf, g.first);
        gl.drawElementsInstanced(gl.TRIANGLES, pg.nt * 3, pg.type, 0, n);
      }
    } else {
      gl.bindVertexArray(me.vao);
      if (!hidden || !mesh.inst) gl.drawElements(gl.TRIANGLES, me.nt * 3, me.type, 0);
      else {
        const ib = me.type === gl.UNSIGNED_INT ? 4 : 2;
        let from = -1, to = -1;
        const flush = () => { if (from >= 0) gl.drawElements(gl.TRIANGLES, (to - from) * 3, me.type, from * 3 * ib); from = -1; };
        mesh.inst.forEach((x, i) => {
          if (hidden[i]) return;
          if (from >= 0 && to === x.tri[0]) to += x.tri[1]; else { flush(); from = x.tri[0]; to = from + x.tri[1]; }
        });
        flush();
      }
    }
    if (sec && sec.caps) {
      // the caps are in front of what lies behind the plane: a pointer on one finds nothing (id 0), not the part's far wall
      const lay = me.instanced ? layoutOf(hidden, selected) : null;
      if (lay && !lay.id) lay.id = ++layN;
      const caps = sectionTargets(me, lay, 0, hidden, null, sec).filter(t => t.cap);
      if (caps.length) {
        if (!SPI) SPI = mkSp(SPFI);
        planeQuad(sec);
        const ib = me.type === gl.UNSIGNED_INT ? 4 : 2;
        const drawT = t => {
          if (t.pg) { gl.bindVertexArray(t.pg.vao); instancePointers(lay.buf, t.slot); gl.drawElementsInstanced(gl.TRIANGLES, t.pg.nt * 3, t.pg.type, 0, 1); }
          else { gl.bindVertexArray(me.vao); gl.drawElements(gl.TRIANGLES, t.n * 3, me.type, t.from * 3 * ib); }
        };
        capPass(caps, drawT, useId, SPI, mv, proj, null);
      }
    }
    gl.bindVertexArray(null); gl.bindFramebuffer(gl.FRAMEBUFFER, null);
    return true;
  }
  // an id read that does not wait for the GPU: the pixel is copied into a pixel-pack buffer and a fence tells when it can be mapped
  const pend = [], pbos = [];
  /** ask for the id (face + 1) of pixel (x, y) of the last id pass; `tag` comes back with the answer from `pollIds` */
  function requestId(x, y, tag) {
    gl.bindFramebuffer(gl.FRAMEBUFFER, idt.fb);
    const pbo = pbos.pop() || gl.createBuffer();
    gl.bindBuffer(gl.PIXEL_PACK_BUFFER, pbo); gl.bufferData(gl.PIXEL_PACK_BUFFER, 16, gl.STREAM_READ);
    gl.readPixels(x, idt.h - 1 - y, 1, 1, gl.RGBA_INTEGER, gl.UNSIGNED_INT, 0);
    gl.bindBuffer(gl.PIXEL_PACK_BUFFER, null); gl.bindFramebuffer(gl.FRAMEBUFFER, null);
    pend.push({ pbo, fence: gl.fenceSync(gl.SYNC_GPU_COMMANDS_COMPLETE, 0), x, y, tag }); gl.flush();
  }
  /** the requests the GPU has finished, oldest first: `{ x, y, tag, id }` */
  function pollIds() {
    const done = [];
    while (pend.length) {
      const q = pend[0], st = gl.clientWaitSync(q.fence, 0, 0);
      if (st !== gl.ALREADY_SIGNALED && st !== gl.CONDITION_SATISFIED) break;
      pend.shift(); gl.deleteSync(q.fence);
      const out = new Uint32Array(4);
      gl.bindBuffer(gl.PIXEL_PACK_BUFFER, q.pbo); gl.getBufferSubData(gl.PIXEL_PACK_BUFFER, 0, out); gl.bindBuffer(gl.PIXEL_PACK_BUFFER, null);
      pbos.push(q.pbo); done.push({ x: q.x, y: q.y, tag: q.tag, id: out[0] });
    }
    return done;
  }
  /** the ids (face + 1, 0 for the background) of the pixels x0.., y0.. (from the top left) of a w x h rectangle of the last id pass, rows from the top */
  function readIds(x0, y0, w, h) {
    gl.bindFramebuffer(gl.FRAMEBUFFER, idt.fb);
    const raw = new Uint32Array(w * h * 4), out = new Uint32Array(w * h);
    gl.readPixels(x0, idt.h - y0 - h, w, h, gl.RGBA_INTEGER, gl.UNSIGNED_INT, raw);
    gl.bindFramebuffer(gl.FRAMEBUFFER, null);
    for (let r = 0; r < h; r++) for (let c = 0; c < w; c++) out[r * w + c] = raw[4 * ((h - 1 - r) * w + c)];
    return out;
  }

  /** the viewer's drag angles (`rot`: about x, about y) or the 9 rotation rows, with a pan and a distance */
  function draw(rot, pan, dist, opts) {
    const cam = camera(rot.length === 9 ? [0, 0] : rot, pan, dist);
    drawView({ r: rot.length === 9 ? rot : cam.r, t: cam.t, tanHalf: cam.tanHalf }, opts);
  }
  /**
   * The view drawn offscreen at W x H and read back as RGBA rows from the top (W * H * 4 bytes). The picture is drawn in tiles of
   * at most `maxTile` pixels a side (and what the GPU allows) into a multisampled renderbuffer, so any size works.
   * The top-left of the full frame is the same for every tile: the camera is that of `view`, the aspect that of W / H.
   */
  function capture(view, opts, W, H, { maxTile = 4096, samples = 4 } = {}) {
    if (!mesh) throw new Error('nothing loaded');
    const lim = Math.min(gl.getParameter(gl.MAX_RENDERBUFFER_SIZE), ...gl.getParameter(gl.MAX_VIEWPORT_DIMS), maxTile);
    const tw = Math.min(W, lim), th = Math.min(H, lim), ns = Math.min(samples, gl.getParameter(gl.MAX_SAMPLES));
    const out = new Uint8Array(W * H * 4), tileBuf = new Uint8Array(tw * th * 4);
    const mk = (ms) => {
      const fb = gl.createFramebuffer(), c = gl.createRenderbuffer(); gl.bindFramebuffer(gl.FRAMEBUFFER, fb);
      gl.bindRenderbuffer(gl.RENDERBUFFER, c); if (ms) gl.renderbufferStorageMultisample(gl.RENDERBUFFER, ns, gl.RGBA8, tw, th); else gl.renderbufferStorage(gl.RENDERBUFFER, gl.RGBA8, tw, th);
      gl.framebufferRenderbuffer(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.RENDERBUFFER, c);
      let d = null;
      if (ms) { d = gl.createRenderbuffer(); gl.bindRenderbuffer(gl.RENDERBUFFER, d); gl.renderbufferStorageMultisample(gl.RENDERBUFFER, ns, gl.DEPTH24_STENCIL8, tw, th); gl.framebufferRenderbuffer(gl.FRAMEBUFFER, gl.DEPTH_STENCIL_ATTACHMENT, gl.RENDERBUFFER, d); }
      return { fb, c, d, ok: gl.checkFramebufferStatus(gl.FRAMEBUFFER) === gl.FRAMEBUFFER_COMPLETE };
    };
    const A = mk(true), B = mk(false);
    try {
      if (!A.ok || !B.ok) throw new Error('the GPU cannot make a framebuffer of ' + tw + 'x' + th);
      for (let y = 0; y < H; y += th) for (let x = 0; x < W; x += tw) {
        const w = Math.min(tw, W - x), h = Math.min(th, H - y);
        gl.bindFramebuffer(gl.FRAMEBUFFER, A.fb);
        drawView(view, { ...opts, tile: { W, H, x, y: H - y - th, w: tw, h: th } });
        gl.bindFramebuffer(gl.READ_FRAMEBUFFER, A.fb); gl.bindFramebuffer(gl.DRAW_FRAMEBUFFER, B.fb);
        gl.blitFramebuffer(0, 0, tw, th, 0, 0, tw, th, gl.COLOR_BUFFER_BIT, gl.NEAREST);
        gl.bindFramebuffer(gl.READ_FRAMEBUFFER, B.fb); gl.readPixels(0, 0, tw, th, gl.RGBA, gl.UNSIGNED_BYTE, tileBuf);
        // the tile's rows are bottom-up and tw x th; the part inside the picture is w x h at the top of the tile
        for (let r = 0; r < h; r++) out.set(tileBuf.subarray((th - 1 - r) * tw * 4, (th - 1 - r) * tw * 4 + w * 4), ((y + r) * W + x) * 4);
      }
    } finally {
      gl.bindFramebuffer(gl.FRAMEBUFFER, null);
      for (const o of [A, B]) { gl.deleteFramebuffer(o.fb); gl.deleteRenderbuffer(o.c); if (o.d) gl.deleteRenderbuffer(o.d); }
    }
    for (let i = 3; i < out.length; i += 4) out[i] = 255;
    return out;
  }
  return { gl, memory: () => mem.bytes, load, loadEdges: loadMeshEdges, levelCount, draw, drawView, setScene, setHidden, capture, setHover, setFaces, sectionInfo, drawIds, readIds, requestId, pollIds, pendingIds: () => pend.length, idSize: () => [idt.w, idt.h] };
}
