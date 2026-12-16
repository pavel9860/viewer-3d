// node identity.mjs CADCORE.js VECTORS_DIR: decodes in WASM the parts that `sh cadcore/tools/identity_vectors.sh` generated and
// compares the scene hash, the warning count and the display file (view_mesh bytes) with the native ones. Exit 1 on any difference.
import { readFileSync } from 'node:fs';
import { resolve, join, basename, dirname } from 'node:path';
import { pathToFileURL } from 'node:url';

const [js, dir] = process.argv.slice(2);
const cad = await (await import(pathToFileURL(resolve(js)))).default();
const parts = join(dir, 'parts');
let bad = 0, n = 0;
const check = (ok, msg) => { n++; if (!ok) { bad++; console.log(`FAIL ${msg}`); } };
const rows = readFileSync(join(dir, 'native.tsv'), 'utf8').split('\n').filter(Boolean).map((l) => l.split('\t'));
for (const [path, hash, warnings] of rows) {
  const bytes = new Uint8Array(readFileSync(join(parts, path)));
  // linked files (a glTF's buffer) are read from the part's folder, as the native host does
  const resolver = (p) => { try { return new Uint8Array(readFileSync(join(parts, dirname(path), decodeURIComponent(p)))); } catch { return null; } };
  const s = cad.decode(bytes, basename(path), resolver, null, null);
  const view = s.viewMesh();
  const want = readFileSync(join(parts, `${path}.kin2`));
  check(s.hash() === hash && String(s.warnings().length) === warnings, `${path}: scene hash wasm ${s.hash()} (${s.warnings().length} warnings), native ${hash} (${warnings})`);
  check(Buffer.compare(Buffer.from(view), want) === 0, `${path}: display file differs (wasm ${view.length} bytes, native ${want.length})`);
  s.delete();
}
check(rows.length > 50, `only ${rows.length} parts`);
console.log(bad ? `FAIL ${bad} of ${n} checks` : `ok ${n} checks (${rows.length} parts)`);
process.exit(bad ? 1 : 0);
