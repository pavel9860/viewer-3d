// Picking (pick.js) against the real renderer: for pixels over several views, the pick of the id buffer is checked against the
// placed mesh the page builds by another path (`prepare`'s expanded level and edges): the picked triangle contains the pixel
// centre, its face, vertex and edge are the ones the placed columns give, the nearest edge equals a brute force over the picked
// face's edges; frames are unchanged by picking; time per pick. A flat file and an instanced file are both run.
import { prepare, camera, createLodRenderer, DIRS } from './raster.js';

const out = document.getElementById('o');
const lines = [];
const log = s => { lines.push(s); out.textContent += s + '\n'; };
const params = new URLSearchParams(location.search);
const W = 400, H = 300, RADIUS = 6, NEAR = 1e-3, NONE = 0xffffffff;
const hash = a => { let h = 0xcbf29ce484222325n; const u = new Uint32Array(a.buffer, a.byteOffset, a.length); for (let i = 0; i < u.length; i++) h = ((h ^ BigInt(u[i])) * 0x100000001b3n) & 0xffffffffffffffffn; return h.toString(16); };

// scene point (the placed mesh's scaled coordinates) -> screen x, y, z (NaN x behind the near plane)
const project = (cam, p) => {
  const r = cam.r, t = cam.t, f = (H / 2) / cam.tanHalf;
  const x = r[0] * p[0] + r[1] * p[1] + r[2] * p[2] + t[0], y = r[3] * p[0] + r[4] * p[1] + r[5] * p[2] + t[1], z = -(r[6] * p[0] + r[7] * p[1] + r[8] * p[2] + t[2]);
  return z > NEAR ? [W / 2 + f * x / z, H / 2 - f * y / z, z] : [NaN, NaN, z];
};
const segDist = (px, py, a, b) => {
  const dx = b[0] - a[0], dy = b[1] - a[1], l2 = dx * dx + dy * dy;
  let s = l2 > 0 ? ((px - a[0]) * dx + (py - a[1]) * dy) / l2 : 0;
  s = Math.max(0, Math.min(1, s));
  return Math.hypot(a[0] + s * dx - px, a[1] + s * dy - py);
};
const inside = (q, px, py) => {
  // the triangle q (three screen points) contains (px, py), within 1.5 px (vertex snapping, f32 placement)
  const e = (a, b) => (b[0] - a[0]) * (py - a[1]) - (b[1] - a[1]) * (px - a[0]);
  const s = [e(q[0], q[1]), e(q[1], q[2]), e(q[2], q[0])];
  if (s.every(v => v >= 0) || s.every(v => v <= 0)) return true;
  return segDist(px, py, q[0], q[1]) < 1.5 || segDist(px, py, q[1], q[2]) < 1.5 || segDist(px, py, q[2], q[0]) < 1.5;
};

