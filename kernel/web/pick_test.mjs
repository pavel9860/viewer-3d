// node pick_test.mjs: pickAt (pick.js) on a synthetic frame: two instances of one two-triangle part (the second moved and
// scaled), a part with B-rep edges and one without; ids and depth are made by a brute-force rasterizer written here.
import { pickAt, pickSource } from './pick.js';

let bad = 0;
const check = (ok, msg) => { if (!ok) bad++; console.log(`${ok ? 'ok  ' : 'FAIL'} ${msg}`); };
const cam = { r: [1, 0, 0, 0, 1, 0, 0, 0, 1], t: [0, 0, -4], tanHalf: Math.tan(0.4) };
const W = 200, H = 150, f = (H / 2) / cam.tanHalf;
// the part: a unit square in z = 0 as two triangles (new vertex order 0..3 = file vertices vperm, triangles in file order perm), faces 0 and 1
const P = new Float32Array([0, 0, 0, 1, 0, 0, 1, 1, 0, 0, 1, 0]);
const T = new Uint32Array([0, 1, 2, 0, 2, 3]), F = new Uint32Array([0, 1]);
// B-rep edges as polylines (six words: first point, count, kind, the two faces): the bottom side (face 0 only), the diagonal
// (faces 0 and 1), the left side (face 1 only)
const ed = { P: new Float32Array([0, 0, 0, 1, 0, 0,   0, 0, 0, 1, 1, 0,   0, 1, 0, 0, 0, 0]), E: new Uint32Array([
  0, 2, 2, 0, 0xffffffff, 0,   2, 2, 1, 0, 1, 0,   4, 2, 2, 1, 0xffffffff, 0]) };
const perm = new Uint32Array([1, 0]), vperm = new Uint32Array([3, 2, 1, 0]);
const mk = (edges) => ({ T, F, P, org: [0, 0, 0], sc: 1, perm, vperm, edges });
// instance 1: scale 0.5 about the origin then moved to x = 1.5, y = -0.5 (M is the scaled rotation)
const M = new Float64Array([1, 0, 0, 0, 1, 0, 0, 0, 1, 0.5, 0, 0, 0, 0.5, 0, 0, 0, 0.5]);
const tt = new Float64Array([-1.2, -0.6, 0, 1.5, -0.5, 0.2]);
const src = pickSource({ ni: 2, tri0: new Uint32Array([0, 2, 4]), part: [0, 0], face0: [0, 2], M, t: tt, parts: [mk({ P: ed.P, E: ed.E })] });

// brute-force frame: nearest triangle wins
const proj = (i, k) => {
  const p = [P[3 * k], P[3 * k + 1], P[3 * k + 2]], o = 9 * i;
  const wx = M[o] * p[0] + M[o + 1] * p[1] + M[o + 2] * p[2] + tt[3 * i], wy = M[o + 3] * p[0] + M[o + 4] * p[1] + M[o + 5] * p[2] + tt[3 * i + 1], wz = M[o + 6] * p[0] + M[o + 7] * p[1] + M[o + 8] * p[2] + tt[3 * i + 2];
  const z = -(wz + cam.t[2]);
  return [W / 2 + f * (wx + cam.t[0]) / z, H / 2 - f * (wy + cam.t[1]) / z, z];
};
const frame = (s) => {
  const id = new Int32Array(W * H).fill(-1), depth = new Float32Array(W * H);
  for (let i = 0; i < 2; i++) for (let t = 0; t < 2; t++) {
    const v = [0, 1, 2].map(k => proj(i, T[3 * t + k]));
    const area = (v[1][0] - v[0][0]) * (v[2][1] - v[0][1]) - (v[2][0] - v[0][0]) * (v[1][1] - v[0][1]);
    for (let y = 0; y < H; y++) for (let x = 0; x < W; x++) {
      const cx = x + 0.5, cy = y + 0.5;
      const w = [0, 1, 2].map(k => ((v[(k + 1) % 3][0] - cx) * (v[(k + 2) % 3][1] - cy) - (v[(k + 2) % 3][0] - cx) * (v[(k + 1) % 3][1] - cy)) / area);
      if (w.some(q => q < 0)) continue;
      const iz = w[0] / v[0][2] + w[1] / v[1][2] + w[2] / v[2][2];
      if (iz > depth[y * W + x]) { depth[y * W + x] = iz; id[y * W + x] = 2 * i + t; }
    }
  }
  return { w: W, h: H, id, depth };
};
const fr = frame();
const px = (i, u, v) => { const a = proj(i, 0), b = proj(i, 1), d = proj(i, 3); return [a[0] + u * (b[0] - a[0]) + v * (d[0] - a[0]), a[1] + u * (b[1] - a[1]) + v * (d[1] - a[1])]; };

