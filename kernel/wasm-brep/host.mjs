// Node host for kbrep: shared memory, helper threads as worker_threads on the same memory. (The page does the same with Workers.)
import { Worker, isMainThread, parentPort, workerData } from 'node:worker_threads';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

const STACK = 2 << 20;

function start(module, memory, helper) {
  let inst;
  const imports = { env: { memory, host_spawn_helper: () => spawn(module, memory) } };
  inst = new WebAssembly.Instance(module, imports);
  const x = inst.exports;
  if (helper) {
    const stack = x.alloc(STACK);
    const tls = x.alloc(Number(x.__tls_size.value) + Number(x.__tls_align.value));
    const align = Number(x.__tls_align.value);
    x.__stack_pointer.value = stack + STACK;
    x.__wasm_init_tls(Math.ceil(tls / align) * align);
    x.par_helper_main();
  }
  return x;
}
function spawn(module, memory) {
  new Worker(fileURLToPath(import.meta.url), { workerData: { module, memory } }).unref();
}
if (!isMainThread && workerData?.module) start(workerData.module, workerData.memory, true);

export function load(path) {
  const module = new WebAssembly.Module(readFileSync(path));
  const memory = new WebAssembly.Memory({ initial: 256, maximum: 65536, shared: true });
  return { ...start(module, memory, false), memory };
}
