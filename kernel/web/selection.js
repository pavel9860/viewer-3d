// Selection (T4.5), CATIA V5 style, on the WebGL page.
// What is under the cursor comes from an id pass (gl.js `drawIds`: the global face id of every pixel, the same vertices, matrices,
// culling and depth as the picture), read one pixel at a time for hover and click and as a rectangle for box and trap selection.
// The id buffer is redrawn only when something it shows changed (camera, size, hidden set, model) and only when a pointer
// action needs it; a mouse move over an unchanged view is one 1-pixel read. Instance, face, edge and vertex are told apart by the filter:
//   instance  the tree instance that owns the face under the pixel (what the specification tree selects)
//   face      the global face id
//   edge      the nearest B-rep edge of the face under the pixel within a few pixels (pick.js, the file's exact edge table)
//   vertex    the nearest B-rep vertex (an end of one of that face's edges; a mesh corner when the part has no edges)
// The id pass has no triangle id (WebGL 2 has no primitive id): pick.js finds the triangle inside the face when edge or vertex need it.
// Instances are the page's `S.selected` (one flag per tree instance, as the tree and the drawing use it); faces are drawn by the shader
// from a face-id texture (gl.js `setFaces`), edges and vertices on an overlay canvas.
import { pickFace, placement, partOf, instOfFace, faceEdges } from './pick.js';

export const FILTERS = ['instance', 'face', 'edge', 'vertex'];
export const TRAPS = { rect: 'Rectangle trap', poly: 'Polygon trap', free: 'Freehand trap' };
const RADIUS = 6, NONE = 0xffffffff;

/** the pick.js source of a prepared mesh as the WebGL page draws it (parts in their own coordinates, level 0; decoded when read) */
export function pickSourceOf(m) {
  const sc = m.scene;
  if (!sc) {
    return { ni: 1, tri0: new Uint32Array([0, m.nt]), part: null, face0: [0], M: [1, 0, 0, 0, 1, 0, 0, 0, 1], t: [0, 0, 0],
      parts: [{ get T() { return m.T; }, get F() { return m.F; }, get P() { return m.P; }, org: m.org, sc: m.sc, perm: null, vperm: null,
        get edges() { const e = m.edges; return e && e.ne > 0 ? { P: e.P, E: e.E } : null; } }] };
  }
  const ni = sc.ni, tri0 = new Uint32Array(ni + 1), M = new Float64Array(9 * ni), t = new Float64Array(3 * ni);
  for (let i = 0; i < ni; i++) {
    tri0[i + 1] = tri0[i] + sc.parts[sc.inst.part[i]].levels[0].nt;
    for (let q = 0; q < 9; q++) M[9 * i + q] = sc.s * sc.inst.M[9 * i + q];
    for (let q = 0; q < 3; q++) t[3 * i + q] = sc.s * (sc.inst.t[3 * i + q] - sc.c[q]);
  }
  const parts = sc.parts.map(p => ({ get T() { return p.levels[0].T; }, get F() { return p.levels[0].F; }, get P() { return p.levels[0].P; },
    org: [0, 0, 0], sc: 1, perm: null, vperm: null, get edges() { const e = p.edges; return e && e.ne > 0 ? { P: e.P, E: e.E } : null; } }));
  return { ni, tri0, part: sc.inst.part, face0: sc.inst.face0, M, t, parts };
}

/**
 * ctx: `S` (page state: model, inst, hidden, selected, view, refining, hv, mv), `R` (gl.js renderer), `cv` the canvas, `ov` the overlay
 * canvas, `camera()` the view as gl.js takes it, `redraw()`, `select(ids, mode)` the page's instance selection (mode false: replace
 * and clear everything, true: toggle, 'add'), `instAtTri(t)` the tree instance owning placed triangle t (or -1), `msg(text)`.
 */
