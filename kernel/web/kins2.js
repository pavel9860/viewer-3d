// KINS v2 codecs and chunk decoder (format: kernel/KINS2.md). The encoders are meshio::kins2 (Rust) and cadcore kins2 (C++).
// QUANT_BITS and NORMAL_BITS are the declared quantization (user decision U3, provisional); files carry the values they were written with.
export const QUANT_BITS = 16, NORMAL_BITS = 12, NORMAL_SPLIT_DEG = 1, BLOCK = 64;

/** vertex codec: `n` u16 values per column, `cols` columns interleaved in `out` (n * cols); returns the bytes read */
export function readColumns(src, at, n, cols, out) {
  let p = at;
  for (let c = 0; c < cols; c++) {
    let prev = 0;
    for (let b = 0; b < n; b += BLOCK) {
      const m = Math.min(BLOCK, n - b), w = src[p++];
      if (w === 0) { for (let i = 0; i < m; i++) out[(b + i) * cols + c] = prev; continue; }
      let acc = 0, bits = 0;
      const mask = (1 << w) - 1;
      for (let i = 0; i < m; i++) {
        while (bits < w) { acc |= src[p++] << bits; bits += 8; }
        const z = acc & mask;
        acc >>>= w; bits -= w;
        prev = (prev + ((z >>> 1) ^ -(z & 1))) & 0xffff;
        out[(b + i) * cols + c] = prev;
      }
    }
  }
  return p - at;
}

/** the index codec: three varints per triangle, d = next - index (0: a new vertex) */
export function readIndices(src, at, nt, out) {
  let p = at, next = 0;
  for (let i = 0; i < 3 * nt; i++) {
    let d = src[p++];
    if (d & 0x80) { d &= 0x7f; for (let s = 7; ; s += 7) { const b = src[p++]; d |= (b & 0x7f) << s; if (!(b & 0x80)) break; } }
    out[i] = d === 0 ? next++ : next - d;
  }
  return p - at;
}

/** zigzag-delta varints, `n` values: the face id of each triangle, or an edge column ((x + 1) wraps so 0xFFFFFFFF is 0) */
export function readDeltas(src, at, n, out, plus1 = false) {
  let p = at, prev = 0;
  for (let i = 0; i < n; i++) {
    let z = src[p++];
    if (z & 0x80) { z &= 0x7f; for (let s = 7; ; s += 7) { const b = src[p++]; z |= (b & 0x7f) << s; if (!(b & 0x80)) break; } }
    prev = (prev + ((z >>> 1) ^ -(z & 1))) | 0;
    out[i] = plus1 ? (prev - 1) >>> 0 : prev >>> 0;
  }
  return p - at;
}

/** one chunk's payload (after its f32 error): the columns the renderer reads: P f32 xyz, T u32, F u32, NC i16 (9 per triangle) or null */
export const prof = {};
const tick = (k, t0) => { const t = performance.now(); prof[k] = (prof[k] || 0) + t - t0; return t; };
export function decodeChunk(src, at, nv, nt, box, qbits, nbits) {
  const dv = new DataView(src.buffer, src.byteOffset + at, 20);
  const len = [0, 1, 2, 3, 4].map(i => dv.getUint32(4 * i, true));
  let p = at + 20;
  let t0 = performance.now();
  const q = new Uint16Array(3 * nv);
  readColumns(src, p, nv, 3, q);
  p += len[0];
  t0 = tick('pos columns', t0);
  const P = new Float32Array(3 * nv), qm = (1 << qbits) - 1;
  const [lo, hi] = box, sc = [0, 1, 2].map(k => (hi[k] - lo[k]) / qm);
  for (let i = 0; i < nv; i++) for (let k = 0; k < 3; k++) P[3 * i + k] = lo[k] + q[3 * i + k] * sc[k];
  t0 = tick('pos dequant', t0);
  let nrm = null;
  if (len[1]) { nrm = new Uint16Array(2 * nv); readColumns(src, p, nv, 2, nrm); }
  p += len[1];
  t0 = tick('nrm columns', t0);
  const T = new Uint32Array(3 * nt);
  readIndices(src, p, nt, T);
  p += len[2];
  t0 = tick('indices', t0);
  const F = new Uint32Array(nt);
  readDeltas(src, p, nt, F);
  t0 = tick('face ids', t0);
  let NC = null;
  if (nrm) {
    // octahedral -> unit vector -> i16 snorm, once per vertex, then copied to the triangle corners
    const V = new Int16Array(3 * nv), m = (1 << nbits) - 1;
    for (let i = 0; i < nv; i++) {
      let u = nrm[2 * i] / m * 2 - 1, v = nrm[2 * i + 1] / m * 2 - 1;
      let x = u, y = v, z = 1 - Math.abs(u) - Math.abs(v);
      if (z < 0) { const ox = x; x = (1 - Math.abs(y)) * (ox >= 0 ? 1 : -1); y = (1 - Math.abs(ox)) * (y >= 0 ? 1 : -1); }
      const l = 32767 / (Math.hypot(x, y, z) || 1);
      V[3 * i] = Math.round(x * l); V[3 * i + 1] = Math.round(y * l); V[3 * i + 2] = Math.round(z * l);
    }
    NC = new Int16Array(9 * nt);
    for (let c = 0; c < 3 * nt; c++) { const v = 3 * T[c]; NC[3 * c] = V[v]; NC[3 * c + 1] = V[v + 1]; NC[3 * c + 2] = V[v + 2]; }
  }
  tick('oct+corners', t0);
  return { nv, nt, P, T, F, NC };
}