// the background and outside the frame
check(pickAt(src, cam, fr, 1, 1) === null, 'background is null');
check(pickAt(src, cam, fr, -1, 5) === null && pickAt(src, cam, fr, W, 5) === null, 'outside the frame is null');
// a point inside triangle 0 (below the diagonal: u > v) of instance 0, and inside triangle 1 of instance 1
let [x, y] = px(0, 0.7, 0.2), r = pickAt(src, cam, fr, Math.floor(x), Math.floor(y), 1);
check(r && r.instance === 0 && r.id === 0 && r.face === 0 && r.triangle === 1 && r.part === 0, `instance 0, face 0, file triangle ${r && r.triangle} (perm 1)`);
check(r && Math.abs(r.point[0] - (0.7 - 1.2)) < 0.02 && Math.abs(r.point[1] - (0.2 - 0.6)) < 0.02, `point from depth (${r && r.point.map(v => v.toFixed(3))})`);
[x, y] = px(1, 0.2, 0.7); r = pickAt(src, cam, fr, Math.floor(x), Math.floor(y), 1);
check(r && r.instance === 1 && r.id === 3 && r.face === 3 && r.triangle === 0, `instance 1, face 3 (face0 2 + 1), file triangle ${r && r.triangle}`);
// a corner: vertex 2 of the part (the file's vertex index 1 through vperm: new 2 -> old 1... vperm[2] = 1)
[x, y] = px(0, 1, 1); r = pickAt(src, cam, fr, Math.floor(x) - 1, Math.floor(y) + 1, 4);
check(r && r.vertex && r.vertex.index === 1, `corner picks vertex (file index ${r && r.vertex && r.vertex.index}, expect vperm[2] = 1)`);
check(pickAt(src, cam, fr, ...px(0, 0.5, 0.3).map(Math.floor), 1).vertex === null, 'no vertex far from every corner');
// an edge: the bottom side (edge 0) a pixel inside it, and the diagonal (edge 1) with both faces
[x, y] = px(0, 0.5, 0.03); r = pickAt(src, cam, fr, Math.floor(x), Math.floor(y), 5);
check(r && r.edge && r.edge.brep && r.edge.index === 0 && r.edge.faces.join() === '0,-1', `bottom side is B-rep edge 0 (${r && r.edge && JSON.stringify(r.edge)})`);
[x, y] = px(1, 0.6, 0.55); r = pickAt(src, cam, fr, Math.floor(x), Math.floor(y), 5);
check(r && r.edge && r.edge.index === 1 && r.edge.faces.join() === '2,3', `diagonal of instance 1 is edge 1 with faces 2,3 (${r && r.edge && JSON.stringify(r.edge)})`);
// no B-rep edges: the nearest side of the triangle, flagged, with the file's vertex indices
const src2 = pickSource({ ...src, parts: [mk(null)] });
[x, y] = px(0, 0.5, 0.03); r = pickAt(src2, cam, fr, Math.floor(x), Math.floor(y), 5);
check(r && r.edge && r.edge.brep === false && r.edge.vertices.join() === '3,2', `without B-rep edges: triangle side ${r && r.edge && r.edge.vertices} marked brep false`);
// a pick uses only the id buffer: nothing in the frame changes, and it is fast
const before = fr.id.slice().join().length;
const t0 = process.hrtime.bigint(); let n = 0;
for (let i = 0; i < 20000; i++) { if (pickAt(src, cam, fr, (i * 7) % W, (i * 13) % H, 6)) n++; }
const us = Number(process.hrtime.bigint() - t0) / 1000 / 20000;
check(fr.id.slice().join().length === before, 'the frame is not changed');
check(us < 1000, `pick time ${us.toFixed(2)} us per call (${n} of 20000 hit)`);
console.log(bad ? `FAIL ${bad}` : 'ALL PASS');
process.exit(bad ? 1 : 0);
