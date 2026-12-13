// node scene_test.mjs: a STEP assembly and a CATProduct folder, converted by the pool, give trees of one layout that
// normalizeTree accepts, with a leaf instance for every placed part and the product ids as properties.
import { readFileSync, readdirSync } from 'node:fs';
import { Pool } from './pool.js';
import { prepare } from './raster.js';
import { normalizeTree, instancesOf } from './scene.js';

const pool = new Pool({ kbrepUrl: new URL('./kbrep.wasm', import.meta.url), cadcoreUrl: new URL('./cadcore.js', import.meta.url) });
let bad = 0;
const check = (ok, msg) => { if (!ok) bad++; console.log(`${ok ? 'ok  ' : 'FAIL'} ${msg}`); };
const shape = (t) => Object.keys(t).sort().join();

const step = await pool.run('view-step', { bytes: new Uint8Array(readFileSync(new URL('./fixtures/assembly.stp', import.meta.url))) });
const dir = new URL('./fixtures/gimbal/', import.meta.url);
const entries = readdirSync(dir).map((n) => ({ path: 'Gimbal/' + n, file: new Uint8Array(readFileSync(new URL(n, dir))) }));
const cat = await pool.run('view-decode', { main: 'Gimbal/gimbal.CATProduct', entries });

const trees = {};
for (const [name, r] of [['STEP assembly', step], ['CATProduct', cat]]) {
  const m = prepare(r.mesh.buffer.slice(r.mesh.byteOffset, r.mesh.byteOffset + r.mesh.byteLength), { lazy: true });
  let t;
  try { t = normalizeTree(m.tree, name, m.nt, m.edges ? m.edges.ne : 0); check(true, `${name}: tree accepted (${t.instances.length} instances, format ${t.format})`); }
  catch (e) { check(false, `${name}: ${e.message}`); continue; }
  trees[name] = t;
  check(instancesOf(t.nodes).length === t.instances.length, `${name}: every instance is a leaf of the tree`);
  check(t.unit_to_mm > 0, `${name}: unit_to_mm ${t.unit_to_mm}`);
}
if (trees['STEP assembly'] && trees.CATProduct) {
  check(shape(trees['STEP assembly']) === shape(trees.CATProduct), `same tree keys: ${shape(trees.CATProduct)}`);
  const props = (t) => { const out = []; const w = (n) => { out.push(...n.props); n.kids.forEach(w); }; w(t.nodes); return out; };
  check(props(trees['STEP assembly']).some(([k]) => k === 'Product id'), 'STEP nodes carry the product id as a property');
  check(props(trees.CATProduct).some(([k]) => k === '_PrdVersion'), 'CATProduct nodes carry their properties');
}
// a tree that does not fit its mesh is refused with a reason
try { normalizeTree({ nodes: { name: 'x', inst: 0, kids: [] }, instances: [{ name: 'x', tri: [0, 99] }] }, 'x', 10); check(false, 'a range past the mesh is refused'); } catch (e) { check(/ends at triangle/.test(e.message), 'a range past the mesh is refused'); }
try { normalizeTree({ nodes: { name: 'x', inst: 1, kids: [] }, instances: [{ name: 'x', tri: [0, 1] }] }, 'x', 10); check(false, 'a dangling instance is refused'); } catch (e) { check(/missing or used twice/.test(e.message), 'a dangling instance is refused'); }
console.log(bad ? `FAIL ${bad}` : 'ALL PASS');
await pool.close();
process.exit(bad ? 1 : 0);
