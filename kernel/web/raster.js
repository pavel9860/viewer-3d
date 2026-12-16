import { LOOK, SMOOTH_EDGES } from './look.js';
import { openFile, readChunk, readEdges, readInstances, readTree, readColors } from './kins2.js';
import { pickAt, pickSource } from './pick.js';

// CPU renderer for kernel meshes (used when WebGL is unavailable, and as the tested reference path).
//
// The rasterizer is kcore::raster (Rust, compiled into k.wasm): exact 1/16-pixel coverage with a top-left rule, 1/z
// depth, near-plane clipping, back faces culled on closed meshes. Sort-middle over workers in shared memory: each
// worker bins a contiguous range of triangles to screen bands, then draws its own interleaved bands from every
// range in triangle order. The frame is bit-identical for any number of workers; without cross-origin isolation it
// runs on the calling thread.

/**
 * open a display file (KINS v2, format in kernel/KINS2.md): the header and the section table are read at once, the chunks (a part
 * at a detail level) are decoded when something reads them, so a first frame decodes only what it draws. Returns the mesh scaled
 * so the placed model's box has diagonal 2 and centre 0, with `levels` (the mesh itself, err 0, then each coarser level with `err`,
 * its deviation from the mesh; lengths in the same units), `chord`, `tree` and `edges` (`P` Float32Array of scaled points, `E`
 * Uint32Array with six words per edge: first point, point count, kind (0 sharp, 1 smooth, 2 boundary), face a, face b
 * (0xFFFFFFFF none), B-rep edge id), `NC` on every level when the file has normals (Int16Array, snorm x3 per triangle corner).
 * A file with one part placed once at the identity is a single mesh; otherwise the mesh is instanced (see `prepareInstanced`).
 * Throws an Error for anything that is not a KINS v2 file (damaged or unknown files included).
 */
export function prepare(buffer) {
  const f = openFile(buffer);
  // nothing to show: a viewer reports the tree's warnings
  if (!f.np) return { nv: 0, nt: 0, levels: [], tree: readTree(buffer, f), edgeCount: 0, normals: false, stats: f.stats, pending: [], chord: 0, err: 0 };
  const inst = f.ni === 1 && f.np === 1 ? readInstances(buffer, f) : null;
  const identity = inst && inst.face0[0] === 0 && inst.part[0] === 0 && [1, 0, 0, 0, 1, 0, 0, 0, 1].every((x, k) => inst.M[k] === x) && inst.t.every(x => x === 0);
  return identity ? prepareFlat(buffer, f) : prepareInstanced(buffer, f);
}

/** a one-part file: the mesh and its levels, each decoded on first read */
function prepareFlat(buffer, f) {
  const c = [0, 1, 2].map(k => (f.lo[k] + f.hi[k]) / 2), s = 2 / (Math.hypot(f.hi[0] - f.lo[0], f.hi[1] - f.lo[1], f.hi[2] - f.lo[2]) || 1);
  const level = k => {
    const ch = f.chunk[k][0], L = readChunk(buffer, f, 0, k);
    const m = build(L, c, s);
    m.NC = L.NC || null;
    return Object.assign(m, { err: ch.err * s, chord: f.chord * s });
  };
  const box = { lo: f.lo.map((x, k) => (x - c[k]) * s), hi: f.hi.map((x, k) => (x - c[k]) * s) };
  // every level, the mesh first, is a table entry whose columns are decoded and built when first read
  const entry = k => {
    const ch = f.chunk[k][0], l = { nv: ch.nv, nt: ch.nt, err: ch.err * s, chord: f.chord * s, lo: box.lo, hi: box.hi };
    lazyBaked(l, () => level(k), ['anyClosed']);
    return l;
  };
  const m = entry(0);
  m.levels = [m];
  for (let k = 1; k < f.nl; k++) m.levels.push(entry(k));
  const tree = readTree(buffer, f);
  if (tree) m.tree = tree;
  m.stats = f.stats; m.normals = f.chunk[0].some(c => c.normals); m.edgeCount = f.edges[0] ? f.edges[0].ne : 0;
  m.colors = readColors(buffer, f);   // the file's face colours (or null)
  let ed;
  Object.defineProperty(m, 'edges', { configurable: true, enumerable: true, get() {
    if (ed === undefined && f.edges[0]) {
      ed = readEdges(buffer, f, 0);
      for (let i = 0; i < ed.np; i++) for (let k = 0; k < 3; k++) ed.P[3 * i + k] = (ed.P[3 * i + k] - c[k]) * s;
    }
    return ed || undefined;
  } });
  // what a viewer decodes after the first frame, one chunk per step: the full mesh, then the edges
  m.pending = [() => m.P, () => m.edges];
  return m;
}

/**
 * an instanced file: each distinct part once with its detail levels and edges, and the instances. Returns the same kind of mesh object
 * as `prepareFlat`, whose triangle, vertex and edge columns are built from the instances only when something reads them (the WebGL
 * viewer, picking): `m.scene` holds the parts for the CPU renderer, which draws from them without building the placed mesh.
 */
function prepareInstanced(buffer, f) {
  const np = f.np, ni = f.ni, nl = f.nl, nfaces = f.nfaces, chord = f.chord, lo = f.lo, hi = f.hi;
  const c = [0, 1, 2].map(k => (lo[k] + hi[k]) / 2), s = 2 / (Math.hypot(hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]) || 1);
  // the error of a level is the largest of its parts' (a part with no levels of its own shares level 0's chunk, error 0)
  const errs = f.chunk.map(lv => Math.max(...lv.map(c => c.err)) * s);
  const tree = readTree(buffer, f);
  if (!f.inst) throw new Error('instanced file without instances');
  const inst = readInstances(buffer, f);
  // the parts' columns per level and the edges, each decoded when first read
  const parts = [...Array(np).keys()].map(p => {
    const part = { levels: [], edges: null };
    for (let l = 0; l < nl; l++) {
      const ch = f.chunk[l][p], L = { nv: ch.nv, nt: ch.nt, at: ch.at };
      let got = null;
      const get = () => got || (got = readChunk(buffer, f, p, l));
      for (const key of ['P', 'T', 'F', 'NC']) lazy(L, key, () => get()[key]);
      part.levels.push(L);
    }
    lazy(part, 'edges', () => (f.edges[p] ? readEdges(buffer, f, p) : null));
    return part;
  });
  // the geometry of a part at a level (positions as they are, normals, closed shells), kept once
  const cache = new Map();
  const built = (k, p) => {
    const key = k * np + p;
    if (!cache.has(key)) { const L = parts[p].levels[k]; cache.set(key, build(L, [0, 0, 0], 1, false)); }
    return cache.get(key);
  };
  const scene = { np, ni, nl, nfaces, c, s, errs, parts, inst, built, colors: readColors(buffer, f) };
  const count = (k, f) => { let n = 0; for (let i = 0; i < ni; i++) n += parts[inst.part[i]].levels[k][f]; return n; };
  const anyClosed = () => parts.some((_, p) => inst.part.includes(p) && built(0, p).anyClosed);
  const box = { lo: lo.map((x, k) => (x - c[k]) * s), hi: hi.map((x, k) => (x - c[k]) * s) };
  // a detail level as a mesh object: counts at once, the placed columns when read
  const level = k => {
    const l = { instanced: true, scene, k, nv: count(k, 'nv'), nt: count(k, 'nt'), err: errs[k], chord: chord * s, lo: box.lo, hi: box.hi };
    lazyBaked(l, () => expandLevel(scene, k));
    Object.defineProperty(l, 'anyClosed', { configurable: true, enumerable: true, get: anyClosed });
    return l;
  };
  const m = level(0);
  m.scene = scene; m.err = 0; m.levels = [m];
  if (tree) m.tree = tree;
  m.stats = f.stats; m.normals = f.chunk[0].some(c => c.normals); m.edgeCount = 0;
  for (let i = 0; i < ni; i++) m.edgeCount += f.edges[inst.part[i]] ? f.edges[inst.part[i]].ne : 0;
  // after the first frame: the used parts' full meshes and edges, the largest first, one chunk per step
  m.pending = [...new Set(inst.part)].sort((x, y) => f.chunk[0][y].nt - f.chunk[0][x].nt).flatMap(p => [() => parts[p].levels[0].P, () => parts[p].edges]);
  // the B-rep edges of the placed model (the same polylines for every level), built when read
  let ed;
  Object.defineProperty(m, 'edges', { configurable: true, enumerable: true, get() { return ed || (parts.some(p => p.edges) ? (ed = expandEdges(scene)) : undefined); } });
  for (let k = 1; k < nl; k++) { const l = level(k); l.edges = undefined; Object.defineProperty(l, 'edges', { get: () => m.edges }); m.levels.push(l); }
  return m;
}

