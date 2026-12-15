// Picking from the CPU renderer's id buffer (T3.7). A frame rendered with `keepDepth` holds, for every pixel, the id of the
// triangle that won it (the triangle's index in the renderer's draw order, instances one after the other) and its depth (1/z).
// `pickAt` turns a pixel into what is under it, without a ray cast and without touching the renderer or its frames:
//   instance  the placed part (binary search over the instances' first triangle ids)
//   face      the triangle's B-rep face id (global: the part's face + the instance's first face)
//   triangle  its index in the part's own (file) triangle order
//   point     the surface point under the pixel centre, in the scene coordinates the camera sees (from depth)
//   vertex    the nearest of the triangle's three corners within `radius` pixels, as the part's own (file) vertex index
//   edge      the nearest B-rep edge of the picked face within `radius` pixels: its index among the part's edges, from
//             the file's own edge table (exact ids). A mesh without B-rep edges falls back to the nearest side of the
//             picked triangle (`brep: false`, the side's two vertex indices): a mesh side is not a model edge, and the
//             id buffer holds no edge ids (edges are drawn as lines into the colour only), so nothing more is exact.
// Cost: a few hundred flops plus the picked face's edges (the face -> edges table of a part is built on first use).

const NEAR = 1e-3, NONE = 0xffffffff;

/**
 * the description of what the renderer drew, from which `pickAt` reads the picked triangle's geometry:
 * `ni` instances, `tri0` (ni + 1 cumulative first triangle ids), `part` (instance -> part index), `face0` (instance -> first face id),
 * `M` (9 per instance, row-major) and `t` (3 per instance) placing the part in the scene (`p -> M p + t`), `parts`: per part
 * `{ T, F, P, org, sc, perm, vperm, edges }` in the renderer's draw order (`T` corner vertex indices, `F` face per triangle, `P` f32
 * positions read as `(P - org) * sc`, `perm`/`vperm` new -> file triangle / vertex index, `edges`: `{ P, E }` polylines as
 * `prepare` gives them (six words per edge: first point, count, kind, the two faces) or null).
 */
export function pickSource(s) { return s; }

/** the faces' edges of a part as a table (`start` per face, `list` of edge indices), built once */
export function faceEdges(part) {
  if (part.edgeTable !== undefined) return part.edgeTable;
  const ed = part.edges;
  if (!ed || !ed.E || !ed.E.length) return (part.edgeTable = null);
  const E = ed.E, ne = E.length / 6;
  let nf = 0;
  for (let e = 0; e < ne; e++) for (let k = 3; k < 5; k++) if (E[6 * e + k] !== NONE && E[6 * e + k] >= nf) nf = E[6 * e + k] + 1;
  const start = new Uint32Array(nf + 1);
  for (let e = 0; e < ne; e++) {
    const a = E[6 * e + 3], b = E[6 * e + 4];
    if (a !== NONE) start[a + 1]++;
    if (b !== NONE && b !== a) start[b + 1]++;
  }
  for (let f = 0; f < nf; f++) start[f + 1] += start[f];
  const list = new Uint32Array(start[nf]), at = start.slice(0, nf);
  for (let e = 0; e < ne; e++) {
    const a = E[6 * e + 3], b = E[6 * e + 4];
    if (a !== NONE) list[at[a]++] = e;
    if (b !== NONE && b !== a) list[at[b]++] = e;
  }
  return (part.edgeTable = { start, list, nf });
}

/** squared distance from (px, py) to the segment (ax, ay)-(bx, by) */
function segDist2(px, py, ax, ay, bx, by) {
  const dx = bx - ax, dy = by - ay, l2 = dx * dx + dy * dy;
  let s = l2 > 0 ? ((px - ax) * dx + (py - ay) * dy) / l2 : 0;
  s = s < 0 ? 0 : s > 1 ? 1 : s;
  const ex = ax + s * dx - px, ey = ay + s * dy - py;
  return ex * ex + ey * ey;
}

