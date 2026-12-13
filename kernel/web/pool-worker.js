// Worker of the shared pool (see pool.js). Modules are instantiated on first use: kbrep over the pool's shared memory
// (own stack and TLS per worker), cadcore as its own Emscripten module.
const STACK = 2 << 20;
let port, kx, cad, cfg;
async function setup() {
  if (typeof self !== 'undefined' && typeof self.postMessage === 'function' && typeof process === 'undefined') {
    port = { post: (m, t) => self.postMessage(m, t || []), on: (fn) => (self.onmessage = (e) => fn(e.data)) };
  } else {
    const { parentPort } = await import('node:worker_threads');
    port = { post: (m, t) => parentPort.postMessage(m, t), on: (fn) => parentPort.on('message', fn) };
  }
  port.on(async (m) => {
    try {
      if (m.type === 'init') { cfg = m; port.post({ type: 'ready' }); }
      else if (m.type === 'help') { kbrep().par_helper_main(); port.post({ type: 'done' }); }
      else if (m.type === 'job') {
        const r = await job(m.kind, m.payload);
        if (r && r.transfer) port.post({ type: 'done', result: r.result }, r.transfer); else port.post({ type: 'done', result: r });
      }
    } catch (e) { port.post({ type: 'done', error: String(e?.message ?? e) }); }
  });
}
function kbrep() {
  if (kx) return kx;
  const imports = { env: { memory: cfg.memory, host_request_helpers: (n) => port.post({ type: 'help', n }) } };
  const x = new WebAssembly.Instance(cfg.kbrep, imports).exports;
  const align = Number(x.__tls_align.value), size = Number(x.__tls_size.value);
  const stack = x.alloc(STACK), tls = x.alloc(size + align);
  x.__stack_pointer.value = stack + STACK;
  x.__wasm_init_tls(Math.ceil(tls / align) * align);
  return (kx = { ...x, memory: cfg.memory });
}
function withBytes(x, bytes, fn) {
  const p = x.alloc(bytes.length);
  new Uint8Array(x.memory.buffer, p, bytes.length).set(bytes);
  try { return fn(p, bytes.length); } finally { x.dealloc(p, bytes.length); }
}
const hex = (h) => BigInt.asUintN(64, h).toString(16).padStart(16, '0');
function brepJob(fn, bytes) {
  const x = kbrep();
  return withBytes(x, bytes, (p, n) => {
    const h = x[fn](p, n);
    const info = new TextDecoder().decode(new Uint8Array(x.memory.buffer, x.result_ptr(), x.result_len()).slice());
    return h === 0n ? { error: info } : { hash: hex(h), info };
  });
}
const norm = (q) => q.replace(/\\/g, '/').replace(/^\.?\//, '');
const HEAD = 2 << 20;
// file contents: a Blob (browser: FileReaderSync) or a Uint8Array (node tests)
function readEntry(file, n) {
  const part = n === undefined ? file : file.slice(0, n);
  if (part instanceof Uint8Array) return part;
  return new Uint8Array(new FileReaderSync().readAsArrayBuffer(part));
}
// resolver (path as written in a linked file -> bytes), locator (CATIA document id -> path, path order, first wins: as the native host)
function resolvers(entries, main) {
  const byPath = new Map(entries.map((e) => [norm(e.path), e.file]));
  const dir = norm(main).includes('/') ? norm(main).replace(/\/[^/]*$/, '/') : '';
  const byBase = new Map();
  for (const e of entries) { const b = norm(e.path).split('/').pop().toLowerCase(); if (!byBase.has(b)) byBase.set(b, e.file); }
  let index = null;
  const full = new Map([...byPath].map(([k, f]) => [k, f]));
  return {
    byPath: full, read: (f) => readEntry(f),
    resolver: (q) => {
      q = norm(q).replace(/%([0-9a-f]{2})/gi, (_, h) => String.fromCharCode(parseInt(h, 16)));
      const f = byPath.get(q) ?? byPath.get(dir + q) ?? byPath.get(q.replace(/^\//, '')) ?? byBase.get(q.split('/').pop().toLowerCase());
      return f ? readEntry(f) : null;
    },
    locator: (id) => {
      if (!index) {
        index = new Map();
        const paths = [...byPath.keys()].filter((k) => /\.(catpart|catproduct)$/i.test(k)).sort((a, b) => (a < b ? -1 : a > b ? 1 : 0));
        for (const k of paths) { const d = cad.documentId(readEntry(byPath.get(k), HEAD)); if (d && !index.has(d)) index.set(d, k); }
      }
      return index.get(id) ?? null;
    },
  };
}
// triangles with instances expanded through the node tree (what `cadcli info` counts)
function placedTriangles(s) {
  const memo = new Map();
  const count = (n) => {
    if (memo.has(n)) return memo.get(n);
    let t = 0;
    for (const m of s.nodeMeshes(n)) t += s.meshIndices(m).length / 3;
    for (const c of s.nodeChildren(n)) t += count(c);
    memo.set(n, t);
    return t;
  };
  return count(0);
}
// the tessellation density options of a job (`sagRel`: chord as a fraction of the part's diagonal, `edgeRatio`: the edges' tolerance as a
// fraction of that; absent or not positive: the defaults of the path), set on the kbrep instance before it meshes
function setDensity(x, p) { x.set_density(p?.sagRel > 0 ? p.sagRel : 0, p?.edgeRatio > 0 ? p.edgeRatio : 0); }
function viewStep(bytes, p) {
  const x = kbrep();
  setDensity(x, p);
  return withBytes(x, bytes, (p, n) => {
    const len = x.step_view_mesh(p, n);
    const info = new TextDecoder().decode(new Uint8Array(x.memory.buffer, x.result_ptr(), x.result_len()).slice());
    if (!len) return { error: info };
    const mesh = new Uint8Array(x.memory.buffer, x.mesh_ptr(), len).slice();
    x.mesh_free();
    return { mesh, info };
  });
}
// A scene with parts shown from their exact B-rep (no stored tessellation): the stored triangles and those parts go to kbrep
// together (`view_merge`, cgmir::view::merge), which meshes each part with levels, normals and edges and writes the one display file. The
// IR bytes are kept for the page (picking and measuring later). `levels`: the coarser detail levels of the parts (0: none).
// Returns { mesh, brep: [IR], ms, counts } or null when no part waits.
function mergeBreps(s, levels, dens) {
  if (!s.brepCount()) return null;
  const vp = s.viewParts();
  if (!vp.breps.length) return null;
  const enc = new TextEncoder(), tree = enc.encode(vp.tree);
  const irs = vp.breps.map((b) => s.brepIr(b.index).slice()), warn = vp.breps.map((b) => enc.encode(b.warning));
  const pad8 = (n) => Math.ceil(n / 8) * 8;
  const nv = vp.pos.length / 3, nt = vp.tri.length / 3;
  let size = 32 + 12 * nv + 16 * nt;
  size = size + pad8(tree.length);
  for (let i = 0; i < irs.length; i++) size += pad8(136 + irs[i].length + warn[i].length);
  const blob = new Uint8Array(size), dv = new DataView(blob.buffer);
  [levels, nt ? 1 : 0, nv, nt, vp.faces, irs.length, tree.length, 0].forEach((v, i) => dv.setUint32(4 * i, v, true));
  let o = 32;
  blob.set(new Uint8Array(vp.pos.buffer, vp.pos.byteOffset, 12 * nv), o); o += 12 * nv;
  blob.set(new Uint8Array(vp.tri.buffer, vp.tri.byteOffset, 12 * nt), o); o += 12 * nt;
  blob.set(new Uint8Array(vp.face.buffer, vp.face.byteOffset, 4 * nt), o); o += 4 * nt;
  blob.set(tree, o); o += pad8(tree.length);
  vp.breps.forEach((b, i) => {
    blob.set(new Uint8Array(b.world.buffer, b.world.byteOffset, 128), o);
    dv.setUint32(o + 128, irs[i].length, true); dv.setUint32(o + 132, warn[i].length, true);
    blob.set(irs[i], o + 136); blob.set(warn[i], o + 136 + irs[i].length);
    o += pad8(136 + irs[i].length + warn[i].length);
  });
  const t0 = performance.now(), x = kbrep();
  setDensity(x, dens);
  const r = withBytes(x, blob, (p, len) => {
    const l = x.view_merge(p, len);
    const info = new TextDecoder().decode(new Uint8Array(x.memory.buffer, x.result_ptr(), x.result_len()).slice());
    if (!l) return { error: info };
    const b = new Uint8Array(x.memory.buffer, x.mesh_ptr(), l).slice();
    x.mesh_free();
    return { b, info };
  });
  if (r.error) throw new Error('exact B-rep merge failed: ' + r.error);
  const d = new DataView(r.b.buffer), n = d.getUint32(0, true);
  const counts = [...Array(n).keys()].map((i) => [d.getUint32(4 + 8 * i, true), d.getUint32(8 + 8 * i, true)]);
  // the loss warnings of the parts that are shown now are gone from the tree: from the list too
  const shown = vp.breps.filter((b, i) => counts[i][0] > 0).map((b) => b.warning);
  return { mesh: r.b.slice(4 + 8 * n), brep: irs, ms: performance.now() - t0, counts, shown };
}
async function job(kind, p) {
  if (kind === 'view-step') { const r = viewStep(p.bytes, p); if (r.error) throw new Error(r.error); return { result: r, transfer: [r.mesh.buffer] }; }
  if (kind === 'step-mesh') return brepJob('step_mesh_hash', p.bytes);
  if (kind === 'step-hash') return brepJob('step_hash', p.bytes);
  if (kind === 'cgm-mesh') return brepJob('cgm_mesh_hash', p.bytes);
  if (kind === 'decode' || kind === 'view-decode') {
    cad ??= await (await import(cfg.cadcoreUrl)).default();
    // a folder: {main: path, entries: [{path, file}]} (files read here, synchronously); a single file: {bytes, name}
    const set = p.entries ? resolvers(p.entries, p.main) : null;
    const bytes = set ? set.read(set.byPath.get(norm(p.main))) : p.bytes;
    const s = cad.decode(bytes, set ? p.main.split('/').pop() : p.name, set?.resolver ?? null, null, set?.locator ?? null);
    if (kind === 'view-decode') {
      const merged = mergeBreps(s, p.levels ?? 10, p);
      const mesh = merged ? merged.mesh : s.viewMesh();
      const left = (w) => { const shown = merged ? [...merged.shown] : []; return w.filter((x) => { const i = shown.indexOf(x); if (i < 0) return true; shown.splice(i, 1); return false; }); };
      const info = { format: s.format(), warnings: left(s.warnings()), brepMs: merged ? [merged.ms] : [], brepTriangles: merged ? merged.counts.map((c) => c[0]) : [], brepParts: merged ? merged.counts.length : 0 };
      s.delete();
      return { result: { mesh, info, brep: merged ? merged.brep : [] }, transfer: [mesh.buffer, ...(merged ? merged.brep.map((b) => b.buffer) : [])] };
    }
    const r = { format: s.format(), hash: s.hash(), warnings: s.warnings(), meshes: s.meshCount(), nodes: s.nodeCount(), triangles: placedTriangles(s) };
    s.delete();
    return r;
  }
  throw new Error(`unknown job ${kind}`);
}
setup();