/** define the placed columns of `o` (the fields `build` returns, and `NC`) as getters that build them from `make()` when first read */
function lazyBaked(o, make, more = []) {
  const keys = ['P', 'org', 'sc', 'V', 'T', 'F', 'N', 'C', 'closed', 'triClosed', 'NC', ...more];
  let done = null;
  const materialize = () => {
    if (!done) done = make();
    for (const k of keys) Object.defineProperty(o, k, Object.getOwnPropertyDescriptor(done, k) || { value: null, writable: true, configurable: true, enumerable: true });
  };
  for (const k of keys) {
    Object.defineProperty(o, k, { configurable: true, enumerable: true, get() { materialize(); return o[k]; }, set(v) { materialize(); o[k] = v; } });
  }
}

/** a normal per triangle corner (snorm i16 x3) from the triangle's own plane, for a part that has none */
export function flatCornerNormals(L) {
  const NC = new Int16Array(9 * L.nt), P = L.P, T = L.T;
  for (let t = 0; t < L.nt; t++) {
    const a = 3 * T[3 * t], b = 3 * T[3 * t + 1], c = 3 * T[3 * t + 2];
    const ux = P[b] - P[a], uy = P[b + 1] - P[a + 1], uz = P[b + 2] - P[a + 2], vx = P[c] - P[a], vy = P[c + 1] - P[a + 1], vz = P[c + 2] - P[a + 2];
    let x = uy * vz - uz * vy, y = uz * vx - ux * vz, z = ux * vy - uy * vx;
    const l = Math.hypot(x, y, z) || 1;
    x = Math.round(x / l * 32767); y = Math.round(y / l * 32767); z = Math.round(z / l * 32767);
    for (let k = 0; k < 3; k++) { NC[9 * t + 3 * k] = x; NC[9 * t + 3 * k + 1] = y; NC[9 * t + 3 * k + 2] = z; }
  }
  return NC;
}

/** the placed mesh of detail level `k` as the baked file has it: positions rounded to f32, corner normals rotated and quantized again */
function expandLevel(sc, k) {
  const { parts, inst, ni } = sc;
  let nv = 0, nt = 0;
  for (let i = 0; i < ni; i++) { const L = parts[inst.part[i]].levels[k]; nv += L.nv; nt += L.nt; }
  // a file with normals on some parts only (stored triangles next to B-rep parts): the others get their triangles' normals
  const hasNC = parts.some(p => p.levels[k].NC);
  const P = new Float32Array(3 * nv), T = new Uint32Array(3 * nt), F = new Uint32Array(nt), NC = hasNC ? new Int16Array(9 * nt) : null;
  let v0 = 0, t0 = 0;
  for (let i = 0; i < ni; i++) {
    const L = parts[inst.part[i]].levels[k], M = inst.M, o = 9 * i, tr = inst.t, sc_ = inst.scale[i];
    for (let j = 0; j < L.nv; j++) {
      const x = L.P[3 * j], y = L.P[3 * j + 1], z = L.P[3 * j + 2];
      for (let a = 0; a < 3; a++) P[3 * (v0 + j) + a] = M[o + 3 * a] * x + M[o + 3 * a + 1] * y + M[o + 3 * a + 2] * z + tr[3 * i + a];
    }
    for (let j = 0; j < 3 * L.nt; j++) T[3 * t0 + j] = L.T[j] + v0;
    for (let j = 0; j < L.nt; j++) F[t0 + j] = L.F[j] + inst.face0[i];
    if (NC) {
      const src = L.NC || flatCornerNormals(L);
      for (let j = 0; j < 3 * L.nt * 3; j += 3) {
        const n = [src[j] / 32767, src[j + 1] / 32767, src[j + 2] / 32767];
        const r = [0, 1, 2].map(a => (M[o + 3 * a] * n[0] + M[o + 3 * a + 1] * n[1] + M[o + 3 * a + 2] * n[2]) / sc_), l = Math.hypot(...r) || 1;
        for (let a = 0; a < 3; a++) NC[9 * t0 + j + a] = Math.round(Math.max(-1, Math.min(1, r[a] / l)) * 32767);
      }
    }
    v0 += L.nv; t0 += L.nt;
  }
  const b = build({ nv, nt, P, T, F }, sc.c, sc.s);
  b.NC = NC;
  return b;
}

/** the placed model's edges as `prepare` gives them (scaled points, six words per edge with the faces of the placed mesh) */
function expandEdges(sc) {
  const { parts, inst, ni } = sc;
  let np = 0, ne = 0;
  for (let i = 0; i < ni; i++) { const e = parts[inst.part[i]].edges; if (e) { np += e.np; ne += e.ne; } }
  const P = new Float32Array(3 * np), E = new Uint32Array(6 * ne);
  let p0 = 0, e0 = 0;
  for (let i = 0; i < ni; i++) {
    const ed = parts[inst.part[i]].edges;
    if (!ed) continue;
    const M = inst.M, o = 9 * i, tr = inst.t;
    for (let j = 0; j < ed.np; j++) {
      const x = ed.P[3 * j], y = ed.P[3 * j + 1], z = ed.P[3 * j + 2];
      // the baked file's f32 world position, then the page's scaling
      for (let a = 0; a < 3; a++) P[3 * (p0 + j) + a] = (Math.fround(M[o + 3 * a] * x + M[o + 3 * a + 1] * y + M[o + 3 * a + 2] * z + tr[3 * i + a]) - sc.c[a]) * sc.s;
    }
    for (let e = 0; e < ed.ne; e++) {
      const w = ed.E.subarray(6 * e, 6 * e + 6), n = 6 * (e0 + e);
      E[n] = w[0] + p0; E[n + 1] = w[1]; E[n + 2] = w[2];
      E[n + 3] = w[3] === 0xffffffff ? w[3] : w[3] + inst.face0[i]; E[n + 4] = w[4] === 0xffffffff ? w[4] : w[4] + inst.face0[i]; E[n + 5] = w[5];
    }
    p0 += ed.np; e0 += ed.ne;
  }
  return { np, ne, P, E };
}

/** a prepared mesh object from decoded columns `{ nv, nt, P, T, F }` (KINS v2: kins2.js), scaled as `prepare` scales a file's mesh */
export function meshFromColumns(L) {
  const [lo, hi] = bbox(L.P, L.nv), c = [0, 1, 2].map(k => (lo[k] + hi[k]) / 2), s = 2 / (Math.hypot(hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]) || 1);
  const m = build(L, c, s);
  m.err = 0; m.levels = [m];
  if (L.NC) m.NC = L.NC;
  return m;
}