/** the triangles of each face of a part as a table (`start` per face, `list` of triangle indices in the part's own order), built once */
function faceTris(part) {
  if (part.triTable !== undefined) return part.triTable;
  const F = part.F, nt = F.length;
  let nf = 0;
  for (let t = 0; t < nt; t++) if (F[t] >= nf) nf = F[t] + 1;
  const start = new Uint32Array(nf + 1);
  for (let t = 0; t < nt; t++) start[F[t] + 1]++;
  for (let f = 0; f < nf; f++) start[f + 1] += start[f];
  const list = new Uint32Array(nt), at = start.slice(0, nf);
  for (let t = 0; t < nt; t++) list[at[F[t]]++] = t;
  return (part.triTable = { start, list, nf });
}

/**
 * the placement of instance `inst` seen by `cam` in a w x h frame: `proj(x, y, z)` takes a point in the part's render coordinates
 * (what `edges.P` holds, or `(P - org) * sc` for a corner) and gives `[screen x, screen y, view depth]` (x is NaN behind the near
 * plane); the returned array is reused by the next call
 */
export function placement(src, cam, inst, w, h) {
  // scene -> view: v = R p + t (the camera looks along -z); part -> view: v = A p + b
  const r = cam.r, tr = cam.t, f = (h / 2) / cam.tanHalf, cx = w / 2, cy = h / 2;
  const M = src.M, o = 9 * inst, q = 3 * inst, tt = src.t;
  const A = [0, 0, 0, 0, 0, 0, 0, 0, 0], b = [0, 0, 0];
  for (let i = 0; i < 3; i++) {
    for (let j = 0; j < 3; j++) A[3 * i + j] = r[3 * i] * M[o + j] + r[3 * i + 1] * M[o + 3 + j] + r[3 * i + 2] * M[o + 6 + j];
    b[i] = r[3 * i] * tt[q] + r[3 * i + 1] * tt[q + 1] + r[3 * i + 2] * tt[q + 2] + tr[i];
  }
  const out = [0, 0, 0];
  const proj = (px, py, pz) => {
    const vx = A[0] * px + A[1] * py + A[2] * pz + b[0], vy = A[3] * px + A[4] * py + A[5] * pz + b[1], z = -(A[6] * px + A[7] * py + A[8] * pz + b[2]);
    out[2] = z;
    if (z > NEAR) { out[0] = cx + f * vx / z; out[1] = cy - f * vy / z; } else out[0] = NaN;
    return out;
  };
  return { proj, f, cx, cy };
}

/** the part (its columns) of instance `inst` */
export const partOf = (src, inst) => src.parts[src.part ? src.part[inst] : 0];

/** the instance that owns global face `gface`, with the face's index in its part: `{ inst, face }` or null (faces are numbered instance after instance) */
export function instOfFace(src, gface) {
  const f0 = src.face0;
  let lo = 0, hi = src.ni - 1;
  if (!(gface >= f0[0])) return null;
  while (lo < hi) { const mid = (lo + hi + 1) >> 1; if (f0[mid] <= gface) lo = mid; else hi = mid - 1; }
  const part = partOf(src, lo), face = gface - f0[lo];
  return face < faceTris(part).nf ? { inst: lo, face } : null;
}

/**
 * the triangle of face `face` (the part's own index) of instance `inst` that is under pixel (x, y): the one containing the pixel
 * centre, nearest to the eye when several do (a face seen from behind itself), else the one nearest to it on screen. A GPU id pass
 * knows the face under a pixel but not the triangle (there is no primitive id in WebGL 2). `{ t, z }` (`z`: view depth of the
 * surface point, 0 when the pixel is outside every triangle) or null for a face with no triangle in front of the eye.
 */