/** a part's EDGE section: P f32 xyz, E u32 x6 per edge (first point from the counts) */
export function decodeEdges(src, at, box, qbits) {
  const dv = new DataView(src.buffer, src.byteOffset + at, 8);
  const np = dv.getUint32(0, true), ne = dv.getUint32(4, true);
  let p = at + 8;
  const q = new Uint16Array(3 * np);
  p += readColumns(src, p, np, 3, q);
  const [lo, hi] = box, qm = (1 << qbits) - 1, sc = [0, 1, 2].map(k => (hi[k] - lo[k]) / qm);
  const P = new Float32Array(3 * np);
  for (let i = 0; i < np; i++) for (let k = 0; k < 3; k++) P[3 * i + k] = lo[k] + q[3 * i + k] * sc[k];
  const E = new Uint32Array(6 * ne), col = new Uint32Array(ne);
  for (const [k, plus1] of [[1, false], [2, false], [3, true], [4, true], [5, false]]) {
    p += readDeltas(src, p, ne, col, plus1);
    for (let e = 0; e < ne; e++) E[6 * e + k] = col[e];
  }
  let first = 0;
  for (let e = 0; e < ne; e++) { E[6 * e] = first; first += E[6 * e + 1]; }
  return { np, ne, P, E, bytes: p - at };
}

// ---- the same decoding in WASM (kcore::kins2 through k.wasm): the page's path; the JS functions above are the reference ----
const HEAP0 = 8 << 20;   // below this k.wasm keeps its stack and static data (as raster.js)
export async function loadWasm(bytes) {
  const mod = bytes instanceof WebAssembly.Module ? bytes : await WebAssembly.compile(bytes);
  const iso = typeof SharedArrayBuffer === 'function' && (typeof self === 'undefined' || self.crossOriginIsolated !== false);
  const mem = new WebAssembly.Memory({ initial: HEAP0 / 65536 + 16, maximum: 65536, shared: iso });
  const X = (await WebAssembly.instantiate(mod, { env: { memory: mem } })).exports;
  return { mem, X, top: HEAP0 };
}
function alloc(rt, bytes) {
  const p = rt.top; rt.top += Math.ceil(bytes / 64) * 64;
  if (rt.top > rt.mem.buffer.byteLength) rt.mem.grow(Math.ceil((rt.top - rt.mem.buffer.byteLength) / 65536));
  return p;
}
/** copy `bytes` into the module's memory (call `rt.top = mark` afterwards to free what a decode used) */
export function putBytes(rt, bytes) { const p = alloc(rt, bytes.length); new Uint8Array(rt.mem.buffer).set(bytes, p); return p; }
function putBox(rt, box) { const p = alloc(rt, 48); new Float64Array(rt.mem.buffer, p, 6).set([...box[0], ...box[1]]); return p; }
/** one chunk payload at `at` (in the module's memory, `len` bytes after the error) -> { nv, nt, P, T, F, NC } as the JS decodeChunk */
export function decodeChunkWasm(rt, at, len, nv, nt, box, qbits, nbits) {
  const X = rt.X, mark = rt.top, bx = putBox(rt, box);
  const sc = alloc(rt, 2 * X.kins2_scratch(nv)), p = alloc(rt, 12 * nv), t = alloc(rt, 12 * nt), f = alloc(rt, 4 * nt), nc = alloc(rt, 18 * nt);
  const t0 = performance.now();
  const r = X.kins2_chunk(at, len, nv, nt, bx, qbits, nbits, sc, p, t, f, nc);
  prof.wasmcall = (prof.wasmcall || 0) + performance.now() - t0;
  if (!r) { rt.top = mark; throw new Error('damaged KINS v2 chunk'); }
  const b = rt.mem.buffer;
  const out = { nv, nt, P: new Float32Array(b.slice(p, p + 12 * nv)), T: new Uint32Array(b.slice(t, t + 12 * nt)), F: new Uint32Array(b.slice(f, f + 4 * nt)), NC: r === 2 ? new Int16Array(b.slice(nc, nc + 18 * nt)) : null };
  rt.top = mark;
  return out;
}
export function decodeEdgesWasm(rt, at, len, box, qbits) {
  const X = rt.X, mark = rt.top, bx = putBox(rt, box), dv = new DataView(rt.mem.buffer, at, 8), np = dv.getUint32(0, true), ne = dv.getUint32(4, true);
  const sc = alloc(rt, 6 * np), col = alloc(rt, 4 * ne), p = alloc(rt, 12 * np), e = alloc(rt, 24 * ne);
  if (!X.kins2_edges(at, len, np, ne, bx, qbits, sc, col, p, e)) { rt.top = mark; throw new Error('damaged KINS v2 edges'); }
  const b = rt.mem.buffer, out = { np, ne, P: new Float32Array(b.slice(p, p + 12 * np)), E: new Uint32Array(b.slice(e, e + 24 * ne)) };
  rt.top = mark;
  return out;
}