function bbox(P, n) {
  const lo = [Infinity, Infinity, Infinity], hi = [-Infinity, -Infinity, -Infinity];
  for (let i = 0; i < n; i++) for (let k = 0; k < 3; k++) { const x = P[3 * i + k]; if (x < lo[k]) lo[k] = x; if (x > hi[k]) hi[k] = x; }
  return [lo, hi];
}

/** define `k` of `o` as a value made by `make()` when first read (or set); the getter works on whichever object it is copied to */
function lazy(o, k, make) {
  Object.defineProperty(o, k, { configurable: true, enumerable: true, get() { const v = make(); Object.defineProperty(this, k, { value: v, writable: true, configurable: true, enumerable: true }); return v; }, set(v) { Object.defineProperty(this, k, { value: v, writable: true, configurable: true, enumerable: true }); } });
}

/** the page's scaled positions, (P - c) * s in f64 (the renderers read the file's f32 P and apply c, s themselves; this is for picking and tests) */
function scaledV(P, nv, c, s) {
  const V = new Float64Array(nv * 3);
  for (let i = 0; i < nv; i++) for (let k = 0; k < 3; k++) V[3 * i + k] = (P[3 * i + k] - c[k]) * s;
  return V;
}

/** unit triangle normals of the scaled positions (f64) */
function triNormals(P, T, nv, nt, c, s) {
  const V = scaledV(P, nv, c, s), N = new Float64Array(nt * 3);
  for (let t = 0; t < nt; t++) {
    const a = 3 * T[3 * t], b = 3 * T[3 * t + 1], d = 3 * T[3 * t + 2];
    const ux = V[b] - V[a], uy = V[b + 1] - V[a + 1], uz = V[b + 2] - V[a + 2], wx = V[d] - V[a], wy = V[d + 1] - V[a + 1], wz = V[d + 2] - V[a + 2];
    const nx = uy * wz - uz * wy, ny = uz * wx - ux * wz, nz = ux * wy - uy * wx, l = Math.hypot(nx, ny, nz) || 1;
    N[3 * t] = nx / l; N[3 * t + 1] = ny / l; N[3 * t + 2] = nz / l;
  }
  return N;
}

/** the base colour of every triangle, from its face id */
function triColours(F, nt) {
  const C = new Float32Array(nt * 3), pal = new Map();
  for (let t = 0; t < nt; t++) { let h = pal.get(F[t]); if (!h) pal.set(F[t], h = hue(F[t])); C.set(h, 3 * t); }
  return C;
}

/**
 * closed shells (every directed edge has its reverse, within the shell): back faces of their triangles can be skipped.
 * Directed edges live in an open-addressing table (a slot keeps its key when its edge is matched, so a later copy of the same
 * edge reuses it); matched edges join their triangles in a union-find, a directed edge seen twice or left unmatched marks its
 * triangles open, and a shell is closed when none of its triangles is.
 */
export function closedShells(T, nv, nt) {
  const parent = new Int32Array(nt);
  for (let t = 0; t < nt; t++) parent[t] = t;
  const find = t => { while (parent[t] !== t) { parent[t] = parent[parent[t]]; t = parent[t]; } return t; };
  let cap = 16;
  while (cap < 6 * nt) cap <<= 1;
  const mask = cap - 1, ka = new Int32Array(cap).fill(-1), kb = new Int32Array(cap), val = new Int32Array(cap).fill(-1), bad = new Uint8Array(nt);
  // the slot of the directed edge a -> b: its own, or the free slot it would take
  const slot = (a, b) => { let i = (Math.imul(a, 0x9e3779b1) ^ Math.imul(b, 0x85ebca6b)) >>> 0 & mask; while (ka[i] >= 0 && (ka[i] !== a || kb[i] !== b)) i = i + 1 & mask; return i; };
  for (let t = 0; t < nt; t++) for (let k = 0; k < 3; k++) {
    const a = T[3 * t + k], b = T[3 * t + (k + 1) % 3], r = slot(b, a);
    if (ka[r] >= 0 && val[r] >= 0) { parent[find(t)] = find(val[r]); val[r] = -1; continue; }
    const i = slot(a, b);
    if (ka[i] >= 0 && val[i] >= 0) { bad[t] = 1; bad[val[i]] = 1; } else { ka[i] = a; kb[i] = b; val[i] = t; }
  }
  for (let i = 0; i < cap; i++) if (val[i] >= 0) bad[val[i]] = 1;
  const openRoot = new Uint8Array(nt), triClosed = new Uint8Array(nt);
  for (let t = 0; t < nt; t++) if (bad[t]) openRoot[find(t)] = 1;
  let allClosed = true;
  for (let t = 0; t < nt; t++) { triClosed[t] = openRoot[find(t)] ? 0 : 1; if (!triClosed[t]) allClosed = false; }
  return { closed: allClosed, triClosed, anyClosed: triClosed.some(x => x) };
}

/**
 * A mesh from the file's columns: `P` (f32 xyz as stored), `T`, `F`, and the origin `org` and scale `sc` that put it in the page's
 * units (the renderers apply them to P themselves). Everything derived is made when first read: `V` (the scaled positions, f64),
 * `N` (triangle normals), `C` (face colours), and the closed-shell flags (`closed`, `triClosed`, `anyClosed`).
 */
function build({ nv, nt, P, T, F }, c, s, colours = true) {
  // the scale is positive and rounding is monotone, so the box of the scaled positions is the scaled box of P
  const [plo, phi] = bbox(P, nv);
  const o = { nv, nt, P, T, F, org: c, sc: s, lo: plo.map((x, k) => (x - c[k]) * s), hi: phi.map((x, k) => (x - c[k]) * s) };
  lazy(o, 'V', () => scaledV(P, nv, c, s));
  lazy(o, 'N', () => triNormals(P, T, nv, nt, c, s));
  if (colours) lazy(o, 'C', () => triColours(F, nt)); else o.C = null;
  let sh = null;
  const shells = () => sh || (sh = closedShells(T, nv, nt));
  lazy(o, 'closed', () => shells().closed);
  lazy(o, 'triClosed', () => shells().triClosed);
  lazy(o, 'anyClosed', () => shells().anyClosed);
  return o;
}

/**
 * the detail level to draw: the coarsest whose deviation from the full mesh, projected at the nearest point of the
 * model's bounding sphere, stays within `px` pixels (the full mesh when the eye is inside the sphere)
 */
export function pickLevel(m, cam, h, px = 1) {
  const f = (h / 2) / cam.tanHalf, t = cam.t;
  // the model centre (origin) is at t in camera space; the sphere through the bounding box's farthest corner
  const near = Math.hypot(t[0], t[1], t[2]) - Math.hypot(...[0, 1, 2].map(k => Math.max(Math.abs(m.lo[k]), Math.abs(m.hi[k]))));
  if (!(near > NEAR)) return 0;
  let k = 0;
  for (let i = 1; i < m.levels.length; i++) if (m.levels[i].err * f / near <= px) k = i;
  return k;
}

export function hue(i) {
  const h = (i * 0.61803398875) % 1, s = 0.45, v = 0.9, k = n => (n + h * 6) % 6;
  const f = n => v - v * s * Math.max(0, Math.min(k(n), 4 - k(n), 1));
  return [f(5), f(3), f(1)];
}

/** camera: rotation about x then y, pan in view space, distance along -z; fov half-angle 0.4 rad */
export function camera(rot, pan, dist) {
  const [ax, ay] = rot, cx = Math.cos(ax), sx = Math.sin(ax), cy = Math.cos(ay), sy = Math.sin(ay);
  // rows of the world -> camera rotation, then translation
  return { r: [cy, 0, sy, sx * sy, cx, -sx * cy, -cx * sy, sx, cx * cy], t: [pan[0], pan[1], -dist], tanHalf: Math.tan(0.4) };
}