export function faceTriangleAt(src, cam, inst, face, w, h, x, y) {
  const part = partOf(src, inst), tab = faceTris(part);
  if (face >= tab.nf) return null;
  const { T, P, org, sc } = part, pl = placement(src, cam, inst, w, h), cxp = x + 0.5, cyp = y + 0.5;
  let best = null, bz = Infinity, near = null, nd = Infinity;
  const sx = [0, 0, 0], sy = [0, 0, 0], sz = [0, 0, 0];
  for (let k = tab.start[face]; k < tab.start[face + 1]; k++) {
    const t = tab.list[k];
    let ok = true;
    for (let c = 0; c < 3; c++) {
      const i = T[3 * t + c], s = pl.proj((P[3 * i] - org[0]) * sc, (P[3 * i + 1] - org[1]) * sc, (P[3 * i + 2] - org[2]) * sc);
      if (s[0] !== s[0]) { ok = false; break; }
      sx[c] = s[0]; sy[c] = s[1]; sz[c] = s[2];
    }
    if (!ok) continue;
    const d = (sy[1] - sy[2]) * (sx[0] - sx[2]) + (sx[2] - sx[1]) * (sy[0] - sy[2]);
    if (d !== 0) {
      const l0 = ((sy[1] - sy[2]) * (cxp - sx[2]) + (sx[2] - sx[1]) * (cyp - sy[2])) / d, l1 = ((sy[2] - sy[0]) * (cxp - sx[2]) + (sx[0] - sx[2]) * (cyp - sy[2])) / d, l2 = 1 - l0 - l1;
      if (l0 >= -1e-9 && l1 >= -1e-9 && l2 >= -1e-9) {
        const z = 1 / (l0 / sz[0] + l1 / sz[1] + l2 / sz[2]);
        if (z < bz) { bz = z; best = t; }
        continue;
      }
    }
    const e = Math.min(segDist2(cxp, cyp, sx[0], sy[0], sx[1], sy[1]), segDist2(cxp, cyp, sx[1], sy[1], sx[2], sy[2]), segDist2(cxp, cyp, sx[2], sy[2], sx[0], sy[0]));
    if (e < nd) { nd = e; near = t; }
  }
  if (best !== null) return { t: best, z: bz };
  return near === null ? null : { t: near, z: 0 };
}

/**
 * what is under pixel (x, y) of a GPU id pass that gave global face `gface` there (no triangle ids): the same record as `pickAt`
 * (the picked triangle is found inside the face, see `faceTriangleAt`), or null when the face is unknown or has no triangle in view
 */
export function pickFace(src, cam, gface, w, h, x, y, radius = 6) {
  const o = instOfFace(src, gface);
  if (!o) return null;
  const hit = faceTriangleAt(src, cam, o.inst, o.face, w, h, x | 0, y | 0);
  if (!hit) return null;
  return pickTri(src, cam, o.inst, hit.t, w, h, x | 0, y | 0, radius, hit.z > 0 ? 1 / hit.z : 0, -1);
}

/**
 * what is under pixel (x, y) of `fr` (a frame of `render(cam, w, h, { keepDepth: true })`, with the same `cam`): null for the
 * background or a pixel outside the frame, else `{ instance, part, face, triangle, id, point, depth, vertex, endpoint, edge }` (see the
 * file header; `vertex`, `endpoint` and `edge` are null when nothing is within `radius` pixels (default 6), `dist` is in pixels).
 */
export function pickAt(src, cam, fr, x, y, radius = 6) {
  const { w, h } = fr;
  if (!fr.id || !(x >= 0 && y >= 0 && x < w && y < h)) return null;
  x |= 0; y |= 0;
  const id = fr.id[y * w + x];
  if (id < 0) return null;
  // the instance: the last whose first triangle id is not above the id
  const tri0 = src.tri0;
  let lo = 0, hi = src.ni - 1;
  while (lo < hi) { const mid = (lo + hi + 1) >> 1; if (tri0[mid] <= id) lo = mid; else hi = mid - 1; }
  const part = partOf(src, lo), lt = id - tri0[lo];
  if (lt < 0 || lt >= part.F.length) return null;
  return pickTri(src, cam, lo, lt, w, h, x, y, radius, fr.depth ? fr.depth[y * w + x] : 0, id);
}

