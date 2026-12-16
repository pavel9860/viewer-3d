// node identity.mjs KBREP.wasm VECTORS_DIR: runs the vectors that `IDENTITY_OUT=VECTORS_DIR cargo test -p cli --test identity`
// wrote (synthetic STEP files and a CGM IR, with the native hashes in native.*.tsv) through the WASM module and compares: B-rep
// body hash and statistics, mesh hash, display file bytes, CGM mesh hash. Exit 1 on any difference.
import { readFileSync, readdirSync } from 'node:fs';
import { join } from 'node:path';
import { load } from './host.mjs';

const [wasm, dir] = process.argv.slice(2);
const x = load(wasm);
const text = () => new TextDecoder().decode(new Uint8Array(x.memory.buffer, x.result_ptr(), x.result_len()));
const hex = (h) => BigInt.asUintN(64, h).toString(16).padStart(16, '0');
const withBytes = (raw, f) => { const p = x.alloc(raw.length); new Uint8Array(x.memory.buffer, p, raw.length).set(raw); try { return f(p, raw.length); } finally { x.dealloc(p, raw.length); } };
let bad = 0, n = 0;
const check = (ok, msg) => { n++; if (!ok) { bad++; console.log(`FAIL ${msg}`); } };

const rows = readdirSync(dir).filter((f) => /^native\..*\.tsv$/.test(f)).flatMap((f) => readFileSync(join(dir, f), 'utf8').split('\n').filter(Boolean).map((l) => l.split('\t')));
for (const [kind, name, want, note] of rows) {
  if (kind === 'body') {
    const h = withBytes(readFileSync(join(dir, `${name}.stp`)), (p, l) => x.step_hash(p, l));
    check(hex(h) === want && text() === note, `body ${name}: wasm ${hex(h)} "${text()}", native ${want} "${note}"`);
  } else if (kind === 'mesh') {
    const h = withBytes(readFileSync(join(dir, `${name}.stp`)), (p, l) => x.step_mesh_hash(p, l));
    check(hex(h) === want && text() === note, `mesh ${name}: wasm ${hex(h)} "${text()}", native ${want} "${note}"`);
  } else if (kind === 'view') {
    x.set_density(0.02, 0.1); // the density cli/tests/identity.rs uses (DENSITY)
    const len = withBytes(readFileSync(join(dir, `${name}.stp`)), (p, l) => x.step_view_mesh(p, l));
    const got = new Uint8Array(x.memory.buffer, x.mesh_ptr(), len).slice();
    const file = readFileSync(join(dir, `${name}.view`));
    check(len === file.length && Buffer.compare(Buffer.from(got), file) === 0, `view ${name}: display file differs (wasm ${len} bytes, native ${file.length})`);
    x.mesh_free();
  } else if (kind === 'cgm') {
    const h = withBytes(readFileSync(join(dir, `${name}.cgmir`)), (p, l) => x.cgm_mesh_hash(p, l));
    check(hex(h) === want && text() === note, `cgm ${name}: wasm ${hex(h)} "${text()}", native ${want} "${note}"`);
  }
}
check(rows.length > 0, 'no native vectors found in ' + dir);
console.log(bad ? `FAIL ${bad} of ${n} checks` : `ok ${n} checks (${rows.length} vectors)`);
process.exit(bad ? 1 : 0);
