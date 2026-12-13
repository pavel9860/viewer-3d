// One pool of at most 4 workers for every job of the page (decode, meshing, brep helper threads), D2.
// Works in a browser (Worker) and in node (worker_threads). Jobs: pool.run(kind, payload, transfer) -> Promise.
//   kinds: 'decode'     {bytes, name, files?}     cadcore decode -> {format, hash, warnings, meshes, nodes}
//          'step-mesh'  {bytes}                   kbrep STEP import + sew + tessellate -> {hash, info}
//          'step-hash'  {bytes}                   kbrep body hash
//          'cgm-mesh'   {bytes}                   kbrep CGM IR tessellation -> {hash, info}
// kbrep's par::map asks for helpers (host_request_helpers); each becomes a short 'help' job on an idle worker, so no
// worker is ever dedicated to brep and the page never has more than `size` threads.
export const MAX_WORKERS = 4;

export class Pool {
  constructor({ size = MAX_WORKERS, kbrepUrl, cadcoreUrl, workerUrl = new URL('./pool-worker.js', import.meta.url) } = {}) {
    if (size > MAX_WORKERS) throw new Error(`pool size ${size} > ${MAX_WORKERS}`);
    this.size = size; this.kbrepUrl = kbrepUrl; this.cadcoreUrl = cadcoreUrl; this.workerUrl = workerUrl;
    this.queue = []; this.helpQueue = []; this.idle = []; this.workers = []; this.log = [];
    this.stats = { created: 0, maxBusy: 0, jobs: 0, helpers: 0 };
    this.ready = this.#start();
  }
  async #start() {
    const isNode = typeof process !== 'undefined' && !!process.versions?.node && typeof Worker === 'undefined';
    const WorkerCtor = isNode ? (await import('node:worker_threads')).Worker : Worker;
    const fetchBytes = async (u) => isNode ? (await import('node:fs')).readFileSync(new URL(u)) : new Uint8Array(await (await fetch(u)).arrayBuffer());
    this.kbrep = this.kbrepUrl ? new WebAssembly.Module(await fetchBytes(this.kbrepUrl)) : null;
    this.memory = this.kbrep ? new WebAssembly.Memory({ initial: 256, maximum: 65536, shared: true }) : null;
    for (let i = 0; i < this.size; i++) {
      const w = isNode ? new WorkerCtor(this.workerUrl) : new WorkerCtor(this.workerUrl, { type: 'module' });
      const on = (fn) => isNode ? w.on('message', fn) : (w.onmessage = (e) => fn(e.data));
      w.busy = false;
      on((m) => this.#message(w, m));
      w.post = (m, t) => w.postMessage(m, t);
      w.post({ type: 'init', kbrep: this.kbrep, memory: this.memory, cadcoreUrl: this.cadcoreUrl?.href ?? this.cadcoreUrl, id: i });
      this.workers.push(w); this.stats.created++;
    }
    await Promise.all(this.workers.map((w) => new Promise((r) => (w.onready = r))));
    this.idle = [...this.workers];
  }
  #busy() { return this.workers.filter((w) => w.busy).length; }
  #message(w, m) {
    if (m.type === 'ready') return w.onready();
    if (m.type === 'help') { for (let i = 0; i < m.n; i++) this.helpQueue.push(null); this.stats.helpers += m.n; return this.#pump(); }
    if (m.type === 'done') {
      w.busy = false; this.idle.push(w);
      const job = w.job; w.job = null;
      if (job.help) { /* nothing to deliver */ } else if (m.error) job.reject(new Error(m.error)); else { job.t1 = performance.now(); this.log.push({ kind: job.kind, w: w.workerIndex, t0: job.t0, t1: job.t1 }); job.resolve(m.result); }
      return this.#pump();
    }
  }
  #pump() {
    while (this.idle.length && (this.helpQueue.length || this.queue.length)) {
      const w = this.idle.shift();
      w.busy = true; this.stats.maxBusy = Math.max(this.stats.maxBusy, this.#busy());
      if (this.helpQueue.length) { this.helpQueue.shift(); w.job = { help: true }; w.post({ type: 'help' }); continue; }
      const job = this.queue.shift(); job.t0 = performance.now(); w.job = job; this.stats.jobs++;
      w.post({ type: 'job', kind: job.kind, payload: job.payload }, job.transfer);
    }
  }
  async run(kind, payload, transfer = []) {
    await this.ready;
    return new Promise((resolve, reject) => { this.queue.push({ kind, payload, transfer, resolve, reject }); this.#pump(); });
  }
  async close() { await this.ready; for (const w of this.workers) w.terminate?.(); }
}
