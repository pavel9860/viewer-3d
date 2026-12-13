// node check.mjs KBREP.wasm FILE.stp...  ->  "hash stats name" per file, as `body_hash` prints it.
import { readFileSync } from 'node:fs';
import { basename } from 'node:path';
const [wasm, ...files] = process.argv.slice(2);
const { instance } = await WebAssembly.instantiate(readFileSync(wasm), {});
const x = instance.exports;
let bad = 0;
for (const f of files) {
  const raw = readFileSync(f);
  const p = x.alloc(raw.length);
  new Uint8Array(x.memory.buffer, p, raw.length).set(raw);
  let h;
  try { h = (process.env.MESH ? x.step_mesh_hash : x.step_hash)(p, raw.length); } catch (e) { console.log(`trap\t${e.message}\t${basename(f)}`); bad = 1; continue; }
  const msg = new TextDecoder().decode(new Uint8Array(x.memory.buffer, x.result_ptr(), x.result_len()));
  x.dealloc(p, raw.length);
  console.log(h === 0n ? `error ${msg} ${basename(f)}` : `${BigInt.asUintN(64, h).toString(16).padStart(16, '0')} ${msg} ${basename(f)}`);
}
process.exit(bad);