/** a whole KINS v2 file: parts with their levels and edges (the columns of prepare's parsing step); `rt` from loadWasm decodes in WASM */
export function decodeFile(b, rt, maxLevel = Infinity) {
  const buffer = b.buffer.slice(b.byteOffset, b.byteOffset + b.byteLength), f = openFile(buffer), prev = decoder;
  decoder = rt || null;
  try {
    const parts = [...Array(f.np)].map((_, p) => ({ levels: [], edges: f.edges[p] ? null : null, box: f.box[p] }));
    for (let l = 0; l < f.nl && l <= maxLevel; l++) for (let p = 0; p < f.np; p++) parts[p].levels.push(readChunk(buffer, f, p, l));
    for (let p = 0; p < f.np; p++) if (f.edges[p]) parts[p].edges = readEdges(buffer, f, p);
    return { parts, header: f };
  } finally { decoder = prev; }
}

// ---- the file: table, and the chunks decoded on demand ----
const HEADER = 92, ENTRY = 32;
let decoder = null;   // the WASM decoder once `initDecoder` has run; until then (and in node) the JS reference decodes
/** load k.wasm for decoding (call once, before opening files in the page) */
export async function initDecoder(url = new URL('k.wasm', import.meta.url)) {
  if (!decoder) decoder = await loadWasm(await (await fetch(url)).arrayBuffer());
  return decoder;
}
/** use a decoder made by `loadWasm` (tests), or null for the JS reference */
export function setDecoder(rt) { decoder = rt; }

/**
 * read the header and the section table of a KINS v2 file (nothing is decoded): counts, the quantization, the placed model's box
 * `lo`, `hi`, and per section where it is. `chunk[level][part]`, `edges[part]`, `box[part]` and the whole-file sections `inst`,
 * `tree`, `colr` ({ at, len }).
 */
export function openFile(buffer) {
  if (buffer.byteLength < HEADER) throw new Error('not a KINS v2 file (too short)');
  const dv = new DataView(buffer), u32 = o => dv.getUint32(o, true), f32 = o => dv.getFloat32(o, true), f64 = o => dv.getFloat64(o, true);
  if (String.fromCharCode(...new Uint8Array(buffer, 0, 4)) !== 'KIN2') throw new Error('not a KINS v2 file (wrong tag)');
  if (u32(4) !== 2) throw new Error(`unsupported display file version ${u32(4)}`);
  const f = { np: u32(8), ni: u32(12), nl: u32(16), nfaces: u32(20), qbits: u32(24), nbits: u32(28), chord: f32(32),
    lo: [f64(36), f64(44), f64(52)], hi: [f64(60), f64(68), f64(76)], chunk: [], edges: [], box: [], inst: null, tree: null, colr: null };
  const n = u32(84);
  if (HEADER + ENTRY * n > buffer.byteLength) throw new Error('damaged KINS v2 file (table outside the file)');
  for (let l = 0; l < f.nl; l++) f.chunk.push(new Array(f.np).fill(null));
  for (let i = 0; i < n; i++) {
    const o = HEADER + ENTRY * i, tag = String.fromCharCode(...new Uint8Array(buffer, o, 4)), part = u32(o + 4), level = u32(o + 8), at = u32(o + 12), len = u32(o + 16);
    if (at + len > buffer.byteLength) throw new Error(`damaged KINS v2 file (section ${tag} outside the file)`);
    if (tag === 'PBOX' && part < f.np) f.box[part] = [[f64(at), f64(at + 8), f64(at + 16)], [f64(at + 24), f64(at + 32), f64(at + 40)]];
    else if (tag === 'CHNK' && part < f.np && level < f.nl) f.chunk[level][part] = { at, len, nv: u32(o + 20), nt: u32(o + 24), err: f32(at), normals: u32(at + 8) > 0 };
    else if (tag === 'EDGE' && part < f.np) f.edges[part] = { at, len, ne: u32(at + 4) };
    else if (tag === 'INST') f.inst = { at, len };
    else if (tag === 'TREE') f.tree = { at, len };
    else if (tag === 'COLR') f.colr = { at, len };
  }
  for (let p = 0; p < f.np; p++) if (!f.box[p]) throw new Error('damaged KINS v2 file (part without a box)');
  for (const lv of f.chunk) if (lv.some(c => !c)) throw new Error('damaged KINS v2 file (missing chunk)');
  // what has been decoded so far (the streaming test reads it): `decoded` counts the full-mesh chunks and the edges (`total` of them),
  // `coarse` the coarser levels' chunks
  f.stats = { total: f.np + f.edges.filter(Boolean).length, decoded: 0, coarse: 0, log: [] };
  return f;
}

