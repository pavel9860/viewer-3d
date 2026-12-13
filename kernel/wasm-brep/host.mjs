// Node host for kbrep: shared memory; each par::map asks for helpers (host_request_helpers) and each request runs
// par_helper_main (drain the job queue, return) on one of 3 persistent worker_threads on the same memory.
// (The page does the same through its worker pool, web/pool.js.)
import { Worker, isMainThread, parentPort, workerData } from 'node:worker_threads';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

const STACK = 2 << 20;
const HELPERS = 3;
let helpers = [], next = 0;

function instantiate(module, memory, request) {
  const x = new WebAssembly.Instance(module, { env: { memory, host_request_helpers: request } }).exports;
  return x;
}
if (!isMainThread && workerData?.module) {
  const { module, memory } = workerData;
  const x = instantiate(module, memory, () => {});
  const align = Number(x.__tls_align.value), size = Number(x.__tls_size.value);
  const stack = x.alloc(STACK), tls = x.alloc(size + align);
  x.__stack_pointer.value = stack + STACK;
  x.__wasm_init_tls(Math.ceil(tls / align) * align);
  parentPort.on('message', () => x.par_helper_main());
}

export function load(path) {
  const module = new WebAssembly.Module(readFileSync(path));
  const memory = new WebAssembly.Memory({ initial: 256, maximum: 65536, shared: true });
  helpers = Array.from({ length: HELPERS }, () => new Worker(fileURLToPath(import.meta.url), { workerData: { module, memory } }));
  helpers.forEach((w) => w.unref());
  const request = (n) => { for (let i = 0; i < n; i++) helpers[next++ % HELPERS].postMessage(1); };
  return { ...instantiate(module, memory, request), memory };
}
