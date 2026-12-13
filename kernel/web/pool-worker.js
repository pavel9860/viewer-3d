// Worker of the shared pool (see pool.js). Modules are instantiated on first use: kbrep over the pool's shared memory
// (own stack and TLS per worker), cadcore as its own Emscripten module.
const STACK = 2 << 20;
let port, kx, cad, cfg;
async function setup() {
  if (typeof self !== 'undefined' && typeof self.postMessage === 'function' && typeof process === 'undefined') {
    port = { post: (m) => self.postMessage(m), on: (fn) => (self.onmessage = (e) => fn(e.data)) };
  } else {
    const { parentPort } = await import('node:worker_threads');
    port = { post: (m) => parentPort.postMessage(m), on: (fn) => parentPort.on('message', fn) };
  }
  port.on(async (m) => {
    try {
      if (m.type === 'init') { cfg = m; port.post({ type: 'ready' }); }
      else if (m.type === 'help') { kbrep().par_helper_main(); port.post({ type: 'done' }); }
      else if (m.type === 'job') port.post({ type: 'done', result: await job(m.kind, m.payload) });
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
async function job(kind, p) {
  if (kind === 'step-mesh') return brepJob('step_mesh_hash', p.bytes);
  if (kind === 'step-hash') return brepJob('step_hash', p.bytes);
  if (kind === 'cgm-mesh') return brepJob('cgm_mesh_hash', p.bytes);
  if (kind === 'decode') {
    cad ??= await (await import(cfg.cadcoreUrl)).default();
    const s = cad.decode(p.bytes, p.name, null, null, null);
    const r = { format: s.format(), hash: s.hash(), warnings: s.warnings(), meshes: s.meshCount(), nodes: s.nodeCount() };
    s.delete();
    return r;
  }
  throw new Error(`unknown job ${kind}`);
}
setup();