export const NEAR = 1e-3;
/** test and benchmark view directions (rotation about x, y) */
export const DIRS = [[0, 0], [Math.PI / 2, 0], [-Math.PI / 2, 0], [0, Math.PI / 2], [0, Math.PI], [0, -Math.PI / 2],
  [0.6, -0.5], [-0.6, 0.5], [0.6, 2.6], [-0.6, -2.6], [1.2, 0.8], [-1.2, 2.2], [0.3, 1.7], [-0.9, -1.1]];
const MB = 1 << 20, HEAP = 16 * MB, CAM_BYTES = 256, HEAD = 16;
// control block: [generation, argument block, bin done, draw done, next tile (byte 16), instanced frame, present done]

// Threads: the calling thread is thread 0, workers are threads 1..3. A frame is started through a control block in
// shared memory (no message round trips): CTL = [generation, argument block, bin done, draw done]. Each thread bins
// its triangle and edge ranges, waits until every range is binned, then draws its bands.
const workerSrc = `
  onmessage = async ({ data: m }) => {
    const X = (await WebAssembly.instantiate(m.mod, { env: { memory: m.mem } })).exports;
    X.__stack_pointer.value = m.sp;
    const ctl = new Int32Array(m.mem.buffer, m.ctl, 16);
    // the stripe of the frame this thread presents (an OffscreenCanvas of the page), if the page set one
    const cv = m.canvas, cx = cv && cv.getContext('2d', m.ctxOpts);
    let img = null;
    // a worker with a stripe waits asynchronously: the browser shows a worker's canvas only after its task ends
    const wt = async (k, v) => { if (cv) { const r = Atomics.waitAsync(ctl, k, v); if (r.async) await r.value; } else Atomics.wait(ctl, k, v); };
    postMessage(0);
    let seen = Atomics.load(ctl, 0);
    const DESC = ${16};
    for (;;) try {
      await wt(0, seen);
      seen = Atomics.load(ctl, 0);
      const U = new Uint32Array(m.mem.buffer), a = Atomics.load(ctl, 1) >>> 2, nw = U[a + 9], i = m.index;
      if (i >= nw) continue;
      if (Atomics.load(ctl, 5)) X.raster_scene_bin(a << 2, i); else X.raster_bin(a << 2, i);
      Atomics.add(ctl, 2, 1); Atomics.notify(ctl, 2);
      for (let v; (v = Atomics.load(ctl, 2)) < nw;) await wt(2, v);
      // a list overflowed: the calling thread grows it and starts the frame again
      let ok = 1;
      const d = U[a + 8] >>> 2;
      for (let k = 0; k < nw; k++) if (U[d + DESC * k + 4] > U[d + DESC * k + 3] || U[d + DESC * k + 10] > U[d + DESC * k + 9]) ok = 0;
      if (ok) {
        X.raster_draw(U[a], U[a + 8], nw, U[a + 10], m.ctl + 16, Atomics.load(ctl, 8));
        if (cv) {
          // every thread's tiles are in the frame: copy this thread's stripe out and put it on its canvas
          Atomics.add(ctl, 6, 1); Atomics.notify(ctl, 6);
          for (let v; (v = Atomics.load(ctl, 6)) < nw;) await wt(6, v);
          // the frame is W x H, cut into nw stripes of SH rows (the last may be shorter): this thread's is rows [i SH, i SH + hh)
          const W = Atomics.load(ctl, 9), H = Atomics.load(ctl, 11), SH = Math.ceil(H / nw), y0 = i * SH, hh = Math.max(0, Math.min(H, y0 + SH) - y0);
          if (hh > 0) {
            if (cv.width !== W || cv.height !== hh) { cv.width = W; cv.height = hh; img = null; }
            img ||= new ImageData(W, hh);
            img.data.set(new Uint8Array(m.mem.buffer, U[a + 10] + 4 * W * y0, 4 * W * hh));
            cx.putImageData(img, 0, 0);
          }
        }
      }
      Atomics.add(ctl, 3, 1); Atomics.notify(ctl, 3);
    } catch (e) { console.error('RASTERWORKER ' + e.stack); }
  };`;

let shared = null; // { mod, mem, X, workers, ctl, top }
/** bytes of the renderer's WASM heap in use (the heap is not freed: a diagnostic for memory per triangle) */
export const heapBytes = () => (shared ? shared.top : 0);
// Stripes for presenting from the threads: one canvas per thread, stacked top to bottom (the first is drawn by the calling
// thread). Call before the first renderer is made; frames then come out on the canvases (thread i copies and puts stripe i, in
// parallel), and `render` returns after all stripes are put. A frame of any size w x h is cut into n stripes of ceil(h / n)
// rows (the last may be shorter) and the canvases take that size, so the page may resize freely; stacked with no gap and
// the same CSS width they show the frame. The canvases beyond the renderer's thread count are hidden.
/** n stacked canvases in `parent` (CSS width 100 %, no gaps) for `setPresent`; `opts` are the 2D context options (`{ alpha: false }` is the fast one) */
export function stripeCanvases(parent, n, opts = { alpha: false }) {
  const cvs = [...Array(n)].map(() => { const c = document.createElement('canvas'); c.width = c.height = 1; c.style.cssText = 'display:block;width:100%;height:auto'; parent.append(c); return c; });
  setPresent(cvs, opts);
  return cvs;
}
let stripes = null, ctxOpts = {};
export function setPresent(canvases, opts = {}) { stripes = canvases; ctxOpts = opts; }
async function runtime(nthreads) {
  if (shared) return shared;
  const mod = await WebAssembly.compile(await (await fetch(new URL('k.wasm', import.meta.url))).arrayBuffer());
  const iso = self.crossOriginIsolated === true && typeof SharedArrayBuffer === 'function';
  const mem = new WebAssembly.Memory({ initial: HEAP / 65536, maximum: 65536, shared: iso });
  const X = (await WebAssembly.instantiate(mod, { env: { memory: mem } })).exports;
  const rt = { mod, mem, X, workers: [], top: HEAP };
  rt.ctl = alloc(rt, 64);
  if (iso && nthreads > 1) {
    const url = URL.createObjectURL(new Blob([workerSrc], { type: 'text/javascript' }));
    rt.workers = await Promise.all([...Array(nthreads - 1).keys()].map(i => new Promise(r => {
      const w = new Worker(url); w.onmessage = () => r(w);
      const canvas = stripes && stripes[i + 1].transferControlToOffscreen();
      w.postMessage({ mod, mem, sp: 8 * MB + (i + 1) * MB, ctl: rt.ctl, index: i + 1, canvas, ctxOpts }, canvas ? [canvas] : []);
    })));
  }
  return (shared = rt);
}
function alloc(rt, bytes) {
  const p = rt.top; rt.top += Math.ceil(bytes / 64) * 64;
  if (rt.top > rt.mem.buffer.byteLength) rt.mem.grow(Math.ceil((rt.top - rt.mem.buffer.byteLength) / 65536));
  return p;
}
const u8 = rt => new Uint8Array(rt.mem.buffer), u32 = rt => new Uint32Array(rt.mem.buffer);
const put = (rt, arr) => { const p = alloc(rt, arr.byteLength); u8(rt).set(new Uint8Array(arr.buffer, arr.byteOffset, arr.byteLength), p); return p; };
/** f32 positions in the module's memory with their origin and scale (f64 org[3], sc) in the 32 bytes before them: the address of the positions */
const putPos = (rt, P, org, sc) => {
  const p = alloc(rt, 32 + P.byteLength);
  new Float64Array(rt.mem.buffer, p, 4).set([org[0], org[1], org[2], sc]);
  new Uint8Array(rt.mem.buffer).set(new Uint8Array(P.buffer, P.byteOffset, P.byteLength), p + 32);
  return p + 32;
};
const pack = c => Math.round(c[0] * 255) | Math.round(c[1] * 255) << 8 | Math.round(c[2] * 255) << 16;

