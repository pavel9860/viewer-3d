import { LOOK, SMOOTH_EDGES } from './look.js';

// CPU renderer for kernel meshes (used when WebGL is unavailable, and as the tested reference path).
//
// The rasterizer is kcore::raster (Rust, compiled into k.wasm): exact 1/16-pixel coverage with a top-left rule, 1/z
// depth, near-plane clipping, back faces culled on closed meshes. Sort-middle over workers in shared memory: each
// worker bins a contiguous range of triangles to screen bands, then draws its own interleaved bands from every
// range in triangle order. The frame is bit-identical for any number of workers; without cross-origin isolation it
// runs on the calling thread.

/**
 * parse a `brep mesh --out` file (format in meshio/src/mesh_file.rs; an instanced file: meshio/src/inst_file.rs), scaled so the full mesh's box has diagonal 2 and
 * centre 0. Returns the mesh with `chord` and `levels`: the mesh itself (err 0), then each coarser level with `err`,
 * its measured deviation from the mesh; lengths in the same scaled units. Optional sections after the levels (format
 * in meshio/src/mesh_file.rs) give `NC` on every level (Int16Array, snorm x3 per triangle corner: the exact outward
 * surface normals) and `m.edges` (`P` Float32Array of scaled points, `E` Uint32Array with six words per edge: first
 * point, point count, kind (0 sharp, 1 smooth, 2 boundary), face a, face b (0xFFFFFFFF none), B-rep edge id), absent
 * when the file has none.
 */
export function prepare(buffer, { lazy = false } = {}) {
  const dv = new DataView(buffer);
  // an instanced file (meshio/src/inst_file.rs) starts with its tag; a mesh file with a vertex count that cannot be this
  if (buffer.byteLength >= 8 && dv.getUint32(0, true) === 0x534e494b) return prepareInstanced(buffer);
  const block = off => {
    const nv = dv.getUint32(off, true), nt = dv.getUint32(off + 4, true), p = off + 8;
    return { nv, nt, P: new Float32Array(buffer.slice(p, p + nv * 12)), T: new Uint32Array(buffer.slice(p + nv * 12, p + nv * 12 + nt * 12)), F: new Uint32Array(buffer.slice(p + nv * 12 + nt * 12, p + nv * 12 + nt * 16)), end: p + nv * 12 + nt * 16 };
  };
  const b0 = block(0);
  const [lo, hi] = bbox(b0.P, b0.nv);
  const c = [0, 1, 2].map(k => (lo[k] + hi[k]) / 2), s = 2 / (Math.hypot(hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]) || 1);
  const m = build(b0, c, s);
  m.err = 0; m.levels = [m];
  // the levels' blocks (offset, error); built at once, or by `m.buildLevels()` when `lazy` (the first frame needs only the mesh)
  const lv = [];
  let off = b0.end;
  if (off + 12 <= buffer.byteLength && String.fromCharCode(...new Uint8Array(buffer, off, 4)) === 'LODS') {
    m.chord = dv.getFloat32(off + 4, true) * s;
    const n = dv.getUint32(off + 8, true);
    off += 12;
    for (let i = 0; i < n; i++) {
      lv.push({ err: dv.getFloat32(off, true) * s, at: off + 4 });
      off += 4 + 8 + dv.getUint32(off + 4, true) * 12 + dv.getUint32(off + 8, true) * 16;
    }
  }
  // sections: tag, byte length, payload; NC of the mesh and each level are consecutive in NRML
  let nrm = -1;
  while (off + 8 <= buffer.byteLength) {
    const tag = String.fromCharCode(...new Uint8Array(buffer, off, 4)), len = dv.getUint32(off + 4, true), p = off + 8;
    if (tag === 'NRML') nrm = p;
    else if (tag === 'TREE') m.tree = JSON.parse(new TextDecoder().decode(new Uint8Array(buffer, p, len)));
    else if (tag === 'EDGE') {
      const np = dv.getUint32(p, true), ne = dv.getUint32(p + 4, true), q = p + 8 + np * 12;
      const P = new Float32Array(buffer.slice(p + 8, q));
      for (let i = 0; i < np; i++) for (let k = 0; k < 3; k++) P[3 * i + k] = (P[3 * i + k] - c[k]) * s;
      m.edges = { np, ne, P, E: new Uint32Array(buffer.slice(q, q + ne * 24)) };
    }
    off = p + len;
  }
  if (nrm >= 0) m.NC = new Int16Array(buffer.slice(nrm, nrm + m.nt * 18));
  let built = false;
  m.buildLevels = () => {
    if (built) return;
    built = true;
    let q = nrm + m.nt * 18;
    for (const { err, at } of lv) {
      const l = Object.assign(build(block(at), c, s), { err, chord: m.chord });
      if (nrm >= 0) { l.NC = new Int16Array(buffer.slice(q, q + l.nt * 18)); q += l.nt * 18; }
      m.levels.push(l);
    }
  };
  if (!lazy) m.buildLevels();
  return m;
}

