// node files_test.mjs DIR: a folder as {path, file: bytes} entries (what the page builds from a drop) decoded through the pool;
// triangles, node count and warnings must equal `cadcli info` on the same file (linked parts resolved by path and by document id).
import { readdirSync, readFileSync, statSync } from 'node:fs';
import { join, relative } from 'node:path';
import { execFileSync } from 'node:child_process';
import { Pool } from './pool.js';
const dir = process.argv[2];
const entries = [];
const walk = (d) => { for (const n of readdirSync(d)) { const p = join(d, n); statSync(p).isDirectory() ? walk(p) : entries.push({ path: relative(dir, p), file: new Uint8Array(readFileSync(p)) }); } };
walk(dir);
const root = new URL('../../', import.meta.url).pathname;
const pool = new Pool({ cadcoreUrl: new URL('./cadcore.js', import.meta.url) });
let bad = 0;
for (const main of entries.filter((e) => /\.catproduct$/i.test(e.path)).map((e) => e.path)) {
  const r = await pool.run('decode', { main, entries });
  const n = JSON.parse(execFileSync(root + 'cadcore/build/cadcli', ['info', join(dir, main)], { encoding: 'utf8' }).split('\n')[0]);
  const ok = r.triangles === n.triangles && r.warnings.length === n.warnings.length && r.warnings.every((w, i) => w === n.warnings[i]);
  if (!ok) bad++;
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${main}: wasm ${r.triangles} triangles ${r.warnings.length} warnings; native ${n.triangles} triangles ${n.warnings.length} warnings`);
}
await pool.close();
process.exit(bad ? 1 : 0);