/**
 * the B-rep edges of a prepared mesh in the renderer's memory: points, and EW words per edge (first point, count, kind,
 * colour, bounding sphere filled here)
 */
function loadEdges(rt, ed) {
  const ne = ed.ne, EW = rt.X.raster_sizes(10), face = new Uint32Array(ne), plain = new Uint32Array(ne), words = new Uint32Array(EW * ne);
  const part = pack(LOOK.part.map(x => x / 255));
  for (let e = 0; e < ne; e++) {
    face[e] = pack(hue(ed.E[6 * e + 3])); plain[e] = part;
    words[EW * e] = ed.E[6 * e]; words[EW * e + 1] = ed.E[6 * e + 1]; words[EW * e + 2] = ed.E[6 * e + 2];
  }
  const pp = put(rt, ed.P), pw = put(rt, words);
  rt.X.raster_edge_bounds(pp, ed.np, pw, ne);
  return { ne, np: ed.np, P: ed.P, p: pp, w: pw, words: new Uint32Array(rt.mem.buffer.slice(pw, pw + 4 * EW * ne)), EW, face, plain, faces: null, E: ed.E };
}
/** the edge colours for per-face colours or the plain part colour (the words' fourth entry) */
function edgeColours(rt, o, faces) {
  if (o.faces === faces) return;
  o.faces = faces;
  const src = faces ? o.face : o.plain, U = u32(rt), at = o.w >>> 2;
  for (let e = 0; e < o.ne; e++) U[at + o.EW * e + 3] = src[e];
}

/**
 * triangles in the culling-friendly draw order and vertices by first use (the per-frame vertex cache is then read nearly
 * sequentially) for a mesh `{ nv, nt, P, org, sc, T, F, N, C, NC, triClosed }` (`C`, `NC` optional); returns the reordered columns and
 * `perm` / `vperm` (new -> old triangle / vertex index). The input is not changed.
 */
function reorder(rt, m) {
  const X = rt.X, { nv, nt } = m;
  const pv0 = putPos(rt, m.P, m.org, m.sc), pt0 = put(rt, m.T), pf0 = put(rt, m.F), pk = alloc(rt, 16 * nt), pp = alloc(rt, 4 * nt);
  const bad = X.raster_validate(pt0, nv, nt) >>> 0;
  if (bad !== 0xffffffff) throw new Error(`mesh: triangle vertex ${bad} is not below the vertex count ${nv}`);
  X.raster_order(pv0, pt0, pf0, nv, nt, pk, pp);
  const perm = new Uint32Array(rt.mem.buffer, pp, nt).slice();
  const T = new Uint32Array(3 * nt), F = new Uint32Array(nt), N = new Float64Array(3 * nt), C = m.C ? new Float32Array(3 * nt) : null, NC = m.NC ? new Int16Array(9 * nt) : null, TC = new Uint8Array(nt);
  for (let k = 0; k < nt; k++) {
    const o = perm[k];
    F[k] = m.F[o]; TC[k] = m.triClosed[o];
    for (let j = 0; j < 3; j++) { T[3 * k + j] = m.T[3 * o + j]; N[3 * k + j] = m.N[3 * o + j]; if (C) C[3 * k + j] = m.C[3 * o + j]; }
    if (NC) for (let j = 0; j < 9; j++) NC[9 * k + j] = m.NC[9 * o + j];
  }
  const ptn = put(rt, T), pnew = alloc(rt, 4 * nv), pold = alloc(rt, 4 * nv);
  X.raster_renumber(ptn, nv, nt, pnew, pold);
  const old = new Uint32Array(rt.mem.buffer, pold, nv), P = new Float32Array(3 * nv);
  for (let i = 0; i < nv; i++) for (let j = 0; j < 3; j++) P[3 * i + j] = m.P[3 * old[i] + j];
  T.set(new Uint32Array(rt.mem.buffer, ptn, 3 * nt));
  return { T, F, N, C, P, NC, triClosed: TC, perm, vperm: old.slice() };
}

/**
 * a renderer for one mesh: `await createRenderer(m)`, then `await r.render(cam, w, h, opts)`.
 * Reorders m in place: triangles (T, N, C, F, NC) into the culling-friendly draw order (m.perm: new -> old index) and
 * vertices (P, and V when read) by first use (m.vperm: new -> old index). `edges`: the mesh's B-rep edges as loaded by `loadEdges`
 * (shared between detail levels), or null.
 *
 * opts: `edges` draw the B-rep edges, `smooth` tangent edges ('hidden' | 'half' | 'full'), `faces` per-face colours
 * (else the part colour), `twoSided` no back-face culling, `bias` how far behind the surface (view-space depth) an
 * edge still shows (default: twice the mesh's chord).
 */
export async function createRenderer(m, nthreads = 4, edges = null) {
  const rt = await runtime(4);
  const nw = Math.max(1, Math.min(nthreads, rt.workers.length + 1));
  const X = rt.X, { nv, nt } = m;
  const VTX = X.raster_sizes(0), CLB = X.raster_sizes(2), CL = X.raster_sizes(3), RPT = X.raster_sizes(4);
  if (!m.perm) {
    Object.assign(m, reorder(rt, m));
    lazy(m, 'V', () => scaledV(m.P, m.nv, m.org, m.sc));   // the positions were renumbered: the f64 copy is made again from them when read
  }
  const pv = putPos(rt, m.P, m.org, m.sc);
  const pt = put(rt, m.T), pn = put(rt, m.N), pc = put(rt, m.C), pnc = m.NC ? put(rt, m.NC) : 0;
  // the module holds the triangle normals and colours now: the page's copies are made again from the positions if something reads them
  lazy(m, 'N', () => triNormals(m.P, m.T, m.nv, m.nt, m.org, m.sc));
  lazy(m, 'C', () => triColours(m.F, m.nt));
  const plain = new Float32Array(3 * nt);
  for (let t = 0; t < nt; t++) for (let k = 0; k < 3; k++) plain[3 * t + k] = LOOK.part[k] / 255;
  const pcPlain = put(rt, plain);
  const pcl = alloc(rt, CLB * Math.ceil(nt / CL));
  X.raster_clusters(pv, pt, pn, pc, nv, nt, put(rt, m.triClosed), pcl);
  // contiguous triangle ranges (whole clusters), one per thread; their order is the draw order
  const ncl = Math.ceil(nt / CL);
  const ranges = [...Array(nw)].map((_, i) => [Math.min(nt, CL * Math.floor(ncl * i / nw)), Math.min(nt, CL * Math.floor(ncl * (i + 1) / nw))]);
  // contiguous edge ranges with about the same number of segments each
  const ed = edges, ne = ed ? ed.ne : 0;
  const eranges = [...Array(nw)].map(() => [0, 0]), esegs = Array(nw).fill(0);
  if (ed) {
    const total = ed.words.reduce((s, _, i) => i % ed.EW === 1 ? s + Math.max(0, ed.words[i] - 1) : s, 0);
    let e = 0;
    for (let i = 0; i < nw; i++) {
      eranges[i][0] = e;
      for (let acc = 0; e < ne && (i === nw - 1 || acc < total / nw); e++) { const s = Math.max(0, ed.words[ed.EW * e + 1] - 1); acc += s; esegs[i] += s; }
      eranges[i][1] = e;
    }
  }
  const caches = ranges.map(() => { const p = alloc(rt, VTX * nv); u8(rt).fill(0, p, p + VTX * nv); return p; });
  const argBlock = (x, faces, hasEdges) => [x.pcam, pv, pt, pn, faces ? pc : pcPlain, nv, nt, pcl, x.pdesc, nw, x.frame, pnc, hasEdges ? ed.p : 0, hasEdges ? ed.w : 0, hasEdges ? ne : 0, hasEdges ? ed.np : 0, ...caches, ...ranges.flat(), ...eranges.flat()];
  return makeRenderer(rt, nw, m, {
    kind: 0, flags: 0, hasEdges: !!ed, esegs, recs: ranges.map(([a, b]) => RPT * (b - a) + 1), words: 16 + 5 * nw,
    argBlock, prepare: faces => { if (ed) edgeColours(rt, ed, faces); },
    // what `pick` reads: the one identity instance of the reordered mesh (edges in the same scaled coordinates)
    pickSource: () => pickSource({ ni: 1, tri0: new Uint32Array([0, nt]), part: null, face0: [0], M: [1, 0, 0, 0, 1, 0, 0, 0, 1], t: [0, 0, 0],
      parts: [{ T: m.T, F: m.F, P: m.P, org: m.org, sc: m.sc, perm: m.perm, vperm: m.vperm, edges: ed && ed.E ? { P: ed.P, E: ed.E } : null }] }),
  });
}