/**
 * parse an instanced mesh file (`KINS`, format in meshio/src/inst_file.rs): each distinct part once with its detail levels and edges,
 * and the instances. Returns the same kind of mesh object as `prepare` (scaled so the placed model's box has diagonal 2 and
 * centre 0), whose triangle, vertex and edge columns are built from the instances only when something reads them (the WebGL
 * viewer, picking): `m.scene` holds the parts for the CPU renderer, which draws from them without building the placed mesh.
 */
function prepareInstanced(buffer) {
  const dv = new DataView(buffer), u32 = o => dv.getUint32(o, true), f32 = o => dv.getFloat32(o, true), f64 = o => dv.getFloat64(o, true);
  if (u32(4) !== 1) throw new Error(`unsupported instanced file version ${u32(4)}`);
  const np = u32(8), ni = u32(12), nl = u32(16), nfaces = u32(20), chord = f32(24);
  const lo = [f64(28), f64(36), f64(44)], hi = [f64(52), f64(60), f64(68)];
  const c = [0, 1, 2].map(k => (lo[k] + hi[k]) / 2), s = 2 / (Math.hypot(hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]) || 1);
  // the blocks of every level and part, then the sections
  let off = 76;
  const errs = [], blocks = [];
  for (let l = 0; l < nl; l++) {
    errs.push(f32(off) * s); off += 4;
    blocks.push([...Array(np).keys()].map(() => {
      const nv = u32(off), nt = u32(off + 4), at = off + 8;
      off = at + nv * 12 + nt * 16;
      return { nv, nt, at };
    }));
  }
  let instAt = -1, nrm = -1, edgeAt = -1, tree;
  while (off + 8 <= buffer.byteLength) {
    const tag = String.fromCharCode(...new Uint8Array(buffer, off, 4)), len = u32(off + 4), p = off + 8;
    if (tag === 'INST') instAt = p;
    else if (tag === 'NRML') nrm = p;
    else if (tag === 'EDGE') edgeAt = p;
    else if (tag === 'TREE') tree = JSON.parse(new TextDecoder().decode(new Uint8Array(buffer, p, len)));
    off = p + len;
  }
  if (instAt < 0) throw new Error('instanced file without instances');
  const inst = { part: new Uint32Array(ni), face0: new Uint32Array(ni), M: new Float64Array(9 * ni), t: new Float64Array(3 * ni), scale: new Float64Array(ni) };
  for (let i = 0; i < ni; i++) {
    const o = instAt + 104 * i;
    inst.part[i] = u32(o); inst.face0[i] = u32(o + 4);
    for (let k = 0; k < 9; k++) inst.M[9 * i + k] = f64(o + 8 + 8 * k);
    for (let k = 0; k < 3; k++) inst.t[3 * i + k] = f64(o + 80 + 8 * k);
    inst.scale[i] = Math.hypot(inst.M[9 * i], inst.M[9 * i + 3], inst.M[9 * i + 6]);
    if (inst.part[i] >= np) throw new Error(`instance ${i} places part ${inst.part[i]} of ${np}`);
  }
  // the parts' columns per level (corner normals: levels one after the other, each its parts)
  const parts = [...Array(np).keys()].map(() => ({ levels: [], edges: null }));
  let q = nrm;
  for (let l = 0; l < nl; l++) for (let p = 0; p < np; p++) {
    const { nv, nt, at } = blocks[l][p];
    const L = { nv, nt, P: new Float32Array(buffer.slice(at, at + nv * 12)), T: new Uint32Array(buffer.slice(at + nv * 12, at + nv * 12 + nt * 12)), F: new Uint32Array(buffer.slice(at + nv * 12 + nt * 12, at + nv * 12 + nt * 16)) };
    if (nrm >= 0) { L.NC = new Int16Array(buffer.slice(q, q + nt * 18)); q += nt * 18; }
    parts[p].levels.push(L);
  }
  if (edgeAt >= 0) {
    let o = edgeAt;
    for (const part of parts) {
      const npt = u32(o), ne = u32(o + 4), e = o + 8 + npt * 12;
      part.edges = { np: npt, ne, P: new Float32Array(buffer.slice(o + 8, e)), E: new Uint32Array(buffer.slice(e, e + ne * 24)) };
      o = e + ne * 24;
    }
  }
  // the geometry of a part at a level (positions as they are, normals, closed shells), kept once
  const cache = new Map();
  const built = (k, p) => {
    const key = k * np + p;
    if (!cache.has(key)) { const L = parts[p].levels[k]; cache.set(key, build(L, [0, 0, 0], 1, false)); }
    return cache.get(key);
  };
  const scene = { np, ni, nl, nfaces, c, s, errs, parts, inst, built };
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
  // the B-rep edges of the placed model (the same polylines for every level), built when read
  let ed;
  Object.defineProperty(m, 'edges', { configurable: true, enumerable: true, get() { return ed || (parts.some(p => p.edges) ? (ed = expandEdges(scene)) : undefined); } });
  for (let k = 1; k < nl; k++) { const l = level(k); l.edges = undefined; Object.defineProperty(l, 'edges', { get: () => m.edges }); m.levels.push(l); }
  m.buildLevels = () => {};
  return m;
}