async function run(name) {
  const M = prepare(await (await fetch('meshes/' + name)).arrayBuffer());
  const R = await createLodRenderer(M);
  const inst = !!M.scene, sc = M.scene;
  // per instance: first triangle, first vertex, first edge (cumulative, instance order) of the placed columns
  let tri0 = [0], v0 = [0], e0 = [0];
  if (inst) for (let i = 0; i < sc.ni; i++) { /* filled per level below */ }
  const bad = [];
  const tot = { picked: 0, bg: 0, vertex: 0, edge: 0, edgeBrep: 0, checks: 0 };
  const fail = msg => { if (bad.length < 5) bad.push(msg); };
  let first = null, hashA = '', hashB = '';
  const times = [];
  const dirs = DIRS.filter((_, i) => i % 2 === 0);
  for (const [di, dir] of dirs.entries()) for (const dist of [0.8, 2.5]) {
    const cam = camera(dir, [0, 0], dist);
    const fr = await R.render(cam, W, H, { edges: true, keepDepth: true, level: 0 });
    const Lm = M.levels[fr.level];
    // the placed mesh's first ids per instance, at this level
    if (inst) {
      tri0 = [0]; v0 = [0]; e0 = [0];
      for (let i = 0; i < sc.ni; i++) { const p = sc.inst.part[i], L = sc.parts[p].levels[fr.level]; tri0.push(tri0[i] + L.nt); v0.push(v0[i] + L.nv); e0.push(e0[i] + (sc.parts[p].edges ? sc.parts[p].edges.ne : 0)); }
    }
    const ed = M.edges;
    if (di === 0 && dist === 0.8) first = { cam, h: hash(fr.id) + hash(fr.depth) + hash(fr.color) };
    for (let y = 3; y < H; y += 11) for (let x = 5; x < W; x += 13) {
      const id = fr.id[y * W + x], r = R.pick(fr, cam, x, y, RADIUS), cx = x + 0.5, cy = y + 0.5;
      tot.checks++;
      if (id < 0) { tot.bg++; if (r !== null) fail(`background pixel ${x},${y} picked`); continue; }
      if (!r) { fail(`pixel ${x},${y} id ${id} picked nothing`); continue; }
      tot.picked++;
      if (r.id !== id) fail(`id ${r.id} != ${id}`);
      // the placed triangle (global, file order) and its corners
      let g, corners, faceExp;
      if (inst) {
        if (r.instance < 0 || r.instance >= sc.ni || id < tri0[r.instance] || id >= tri0[r.instance + 1]) { fail(`instance ${r.instance} does not own id ${id}`); continue; }
        g = tri0[r.instance] + r.triangle;
        corners = [0, 1, 2].map(k => Lm.T[3 * g + k]);
        faceExp = Lm.F[g];
        if (sc.inst.part[r.instance] !== r.part) fail('part');
      } else {
        g = id; corners = [0, 1, 2].map(k => Lm.T[3 * g + k]); faceExp = Lm.F[g];
        if (r.instance !== 0 || r.triangle !== Lm.perm[id]) fail(`triangle ${r.triangle} != perm ${Lm.perm[id]}`);
      }
      if (r.face !== faceExp) fail(`face ${r.face} != ${faceExp} at ${x},${y}`);
      const P = Lm.P, org = Lm.org, scl = Lm.sc, at = v => [(P[3 * v] - org[0]) * scl, (P[3 * v + 1] - org[1]) * scl, (P[3 * v + 2] - org[2]) * scl];
      const q = corners.map(v => project(cam, at(v)));
      if (q.some(a => a[0] !== a[0])) continue; // a corner behind the eye: the triangle is clipped, no containment test
      if (!inside(q, cx, cy)) fail(`pixel ${x},${y} is outside the projected triangle ${id}`);
      // depth: the point under the pixel reprojects to the pixel
      if (r.point) { const s = project(cam, r.point); if (Math.hypot(s[0] - cx, s[1] - cy) > 0.05) fail(`point reprojects ${Math.hypot(s[0] - cx, s[1] - cy).toFixed(3)} px away`); }
      // vertex: the nearest corner within the radius (file index: flat through vperm, instanced as the part's own)
      const dv = q.map(a => Math.hypot(a[0] - cx, a[1] - cy)), kv = dv.indexOf(Math.min(...dv));
      const fileIdx = v => (inst ? v - v0[r.instance] : Lm.vperm[v]);
      if (dv[kv] <= RADIUS - 0.01) {
        tot.vertex++;
        if (!r.vertex || r.vertex.index !== fileIdx(corners[kv])) fail(`vertex ${r.vertex && r.vertex.index} != ${fileIdx(corners[kv])} at ${x},${y}`);
      } else if (dv[kv] > RADIUS + 0.01 && r.vertex) fail(`vertex picked beyond the radius at ${x},${y}`);
      // edge: brute force over the placed edges of the picked face
      if (ed) {
        let best = Infinity, bi = -1;
        for (let e = 0; e < ed.ne; e++) {
          if (ed.E[6 * e + 3] !== r.face && ed.E[6 * e + 4] !== r.face) continue;
          let prev = null;
          for (let j = 0; j < ed.E[6 * e + 1]; j++) {
            const k = ed.E[6 * e] + j, s = project(cam, [ed.P[3 * k], ed.P[3 * k + 1], ed.P[3 * k + 2]]);
            if (prev && s[0] === s[0] && prev[0] === prev[0]) { const d = segDist(cx, cy, prev, s); if (d < best) { best = d; bi = e; } }
            prev = s;
          }
        }
        if (best <= RADIUS - 0.01) {
          tot.edge++; tot.edgeBrep++;
          if (!r.edge || !r.edge.brep) fail(`no edge at ${x},${y} (brute force ${best.toFixed(2)} px)`);
          else if (Math.abs(r.edge.dist - best) > 0.02) fail(`edge dist ${r.edge.dist.toFixed(3)} != ${best.toFixed(3)}`);
          else {
            const gi = inst ? e0[r.instance] + r.edge.index : r.edge.index;
            // (nearest edges that share an end point tie at that point: any of them is right, its own distance was checked above)
            if (gi < 0 || gi >= ed.ne) fail(`edge index ${gi}`);
            if (r.edge.faces[0] !== ed.E[6 * gi + 3] && r.edge.faces[1] !== ed.E[6 * gi + 3]) fail('edge faces');
          }
        } else if (best > RADIUS + 0.01 && r.edge && r.edge.brep) fail(`edge picked beyond the radius at ${x},${y}`);
      } else if (r.edge && r.edge.brep) fail('B-rep edge from a mesh without edges');
    }
    // time: every pixel of a grid, per call (browser clocks are coarse: also the mean of the whole loop)
    if (di === 2) {
      const hits = [];
      for (let y = 0; y < H; y += 3) for (let x = 0; x < W; x += 3) if (fr.id[y * W + x] >= 0) hits.push([x, y]);
      R.pick(fr, cam, 0, 0, RADIUS);
      const t0 = performance.now(); let n = 0, nh = hits.length;
      for (let rep = 0; rep < 5; rep++) for (const [x, y] of hits) if (R.pick(fr, cam, x, y, RADIUS)) n++;
      times.push((performance.now() - t0) / (5 * hits.length) * 1000);
      const per = hits.slice(0, 2000).map(([x, y]) => { const a = performance.now(); R.pick(fr, cam, x, y, RADIUS); return performance.now() - a; });
      per.sort((a, b) => a - b);
      times.push(per[per.length - 1] * 1000, hits.length);
    }
  }
  // the first view again: picking changed nothing in the frame
  const fr2 = await R.render(first.cam, W, H, { edges: true, keepDepth: true, level: 0 });
  hashA = first.h; hashB = hash(fr2.id) + hash(fr2.depth) + hash(fr2.color);
  const ok = bad.length === 0 && hashA === hashB && tot.picked > 0;
  log(`${ok ? 'PASS' : 'FAIL'} ${name.padEnd(12)} ${inst ? 'instanced' : 'flat     '} ${tot.checks} pixels (${tot.picked} on the model, ${tot.bg} background), ${tot.vertex} with a vertex, ${tot.edgeBrep} with a B-rep edge in ${RADIUS} px | frame unchanged ${hashA === hashB} | pick ${times[0].toFixed(2)} us mean over ${times[2]} pixels on the model, ${times[1].toFixed(0)} us slowest of 2000 (clock grain)`);
  for (const b of bad) log('     ' + b);
  return { ok, us: times[0] };
}

try {
  const list = params.has('m') ? params.get('m').split(',') : ['small.kin2', 'part.kin2', 'large.kin2'];
  let failures = 0;
  for (const n of list) { const r = await run(n); failures += r.ok ? 0 : 1; }
  log(failures ? `${failures} FAILED` : 'ALL PASS');
} catch (e) { log('ERROR ' + e + '\n' + (e.stack || '')); }
log('DONE');
fetch('/result', { method: 'POST', body: lines.join('\n') }).catch(() => {});