export function createSelection(ctx) {
  const { S, R, cv, ov, camera, redraw, select, instAtTri, msg, onChange = () => {} } = ctx;
  const sub = { face: new Map(), edge: new Map(), vertex: new Map() };
  const X = { filter: 'instance', trap: null, hover: null, mouse: null, key: '', src: null, srcModel: null, raf: 0, painted: false, drag: null, poly: null, shape: null, failed: false, stats: { hover: [], pass: [] } };
  const dpr = () => cv.width / (cv.clientWidth || cv.width);

  const src = () => {
    if (X.srcModel !== S.model) { X.srcModel = S.model; X.src = S.model ? pickSourceOf(S.model) : null; X.first = null; X.range = new Map(); X.key = ''; }
    return X.src;
  };
  /** the id pass can be read: a model whose full mesh is loaded, and a GPU that renders to R32UI */
  const ready = () => !!S.model && !S.refining && !X.failed;

  // ---- the id buffer --------------------------------------------------------------------------------------------------
  const keyOf = () => { const c = camera(); return `${S.mv}|${cv.width}x${cv.height}|${S.hv}|${c.r.join()}|${c.t.join()}|${c.tanHalf}`; };
  /** redraw the id pass when the view, the size or the hidden set changed since the last one; false when the GPU cannot */
  function ensureIds() {
    const k = keyOf();
    if (k === X.key) return true;
    const t0 = performance.now();
    if (!R.drawIds(camera(), { hidden: S.hidden, selected: S.selected, section: S.section && S.section.on ? S.section : null })) { X.failed = true; return false; }
    X.key = k; X.stats.pass.push(performance.now() - t0);
    return true;
  }
  const clip = (px, py) => px >= 0 && py >= 0 && px < cv.width && py < cv.height;
  /** the global face id under device pixel (px, py), -1 for the background */
  function faceAt(px, py) {
    if (!ready() || !ensureIds() || !clip(px, py)) return -1;
    return R.readIds(px | 0, py | 0, 1, 1)[0] - 1;
  }
  /** a w x h rectangle of ids (face + 1) from (x0, y0), read in bands so a 4K frame does not need a 130 MB read */
  function readRect(x0, y0, w, h) {
    const out = new Uint32Array(w * h), band = Math.max(1, Math.floor(1e6 / w));
    for (let y = 0; y < h; y += band) { const n = Math.min(band, h - y); out.set(R.readIds(x0, y0 + y, w, n), y * w); }
    return out;
  }

  // ---- owners and ranges --------------------------------------------------------------------------------------------------
  const ownerOfPl = j => instAtTri(src().tri0[j]);
  function ownerOfFace(g) {
    const sr = src(), o = instOfFace(sr, g);
    if (!o) return -1;
    if (S.model.scene) return ownerOfPl(o.inst);
    if (!X.first) {
      const F = sr.parts[0].F, nt = F.length;
      let nf = 0; for (let t = 0; t < nt; t++) if (F[t] >= nf) nf = F[t] + 1;
      X.first = new Uint32Array(nf).fill(NONE);
      for (let t = nt - 1; t >= 0; t--) X.first[F[t]] = t;
    }
    return instAtTri(X.first[g]);
  }
  /** the global face ids [lo, hi) of tree instance i (its placements' faces follow each other) */
  function faceRange(i) {
    if (X.range.has(i)) return X.range.get(i);
    const sr = src(), [t0, n] = S.inst[i].tri;
    let r = null;
    if (S.model.scene) {
      const lower = t => { let a = 0, b = sr.ni; while (a < b) { const m = (a + b) >> 1; if (sr.tri0[m] < t) a = m + 1; else b = m; } return a; };
      const j0 = lower(t0), j1 = lower(t0 + n);
      if (j0 < j1) r = [sr.face0[j0], j1 < sr.ni ? sr.face0[j1] : NONE];
    } else {
      const F = sr.parts[0].F;
      let lo = NONE, hi = 0;
      for (let t = t0; t < t0 + n; t++) { if (F[t] < lo) lo = F[t]; if (F[t] >= hi) hi = F[t] + 1; }
      if (lo < hi) r = [lo, hi];
    }
    X.range.set(i, r);
    return r;
  }

  // ---- what is under a pixel, by filter ----------------------------------------------------------------------------------------
  const q5 = v => Math.round(v * 1e5);
  /** `{ kind, key, inst (tree instance), ... }` for the filter, or null */
  const hitAt = (px, py, filter = X.filter) => hitFromFace(faceAt(px, py), px, py, filter);
  /** the hit for the filter given the face `g` under pixel (px, py) */
  function hitFromFace(g, px, py, filter = X.filter) {
    if (g < 0) return null;
    const inst = ownerOfFace(g);
    if (inst < 0) return null;
    if (filter === 'instance') return { kind: 'instance', key: inst, inst, gface: g };
    if (filter === 'face') return { kind: 'face', key: g, gface: g, inst };
    const sr = src(), [w, h] = R.idSize(), pk = pickFace(sr, camera(), g, w, h, px, py, RADIUS * dpr());
    if (!pk) return null;
    const pl = pk.instance;
    if (filter === 'edge') return pk.edge && pk.edge.brep ? { kind: 'edge', key: `${pl}:${pk.edge.index}`, pl, e: pk.edge.index, inst, gface: g } : null;
    if (pk.endpoint) { const p = pk.endpoint.p; return { kind: 'vertex', key: `${pl}:${q5(p[0])},${q5(p[1])},${q5(p[2])}`, pl, p, inst, gface: g }; }
    if (!faceEdges(partOf(sr, pl)) && pk.vertex) return { kind: 'vertex', key: `${pl}:m${pk.vertex.index}`, pl, p: pk.vertex.p, inst, gface: g };
    return null;
  }

  // ---- the selection ----------------------------------------------------------------------------------------------------------
  const count = () => S.selected.reduce((a, b) => a + b, 0) + sub.face.size + sub.edge.size + sub.vertex.size;
  const nameOf = i => (S.inst[i] ? S.inst[i].name : '?');
  function describeHit(h) {
    if (h.kind === 'instance') return nameOf(h.inst);
    return `${{ face: 'Face', edge: 'Edge', vertex: 'Vertex' }[h.kind]} of ${nameOf(h.inst)}`;
  }
  function describe() {
    const ni = S.selected.reduce((a, b) => a + b, 0), nf = sub.face.size, ne = sub.edge.size, nv = sub.vertex.size, total = ni + nf + ne + nv;
    if (!total) return 'Select an object or a command';
    if (total === 1) return ni ? nameOf(S.selected.indexOf(1)) : describeHit([...sub.face.values(), ...sub.edge.values(), ...sub.vertex.values()][0]);
    const word = (n, w) => (n === 1 ? w : w === 'vertex' ? 'vertices' : w + 's');
    return [[ni, 'object'], [nf, 'face'], [ne, 'edge'], [nv, 'vertex']].filter(([n]) => n).map(([n, w]) => `${n} ${word(n, w)}`).join(', ') + ' selected';
  }
  function changed() {
    R.setFaces(new Set(sub.face.keys()));
    msg(describe()); onChange(); paint(); redraw();
  }
  /** drop the faces, edges and vertices from the selection (instances are the page's) */
  function clearSub() { const n = sub.face.size + sub.edge.size + sub.vertex.size; sub.face.clear(); sub.edge.clear(); sub.vertex.clear(); if (n) R.setFaces(null); return n; }
  function clear() { if (!count()) return false; select([], false); return true; }
  /** items: hits as `hitAt` gives them. mode: false replace, true toggle (all selected: remove them), 'add' */
  function apply(items, mode) {
    if (!mode) select([], false); // the page clears instances and, through `reset sub`, ours
    const inst = items.filter(i => i.kind === 'instance').map(i => i.inst);
    if (inst.length) select(inst, mode === true ? true : 'add');
    for (const kind of ['face', 'edge', 'vertex']) {
      const its = items.filter(i => i.kind === kind), m = sub[kind];
      if (!its.length) continue;
      if (mode === true && its.every(i => m.has(i.key))) for (const i of its) m.delete(i.key);
      else for (const i of its) m.set(i.key, i);
    }
    changed();
  }
  function click(px, py, { ctrl = false, shift = false } = {}) {
    const h = hitAt(px, py), mode = ctrl ? true : shift ? 'add' : false;
    if (!h) { if (!mode) clear(); return null; }
    apply([h], mode);
    return h;
  }

  // ---- hover (pre-highlight) --------------------------------------------------------------------------------------------------
  function setHover(h) {
    const a = X.hover;
    if ((a && a.kind) === (h && h.kind) && (a && a.key) === (h && h.key)) return;
    X.hover = h;
    let range = null;
    if (h && h.kind === 'instance') range = faceRange(h.inst);
    else if (h && h.kind === 'face') range = [h.gface, h.gface + 1];
    R.setHover(range);
    msg(h ? describeHit(h) : describe());
    redraw();
  }
  /**
   * One step of the hover, once per frame: the answers of the id reads the GPU has finished are applied (the newest one for the
   * current id buffer), and a new read is asked for when the pointer or the view moved. Nothing here waits for the GPU: the id
   * pass is only submitted and the pixel is read into a buffer that is mapped a frame or two later.
   */
  function tick() {
    X.raf = 0;
    const t0 = performance.now();
    let latest = null;
    for (const r of R.pollIds()) if (r.tag === X.key) latest = r;
    if (latest) setHover(hitFromFace(latest.id - 1, latest.x, latest.y));
    const m = X.mouse;
    let waiting = false;   // the pointer wants an answer but the view is moving or the mesh is loading: look again next frame
    if (m && !X.drag && !S.tool && !S.normalMode && !X.failed && (!X.asked || X.asked[0] !== m[0] || X.asked[1] !== m[1] || X.asked[2] !== keyOf())) {
      if (!ready() || S.busy) waiting = true;
      else if (R.pendingIds() < 2) { if (clip(m[0], m[1]) && ensureIds()) { R.requestId(m[0] | 0, m[1] | 0, X.key); X.asked = [m[0], m[1], X.key]; } }
      else waiting = true;
    }
    if (R.pendingIds() || waiting) X.raf = requestAnimationFrame(tick);
    X.stats.hover.push(performance.now() - t0);
  }
  const schedule = () => { if (!X.raf) X.raf = requestAnimationFrame(tick); };
  /** the pointer is at device pixel (px, py) of the canvas: pre-highlight what is under it, at most once per frame */
  function hoverAt(px, py) { X.mouse = [px, py]; schedule(); }
  /** every hover read is answered and applied (for tests) */
  async function settle() {
    for (let i = 0; i < 1500 && (X.raf || R.pendingIds()); i++) {
      // a page that is not shown gets no animation frames: the step is run here
      if (X.raf) { cancelAnimationFrame(X.raf); X.raf = 0; tick(); }
      await new Promise(r => setTimeout(r, 5));
    }
  }
  function hoverOut() { X.mouse = null; X.asked = null; if (X.hover) setHover(null); }
  /** the view or the hidden set changed: what was under the pointer is unknown until it stops */
  function invalidate() { X.key = ''; X.asked = null; if (X.hover) { X.hover = null; R.setHover(null); } if (X.mouse) schedule(); }

  // ---- box and trap selection ---------------------------------------------------------------------------------------------------
  /** the pixel mask of a polygon (device pixels): 1 inside, over the bounding box x0, y0, w, h */
  function polyMask(pts, x0, y0, w, h) {
    const mask = new Uint8Array(w * h), n = pts.length;
    for (let y = 0; y < h; y++) {
      const yc = y0 + y + 0.5, xs = [];
      for (let i = 0; i < n; i++) {
        const a = pts[i], b = pts[(i + 1) % n];
        if ((a[1] <= yc) !== (b[1] <= yc)) xs.push(a[0] + (yc - a[1]) / (b[1] - a[1]) * (b[0] - a[0]));
      }
      xs.sort((p, q) => p - q);
      for (let k = 0; k + 1 < xs.length; k += 2) {
        const from = Math.max(0, Math.ceil(xs[k] - 0.5 - x0)), to = Math.min(w - 1, Math.floor(xs[k + 1] - 0.5 - x0));
        for (let x = from; x <= to; x++) mask[y * w + x] = 1;
      }
    }
    return mask;
  }
  /**
   * everything the filter admits that is visible inside the shape: { type: 'rect', x0, y0, x1, y1 } or { type: 'poly', pts } (device
   * pixels). Instances and faces are those with a visible pixel inside; edges and vertices those of the visible faces whose polyline
   * (end, for a vertex) is inside and not hidden behind another face. Returns the items (hits).
   */
  function itemsIn(shape, filter = X.filter) {
    if (!ready() || !ensureIds()) return [];
    const [W, H] = R.idSize(), sr = src();
    let xa, ya, xb, yb;
    if (shape.type === 'rect') { xa = Math.min(shape.x0, shape.x1); xb = Math.max(shape.x0, shape.x1); ya = Math.min(shape.y0, shape.y1); yb = Math.max(shape.y0, shape.y1); }
    else { xa = Math.min(...shape.pts.map(p => p[0])); xb = Math.max(...shape.pts.map(p => p[0])); ya = Math.min(...shape.pts.map(p => p[1])); yb = Math.max(...shape.pts.map(p => p[1])); }
    // the read rectangle is one pixel larger on every side for the visibility test of edge points near the border
    const bx0 = Math.max(0, Math.floor(xa) - 1), by0 = Math.max(0, Math.floor(ya) - 1), bx1 = Math.min(W, Math.ceil(xb) + 1), by1 = Math.min(H, Math.ceil(yb) + 1), bw = bx1 - bx0, bh = by1 - by0;
    if (bw <= 0 || bh <= 0) return [];
    const ids = readRect(bx0, by0, bw, bh);
    const mask = shape.type === 'poly' ? polyMask(shape.pts, bx0, by0, bw, bh) : null;
    const inside = (x, y) => {
      if (x < bx0 || y < by0 || x >= bx1 || y >= by1) return false;
      if (mask) return mask[(y - by0) * bw + (x - bx0)] === 1;
      return x + 0.5 >= xa && x + 0.5 <= xb && y + 0.5 >= ya && y + 0.5 <= yb;
    };
    const faces = new Set();
    let last = 0;
    for (let y = 0; y < bh; y++) for (let x = 0; x < bw; x++) {
      const v = ids[y * bw + x];
      if (v === last || !v) { last = v; continue; }
      last = v;
      if (!faces.has(v - 1) && inside(bx0 + x, by0 + y)) faces.add(v - 1);
    }
    if (filter === 'face') return [...faces].map(g => ({ kind: 'face', key: g, gface: g, inst: ownerOfFace(g) })).filter(h => h.inst >= 0);
    if (filter === 'instance') { const seen = new Set(); for (const g of faces) seen.add(ownerOfFace(g)); seen.delete(-1); return [...seen].map(i => ({ kind: 'instance', key: i, inst: i })); }
    // edges and vertices
    const cam = camera(), items = new Map(), pls = new Map();
    const seenEdge = new Set();
    const visible = (x, y, ga, gb) => {
      for (let dy = -1; dy <= 1; dy++) for (let dx = -1; dx <= 1; dx++) {
        const xx = Math.floor(x) + dx, yy = Math.floor(y) + dy;
        if (xx < bx0 || yy < by0 || xx >= bx1 || yy >= by1) continue;
        const v = ids[(yy - by0) * bw + (xx - bx0)] - 1;
        if (v === ga || v === gb) return true;
      }
      return false;
    };
    for (const g of faces) {
      const o = instOfFace(sr, g);
      if (!o) continue;
      const part = partOf(sr, o.inst), tab = faceEdges(part);
      if (!tab || o.face >= tab.nf) continue;
      let pl = pls.get(o.inst); if (!pl) pls.set(o.inst, pl = placement(sr, cam, o.inst, W, H));
      const { E, P } = part.edges, f0 = sr.face0[o.inst], inst = ownerOfFace(g);
      for (let k = tab.start[o.face]; k < tab.start[o.face + 1]; k++) {
        const e = tab.list[k], ekey = `${o.inst}:${e}`;
        if (seenEdge.has(ekey)) continue;
        seenEdge.add(ekey);
        const p0 = E[6 * e], n = E[6 * e + 1], fa = E[6 * e + 3], fb = E[6 * e + 4], ga = fa === NONE ? -2 : fa + f0, gb = fb === NONE ? -2 : fb + f0;
        let any = false;
        for (let j = 0; j < n; j++) {
          const s = pl.proj(P[3 * (p0 + j)], P[3 * (p0 + j) + 1], P[3 * (p0 + j) + 2]);
          if (s[0] !== s[0] || !inside(Math.floor(s[0]), Math.floor(s[1])) || !visible(s[0], s[1], ga, gb)) continue;
          any = true;
          if (filter === 'vertex' && (j === 0 || j === n - 1)) {
            const p = [P[3 * (p0 + j)], P[3 * (p0 + j) + 1], P[3 * (p0 + j) + 2]], key = `${o.inst}:${q5(p[0])},${q5(p[1])},${q5(p[2])}`;
            if (!items.has(key)) items.set(key, { kind: 'vertex', key, pl: o.inst, p, inst });
          }
          if (filter === 'edge') break;
        }
        if (filter === 'edge' && any) items.set(ekey, { kind: 'edge', key: ekey, pl: o.inst, e, inst });
      }
    }
    return [...items.values()];
  }
  function shapeSelect(shape, mods = {}) {
    const items = itemsIn(shape), mode = mods.ctrl ? true : mods.shift ? 'add' : false;
    if (!items.length && !mode) { clear(); return items; }
    if (items.length) apply(items, mode);
    return items;
  }
  /** the box from (x0, y0) to (x1, y1), device pixels */
  const box = (x0, y0, x1, y1, mods) => shapeSelect({ type: 'rect', x0, y0, x1, y1 }, mods);

  // pointer gestures of the trap tools. `dragStart` is called for a left press that starts a selection gesture instead of a rotation
  function dragStart(px, py, mods) {
    const tool = X.trap || 'rect';
    X.drag = { tool, x0: px, y0: py, pts: [[px, py]], moved: false, mods };
    if (tool === 'poly' && !X.poly) X.poly = { pts: [], mods };
  }
  function dragMove(px, py) {
    X.mouse = [px, py];
    const d = X.drag;
    if (d) {
      if (Math.hypot(px - d.x0, py - d.y0) > 3 * dpr()) d.moved = true;
      if (d.tool === 'free' && d.moved) d.pts.push([px, py]);
      X.shape = d.tool === 'rect' && d.moved ? { type: 'rect', x0: d.x0, y0: d.y0, x1: px, y1: py } : d.tool === 'free' && d.moved ? { type: 'poly', pts: d.pts } : X.shape;
    }
    if (X.poly) X.shape = { type: 'poly', pts: [...X.poly.pts, [px, py]], open: true };
    if (d || X.poly) paint();
  }
  function endShape() { X.shape = null; X.poly = null; paint(); }
  /** the left button was released: finish the gesture (a click without movement is a click select, or a polygon point) */
  function dragEnd(px, py, mods) {
    const d = X.drag; X.drag = null;
    if (!d) return;
    const m = { ctrl: d.mods.ctrl || mods.ctrl, shift: d.mods.shift || mods.shift };
    if (d.tool === 'poly') {
      X.poly.pts.push([d.x0, d.y0]);
      X.shape = { type: 'poly', pts: [...X.poly.pts, [px, py]], open: true };
      paint();
      return;
    }
    X.shape = null; paint();
    if (!d.moved) { click(px, py, m); return; }
    if (d.tool === 'rect') box(d.x0, d.y0, px, py, m);
    else if (d.pts.length >= 3) shapeSelect({ type: 'poly', pts: d.pts }, m);
  }
  /** close the polygon being drawn and select with it (double click or Enter) */
  function closePoly() {
    const p = X.poly; if (!p) return false;
    const pts = p.pts.filter((q, i) => !i || Math.hypot(q[0] - p.pts[i - 1][0], q[1] - p.pts[i - 1][1]) > 1);
    X.poly = null; X.shape = null; paint();
    if (pts.length >= 3) shapeSelect({ type: 'poly', pts }, p.mods); else msg('A polygon needs three points', true);
    return true;
  }
  /** Esc: end a gesture in progress; true when there was one */
  function cancel() { const was = !!(X.drag || X.poly || X.shape); X.drag = null; endShape(); return was; }
  function setTrap(t) { cancel(); X.trap = t && TRAPS[t] ? t : null; msg(X.trap ? `${TRAPS[X.trap]}: ${X.trap === 'poly' ? 'click the corners, double-click or Enter closes' : 'drag in the view'} (Ctrl toggles, Shift adds, Esc ends)` : 'Select an object or a command'); }
  function setFilter(f) { if (!FILTERS.includes(f)) return; X.filter = f; X.asked = null; setHover(null); if (X.mouse) hoverAt(...X.mouse); msg(`Selection filter: ${f}`); }

  // ---- the overlay: edges and vertices, selected and hovered, and the rubber band --------------------------------------------------
  function paint() {
    const hv = X.hover && (X.hover.kind === 'edge' || X.hover.kind === 'vertex') ? X.hover : null;
    const need = hv || sub.edge.size || sub.vertex.size || X.shape;
    if (!need && !X.painted) return;
    if (ov.width !== cv.width || ov.height !== cv.height) { ov.width = cv.width; ov.height = cv.height; }
    const c = ov.getContext('2d');
    c.clearRect(0, 0, ov.width, ov.height);
    X.painted = !!need;
    if (!need) return;
    const k = dpr(), sr = src(), cam = camera(), pls = new Map();
    const plOf = j => { let p = pls.get(j); if (!p) pls.set(j, p = placement(sr, cam, j, cv.width, cv.height)); return p; };
    const edge = (it, col, wd) => {
      const ed = partOf(sr, it.pl).edges; if (!ed) return;
      const pl = plOf(it.pl), p0 = ed.E[6 * it.e], n = ed.E[6 * it.e + 1];
      c.strokeStyle = col; c.lineWidth = wd * k; c.beginPath();
      let pen = false;
      for (let j = 0; j < n; j++) {
        const s = pl.proj(ed.P[3 * (p0 + j)], ed.P[3 * (p0 + j) + 1], ed.P[3 * (p0 + j) + 2]);
        if (s[0] !== s[0]) { pen = false; continue; }
        if (pen) c.lineTo(s[0], s[1]); else c.moveTo(s[0], s[1]);
        pen = true;
      }
      c.stroke();
    };
    const vertex = (it, col, r) => {
      const s = plOf(it.pl).proj(it.p[0], it.p[1], it.p[2]);
      if (s[0] !== s[0]) return;
      c.fillStyle = col; c.strokeStyle = '#000'; c.lineWidth = k;
      c.beginPath(); c.rect(s[0] - r * k, s[1] - r * k, 2 * r * k, 2 * r * k); c.fill(); c.stroke();
    };
    c.lineJoin = 'round'; c.lineCap = 'round';
    for (const it of sub.edge.values()) edge(it, '#ff9a1e', 3);
    for (const it of sub.vertex.values()) vertex(it, '#ff9a1e', 4);
    if (hv) { if (hv.kind === 'edge') edge(hv, '#3cb4ff', 3.5); else vertex(hv, '#3cb4ff', 5); }
    const sh = X.shape;
    if (sh) {
      c.lineWidth = k; c.setLineDash([6 * k, 4 * k]); c.fillStyle = 'rgba(255,255,255,0.12)';
      for (const col of ['#000', '#fff']) {
        c.strokeStyle = col; c.lineDashOffset = col === '#fff' ? 5 * k : 0; c.beginPath();
        if (sh.type === 'rect') c.rect(Math.min(sh.x0, sh.x1), Math.min(sh.y0, sh.y1), Math.abs(sh.x1 - sh.x0), Math.abs(sh.y1 - sh.y0));
        else { sh.pts.forEach((p, i) => (i ? c.lineTo(p[0], p[1]) : c.moveTo(p[0], p[1]))); if (!sh.open) c.closePath(); }
        c.stroke();
      }
      if (sh.type === 'rect') { c.fillRect(Math.min(sh.x0, sh.x1), Math.min(sh.y0, sh.y1), Math.abs(sh.x1 - sh.x0), Math.abs(sh.y1 - sh.y0)); }
      c.setLineDash([]);
    }
  }
  /** a new model: nothing selected, nothing hovered */
  function reset() { sub.face.clear(); sub.edge.clear(); sub.vertex.clear(); X.hover = null; X.key = ''; X.srcModel = null; X.failed = false; X.drag = null; X.poly = null; X.shape = null; R.setHover(null); R.setFaces(null); paint(); }

  return {
    X, sub, FILTERS, ready, hitAt, faceAt, itemsIn, click, box, shapeSelect, apply, clear, clearSub, count, describe, changed, reset, paint, invalidate,
    hoverAt, hoverOut, settle, tick, hitFromFace, dragStart, dragMove, dragEnd, closePoly, cancel, setTrap, setFilter, faceRange, ownerOfFace, src, ensureIds, readRect,
    get filter() { return X.filter; }, get trap() { return X.trap; }, get hover() { return X.hover; }, get dragging() { return !!X.drag; }, get drawing() { return !!(X.drag || X.poly); },
  };
}