/** define the placed columns of `o` (the fields `build` returns, and `NC`) as getters that build them from `make()` when first read */
function lazyBaked(o, make) {
  const keys = ['V', 'T', 'F', 'N', 'C', 'closed', 'triClosed', 'anyClosed', 'NC'];
  let done = null;
  const materialize = () => {
    if (!done) done = make();
    for (const k of keys) if (k !== 'anyClosed') Object.defineProperty(o, k, { value: done[k], writable: true, configurable: true, enumerable: true });
  };
  for (const k of keys) {
    if (k === 'anyClosed') continue;
    Object.defineProperty(o, k, { configurable: true, enumerable: true, get() { materialize(); return o[k]; }, set(v) { materialize(); o[k] = v; } });
  }
}

/** the placed mesh of detail level `k` as the baked file has it: positions rounded to f32, corner normals rotated and quantized again */
function expandLevel(sc, k) {
  const { parts, inst, ni } = sc;
  let nv = 0, nt = 0;
  for (let i = 0; i < ni; i++) { const L = parts[inst.part[i]].levels[k]; nv += L.nv; nt += L.nt; }
  const hasNC = parts.every(p => p.levels[k].NC);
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
      for (let j = 0; j < 3 * L.nt * 3; j += 3) {
        const n = [L.NC[j] / 32767, L.NC[j + 1] / 32767, L.NC[j + 2] / 32767];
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

function bbox(P, n) {
  const lo = [Infinity, Infinity, Infinity], hi = [-Infinity, -Infinity, -Infinity];
  for (let i = 0; i < n; i++) for (let k = 0; k < 3; k++) { const x = P[3 * i + k]; if (x < lo[k]) lo[k] = x; if (x > hi[k]) hi[k] = x; }
  return [lo, hi];
}

function build({ nv, nt, P, T, F }, c, s, colours = true) {
  const V = new Float64Array(nv * 3);
  for (let i = 0; i < nv; i++) for (let k = 0; k < 3; k++) V[3 * i + k] = (P[3 * i + k] - c[k]) * s;
  // world normals and face colours per triangle
  const N = new Float64Array(nt * 3), C = colours ? new Float32Array(nt * 3) : null;
  for (let t = 0; t < nt; t++) {
    const a = 3 * T[3 * t], b = 3 * T[3 * t + 1], d = 3 * T[3 * t + 2];
    const ux = V[b] - V[a], uy = V[b + 1] - V[a + 1], uz = V[b + 2] - V[a + 2], wx = V[d] - V[a], wy = V[d + 1] - V[a + 1], wz = V[d + 2] - V[a + 2];
    const nx = uy * wz - uz * wy, ny = uz * wx - ux * wz, nz = ux * wy - uy * wx, l = Math.hypot(nx, ny, nz) || 1;
    N[3 * t] = nx / l; N[3 * t + 1] = ny / l; N[3 * t + 2] = nz / l;
    if (colours) C.set(hue(F[t]), 3 * t);
  }
  // closed shells (every directed edge has its reverse, within the shell): back faces of their triangles can be skipped
  const parent = new Int32Array(nt);
  for (let t = 0; t < nt; t++) parent[t] = t;
  const find = t => { while (parent[t] !== t) { parent[t] = parent[parent[t]]; t = parent[t]; } return t; };
  const dir = new Map(), bad = new Uint8Array(nt);
  for (let t = 0; t < nt; t++) for (let k = 0; k < 3; k++) {
    const a = T[3 * t + k], b = T[3 * t + (k + 1) % 3], key = a * nv + b, rev = b * nv + a, o = dir.get(rev);
    if (o !== undefined) { dir.delete(rev); parent[find(t)] = find(o); }
    else if (dir.has(key)) { bad[t] = 1; bad[dir.get(key)] = 1; } else dir.set(key, t);
  }
  for (const t of dir.values()) bad[t] = 1;
  const openRoot = new Uint8Array(nt), triClosed = new Uint8Array(nt);
  for (let t = 0; t < nt; t++) if (bad[t]) openRoot[find(t)] = 1;
  let allClosed = true;
  for (let t = 0; t < nt; t++) { triClosed[t] = openRoot[find(t)] ? 0 : 1; if (!triClosed[t]) allClosed = false; }
  const [lo, hi] = bbox(V, nv);
  return { nv, nt, V, T, F, N, C, closed: allClosed, triClosed, anyClosed: triClosed.some(x => x), lo, hi };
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
    const ctl = new Int32Array(m.mem.buffer, m.ctl, 8);
    // the stripe of the frame this thread presents (an OffscreenCanvas of the page), if the page set one
    const cv = m.canvas, cx = cv && cv.getContext('2d', m.ctxOpts), img = cv && new ImageData(cv.width, cv.height);
    postMessage(0);
    let seen = Atomics.load(ctl, 0);
    const DESC = ${16};
    for (;;) {
      Atomics.wait(ctl, 0, seen);
      seen = Atomics.load(ctl, 0);
      const U = new Uint32Array(m.mem.buffer), a = Atomics.load(ctl, 1) >>> 2, nw = U[a + 9], i = m.index;
      if (i >= nw) continue;
      if (Atomics.load(ctl, 5)) X.raster_scene_bin(a << 2, i); else X.raster_bin(a << 2, i);
      Atomics.add(ctl, 2, 1); Atomics.notify(ctl, 2);
      for (let v; (v = Atomics.load(ctl, 2)) < nw;) Atomics.wait(ctl, 2, v);
      // a list overflowed: the calling thread grows it and starts the frame again
      let ok = 1;
      const d = U[a + 8] >>> 2;
      for (let k = 0; k < nw; k++) if (U[d + DESC * k + 4] > U[d + DESC * k + 3] || U[d + DESC * k + 10] > U[d + DESC * k + 9]) ok = 0;
      if (ok) {
        X.raster_draw(U[a], U[a + 8], nw, U[a + 10], m.ctl + 16);
        if (cv) {
          // every thread's tiles are in the frame: copy this thread's stripe out and put it on its canvas
          Atomics.add(ctl, 6, 1); Atomics.notify(ctl, 6);
          for (let v; (v = Atomics.load(ctl, 6)) < nw;) Atomics.wait(ctl, 6, v);
          img.data.set(new Uint8Array(m.mem.buffer, U[a + 10] + 4 * cv.width * cv.height * i, 4 * cv.width * cv.height));
          cx.putImageData(img, 0, 0);
        }
      }
      Atomics.add(ctl, 3, 1); Atomics.notify(ctl, 3);
    }
  };`;

let shared = null; // { mod, mem, X, workers, ctl, top }
// Stripes for presenting from the threads: one canvas per thread, stacked top to bottom, each w x h/threads. Call
// before the first renderer is made; frames then come out on the canvases (thread i copies and puts stripe i, in
// parallel), and `render` returns after all stripes are put.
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
  return { ne, np: ed.np, p: pp, w: pw, words: new Uint32Array(rt.mem.buffer.slice(pw, pw + 4 * EW * ne)), EW, face, plain, faces: null, E: ed.E };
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
 * sequentially) for a mesh `{ nv, nt, V, T, F, N, C, NC, triClosed }` (`C`, `NC` optional); returns the reordered columns and
 * `perm` / `vperm` (new -> old triangle / vertex index). The input is not changed.
 */
function reorder(rt, m) {
  const X = rt.X, { nv, nt } = m;
  const pv0 = put(rt, m.V), pt0 = put(rt, m.T), pf0 = put(rt, m.F), pk = alloc(rt, 16 * nt), pp = alloc(rt, 4 * nt);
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
  const old = new Uint32Array(rt.mem.buffer, pold, nv), V = new Float64Array(3 * nv);
  for (let i = 0; i < nv; i++) for (let j = 0; j < 3; j++) V[3 * i + j] = m.V[3 * old[i] + j];
  T.set(new Uint32Array(rt.mem.buffer, ptn, 3 * nt));
  return { T, F, N, C, V, NC, triClosed: TC, perm, vperm: old.slice() };
}

/**
 * a renderer for one mesh: `await createRenderer(m)`, then `await r.render(cam, w, h, opts)`.
 * Reorders m in place: triangles (T, N, C, F, NC) into the culling-friendly draw order (m.perm: new -> old index) and
 * vertices (V) by first use (m.vperm: new -> old index). `edges`: the mesh's B-rep edges as loaded by `loadEdges`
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
  if (!m.perm) Object.assign(m, reorder(rt, m));
  const pv = put(rt, m.V);
  const pt = put(rt, m.T), pn = put(rt, m.N), pc = put(rt, m.C), pnc = m.NC ? put(rt, m.NC) : 0;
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
  const ctl = () => new Int32Array(rt.mem.buffer, rt.ctl, 8);
  const main = stripes ? { ctx: stripes[0].getContext('2d', ctxOpts), img: new ImageData(stripes[0].width, stripes[0].height) } : null;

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
      X.raster_draw(pcam, pdesc, nw, frame, rt.ctl + 16);
      if (stripes && nw > 1) {
        // the stripe of this thread (the first) once every thread has drawn
        Atomics.add(c, 6, 1); Atomics.notify(c, 6);
        await until(c, 6, nw);
        const sh = stripes[0].height, W = stripes[0].width;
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
      X.raster_draw(pcam, pdesc, nw, frame, rt.ctl + 16);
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
  return { render, profile, threads: nw };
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
    const r = reorder(rt, { nv: L.nv, nt: L.nt, V: g.V, T: L.T, F: L.F, N: g.N, C: null, NC: L.NC || null, triClosed: g.triClosed });
    const pv = put(rt, r.V), pt = put(rt, r.T), pn = put(rt, r.N), pf = put(rt, r.F), pnc = r.NC ? put(rt, r.NC) : 0;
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
    const o = { nt: L.nt, segs, hasEdges: ne > 0 };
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
    async profile(cam, w, h, opts = {}) {
      const k = opts.level ?? pickLevel(m, cam, h, opts.px ?? px);
      return { ...(await (await get(k)).profile(cam, w, h, opts)), level: k, nt: m.levels[k].nt };
    },
  };
}