/**
 * the frame orchestration shared by the baked and the instanced renderer: the chunks' buffers (`src.recs`, `src.esegs`:
 * capacities per chunk), the argument block, the camera, binning on all threads and drawing. `src`: `kind` (0 baked, 1
 * instanced: which export bins), `flags` (extra `Cam.flags`), `hasEdges`, `argBlock(x, faces, edgesOn)` (`x`: pcam, pdesc,
 * frame), `prepare(faces)` (per frame, before the camera), `words` (the argument block's size). `m`: lo, hi, anyClosed, chord.
 */
function makeRenderer(rt, nw, m, src) {
  const X = rt.X;
  const REC = X.raster_sizes(1), SEG = X.raster_sizes(5), DESC = X.raster_sizes(7), RPT0 = X.raster_sizes(4);
  // `Bins::need` / `sneed` carry this bit when the records / segments did not fit their array (the count is in the low bits)
  const OVER = 0x80000000;
  const TW = X.raster_sizes(8), TH = X.raster_sizes(9);
  const bin = (parg, i) => src.kind ? X.raster_scene_bin(parg, i) : X.raster_bin(parg, i);
  const pcam = alloc(rt, CAM_BYTES), pdesc = alloc(rt, 4 * DESC * nw), parg = alloc(rt, 4 * src.words);
  // per chunk: triangle records, tile starts and list; segments, tile starts and list. The record and segment arrays start at
  // what a frame normally needs (a record per triangle, a quarter of the segments; `src.recs` and `src.esegs` are the worst
  // cases) and, like the lists, grow when a frame needs more.
  const chunk = src.recs.map((n, i) => { const rcap = Math.ceil(n / RPT0), scap = (src.esegs[i] >> 2) + 64; return { rec: alloc(rt, REC * rcap), rcap, start: 0, list: 0, np: 0, seg: alloc(rt, SEG * scap), nseg: scap, sstart: 0, slist: 0, snp: 0 }; });
  let ntiles = 0, frame = 0, cap = 0, frameNo = 0, keep = false;
  const setDesc = () => { const U = u32(rt); chunk.forEach((c, i) => U.set([c.rec, c.start, c.list, c.np, 0, c.rcap, c.seg, c.sstart, c.slist, c.snp, 0, c.nseg], pdesc / 4 + DESC * i)); };
  const growList = (c, n) => { c.np = n; c.list = alloc(rt, 4 * n); };
  const growSegList = (c, n) => { c.snp = n; c.slist = alloc(rt, 4 * n); };
  const growRec = (c, i, n) => { c.rcap = Math.max(n, Math.min(src.recs[i], n + (n >> 1))); c.rec = alloc(rt, REC * c.rcap); };
  const growSeg = (c, i, n) => { c.nseg = Math.max(n, Math.min(src.esegs[i] + 1, n + (n >> 1))); c.seg = alloc(rt, SEG * c.nseg); };
  chunk.forEach((c, i) => { growList(c, 4 * c.rcap + 1024); growSegList(c, 2 * c.nseg + 1024); });
  const ctl = () => new Int32Array(rt.mem.buffer, rt.ctl, 16);
  const main = stripes ? { ctx: stripes[0].getContext('2d', ctxOpts), img: null } : null;
  // per tile, 1 when its pixels are the plain background of the last frame (see `kcore::raster::Frame::clean`): zeroed when the size,
  // the buffer or the background changes
  let clean = 0, cleanCap = 0, cleanKey = '', fw = 0, fh = 0;
  const cleanFlags = (w, h) => {
    const nt2 = Math.ceil(w / TW) * Math.ceil(h / TH), key = `${w}x${h}:${frame}:${keep}:${LOOK.bgTop}:${LOOK.bgBottom}`;
    if (nt2 > cleanCap) { clean = alloc(rt, nt2); cleanCap = nt2; cleanKey = ''; }
    if (key !== cleanKey) { u8(rt).fill(0, clean, clean + nt2); cleanKey = key; }
    return clean;
  };

  // wait without spinning (a spinning thread competes with the workers for cores)
  async function until(c, k, n) {
    for (let v; (v = Atomics.load(c, k)) < n;) {
      const r = Atomics.waitAsync(c, k, v);
      if (r.async) await r.value;
    }
  }
  const argBlock = (faces, hasEdges) => src.argBlock({ pcam, pdesc, frame }, faces, hasEdges);
  // the arrays a frame outgrew (their needs are in the descriptors after binning; a frame whose records or segments did not
  // fit has no lists): grown here
  function overflow() {
    const D = u32(rt);
    let any = false;
    chunk.forEach((c, i) => {
      const need = D[pdesc / 4 + DESC * i + 4], sneed = D[pdesc / 4 + DESC * i + 10];
      if (need & OVER) { growRec(c, i, need & ~OVER); any = true; } else if (need > c.np) { growList(c, need + (need >> 2)); any = true; }
      if (sneed & OVER) { growSeg(c, i, sneed & ~OVER); any = true; } else if (sneed > c.snp) { growSegList(c, sneed + (sneed >> 2)); any = true; }
    });
    return any;
  }
  // one frame on all threads; false when a list overflowed (grown here: the caller renders again)
  async function run(faces, hasEdges) {
    setDesc();
    u32(rt).set(argBlock(faces, hasEdges), parg / 4);
    const c = ctl();
    Atomics.store(c, 4, 0); // next tile
    Atomics.store(c, 5, src.kind); // which export bins
    Atomics.store(c, 6, 0); // threads done drawing (presenting)
    Atomics.store(c, 8, cleanFlags(fw, fh)); Atomics.store(c, 9, fw); Atomics.store(c, 10, Math.ceil(fh / nw)); Atomics.store(c, 11, fh); // tile flags, frame size and stripe rows for the threads
    if (nw > 1) {
      Atomics.store(c, 1, parg); Atomics.store(c, 2, 0); Atomics.store(c, 3, 0);
      Atomics.add(c, 0, 1); Atomics.notify(c, 0);
    }
    bin(parg, 0);
    if (nw > 1) {
      Atomics.add(c, 2, 1); Atomics.notify(c, 2);
      await until(c, 2, nw);
    }
    const bad = overflow();
    if (!bad) {
      X.raster_draw(pcam, pdesc, nw, frame, rt.ctl + 16, Atomics.load(c, 8));
      if (stripes) {
        // the stripe of this thread (the first) once every thread has drawn
        if (nw > 1) { Atomics.add(c, 6, 1); Atomics.notify(c, 6); await until(c, 6, nw); }
        const W = fw, sh = Math.min(fh, Math.ceil(fh / nw));
        stripes.forEach((cv, k) => { const d = k < nw && k * Math.ceil(fh / nw) < fh ? 'block' : 'none'; if (cv.style.display !== d) cv.style.display = d; });
        const cv0 = stripes[0];
        if (cv0.width !== W || cv0.height !== sh) { cv0.width = W; cv0.height = sh; main.img = null; }
        main.img ||= new ImageData(W, sh);
        main.img.data.set(new Uint8Array(rt.mem.buffer, frame, 4 * W * sh));
        main.ctx.putImageData(main.img, 0, 0);
      }
    }
    if (nw > 1) await until(c, 3, nw - 1);
    return !bad;
  }

  function setCam(cam, w, h, opts) {
    const r = cam.r, tr = cam.t;
    // back faces are hidden by front faces only when the eye is outside the (closed) model's bounding box
    const e = [-(r[0] * tr[0] + r[3] * tr[1] + r[6] * tr[2]), -(r[1] * tr[0] + r[4] * tr[1] + r[7] * tr[2]), -(r[2] * tr[0] + r[5] * tr[1] + r[8] * tr[2])];
    const inside = [0, 1, 2].every(k => e[k] >= m.lo[k] && e[k] <= m.hi[k]);
    const cull = m.anyClosed && !opts.twoSided && !inside;
    const dv = new DataView(rt.mem.buffer, pcam, CAM_BYTES);
    for (let i = 0; i < 9; i++) dv.setFloat64(8 * i, r[i], true);
    for (let i = 0; i < 3; i++) dv.setFloat64(72 + 8 * i, tr[i], true);
    dv.setFloat64(96, (h / 2) / cam.tanHalf, true);
    dv.setUint32(104, w, true); dv.setUint32(108, h, true);
    // flags: 1 cull, 2 edges, 8 keep depth and ids; 16, 32, 64 skip triangles, shading, edges (profiling); 128 keyed edges
    dv.setUint32(112, (cull ? 1 : 0) | (opts.edges && src.hasEdges ? 2 : 0) | (opts.keepDepth ? 8 : 0) | (opts.skip || 0) | src.flags, true);
    dv.setUint32(116, frameNo, true); dv.setUint32(120, Math.ceil(w / TW), true); dv.setUint32(124, Math.ceil(h / TH), true);
    // the look (kcore::raster::Look)
    const f = (o, ...x) => x.forEach((v, i) => dv.setFloat32(128 + o + 4 * i, v, true));
    const l = LOOK.light, ln = Math.hypot(...l);
    f(0, l[0] / ln, l[1] / ln, l[2] / ln, LOOK.ambient, LOOK.specular);
    dv.setUint32(148, LOOK.shininess, true);
    f(24, opts.bias ?? 2 * (m.chord || 0.002), SMOOTH_EDGES[opts.smooth ?? 'half']);
    f(32, ...LOOK.bgTop.map(x => x / 255), 0, ...LOOK.bgBottom.map(x => x / 255), 0, ...LOOK.edge.map(x => x / 255), 0);
    return opts.edges && src.hasEdges;
  }
  function prepareFrame(w, h, opts) {
    fw = w; fh = h;
    const nt2 = Math.ceil(w / TW) * Math.ceil(h / TH);
    if (nt2 > ntiles) { ntiles = nt2; for (const c of chunk) { c.start = alloc(rt, 4 * (nt2 + 1)); c.sstart = alloc(rt, 4 * (nt2 + 1)); } }
    keep = !!opts.keepDepth;
    const need = keep ? 12 * w * h : 4 * w * h;
    if (need > cap) { cap = need; frame = alloc(rt, cap); }
    src.prepare(opts.faces !== false && opts.faces !== 0);
  }

  async function render(cam, w, h, opts = {}) {
    prepareFrame(w, h, opts);
    const faces = opts.faces !== false && opts.faces !== 0;
    const t0 = performance.now();
    for (;;) {
      // a new frame number per attempt: every vertex cache entry is recomputed
      frameNo = (frameNo + 1) >>> 0 || 1;
      const hasEdges = setCam(cam, w, h, opts);
      if (await run(faces, hasEdges)) break;
    }
    const ms = performance.now() - t0;
    const n = w * h, buf = rt.mem.buffer;
    return { w, h, ms, color: new Uint32Array(buf, frame, n), depth: keep ? new Float32Array(buf, frame + 4 * n, n) : null, id: keep ? new Int32Array(buf, frame + 8 * n, n) : null };
  }

  /** the phases of a frame on this thread (ms): binning, triangles, shading, edges (by running with stages skipped) */
  async function profile(cam, w, h, opts = {}) {
    prepareFrame(w, h, opts);
    const faces = opts.faces !== false && opts.faces !== 0;
    const draw = async skip => {
      const t = performance.now();
      Atomics.store(ctl(), 4, 0);
      setCam(cam, w, h, { ...opts, skip });
      X.raster_draw(pcam, pdesc, nw, frame, rt.ctl + 16, cleanFlags(w, h));
      return performance.now() - t;
    };
    for (;;) {
      frameNo = (frameNo + 1) >>> 0 || 1;
      const hasEdges = setCam(cam, w, h, opts);
      setDesc();
      u32(rt).set(argBlock(faces, hasEdges), parg / 4);
      const t0 = performance.now();
      for (let i = 0; i < nw; i++) bin(parg, i);
      const binned = performance.now() - t0;
      if (overflow()) continue;
      const all = await draw(0), noEdges = await draw(64), tris = await draw(64 | 32);
      return { bin: binned, tris, shade: Math.max(0, noEdges - tris), edges: Math.max(0, all - noEdges) };
    }
  }
  let psrc = null;
  /** what is under pixel (x, y) of a frame this renderer made with `keepDepth` (and the same `cam`): see pick.js; null for background */
  const pick = (fr, cam, x, y, radius) => pickAt(psrc ||= src.pickSource(), cam, fr, x, y, radius);
  return { render, profile, pick, threads: nw };
}

