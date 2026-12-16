// node identity.mjs K.wasm VECTORS_DIR: the raster frames that `IDENTITY_OUT=VECTORS_DIR cargo test -p cli --test identity` wrote
// (sphere.frames: mesh, cameras, native frame hashes) drawn by the WASM module, on one chunk and on three (the page splits the
// triangles over its threads the same way), and compared with the native hashes. Exit 1 on any difference.
import { readFileSync } from 'node:fs';
import { join } from 'node:path';

const [wasm, dir] = process.argv.slice(2);
const MB = 1 << 20, HEAP = 16 * MB;
const mem = new WebAssembly.Memory({ initial: 256 * MB / 65536, maximum: 65536, shared: true });
const X = new WebAssembly.Instance(new WebAssembly.Module(readFileSync(wasm)), { env: { memory: mem } }).exports;
let top = HEAP;
const alloc = (n) => { const p = top; top += Math.ceil(n / 64) * 64; if (top > mem.buffer.byteLength) throw new Error('out of memory'); return p; };
const put = (bytes) => { const p = alloc(bytes.length); new Uint8Array(mem.buffer).set(bytes, p); return p; };

const f = readFileSync(join(dir, 'sphere.frames'));
const dv = new DataView(f.buffer, f.byteOffset, f.byteLength);
const [nv, nt, views] = [0, 4, 8].map((o) => dv.getUint32(o, true));
let at = 12;
const take = (n) => { const b = new Uint8Array(f.buffer, f.byteOffset + at, n); at += n; return b; };
const pos = take(12 * nv), tri = take(12 * nt), nrm = take(24 * nt);
// positions carry their origin and scale (f64 org[3], sc) in the 32 bytes before them
const org = alloc(32 + pos.length);
new Float64Array(mem.buffer, org, 4).set([0, 0, 0, 1]);
new Uint8Array(mem.buffer).set(pos, org + 32);
const pv = org + 32, pt = put(tri), pn = put(nrm);
const pc = put(new Uint8Array(new Float32Array(3 * nt).fill(0.6).buffer));
const [VTX, REC, CLB, CL, RPT, SEG, CAM, DESC, TW, TH] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9].map((k) => X.raster_sizes(k));
const ncl = Math.ceil(nt / CL), pcl = alloc(CLB * ncl);
X.raster_clusters(pv, pt, pn, pc, nv, nt, 0, pcl);

let bad = 0, n = 0;
for (let v = 0; v < views; v++) {
  const cam = take(CAM), want = new DataView(take(8).slice().buffer).getBigUint64(0, true);
  const cd = new DataView(cam.buffer, cam.byteOffset, CAM);
  const [w, h, ntx, nty] = [104, 108, 120, 124].map((o) => cd.getUint32(o, true));
  const tiles = ntx * nty, npx = w * h;
  for (const nch of [1, 3]) {
    const pcam = put(cam), pdesc = alloc(4 * DESC * nch), frame = alloc(12 * npx), next = alloc(64);
    const ranges = [...Array(nch).keys()].map((i) => [Math.min(nt, CL * Math.floor(ncl * i / nch)), Math.min(nt, CL * Math.floor(ncl * (i + 1) / nch))]);
    const arg = [pcam, pv, pt, pn, pc, nv, nt, pcl, pdesc, nch, frame, 0, 0, 0, 0, 0];
    const U = new Uint32Array(mem.buffer);
    ranges.forEach(([a, b], i) => {
      const rcap = RPT * (b - a) + 1, lcap = 8 * (b - a) * tiles + 64;
      const d = [alloc(REC * rcap), alloc(4 * (tiles + 1)), alloc(4 * lcap), lcap, 0, rcap, alloc(SEG), alloc(4 * (tiles + 1)), alloc(4 * 64), 64, 0, 1];
      U.set(d, pdesc / 4 + DESC * i);
      arg.push(alloc(VTX * nv));
    });
    arg.push(...ranges.flat(), ...Array(2 * nch).fill(0));
    const parg = alloc(4 * arg.length);
    U.set(arg, parg / 4);
    for (let i = 0; i < nch; i++) X.raster_bin(parg, i);
    const OVER = 0x80000000;
    for (let i = 0; i < nch; i++) if (U[pdesc / 4 + DESC * i + 4] & OVER) throw new Error('bins overflowed');
    X.raster_draw(pcam, pdesc, nch, frame, next, 0);
    const got = BigInt.asUintN(64, X.hash(frame, 12 * npx));
    n++;
    if (got !== want) { bad++; console.log(`FAIL view ${v}, ${nch} chunk(s): wasm ${got.toString(16)}, native ${want.toString(16)}`); }
  }
}
console.log(bad ? `FAIL ${bad} of ${n} frames` : `ok ${n} frames`);
process.exit(bad ? 1 : 0);
