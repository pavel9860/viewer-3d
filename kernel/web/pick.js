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
function faceEdges(part) {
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

/**
 * what is under pixel (x, y) of `fr` (a frame of `render(cam, w, h, { keepDepth: true })`, with the same `cam`): null for the
 * background or a pixel outside the frame, else `{ instance, part, face, triangle, id, point, depth, vertex, edge }` (see the
 * file header; `vertex` and `edge` are null when nothing is within `radius` pixels (default 6), `dist` is in pixels).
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
  const inst = lo, part = src.parts[src.part ? src.part[inst] : 0], lt = id - tri0[inst];
  if (lt < 0 || lt >= part.F.length) return null;
  // scene -> view: v = R p + t (the camera looks along -z); part -> view: v = A p + b
  const r = cam.r, tr = cam.t, f = (h / 2) / cam.tanHalf, cx = w / 2, cy = h / 2;
  const M = src.M, o = 9 * inst, q = 3 * inst, tt = src.t;
  const A = [0, 0, 0, 0, 0, 0, 0, 0, 0], b = [0, 0, 0];
  for (let i = 0; i < 3; i++) {
    for (let j = 0; j < 3; j++) A[3 * i + j] = r[3 * i] * M[o + j] + r[3 * i + 1] * M[o + 3 + j] + r[3 * i + 2] * M[o + 6 + j];
    b[i] = r[3 * i] * tt[q] + r[3 * i + 1] * tt[q + 1] + r[3 * i + 2] * tt[q + 2] + tr[i];
  }
  // a part point as screen x, y and view depth (z in front of the eye, NaN x when behind the near plane)
  const out = [0, 0, 0];
  const proj = (px, py, pz) => {
    const vx = A[0] * px + A[1] * py + A[2] * pz + b[0], vy = A[3] * px + A[4] * py + A[5] * pz + b[1], z = -(A[6] * px + A[7] * py + A[8] * pz + b[2]);
    out[2] = z;
    if (z > NEAR) { out[0] = cx + f * vx / z; out[1] = cy - f * vy / z; } else out[0] = NaN;
    return out;
  };
  const cxp = x + 0.5, cyp = y + 0.5, r2 = radius * radius;
  // the surface point under the pixel centre from the depth (1/z), back to scene coordinates
  let point = null, depth = null;
  if (fr.depth && fr.depth[y * w + x] > 0) {
    const z = 1 / fr.depth[y * w + x], vx = (cxp - cx) * z / f, vy = -(cyp - cy) * z / f, vz = -z, dx = vx - tr[0], dy = vy - tr[1], dz = vz - tr[2];
    point = [r[0] * dx + r[3] * dy + r[6] * dz, r[1] * dx + r[4] * dy + r[7] * dz, r[2] * dx + r[5] * dy + r[8] * dz];
    depth = z;
  }
  // the corners
  const { T, P, org, sc } = part, corner = [T[3 * lt], T[3 * lt + 1], T[3 * lt + 2]], sx = [0, 0, 0], sy = [0, 0, 0];
  let vertex = null, vbest = r2;
  for (let k = 0; k < 3; k++) {
    const i = corner[k], s = proj((P[3 * i] - org[0]) * sc, (P[3 * i + 1] - org[1]) * sc, (P[3 * i + 2] - org[2]) * sc);
    sx[k] = s[0]; sy[k] = s[1];
    const d2 = (s[0] - cxp) ** 2 + (s[1] - cyp) ** 2;
    if (d2 <= vbest) { vbest = d2; vertex = { index: part.vperm ? part.vperm[i] : i, dist: Math.sqrt(d2) }; }
  }
  // the edge: the picked face's B-rep edges, else the picked triangle's sides
  let edge = null, ebest = r2;
  const tab = faceEdges(part), face = part.F[lt];
  if (tab) {
    const ed = part.edges, E = ed.E, EP = ed.P;
    if (face < tab.nf) for (let k = tab.start[face]; k < tab.start[face + 1]; k++) {
      const e = tab.list[k], p0 = E[6 * e], n = E[6 * e + 1];
      let px0 = 0, py0 = 0, ok = false;
      for (let j = 0; j < n; j++) {
        const s = proj(EP[3 * (p0 + j)], EP[3 * (p0 + j) + 1], EP[3 * (p0 + j) + 2]);
        const good = s[0] === s[0], px1 = s[0], py1 = s[1];
        if (j && ok && good) {
          const d2 = segDist2(cxp, cyp, px0, py0, px1, py1);
          if (d2 <= ebest) {
            ebest = d2;
            const fa = E[6 * e + 3], fb = E[6 * e + 4], f0 = src.face0 ? src.face0[inst] : 0;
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
  const f0 = src.face0 ? src.face0[inst] : 0;
  return { instance: inst, part: src.part ? src.part[inst] : 0, face: face + f0, triangle: part.perm ? part.perm[lt] : lt, id, point, depth, vertex, edge };
}
