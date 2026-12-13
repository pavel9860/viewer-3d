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
function viewStep(bytes) {
  const x = kbrep();
  return withBytes(x, bytes, (p, n) => {
    const len = x.step_view_mesh(p, n);
    const info = new TextDecoder().decode(new Uint8Array(x.memory.buffer, x.result_ptr(), x.result_len()).slice());
    if (!len) return { error: info };
    const mesh = new Uint8Array(x.memory.buffer, x.mesh_ptr(), len).slice();
    x.mesh_free();
    return { mesh, info };
  });
}
// The parts the scene shows from their exact B-rep (no stored tessellation): meshed here by kbrep (cgmir), the triangles go back
// into the scene, the IR bytes are kept for the page (picking and measuring later). Returns [{ ir, ms, triangles, failed }].
function meshBreps(s) {
  const out = [];
  for (let i = 0, n = s.brepCount(); i < n; i++) {
    const ir = s.brepIr(i).slice(), t0 = performance.now(), x = kbrep();
    const r = withBytes(x, ir, (p, len) => {
      const l = x.cgm_view_geometry(p, len);
      const info = new TextDecoder().decode(new Uint8Array(x.memory.buffer, x.result_ptr(), x.result_len()).slice());
      if (!l) return { error: info };
      const b = new Uint8Array(x.memory.buffer, x.mesh_ptr(), l).slice();
      x.mesh_free();
      return { b, info };
    });
    if (r.error) { out.push({ ir, ms: performance.now() - t0, triangles: 0, error: r.error }); continue; }
    const dv = new DataView(r.b.buffer), nv = dv.getUint32(0, true), nt = dv.getUint32(4, true), nf = dv.getUint32(8, true);
    const pos = new Float32Array(r.b.buffer.slice(12, 12 + 12 * nv)), tri = new Uint32Array(r.b.buffer.slice(12 + 12 * nv, 12 + 12 * nv + 12 * nt));
    const faces = new Uint32Array(r.b.buffer.slice(12 + 12 * nv + 12 * nt, 12 + 12 * nv + 12 * nt + 4 * nf));
    s.attachBrep(i, pos, tri, faces);
    out.push({ ir, ms: performance.now() - t0, triangles: nt, info: r.info });
  }
  return out;
}
async function job(kind, p) {
  if (kind === 'view-step') { const r = viewStep(p.bytes); if (r.error) throw new Error(r.error); return { result: r, transfer: [r.mesh.buffer] }; }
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
      const brep = meshBreps(s);
      const mesh = s.viewMesh(), info = { format: s.format(), warnings: s.warnings(), brepMs: brep.map((b) => b.ms), brepTriangles: brep.map((b) => b.triangles) };
      s.delete();
      return { result: { mesh, info, brep: brep.map((b) => b.ir) }, transfer: [mesh.buffer, ...brep.map((b) => b.ir.buffer)] };
    }
    const r = { format: s.format(), hash: s.hash(), warnings: s.warnings(), meshes: s.meshCount(), nodes: s.nodeCount(), triangles: placedTriangles(s) };
    s.delete();
    return r;
  }
  throw new Error(`unknown job ${kind}`);
}
setup();