/**
 * a renderer for the instanced scene of a prepared mesh (`m.scene`) at detail level `k`: each distinct part is in memory once;
 * every frame bins the instances in view (whole instances outside it are dropped by their part's bounding sphere), the instances
 * of the same part sharing the part's vertex cache. Same frames and options as `createRenderer`.
 */
export async function createInstRenderer(m, k, nthreads = 4) {
  const sc = m.scene, rt = await runtime(4);
  const nw = Math.max(1, Math.min(nthreads, rt.workers.length + 1));
  const X = rt.X;
  const VTX = X.raster_sizes(0), CLB = X.raster_sizes(2), CL = X.raster_sizes(3), RPT = X.raster_sizes(4), PART = X.raster_sizes(11), INST = X.raster_sizes(12), EW = X.raster_sizes(10);
  // the parts at this level: drawing order, uploaded, with their edges; vertex caches one after the other (nv + 1 entries each)
  const ptable = alloc(rt, PART * sc.np);
  let cacheEntries = 0, anyClosed = false;
  const info = sc.parts.map((p, pi) => {
    const L = p.levels[k], g = sc.built(k, pi);
    anyClosed ||= g.anyClosed;
    const r = reorder(rt, { nv: L.nv, nt: L.nt, P: g.P, org: g.org, sc: g.sc, T: L.T, F: L.F, N: g.N, C: null, NC: L.NC || null, triClosed: g.triClosed });
    const pv = putPos(rt, r.P, g.org, g.sc), pt = put(rt, r.T), pn = put(rt, r.N), pf = put(rt, r.F), pnc = r.NC ? put(rt, r.NC) : 0;
    const pcl = alloc(rt, CLB * Math.ceil(L.nt / CL));
    X.raster_part_clusters(pv, pt, pn, pnc, L.nv, L.nt, put(rt, r.triClosed), pcl);
    // the part's edges (points in the part's own coordinates; each edge's first face for the palette)
    const E = p.edges, ne = E ? E.ne : 0;
    let pep = 0, pw = 0, pef = 0, segs = 0;
    if (ne > 0) {
      const words = new Uint32Array(EW * ne), ef = new Uint32Array(ne);
      for (let e = 0; e < ne; e++) {
        words[EW * e] = E.E[6 * e]; words[EW * e + 1] = E.E[6 * e + 1]; words[EW * e + 2] = E.E[6 * e + 2];
        ef[e] = E.E[6 * e + 3]; segs += Math.max(0, E.E[6 * e + 1] - 1);
      }
      pep = put(rt, E.P); pw = put(rt, words); pef = put(rt, ef);
      X.raster_edge_bounds(pep, E.np, pw, ne);
    }
    X.raster_part_set(ptable, pi, pv, pt, pn, pf, pnc, pcl, L.nv, L.nt, pep, ne > 0 ? E.np : 0, pw, ne, pef, cacheEntries);
    const o = { nt: L.nt, segs, hasEdges: ne > 0, pick: { T: r.T, F: r.F, P: r.P, org: g.org, sc: g.sc, perm: r.perm, vperm: r.vperm, edges: E && ne > 0 ? { P: E.P, E: E.E } : null } };
    cacheEntries += L.nv + 1;
    return o;
  });
  // the instances in the model scaled to diagonal 2 about the origin: world = s (m p + t - centre)
  const pinst = alloc(rt, INST * sc.ni), idv = new DataView(rt.mem.buffer, pinst, INST * sc.ni);
  let tri0 = 0, anyEdges = false;
  const cost = new Float64Array(sc.ni);
  for (let i = 0; i < sc.ni; i++) {
    const o = INST * i, part = sc.inst.part[i], M = sc.inst.M, T = sc.inst.t;
    for (let q = 0; q < 9; q++) idv.setFloat64(o + 8 * q, sc.s * M[9 * i + q], true);
    for (let q = 0; q < 3; q++) idv.setFloat64(o + 72 + 8 * q, sc.s * (T[3 * i + q] - sc.c[q]), true);
    idv.setFloat64(o + 96, sc.s * sc.inst.scale[i], true);
    idv.setUint32(o + 104, part, true); idv.setUint32(o + 108, sc.inst.face0[i], true); idv.setUint32(o + 112, tri0, true); idv.setUint32(o + 116, 0, true);
    tri0 += info[part].nt;
    cost[i] = info[part].nt + info[part].segs;
    anyEdges ||= info[part].hasEdges;
  }
  // the instances dealt to the chunks: heaviest first, each to the chunk with the least so far; ascending within a chunk
  const mine = [...Array(nw)].map(() => []), load = new Float64Array(nw);
  for (const i of [...Array(sc.ni).keys()].sort((a, b) => cost[b] - cost[a] || a - b)) {
    let c = 0;
    for (let q = 1; q < nw; q++) if (load[q] < load[c]) c = q;
    load[c] += cost[i]; mine[c].push(i);
  }
  const pmine = alloc(rt, 8 * nw), mineWords = [];
  mine.forEach(l => { l.sort((a, b) => a - b); mineWords.push(put(rt, Uint32Array.from(l)), l.length); });
  u32(rt).set(mineWords, pmine / 4);
  const pcaches = alloc(rt, 4 * nw);
  u32(rt).set([...Array(nw)].map(() => { const p = alloc(rt, VTX * cacheEntries); u8(rt).fill(0, p, p + VTX * cacheEntries); return p; }), pcaches / 4);
  // the palettes (two words per face: triangle colour, edge colour): per-face colours, or the part colour
  const nf = sc.nfaces, hues = new Float32Array(3 * nf), plain = new Float32Array(3 * nf);
  const palF = alloc(rt, 8 * nf), palP = alloc(rt, 8 * nf), U = u32(rt), part = pack(LOOK.part.map(x => x / 255));
  for (let g = 0; g < nf; g++) { hues.set(hue(g), 3 * g); for (let q = 0; q < 3; q++) plain[3 * g + q] = LOOK.part[q] / 255; }
  X.raster_palette(put(rt, hues), nf, palF); X.raster_palette(put(rt, plain), nf, palP);
  for (let g = 0; g < nf; g++) { U[palF / 4 + 2 * g + 1] = pack(hue(g)); U[palP / 4 + 2 * g + 1] = part; }
  const sum = f => mine.map(l => l.reduce((s, i) => s + f(info[sc.inst.part[i]]), 0));
  const trisOf = sum(p => p.nt), segsOf = sum(p => p.segs);
  const argBlock = (x, faces) => [x.pcam, ptable, pinst, faces ? palF : palP, 2 * nf, pmine, pcaches, cacheEntries, x.pdesc, nw, x.frame, sc.np, sc.ni];
  // the culling decisions of `setCam` need the placed model's box and whether any shell is closed
  return makeRenderer(rt, nw, { lo: m.lo, hi: m.hi, chord: m.chord, anyClosed }, {
    kind: 1, flags: 128, hasEdges: anyEdges, esegs: segsOf, recs: trisOf.map(n => RPT * n + 1), words: 16,
    argBlock, prepare: () => {},
    // what `pick` reads: the instances in the order the renderer numbers their triangles
    pickSource: () => {
      const ni = sc.ni, tri0 = new Uint32Array(ni + 1), M = new Float64Array(9 * ni), t = new Float64Array(3 * ni);
      for (let i = 0; i < ni; i++) {
        tri0[i + 1] = tri0[i] + info[sc.inst.part[i]].nt;
        for (let q = 0; q < 9; q++) M[9 * i + q] = sc.s * sc.inst.M[9 * i + q];
        for (let q = 0; q < 3; q++) t[3 * i + q] = sc.s * (sc.inst.t[3 * i + q] - sc.c[q]);
      }
      return pickSource({ ni, tri0, part: sc.inst.part, face0: sc.inst.face0, M, t, parts: info.map(o => o.pick) });
    },
  });
}

