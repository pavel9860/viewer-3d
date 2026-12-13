// node pool_test.mjs: decode, STEP meshing and CGM meshing submitted together to one pool of 4 workers. Checks that every
// result equals native (body_hash example, cadcli scenehash), that jobs overlapped, and that no more than 4 workers exist.
import { readFileSync } from 'node:fs';
import { execFileSync } from 'node:child_process';
import { basename } from 'node:path';
import { Pool } from './pool.js';

const root = new URL('../../', import.meta.url).pathname;
const [stepList, irList, decList] = process.argv.slice(2).map((f) => readFileSync(f, 'utf8').split('\n').filter(Boolean));
const native = (bin, args) => execFileSync(root + bin, args, { encoding: 'utf8' }).split('\n')[0];
const pool = new Pool({ kbrepUrl: new URL('./kbrep.wasm', import.meta.url), cadcoreUrl: new URL('./cadcore.js', import.meta.url) });
const jobs = [];
const expect = [];
for (const f of stepList) { jobs.push(pool.run('step-mesh', { bytes: new Uint8Array(readFileSync(f)) })); expect.push(['step-mesh', f]); }
for (const f of irList) { jobs.push(pool.run('cgm-mesh', { bytes: new Uint8Array(readFileSync(f)) })); expect.push(['cgm-mesh', f]); }
for (const f of decList) { jobs.push(pool.run('decode', { bytes: new Uint8Array(readFileSync(f)), name: basename(f) })); expect.push(['decode', f]); }
const t0 = performance.now();
const res = await Promise.all(jobs);
const ms = performance.now() - t0;
let bad = 0;
res.forEach((r, i) => {
  const [kind, f] = expect[i];
  let want;
  if (kind === 'decode') want = native('cadcore/build/cadcli', ['scenehash', '--threads', '1', f]).split('\t')[0];
  else want = native('kernel/target/release/examples/body_hash', [f, kind === 'cgm-mesh' ? '--cgm' : '--mesh', '--workers', '1']).split(' ')[0];
  if (r.hash !== want) { bad++; console.log(`MISMATCH ${kind} ${basename(f)}: pool ${r.hash} native ${want} ${r.error ?? ''}`); }
});
const kinds = new Set(pool.log.map((e) => e.kind));
const overlap = pool.log.some((a) => pool.log.some((b) => a !== b && a.kind !== b.kind && a.t0 < b.t1 && b.t0 < a.t1));
console.log(`${res.length} jobs in ${ms.toFixed(0)} ms; workers created ${pool.stats.created}, max busy ${pool.stats.maxBusy}, helper jobs ${pool.stats.helpers}; kinds ${[...kinds]}; different kinds overlapped: ${overlap}`);
if (pool.stats.created > 4 || pool.stats.maxBusy > 4) { console.log('FAIL: more than 4 workers'); bad++; }
if (!overlap) { console.log('FAIL: no overlap'); bad++; }
console.log(bad ? `FAIL ${bad}` : 'ALL PASS');
await pool.close();
process.exit(bad ? 1 : 0);