/** the record of `pickAt` for triangle `lt` (the part's render order) of instance `inst`; `depth` is 1/z at the pixel or 0 */
function pickTri(src, cam, inst, lt, w, h, x, y, radius, depth1, id) {
  const part = partOf(src, inst), r = cam.r, tr = cam.t;
  const { proj, f, cx, cy } = placement(src, cam, inst, w, h);
  const cxp = x + 0.5, cyp = y + 0.5, r2 = radius * radius;
  // the surface point under the pixel centre from the depth (1/z), back to scene coordinates
  let point = null, depth = null;
  if (depth1 > 0) {
    const z = 1 / depth1, vx = (cxp - cx) * z / f, vy = -(cyp - cy) * z / f, vz = -z, dx = vx - tr[0], dy = vy - tr[1], dz = vz - tr[2];
    point = [r[0] * dx + r[3] * dy + r[6] * dz, r[1] * dx + r[4] * dy + r[7] * dz, r[2] * dx + r[5] * dy + r[8] * dz];
    depth = z;
  }
  // the corners
  const { T, P, org, sc } = part, corner = [T[3 * lt], T[3 * lt + 1], T[3 * lt + 2]], sx = [0, 0, 0], sy = [0, 0, 0];
  let vertex = null, vbest = r2;
  for (let k = 0; k < 3; k++) {
    const i = corner[k], q = [(P[3 * i] - org[0]) * sc, (P[3 * i + 1] - org[1]) * sc, (P[3 * i + 2] - org[2]) * sc], s = proj(q[0], q[1], q[2]);
    sx[k] = s[0]; sy[k] = s[1];
    const d2 = (s[0] - cxp) ** 2 + (s[1] - cyp) ** 2;
    if (d2 <= vbest) { vbest = d2; vertex = { index: part.vperm ? part.vperm[i] : i, p: q, dist: Math.sqrt(d2) }; }
  }
  // the edge: the picked face's B-rep edges, else the picked triangle's sides; the endpoint: the nearest end of one of those edges
  let edge = null, ebest = r2, endpoint = null, pbest = r2;
  const tab = faceEdges(part), face = part.F[lt], f0 = src.face0 ? src.face0[inst] : 0;
  if (tab) {
    const ed = part.edges, E = ed.E, EP = ed.P;
    if (face < tab.nf) for (let k = tab.start[face]; k < tab.start[face + 1]; k++) {
      const e = tab.list[k], p0 = E[6 * e], n = E[6 * e + 1];
      let px0 = 0, py0 = 0, ok = false;
      for (let j = 0; j < n; j++) {
        const s = proj(EP[3 * (p0 + j)], EP[3 * (p0 + j) + 1], EP[3 * (p0 + j) + 2]);
        const good = s[0] === s[0], px1 = s[0], py1 = s[1];
        if (good && (j === 0 || j === n - 1)) {
          const d2 = (px1 - cxp) ** 2 + (py1 - cyp) ** 2;
          if (d2 <= pbest) { pbest = d2; endpoint = { edge: e, end: j === 0 ? 0 : 1, p: [EP[3 * (p0 + j)], EP[3 * (p0 + j) + 1], EP[3 * (p0 + j) + 2]], dist: Math.sqrt(d2) }; }
        }
        if (j && ok && good) {
          const d2 = segDist2(cxp, cyp, px0, py0, px1, py1);
          if (d2 <= ebest) {
            ebest = d2;
            const fa = E[6 * e + 3], fb = E[6 * e + 4];
            edge = { index: e, brep: true, kind: E[6 * e + 2], faces: [fa === NONE ? -1 : fa + f0, fb === NONE ? -1 : fb + f0], dist: Math.sqrt(d2) };
          }
        }
        px0 = px1; py0 = py1; ok = good;
      }
    }
  } else {
    for (let k = 0; k < 3; k++) {
      const k2 = (k + 1) % 3;
      if (sx[k] !== sx[k] || sx[k2] !== sx[k2]) continue;
      const d2 = segDist2(cxp, cyp, sx[k], sy[k], sx[k2], sy[k2]);
      if (d2 <= ebest) {
        ebest = d2;
        const va = corner[k], vb = corner[k2];
        edge = { index: -1, brep: false, vertices: [part.vperm ? part.vperm[va] : va, part.vperm ? part.vperm[vb] : vb], dist: Math.sqrt(d2) };
      }
    }
  }
  return { instance: inst, part: src.part ? src.part[inst] : 0, face: face + f0, triangle: part.perm ? part.perm[lt] : lt, id, point, depth, vertex, endpoint, edge };
}