/**
 * a renderer over a mesh's detail levels: each frame draws the level `pickLevel` chooses (renderers per level are
 * made on first use); the frame reports the level drawn. Every level draws the full mesh's B-rep edges. A mesh from an
 * instanced file (`m.scene`) is drawn from its parts and instances.
 */
export async function createLodRenderer(m, nthreads = 4, px = 1) {
  const rs = new Map();
  let edges = null;
  const get = async k => {
    if (!rs.has(k)) {
      // an instanced file draws from its parts (no placed mesh is built); else the placed mesh
      if (m.scene) rs.set(k, await createInstRenderer(m, k, nthreads));
      else {
        if (!edges && m.edges) edges = loadEdges(await runtime(4), m.edges);
        rs.set(k, await createRenderer(m.levels[k], nthreads, edges));
      }
    }
    return rs.get(k);
  };
  const r0 = await get(0);
  return {
    threads: r0.threads,
    async render(cam, w, h, opts = {}) {
      const k = opts.level ?? pickLevel(m, cam, h, opts.px ?? px);
      const fr = await (await get(k)).render(cam, w, h, opts);
      return { ...fr, level: k, nt: m.levels[k].nt };
    },
    /** what is under pixel (x, y) of a frame from `render` with `keepDepth` (the id buffer is of the frame's level) */
    pick(fr, cam, x, y, radius) { return rs.get(fr.level).pick(fr, cam, x, y, radius); },
    async profile(cam, w, h, opts = {}) {
      const k = opts.level ?? pickLevel(m, cam, h, opts.px ?? px);
      return { ...(await (await get(k)).profile(cam, w, h, opts)), level: k, nt: m.levels[k].nt };
    },
  };
}
