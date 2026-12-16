// node wasm/check.mjs BUILD_DIR FILE...  ->  "hash<TAB>warnings<TAB>path" per file, as `cadcli scenehash` prints it.
import { readFileSync, existsSync, readdirSync, openSync, readSync, closeSync } from 'node:fs';
import { dirname, join, basename, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

const [build, ...files] = process.argv.slice(2);
const mod = await (await import(pathToFileURL(join(build, 'cadcore.js')).href)).default();
let bad = 0;
// Folder index by CATIA document id (what a browser host builds from the dropped folder), first found wins.
const indexes = new Map();
function indexFor(dir) {
  if (indexes.has(dir)) return indexes.get(dir);
  const idx = new Map();
  const found = [];
  const walk = (d) => {
    for (const e of readdirSync(d, { withFileTypes: true })) {
      const p = resolve(d, e.name);
      if (e.isDirectory()) walk(p);
      else if (/\.(catpart|catproduct)$/i.test(e.name)) found.push(p);
    }
  };
  walk(dir);
  found.sort((a, b) => (a < b ? -1 : a > b ? 1 : 0));  // same order as the native host: path order, first wins
  for (const p of found) {
    const fd = openSync(p, 'r'); const buf = new Uint8Array(2 << 20); const n = readSync(fd, buf, 0, buf.length, 0); closeSync(fd);
    const id = mod.documentId(buf.subarray(0, n));
    if (id && !idx.has(id)) idx.set(id, p);
  }
  indexes.set(dir, idx);
  return idx;
}
// Every file under the folder, in path order (what the page's file lister gives).
const listings = new Map();
function listFor(dir) {
  if (!listings.has(dir)) {
    const out = [];
    const walk = (d) => { for (const e of readdirSync(d, { withFileTypes: true })) { const p = resolve(d, e.name); if (e.isDirectory()) walk(p); else out.push(p); } };
    walk(dir);
    out.sort((a, b) => (a < b ? -1 : a > b ? 1 : 0));
    listings.set(dir, out);
  }
  return listings.get(dir);
}
for (const f of files) {
  const dir = dirname(f);
  const resolver = (p) => {
    p = p.replaceAll('\\', '/').replace(/%([0-9a-f]{2})/gi, (_, h) => String.fromCharCode(parseInt(h, 16)));
    const c = p.startsWith('/') ? p : join(dir, p);
    try { return new Uint8Array(readFileSync(c)); } catch { return null; }
  };
  const locator = (id) => indexFor(dir).get(id) ?? null;
  try {
    const s = mod.decode(new Uint8Array(readFileSync(f)), basename(f), resolver, () => listFor(dir), locator);
    if (process.env.DUMP) for (const w of s.warnings()) console.error("W", w);
    if (process.env.DUMP) for (let i = 0; i < s.nodeCount(); i++) { const m = s.nodeMeshes(i); console.error(i, s.nodeName(i), "meshes", [...m].map((k) => s.meshIndices(k).length / 3).join(","), Array.from(s.nodeTransform(i)).filter((_, j) => j > 11 && j < 15).join(" ")); };
    console.log(`${s.hash()}\t${s.warnings().length}\t${f}`);
    s.delete();
  } catch (e) {
    console.log(`error\t${e.message ?? e}\t${f}`);
    bad = 1;
  }
}
process.exit(bad);