/** one chunk of the file, decoded now: { nv, nt, err, P, T, F, NC } (NC null without normals); the part's box applies */
export function readChunk(buffer, f, part, level) {
  const c = f.chunk[level][part], src = new Uint8Array(buffer, c.at, c.len);
  f.stats[level ? 'coarse' : 'decoded']++; f.stats.log.push({ t: performance.now(), part, level });
  let r;
  if (decoder) {
    const mark = decoder.top, at = putBytes(decoder, src);
    try { r = decodeChunkWasm(decoder, at + 4, c.len - 4, c.nv, c.nt, f.box[part], f.qbits, f.nbits); } finally { decoder.top = mark; }
  } else r = decodeChunk(src, 4, c.nv, c.nt, f.box[part], f.qbits, f.nbits);
  r.err = c.err;
  return r;
}

/** a part's edges, decoded now: { np, ne, P, E } (E: six words per edge) */
export function readEdges(buffer, f, part) {
  const e = f.edges[part], src = new Uint8Array(buffer, e.at, e.len);
  f.stats.decoded++; f.stats.log.push({ t: performance.now(), part, level: -1 });
  if (decoder) {
    const mark = decoder.top, at = putBytes(decoder, src);
    try { return decodeEdgesWasm(decoder, at, e.len, f.box[part], f.qbits); } finally { decoder.top = mark; }
  }
  return decodeEdges(src, 0, f.box[part], f.qbits);
}

/** the instances: part, face0, 3x3 rows and translation, as arrays */
export function readInstances(buffer, f) {
  const dv = new DataView(buffer), at = f.inst.at, n = f.ni;
  if (f.inst.len < 104 * n) throw new Error('damaged KINS v2 file (instances)');
  const inst = { part: new Uint32Array(n), face0: new Uint32Array(n), M: new Float64Array(9 * n), t: new Float64Array(3 * n), scale: new Float64Array(n) };
  for (let i = 0; i < n; i++) {
    const o = at + 104 * i;
    inst.part[i] = dv.getUint32(o, true); inst.face0[i] = dv.getUint32(o + 4, true);
    for (let k = 0; k < 9; k++) inst.M[9 * i + k] = dv.getFloat64(o + 8 + 8 * k, true);
    for (let k = 0; k < 3; k++) inst.t[3 * i + k] = dv.getFloat64(o + 80 + 8 * k, true);
    inst.scale[i] = Math.hypot(inst.M[9 * i], inst.M[9 * i + 3], inst.M[9 * i + 6]);
    if (inst.part[i] >= f.np) throw new Error(`instance ${i} places part ${inst.part[i]} of ${f.np}`);
  }
  return inst;
}

/** the instance tree (parsed JSON) or undefined */
export const readTree = (buffer, f) => (f.tree && f.tree.len ? JSON.parse(new TextDecoder().decode(new Uint8Array(buffer, f.tree.at, f.tree.len))) : undefined);

/** the face colours the file states (r | g << 8 | b << 16 | alpha << 24 per face id of the placed model, alpha 0: none) or null */
export function readColors(buffer, f) {
  if (!f.colr || f.colr.len < 4) return null;
  const dv = new DataView(buffer), n = Math.min(dv.getUint32(f.colr.at, true), (f.colr.len - 4) >> 2), out = new Uint32Array(n);
  for (let i = 0; i < n; i++) out[i] = dv.getUint32(f.colr.at + 4 + 4 * i, true);
  return out.some(x => x >>> 24) ? out : null;
}
