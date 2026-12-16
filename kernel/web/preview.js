// Mesh preview with a CAD-application layout (menu bar, specification tree, view toolbar, compass, axis triad, status bar)
// and CATIA V5 style mouse navigation (nav.js) on the WebGL 2 renderer (gl.js). Files that are not a display file (.kin2) are converted in
// the page by the shared worker pool (pool.js): STEP by the kernel (kbrep.wasm), everything else decoded by cadcore (cadcore.wasm).
// Nothing leaves the machine; any static server with the cross-origin isolation headers serves the page.
import { prepare, pickLevel } from './raster.js';
import { createGlRenderer } from './gl.js';
import * as N from './nav.js';
import { icon } from './icons.js';
import { Pool } from './pool.js';
import { initDecoder } from './kins2.js';
import { normalizeTree, nodeWarnings } from './scene.js';
import { createSelection, FILTERS, TRAPS } from './selection.js';

let workers;
const pool = () => (workers ??= new Pool({ kbrepUrl: new URL('./kbrep.wasm', import.meta.url), cadcoreUrl: new URL('./cadcore.js', import.meta.url) }));

// the display file's chunks are decoded by k.wasm once it is loaded (the JS reference decodes meanwhile)
const decoderReady = initDecoder().catch(() => {});
const T0 = performance.now(); // ms since the navigation started
const Q = new URLSearchParams(location.search);
const $ = id => document.getElementById(id);
const el = (tag, cls, html) => { const e = document.createElement(tag); if (cls) e.className = cls; if (html !== undefined) e.innerHTML = html; return e; };
const cv = $('c');
const R = createGlRenderer(cv, { desynchronized: Q.has('desync'), antialias: Q.get('aa') !== '0', instanced: Q.get('expand') !== '1' });
// ?size=WxH (measurement): the canvas keeps that CSS size whatever the window, so the drawing buffer is that big (4K on a small window)
if (/^\d+x\d+$/.test(Q.get('size') || '')) { const [sw, sh] = Q.get('size').split('x'); cv.style.width = sw + 'px'; cv.style.height = sh + 'px'; }

// render styles (CATIA's View > Render Style)
const STYLES = {
  shading: { label: 'Shading', o: { edges: false } },
  edges: { label: 'Shading with Edges', o: { edges: true, smooth: 'full' } },
  nosmooth: { label: 'Shading with Edges without Smooth Edges', o: { edges: true, smooth: 'hidden' } },
  half: { label: 'Shading with Edges and Hidden Edges Half Visible (smooth edges)', short: 'Shading with Edges, half-visible smooth edges', o: { edges: true, smooth: 'half' } },
  wire: { label: 'Wireframe (edges only)', o: { edges: true, smooth: 'full', fill: false } },
  custom: { label: 'Customize View...', o: null },
};
const VIEW_NAMES = { iso: 'Isometric View', front: 'Front View', back: 'Back View', left: 'Left View', right: 'Right View', top: 'Top View', bottom: 'Bottom View' };

const S = {
  look: newLook(0), fileColors: true, model: null, name: '', inst: [], view: N.newView(), style: 'half', custom: { edges: true, smooth: 'half', fill: true },
  hidden: null, selected: new Uint8Array(0), node: null, treeZoom: 1, cmdTip: '', mv: 0, hv: 0, savedViews: [], info: null, warnings: [], nodeWarnings: [], tool: null, normalMode: false, zoomArea: false, animate: true, anim: null, dirty: false, busy: 0, idle: null, treeShown: true, compass: true, triad: true,
  section: { on: false, n: [0, 0, 1], d: 0, caps: true, curves: true, key: 0 }, secPick: false, secMove: false,
};
const mouse = new N.Mouse();
const size = () => ({ w: cv.clientWidth, h: cv.clientHeight });
const aspect = () => { const { w, h } = size(); return w / h; };

// ---- status, dialogs, popups ------------------------------------------------------------------------------------
const msg = (t, err = false) => { $('msg').textContent = t; $('status').classList.toggle('err', err); };
let modalClose = null;
function dialog(title, body, buttons = [['OK']], cls = '', onclose = null) {
  const m = $('modal'), d = el('div', 'dlg ' + cls), b = el('div', 'body'), bt = el('div', 'btns');
  d.append(el('h3', '', title), b, bt);
  if (typeof body === 'string') b.innerHTML = body; else b.append(body);
  const close = () => { m.classList.remove('on'); m.innerHTML = ''; modalClose = null; if (onclose) onclose(); };
  modalClose = close;
  for (const [label, fn] of buttons) { const x = el('button', '', label); x.onclick = () => { close(); if (fn) fn(); }; bt.append(x); }
  m.innerHTML = ''; m.append(d); m.classList.add('on');
  return { close, body: b };
}
function failure(title, text, detail) {
  msg(`${title}: ${text}`, true);
  const b = el('div'); b.append(el('div', '', text.replace(/</g, '&lt;')));
  if (detail) b.append(el('pre', '', detail.replace(/</g, '&lt;')));
  dialog(title, b, [['OK']], 'err');
}
let popup = null;
function dropPopup() { if (popup) { popup.remove(); popup = null; } }
function closePopup() { dropPopup(); for (const x of document.querySelectorAll('#menubar .open')) x.classList.remove('open'); }
/** a menu at (x, y); items: { label, act, key, checked, disabled, sep, head } (a function for a dynamic state) */
function showMenu(items, x, y, up = false, left = false) {
  dropPopup();
  const p = el('div', 'popup');
  for (const it of items) {
    if (it.sep) { p.append(el('div', 'sep')); continue; }
    if (it.head) { p.append(el('div', 'head', it.head)); continue; }
    const dis = typeof it.disabled === 'function' ? it.disabled() : it.disabled, chk = typeof it.checked === 'function' ? it.checked() : it.checked;
    const r = el('div', 'it' + (dis ? ' dis' : '') + (chk ? ' chk' : ''));
    r.append(el('span', '', it.label)); if (it.key) r.append(el('span', 'k', it.key));
    r.onclick = e => { e.stopPropagation(); if (dis) return; closePopup(); it.act && it.act(); };
    p.append(r);
  }
  document.body.append(p);
  const w = p.offsetWidth, h = p.offsetHeight;
  p.style.left = Math.max(2, Math.min(left ? x - w : x, innerWidth - w - 2)) + 'px';
  p.style.top = Math.max(2, up ? y - h : Math.min(y, innerHeight - h - 2)) + 'px';
  popup = p;
  return p;
}
onmousedown = e => { if (popup && !popup.contains(e.target) && !e.target.closest('#menubar')) closePopup(); };

const styleOpts = () => { const st = STYLES[S.style], o = st.o || { edges: S.custom.edges, smooth: S.custom.smooth, fill: S.custom.fill }; return { ...o, faces: $('faces').checked, style: S.look.active ? S.look : null, fileColors: S.fileColors, section: S.section.on ? S.section : null }; };

// ---- per-instance colour and transparency (Edit > Properties): `S.look.ov` holds r, g, b (0-1, r < 0: the file's / default colour) and the opacity per tree instance
function newLook(n) { const ov = new Float32Array(4 * n); for (let i = 0; i < n; i++) { ov[4 * i] = -1; ov[4 * i + 3] = 1; } return { ov, key: 0, active: false, alphaAny: false }; }
function lookChanged() {
  const L = S.look, n = L.ov.length >> 2; L.active = false; L.alphaAny = false;
  for (let i = 0; i < n; i++) { if (L.ov[4 * i] >= 0 || L.ov[4 * i + 3] < 1) L.active = true; if (L.ov[4 * i + 3] < 1) L.alphaAny = true; }
  L.key++; sel.invalidate(); redraw();
}
/** set the colour ([r, g, b] 0-255, null: the original colour, undefined: unchanged) and the opacity (0-1, undefined: unchanged) of the instances */
function setLook(ids, { color, alpha } = {}) {
  const ov = S.look.ov;
  for (const i of ids) {
    if (color === null) { ov[4 * i] = -1; ov[4 * i + 1] = 0; ov[4 * i + 2] = 0; } else if (color) { ov[4 * i] = color[0] / 255; ov[4 * i + 1] = color[1] / 255; ov[4 * i + 2] = color[2] / 255; }
    if (alpha !== undefined) ov[4 * i + 3] = Math.max(0.05, Math.min(1, alpha));
  }
  lookChanged();
}
/** back to the file's or default colour and full opacity (no ids: every instance) */
function resetLook(ids) { setLook(ids || S.inst.map((_, i) => i), { color: null, alpha: 1 }); }
/** Edit > Properties: the node's data (name, type, path, file, release / format, counts, visibility, warnings, file properties) and the colour and transparency of its instances */
function propertiesDialog(node) {
  if (!(node && node.kids)) node = currentNode();
  const ids = node ? instsOf(node) : selectedIds();
  if (!node && !ids.length) return msg('Select an object first', true);
  const i0 = ids[0], ov = S.look.ov, own = ids.length && ov[4 * i0] >= 0, hex = c => '#' + [0, 1, 2].map(k => Math.round(c[k] * 255).toString(16).padStart(2, '0')).join('');
  const b = el('div');
  let html = '';
  if (node) {
    const pr = Object.fromEntries((node.props || []).map(([k, v]) => [String(k).toLowerCase(), String(v)]));
    const tri = ids.reduce((a, i) => a + S.inst[i].tri[1], 0), hid = ids.length && S.hidden ? ids.filter(i => S.hidden[i]).length : 0;
    const nw = (node.warnings || []).concat(node._parent ? [] : S.warnings || []);
    const rows = [['Name', node.name], ['Type', KINDS[node._kind]], ['Path', nodePath(node)], ['File', pr.file || pr.path || S.name], ['Release / format', pr.release || pr.version || S.info.format],
      ['Instances', ids.length], ['Triangles', tri.toLocaleString('en-US')], ['Visibility', !ids.length ? 'no geometry' : hid === 0 ? 'shown' : hid === ids.length ? 'hidden' : `${hid} of ${ids.length} hidden`],
      ...(node.props || []).filter(([k]) => !/^(file|path|release|version|kind|type|node kind)$/i.test(k)).map(([k, v]) => [k, v]), ['Warnings', nw.length ? nw.join('; ') : 'none']];
    html += '<table class="prt">' + rows.map(([k, v]) => `<tr><td>${esc(k)}</td><td>${esc(v)}</td></tr>`).join('') + '</table>';
  }
  if (ids.length) html += `<div>${ids.length} object${ids.length > 1 ? 's' : ''}: ${esc(S.inst[i0].name || '')}</div>
    <label><input type="checkbox" id="pr-own" ${own ? 'checked' : ''}> Own colour <input type="color" id="pr-col" value="${own ? hex(ov.subarray(4 * i0, 4 * i0 + 3)) : '#d2d2ff'}"></label>
    <label>Transparency <input type="range" id="pr-tr" min="0" max="95" value="${Math.round((1 - ov[4 * i0 + 3]) * 100)}"> <span id="pr-trv"></span></label>`;
  b.innerHTML = html;
  const tr = b.querySelector('#pr-tr');
  if (tr) { const tv = b.querySelector('#pr-trv'); tr.oninput = () => { tv.textContent = tr.value + ' %'; }; tr.oninput(); }
  const apply = () => {
    const h = b.querySelector('#pr-col').value, c = [1, 3, 5].map(k => parseInt(h.slice(k, k + 2), 16));
    setLook(ids, { color: b.querySelector('#pr-own').checked ? c : null, alpha: 1 - tr.value / 100 }); msg('Properties applied');
  };
  dialog('Properties', b, ids.length ? [['OK', apply], ['Reset', () => { resetLook(ids); msg('Colour and transparency reset'); }], ['Cancel']] : [['OK']]);
}

// ---- drawing ------------------------------------------------------------------------------------------------------
function frame() {
  S.dirty = false;
  if (!S.model) return;
  const pf = S.prof, tA = pf && performance.now();
  const w = Math.round(cv.clientWidth * devicePixelRatio), h = Math.round(cv.clientHeight * devicePixelRatio);
  if (cv.width !== w || cv.height !== h) { cv.width = w; cv.height = h; }
  const g = N.toGl(S.view);
  const o = styleOpts();
  // hidden or highlighted instances are ranges of the full mesh; while the view moves otherwise the coarsest level within a pixel
  const ranged = S.hidden || (S.selected && S.selected.some(x => x)) || S.look.active || S.section.on;
  const level = (S.busy || S.refining) && !ranged ? Math.min(pickLevel(S.model, g, h, 1), R.levelCount() - 1) : 0;
  const tB = pf && performance.now();
  R.drawView(g, { ...o, level, hidden: S.hidden, selected: S.selected });
  const tC = pf && performance.now();
  sel.paint();
  if (S.compass) drawCompass($('compass'), true);
  if (S.triad) drawCompass($('triad'), false);
  if (pf) { pf.pre.push(tB - tA); pf.submit.push(tC - tB); pf.extra.push(performance.now() - tC); }
}
const redraw = () => { if (!S.dirty) { S.dirty = true; requestAnimationFrame(frame); } };
/** the view changed by interaction: draw coarse now, the full mesh once it stops */
function moving() { S.busy++; sel.invalidate(); redraw(); clearTimeout(S.idle); S.idle = setTimeout(() => { S.busy = 0; sel.invalidate(); redraw(); }, 150); }

const AXES = [['X', '#d02020', [1, 0, 0]], ['Y', '#1f9a1f', [0, 1, 0]], ['Z', '#2050d0', [0, 0, 1]]];
let compassTips = [], compassPlanes = [];
const compassPlanesNew = [];
/** the world axes seen in the current view; `ring`: the compass (a ground circle and click targets), else the plain triad */
function drawCompass(c, ring) {
  const g = c.getContext('2d'), W = c.width, cx = W / 2, cy = W / 2, L = W * (ring ? 0.34 : 0.36), r = S.view.r;
  g.clearRect(0, 0, W, W);
  const axes = AXES.map(([n, col, v], k) => ({ n, col, k, x: r[k], y: r[3 + k], z: r[6 + k] })).sort((a, b) => a.z - b.z);
  if (ring) {
    // the compass base: a circle in the world's xy plane
    g.strokeStyle = '#3a3a3acc'; g.lineWidth = 2; g.beginPath();
    for (let i = 0; i <= 48; i++) { const t = i / 48 * 2 * Math.PI, px = Math.cos(t) * 0.95, py = Math.sin(t) * 0.95; const X = cx + L * (r[0] * px + r[1] * py), Y = cy - L * (r[3] * px + r[4] * py); i ? g.lineTo(X, Y) : g.moveTo(X, Y); }
    g.stroke();
    g.fillStyle = '#3a3a3a'; g.beginPath(); g.arc(cx, cy, 5, 0, 7); g.fill();
    // the three plane squares (normal x: yz, normal y: xz, normal z: xy), each in the positive quadrant; click targets
    compassPlanesNew.length = 0;
    for (let k = 0; k < 3; k++) {
      const a = (k + 1) % 3, b = (k + 2) % 3, q = 0.5;
      const pt = (u, v) => [cx + L * (r[a] * u + r[b] * v), cy - L * (r[3 + a] * u + r[3 + b] * v)];
      const poly = [pt(0, 0), pt(q, 0), pt(q, q), pt(0, q)];
      g.fillStyle = ['#d0202033', '#1f9a1f33', '#2050d033'][k]; g.strokeStyle = ['#d02020', '#1f9a1f', '#2050d0'][k]; g.lineWidth = 1.5;
      g.beginPath(); poly.forEach(([X, Y], i) => i ? g.lineTo(X, Y) : g.moveTo(X, Y)); g.closePath(); g.fill(); g.stroke();
      compassPlanesNew.push({ k, z: r[6 + a] * q / 2 + r[6 + b] * q / 2, poly: poly.map(([X, Y]) => [X / 2, Y / 2]) });
    }
    compassPlanes = compassPlanesNew.slice();
  }
  const tips = [];
  for (const a of axes) {
    const X = cx + L * a.x, Y = cy - L * a.y;
    g.strokeStyle = a.col; g.fillStyle = a.col; g.lineWidth = ring ? 3.5 : 3;
    g.beginPath(); g.moveTo(cx, cy); g.lineTo(X, Y); g.stroke();
    const ang = Math.atan2(-(Y - cy), X - cx), hd = ring ? 13 : 11;
    g.beginPath(); g.moveTo(X, Y);
    g.lineTo(X - hd * Math.cos(-ang - 0.4), Y - hd * Math.sin(-ang - 0.4)); g.lineTo(X - hd * Math.cos(-ang + 0.4), Y - hd * Math.sin(-ang + 0.4)); g.closePath(); g.fill();
    g.font = `bold ${ring ? 22 : 20}px system-ui, sans-serif`; g.fillStyle = a.col; g.textAlign = 'center'; g.textBaseline = 'middle';
    g.fillText(a.n, X + (X - cx) * 0.22, Y + (Y - cy) * 0.22);
    tips.push({ k: a.k, x: X / 2, y: Y / 2 });
  }
  if (ring) compassTips = tips;
}
// the compass: click an axis tip = view along it, click a plane square = view normal to the plane, drag a tip = turn about that
// axis, drag elsewhere = free turn; a drag that ends within 5 degrees of an axis snaps to the view along it
let compassDrag = null;
const cpos = e => { const r = $('compass').getBoundingClientRect(); return [(e.clientX - r.left) * 92 / r.width, (e.clientY - r.top) * 92 / r.height]; };
const inPoly = (p, x, y) => { let c = false; for (let i = 0, j = p.length - 1; i < p.length; j = i++) if ((p[i][1] > y) !== (p[j][1] > y) && x < (p[j][0] - p[i][0]) * (y - p[i][1]) / (p[j][1] - p[i][1]) + p[i][0]) c = !c; return c; };
/** what is under (x, y) of the compass (css pixels): { tip: k } | { plane: k (its normal axis) } | {} */
function compassAt(x, y) {
  const t = compassTips.map(t => ({ ...t, d: Math.hypot(t.x - x, t.y - y) })).sort((a, b) => a.d - b.d)[0];
  if (t && t.d < 14) return { tip: t.k };
  const pl = compassPlanes.filter(p => inPoly(p.poly, x, y)).sort((a, b) => b.z - a.z)[0];
  return pl ? { plane: pl.k } : {};
}
$('compass').onmousedown = e => {
  if (e.button !== 0 || !S.model) return;
  e.preventDefault(); e.stopPropagation(); cancelAnim();
  const [x, y] = cpos(e);
  compassDrag = { ...compassAt(x, y), x: e.clientX, y: e.clientY, x0: e.clientX, y0: e.clientY, moved: 0 };
};
function compassMove(e) {
  const d = compassDrag, dx = e.clientX - d.x, dy = e.clientY - d.y;
  d.x = e.clientX; d.y = e.clientY; d.moved = Math.hypot(e.clientX - d.x0, e.clientY - d.y0);
  if (d.moved <= 3 || (!dx && !dy)) return;
  if (d.tip !== undefined) {
    // turn about the world axis: the motion across the axis's picture (along the circle when it points at the viewer)
    const r = S.view.r, k = d.tip, px = r[k], py = -r[3 + k], l = Math.hypot(px, py);
    const a = l > 0.3 ? (dx * -py + dy * px) / l / 46 : (e.clientX - d.x0 > 0 ? 1 : -1) * Math.hypot(dx, dy) / 46;
    S.view = N.rotateAbout(S.view, k, -a);
  } else { const k = 1 / (0.5 * Math.min(cv.clientWidth, cv.clientHeight)); S.view = N.rotate(S.view, dy * k, dx * k); }
  moving();
}
function compassUp(e) {
  const d = compassDrag; compassDrag = null;
  // Alt + click on a plane square puts the section plane there (through the model's centre)
  if (d.moved <= 3 && d.plane !== undefined && e && e.altKey) { sectionPlane(d.plane); return; }
  if (d.moved <= 3) { if (d.tip !== undefined) viewAlongAxis(d.tip, 1); else if (d.plane !== undefined) viewAlongAxis(d.plane); return; }
  const n = N.nearAxis(S.view, 5);
  if (n) goTo(N.viewAlong(S.view, n.k, n.sign));
}
/**
 * The rest of the file after the first frame (which drew the coarsest level a pixel allows): the full mesh and the edges, one chunk
 * per step, steps in slices of a few milliseconds so input is handled in between. When all is decoded the edges are uploaded and the
 * full mesh is drawn; `window.__stream` records the times for the tests.
 */
function streamRest(m, statText) {
  const steps = [...m.pending], t0 = performance.now();
  const st = window.__stream = { first: t0, done: null, steps: steps.length, decodedAtFirstFrame: m.stats.decoded, slices: 0, longest: 0 };
  let i = 0;
  const slice = () => {
    if (S.model !== m) return;
    const s0 = performance.now();
    do steps[i++](); while (i < steps.length && performance.now() - s0 < 8);
    st.slices++; st.longest = Math.max(st.longest, performance.now() - s0);
    if (i < steps.length) return setTimeout(slice, 0);
    const k = R.loadEdges();
    if (S.hidden) R.setHidden(S.hidden);
    S.refining = false; st.done = performance.now(); st.decodedAtDone = m.stats.decoded;
    $('stat').textContent = statText(k);
    if (S.info) { S.info.timings.complete = st.done - st.first; renderNotes(); }
    redraw();
  };
  setTimeout(slice, 0);
}

// ---- the model ----------------------------------------------------------------------------------------------------
const base = n => n.split('/').pop();
function openBuffer(buf, name, info = '', meta = {}) {
  const t = [performance.now()];
  let m;
  try { m = prepare(buf, { lazy: true }); } catch (e) { return failure('Cannot open ' + name, 'not a display file the viewer understands (' + e.message + ')'); }
  t.push(performance.now());
  if (!m.nt) return failure('Cannot open ' + name, 'the file holds no triangles: nothing to show', m.tree && m.tree.warnings && m.tree.warnings.length ? m.tree.warnings.join('\n') : '');
  S.model = m; S.name = name; S.refining = true;
  const s = R.load(m);
  // the instance tree: the file's, or the whole mesh as one body
  let tree;
  try { tree = normalizeTree(m.tree, base(name), m.nt, m.edgeCount); } catch (e) { return failure('Cannot open ' + name, e.message); }
  S.inst = tree.instances; S.look = newLook(S.inst.length);
  R.setScene(S.inst);
  S.hidden = null; S.selected = new Uint8Array(S.inst.length); S.mv++; S.hv++; sel.reset();
  buildTree(tree.nodes);
  t.push(performance.now());
  S.view = N.fitAll(S.view, aspect());
  if (N.VIEWS[Q.get('view')]) S.view = N.standardView(S.view, Q.get('view'), aspect());
  $('drop').classList.add('hidden');
  document.title = base(name) + ' - Mesh preview';
  frame();
  const px = new Uint8Array(4); R.gl.readPixels(0, 0, 1, 1, R.gl.RGBA, R.gl.UNSIGNED_BYTE, px); // the GPU has finished the first frame
  t.push(performance.now());
  const statText = k => `${m.nt} triangles, ${S.inst.length} instance${S.inst.length === 1 ? '' : 's'}${k ? `, ${k.kinds.sharp + k.kinds.boundary + k.kinds.smooth} edges` : m.edgeCount ? ', edges loading' : ', no edges in the file'}${s.normals ? '' : ', flat shading'} | ${(t[3] - t[0]).toFixed(0)} ms to first frame`;
  $('stat').textContent = statText(null);
  streamRest(m, statText);
  msg(info ? `${base(name)}: ${info}` : `${base(name)} opened`);
  window.__first = { name, decodedAtFirstFrame: m.stats.decoded, chunks: m.stats.total, parse: t[1] - t[0], tree: t[2] - t[1], draw: t[3] - t[2], sincePageStart: t[3] - T0, triangles: m.nt };
  const warn = (tree.warnings || []).filter(Boolean), nw = nodeWarnings(tree.nodes);
  S.warnings = warn; S.nodeWarnings = nw;
  const leaves = n => (n.kids.length ? n.kids.reduce((a, k) => a + leaves(k), 0) : 1), nodes = n => 1 + n.kids.reduce((a, k) => a + nodes(k), 0);
  S.info = {
    name: base(name), size: buf.byteLength, format: tree.format, unit_to_mm: tree.unit_to_mm, triangles: m.nt, instances: S.inst.length, parts: leaves(tree.nodes), nodes: nodes(tree.nodes), edges: m.edgeCount,
    timings: { read: meta.readMs ?? null, decode: meta.convertMs ?? null, parse: t[1] - t[0], firstFrame: t[3] - t[0], complete: null },
  };
  S.savedViews = loadViews();
  if (warn.length + nw.length) msg(`${base(name)}: ${warn.length + nw.length} note${warn.length + nw.length > 1 ? 's' : ''} while reading (shown in the Notes panel)`, true);
  renderNotes(warn.length + nw.length > 0);
  // ?menu=View opens a menu, ?sel=3 selects an instance, ?hide=5 hides one: reproducible screenshots
  if (Q.has('hide')) setHiddenOf([+Q.get('hide')], true);
  if (Q.has('sel')) select(Q.get('sel').split(',').map(Number), false);
  if (Q.has('menu')) { const b = [...document.querySelectorAll('#menubar > div')].find(x => x.textContent === Q.get('menu')); if (b) b.dispatchEvent(new MouseEvent('mousedown', { bubbles: true })); }
  setTimeout(() => { window.__levels = R.levelCount(); if (Q.has('bench')) bench(); }, 0);
}
// ---- the Notes panel: file information, timings and every loss or warning of the decoders (never silent) -------------------
const esc = t => String(t).replace(/&/g, '&amp;').replace(/</g, '&lt;');
const fmtBytes = n => (n < 1024 ? n + ' B' : n < 1048576 ? (n / 1024).toFixed(1) + ' KB' : (n / 1048576).toFixed(2) + ' MB');
const fmtMs = v => (v == null ? 'not measured' : v < 1000 ? v.toFixed(0) + ' ms' : (v / 1000).toFixed(2) + ' s');
const UNITS = { 1: 'mm', 10: 'cm', 1000: 'm', 25.4: 'inch', 304.8: 'foot' };
/** (re)draws the panel from S.info and the warnings; `show` true opens it, false keeps it as it is */
function renderNotes(show) {
  const P = $('notes'), i = S.info;
  if (show) P.classList.add('on');
  if (!i) { P.innerHTML = ''; P.classList.remove('on'); return; }
  const rows = a => '<table>' + a.map(([k, v]) => `<tr><td>${k}</td><td>${esc(v)}</td></tr>`).join('') + '</table>';
  const w = S.warnings || [], nw = S.nodeWarnings || [], total = w.length + nw.length, t = i.timings;
  P.innerHTML = `<h3><span>Notes${total ? ` (${total})` : ''}</span><button title="Close (I)" id="notes-x">&times;</button></h3><div class="nb">
    <h4>Warnings and losses</h4>${total ? '<ul>' + w.map(x => `<li>${esc(x)}</li>`).join('') + nw.map(x => `<li><span class="p">${esc(x.path)}</span>${esc(x.text)}</li>`).join('') + '</ul>' : '<div class="none">The file was read without notes.</div>'}
    <h4>File</h4>${rows([['Name', i.name], ['Format', i.format], ['Size', fmtBytes(i.size)], ['Unit', UNITS[i.unit_to_mm] || `1 unit = ${i.unit_to_mm} mm`], ['Triangles', i.triangles.toLocaleString('en-US')], ['Instances', i.instances], ['Parts', i.parts], ['Tree nodes', i.nodes], ['B-rep edges', i.edges]])}
    <h4>Timings</h4>${rows([['Read file', fmtMs(t.read)], ['Decode / convert', t.decode == null ? 'none (display file)' : fmtMs(t.decode)], ['Parse display file', fmtMs(t.parse)], ['First frame (parse to pixels)', fmtMs(t.firstFrame)], ['All detail loaded', t.complete == null ? 'loading...' : fmtMs(t.complete)]])}</div>`;
  $('notes-x').onclick = () => P.classList.remove('on');
}
const toggleNotes = () => { if (S.info) $('notes').classList.toggle('on'); };

// ---- opening files ------------------------------------------------------------------------------------------------
const OPENABLE = /\.(catproduct|catpart|cgr|stp|step|p21|stl|obj|ply|off|3mf|3dxml|glb|gltf|dxf|igs|iges|kin2|catdrawing|model|session)$/i;
const PRODUCTISH = /\.(catproduct|3dxml|stp|step|p21|kin2)$/i;
let busyOpening = false;
/** `items`: [{ file: File, rel: path inside the dropped folder or the name }] */
async function openItems(items) {
  if (busyOpening) return msg('Another file is still opening', true);
  if (!items.length) return;
  const cands = items.filter(i => OPENABLE.test(i.file.name));
  if (!cands.length) return failure('Cannot open', 'none of the ' + items.length + ' files is a CAD or mesh format the viewer reads (' + items.slice(0, 5).map(i => i.file.name).join(', ') + (items.length > 5 ? ', ...' : '') + ')');
  let main = cands[0];
  if (items.length > 1 || items[0].rel.includes('/')) {
    // top-level product files first; the user picks when several are possible
    const top = cands.filter(i => PRODUCTISH.test(i.file.name)).sort((a, b) => a.rel.split('/').length - b.rel.split('/').length || a.rel.localeCompare(b.rel));
    const pool = top.length ? top : cands;
    if (pool.length > 1) {
      const b = el('div'); b.append(el('div', '', `${items.length} files, ${pool.length} can be opened. Open which one?`));
      let chosen = false;
      for (const c of pool.slice(0, 60)) { const x = el('button', 'pick', c.rel.replace(/</g, '&lt;')); x.onclick = () => { chosen = true; $('modal').classList.remove('on'); $('modal').innerHTML = ''; openOne(c, items); }; b.append(x); }
      dialog('Open', b, [['Cancel']]);
      return;
    }
    main = pool[0];
  }
  return openOne(main, items);
}
async function openOne(main, items) {
  busyOpening = true;
  try {
    await decoderReady;
    if (/\.kin2$/i.test(main.file.name)) { const t0 = performance.now(), b = await main.file.arrayBuffer(); return openBuffer(b, main.file.name, '', { readMs: performance.now() - t0 }); }
    const t = performance.now();
    msg(`Converting ${main.file.name} ...`);
    let r;
    let readMs = null;
    if (/\.(stp|step|p21)$/i.test(main.file.name)) { const t1 = performance.now(), bytes = new Uint8Array(await main.file.arrayBuffer()); readMs = performance.now() - t1; r = await pool().run('view-step', { bytes }); }
    else {
      // the folder structure is kept: linked files resolve relative to the main file, in the worker, from the File objects
      const root = main.rel.includes('/') ? main.rel.slice(0, main.rel.lastIndexOf('/') + 1) : '';
      r = await pool().run('view-decode', { main: main.rel, entries: items.filter(i => i.rel.startsWith(root)).map(i => ({ path: i.rel, file: i.file })) });
    }
    const note = typeof r.info === 'string' ? r.info : `${r.info.format}${r.info.brepMs && r.info.brepMs.length ? ', ' + r.info.brepMs.length + ' part' + (r.info.brepMs.length > 1 ? 's' : '') + ' from the exact B-rep' : ''}${r.info.warnings.length ? ', ' + r.info.warnings.length + ' warnings' : ''}`;
    S.brepIr = r.brep || [];   // the exact B-rep (CGM IR) of the parts shown from it, kept for picking and measuring
    openBuffer(r.mesh.buffer, main.file.name, `converted in ${((performance.now() - t) / 1000).toFixed(1)} s (${note})`, { readMs, convertMs: performance.now() - t - (readMs || 0) });
  } catch (e) { failure('Cannot open ' + main.file.name, e.message || String(e)); }
  finally { busyOpening = false; }
}
const pickFiles = async e => { const f = [...e.target.files]; e.target.value = ''; openItems(f.map(file => ({ file, rel: file.webkitRelativePath || file.name }))); };
$('pickfiles').onchange = pickFiles; $('pickdir').onchange = pickFiles;
async function gather(entry, prefix, out) {
  if (entry.isFile) await new Promise(res => entry.file(file => { out.push({ file, rel: prefix + entry.name }); res(); }, res));
  else if (entry.isDirectory) {
    const rd = entry.createReader();
    for (;;) { const es = await new Promise(res => rd.readEntries(res, () => res([]))); if (!es.length) break; for (const x of es) await gather(x, prefix + entry.name + '/', out); }
  }
}
const vp = $('vp');
ondragover = e => { e.preventDefault(); vp.classList.add('over'); };
ondragleave = e => { if (!e.relatedTarget) vp.classList.remove('over'); };
ondrop = async e => {
  e.preventDefault(); vp.classList.remove('over');
  const out = [], its = [...e.dataTransfer.items].map(i => i.webkitGetAsEntry && i.webkitGetAsEntry()).filter(Boolean);
  if (its.length) for (const en of its) await gather(en, '', out); else for (const f of e.dataTransfer.files) out.push({ file: f, rel: f.name });
  openItems(out);
};

// ---- the specification tree -----------------------------------------------------------------------------------------
let treeRoot = null, rowOf = new Map();
function instsOf(n) { if (!n._i) n._i = [...(n.inst >= 0 ? [n.inst] : []), ...n.kids.flatMap(instsOf)]; return n._i; }
/** the kind of a node (the file's `kind`/`type` property when a writer gives one): product, part, body or geoset; else from the shape of the tree */
const KINDS = { product: 'Product', part: 'Part', body: 'Body', geoset: 'Geometrical Set' };
function nodeKind(n, parent) {
  const pr = Object.fromEntries((n.props || []).map(([k, v]) => [String(k).toLowerCase(), String(v)]));
  const t = (pr.kind || pr.type || pr['node kind'] || '').toLowerCase().replace(/[^a-z]/g, '');
  if (/^(product|assembly)$/.test(t)) return 'product'; if (t === 'part') return 'part'; if (t === 'body' || t === 'partbody') return 'body';
  if (/^(geometricalset|geometricset|geoset|set|hybridbody)$/.test(t)) return 'geoset';
  if (n.kids.length) return n.inst >= 0 ? 'part' : 'product';
  return !parent ? 'body' : parent._kind === 'part' ? 'body' : 'part';
}
const nodePath = n => { const out = []; for (let x = n; x; x = x._parent) out.unshift(x.name); return out.join(' / '); };
let nodeUi = new Map();   // node -> { car, kids, row, depth }
function buildTree(root) {
  treeRoot = root; rowOf = new Map(); nodeUi = new Map(); S.node = null;
  const host = $('tree'); host.innerHTML = '';
  const inner = el('div'); inner.id = 'treein'; inner.style.zoom = S.treeZoom;
  const build = (n, depth, open, parent) => {
    n._parent = parent || null; n._kind = nodeKind(n, parent);
    const wrap = el('div'), row = el('div', 'row'), has = n.kids.length > 0;
    row.style.paddingLeft = 4 + depth * 14 + 'px';
    const car = el('span', 'caret' + (has ? (open ? ' open' : '') : ' none'), icon('caret', 10));
    const ic = el('span', 'kind', icon(n._kind, 15).replace('<svg', '<svg class="ic"')); ic.dataset.kind = n._kind;
    row.append(car, ic);
    const label = n.name.length > 70 ? n.name.slice(0, 34) + '...' + n.name.slice(-30) : n.name;
    const lb = el('span', '', label.replace(/</g, '&lt;')); lb.title = n.name; row.append(lb);
    const kids = el('div', 'kids' + (open ? ' open' : ''));
    nodeUi.set(n, { car, kids, row, depth });
    car.onclick = e => { e.stopPropagation(); if (has) setOpen(n, !kids.classList.contains('open')); };
    row.onclick = e => { S.node = n; select(instsOf(n), e.ctrlKey || e.metaKey ? true : e.shiftKey ? 'add' : false); S.node = n; if (!instsOf(n).length) msg(`${KINDS[n._kind]}: ${n.name}`); };
    row.ondblclick = () => { if (has) car.onclick(new Event('x')); else zoomTo(instsOf(n)); };
    row.oncontextmenu = e => {
      e.preventDefault(); S.node = n;
      if (instsOf(n).length && !instsOf(n).every(i => S.selected[i])) { select(instsOf(n), false); S.node = n; }
      showMenu(treeMenu(n), e.clientX, e.clientY);
    };
    rowOf.set(n, row);
    wrap.append(row);
    if (has) { for (const k of n.kids) kids.append(build(k, depth + 1, depth < 1, n)); wrap.append(kids); }
    return wrap;
  };
  inner.append(build(root, 0, true, null)); host.append(inner);
  paintTree();
}
const treeMenu = n => [
  { label: 'Properties...', act: () => propertiesDialog(n) }, { label: 'Reset colour and transparency', disabled: !instsOf(n).length, act: () => resetLook(instsOf(n)) }, { sep: 1 },
  { label: 'Hide', disabled: !instsOf(n).length, act: () => setHiddenOf(instsOf(n), true) }, { label: 'Show', disabled: !instsOf(n).length, act: () => setHiddenOf(instsOf(n), false) }, { label: 'Hide others', disabled: !instsOf(n).length, act: hideOthers }, { sep: 1 },
  { label: 'Zoom to', disabled: !instsOf(n).length, act: () => zoomTo(instsOf(n)) }, { label: 'Expand all below', disabled: !n.kids.length, act: () => expandBelow(n, true) }, { label: 'Collapse below', disabled: !n.kids.length, act: () => expandBelow(n, false) },
];
/** open or close one node's branch */
function setOpen(n, open) { const u = nodeUi.get(n); if (!u || !n.kids.length) return; u.kids.classList.toggle('open', open); u.car.classList.toggle('open', open); }
function expandBelow(n, open) { setOpen(n, open); for (const k of n.kids) expandBelow(k, open); }
/** CATIA's Expand First Level / Second Level / All Levels: nodes above `levels` are open, the rest closed (Infinity: all); 0 collapses the tree */
function expandLevels(levels) {
  if (!treeRoot) return;
  const go = (n, d) => { setOpen(n, d < levels); n.kids.forEach(k => go(k, d + 1)); };
  go(treeRoot, 0); msg(levels === 0 ? 'Tree collapsed' : levels === Infinity ? 'Tree expanded: all levels' : `Tree expanded: ${levels} level${levels > 1 ? 's' : ''}`);
}
/** the rows that show: a row is visible when every ancestor is open */
const treeOpenCount = () => [...nodeUi].filter(([n]) => { for (let p = n._parent; p; p = p._parent) if (!nodeUi.get(p).kids.classList.contains('open')) return false; return true; }).length;
function treeZoom(f) { S.treeZoom = Math.max(0.5, Math.min(3, f === 1 ? 1 : S.treeZoom * f)); const t = $('treein'); if (t) t.style.zoom = S.treeZoom; msg(`Tree zoom ${Math.round(S.treeZoom * 100)} %`); }
// the tree: Ctrl + wheel zooms it, the middle button drags it (the wheel alone scrolls it)
$('tree').addEventListener('wheel', e => { if (e.ctrlKey || e.metaKey) { e.preventDefault(); treeZoom(e.deltaY < 0 ? 1.1 : 1 / 1.1); } }, { passive: false });
let treePan = null;
$('tree').addEventListener('mousedown', e => { if (e.button === 1) { e.preventDefault(); e.stopPropagation(); treePan = { x: e.clientX, y: e.clientY }; } });
addEventListener('mousemove', e => { if (!treePan) return; const t = $('tree'); t.scrollLeft -= e.clientX - treePan.x; t.scrollTop -= e.clientY - treePan.y; treePan = { x: e.clientX, y: e.clientY }; });
addEventListener('mouseup', e => { if (e.button === 1) treePan = null; });
/** the node the Properties command describes: the clicked node while its instances are the selection, else the leaf of a single selected instance */
function currentNode() {
  const ids = selectedIds();
  if (S.node && instsOf(S.node).length && instsOf(S.node).length === ids.length && instsOf(S.node).every(i => S.selected[i])) return S.node;
  if (ids.length === 1) return [...rowOf.keys()].find(n => n.inst === ids[0]) || null;
  return null;
}
function paintTree() {
  if (!treeRoot) return;
  // rows of the instances that own a selected face, edge or vertex are marked too (a lighter mark than a selected instance)
  const owners = new Set([...sel.sub.face.values(), ...sel.sub.edge.values(), ...sel.sub.vertex.values()].map(x => x.inst));
  for (const [n, row] of rowOf) {
    const ids = instsOf(n), on = ids.length > 0 && ids.every(i => S.selected[i]);
    row.classList.toggle('sel', on);
    row.classList.toggle('sub', !on && owners.size > 0 && ids.some(i => owners.has(i)));
    row.classList.toggle('hid', ids.length > 0 && !!S.hidden && ids.every(i => S.hidden[i]));
  }
}
/** the instances `ids` selected: `mode` false replaces the whole selection (faces, edges and vertices too), true toggles them, 'add' adds them */
function select(ids, mode) {
  if (!mode) { S.selected.fill(0); sel.clearSub(); }
  const on = mode === true && ids.every(i => S.selected[i]) ? 0 : 1;
  for (const i of ids) S.selected[i] = on;
  msg(sel.describe());
  paintTree(); redraw();
}
/** the tree shows the first selected instance's row: its ancestors opened, scrolled into view */
function revealSelected() {
  const i = S.selected ? S.selected.indexOf(1) : -1;
  const row = i < 0 ? null : [...rowOf].find(([n]) => n.inst === i && !n.kids.length);
  if (!row) return;
  for (let e = row[1].parentElement; e && e.id !== 'tree'; e = e.parentElement) {
    if (e.classList.contains('kids')) { e.classList.add('open'); const c = e.previousElementSibling && e.previousElementSibling.querySelector('.caret'); if (c) c.classList.add('open'); }
  }
  row[1].scrollIntoView({ block: 'nearest' });
}
function applyHidden() {
  if (S.hidden && !S.hidden.some(x => x)) S.hidden = null;
  S.hv++; sel.invalidate();
  R.setHidden(S.hidden); paintTree(); redraw();
}
function setHiddenOf(ids, hide) {
  if (!S.hidden) S.hidden = new Uint8Array(S.inst.length);
  for (const i of ids) { S.hidden[i] = hide ? 1 : 0; if (hide) S.selected[i] = 0; }
  applyHidden();
}
const selectedIds = () => S.inst.map((_, i) => i).filter(i => S.selected && S.selected[i]);
const hideOthers = () => { const keep = new Set(selectedIds()); setHiddenOf(S.inst.map((_, i) => i).filter(i => !keep.has(i)), true); };
const showAll = () => { S.hidden = null; applyHidden(); };
function hideShow() {
  const ids = selectedIds();
  if (ids.length) { setHiddenOf(ids, true); msg(`${ids.length} object${ids.length > 1 ? 's' : ''} hidden`); }
  else if (S.hidden) { showAll(); msg('All objects shown'); } else msg('Select an object to hide', true);
}
function swapVisible() {
  if (!S.model) return;
  const h = new Uint8Array(S.inst.length); S.inst.forEach((_, i) => { h[i] = S.hidden && S.hidden[i] ? 0 : 1; });
  S.selected.fill(0); S.hidden = h;
  if (h.every(x => x)) { S.hidden = null; msg('Nothing was hidden: nothing to swap'); }
  applyHidden();
}
function zoomTo(ids) {
  if (!S.model || !ids.length) return;
  const { V, T } = S.model;
  const lo = [1e30, 1e30, 1e30], hi = [-1e30, -1e30, -1e30];
  for (const i of ids) for (let t = S.inst[i].tri[0]; t < S.inst[i].tri[0] + S.inst[i].tri[1]; t++) for (let k = 0; k < 3; k++) { const v = 3 * T[3 * t + k]; for (let a = 0; a < 3; a++) { lo[a] = Math.min(lo[a], V[v + a]); hi[a] = Math.max(hi[a], V[v + a]); } }
  if (lo[0] > hi[0]) return;
  const c = [0, 1, 2].map(a => (lo[a] + hi[a]) / 2), rad = Math.max(0.5 * Math.hypot(hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]), 1e-6);
  goTo({ ...S.view, c, pan: [0, 0], dist: N.fitDist(aspect(), rad) });
}
const instOfTri = t => { let a = 0, b = S.inst.length - 1; while (a < b) { const m = (a + b + 1) >> 1; if (S.inst[m].tri[0] <= t) a = m; else b = m - 1; } return S.inst.length && t >= S.inst[a].tri[0] && t < S.inst[a].tri[0] + S.inst[a].tri[1] ? a : -1; };

const sel = createSelection({ S, R, cv, ov: $('ov'), camera: () => N.toGl(S.view), redraw: () => redraw(), select, instAtTri: instOfTri, msg, onChange: () => paintTree() });

// ---- views and commands -----------------------------------------------------------------------------------------------
// animated view changes: ~300 ms, smoothstep, a slerp of the rotation; off through View > Animate view changes; any mouse or wheel input ends it
const ANIM_MS = 300;
function cancelAnim() { const a = S.anim; if (!a) return; S.anim = null; cancelAnimationFrame(a.raf); clearTimeout(a.timer); a.resolve(); }
/** jump to the end of a running animation (the target view exactly) */
function finishAnim() { const a = S.anim; if (!a) return; S.view = a.target; cancelAnim(); moving(); }
/** go to view `target`: animated when on, else at once; resolves when the view has arrived (or the animation was cancelled) */
function goTo(target) {
  cancelAnim();
  if (!S.animate) { S.view = target; moving(); return Promise.resolve(); }
  const from = S.view, t0 = performance.now(), a = S.anim = { target };
  const done = new Promise(r => { a.resolve = r; });
  const step = () => {
    if (S.anim !== a) return;
    const k = Math.min(1, (performance.now() - t0) / ANIM_MS);
    S.view = N.lerpView(from, target, N.ease(k)); moving();
    if (k >= 1) { S.anim = null; clearTimeout(a.timer); a.resolve(); } else a.raf = requestAnimationFrame(step);
  };
  a.timer = setTimeout(finishAnim, ANIM_MS + 100); // a hidden page gets no animation frames
  step();
  return done;
}
function setView(name) { if (!S.model) return; msg(VIEW_NAMES[name]); return goTo(N.standardView(S.view, name, aspect())); }
function fitAll() { if (!S.model) return; msg('Fit All In'); return goTo(N.fitAll(S.view, aspect())); }
/** the view along world axis k (the compass planes and axes); sign 0: from the side the camera is on */
function viewAlongAxis(k, sign = 0) { if (!S.model) return; msg(`Normal to the ${'YZ XZ XY'.split(' ')[k]} plane`); return goTo(N.viewAlong(S.view, k, sign)); }
// Zoom Area: a one-shot command, drag a rectangle with the left button (Esc cancels)
function zoomAreaMode() {
  S.zoomArea = !S.zoomArea; zrDrag = null; $('zrect').style.display = 'none'; cv.style.cursor = S.zoomArea ? 'zoom-in' : '';
  syncToolbar(); msg(S.zoomArea ? 'Zoom Area: drag a rectangle' : 'Select an object or a command');
}
let zrDrag = null;
function zoomAreaEnd(e) {
  const d = zrDrag; zrDrag = null; $('zrect').style.display = 'none';
  if (Math.hypot(e.clientX - d.x, e.clientY - d.y) < 4) return; // a click: stay in the command
  zoomAreaMode();
  const r = d.rect, nx = x => 2 * (x - r.left) / r.width - 1, ny = y => 1 - 2 * (y - r.top) / r.height;
  goTo(N.zoomRect(S.view, nx(d.x), ny(d.y), nx(e.clientX), ny(e.clientY), aspect()));
}
function setStyle(k) {
  if (k === 'custom') {
    const b = el('div');
    b.innerHTML = `<label><input type="checkbox" id="cv-fill" ${S.custom.fill ? 'checked' : ''}> Shading (faces)</label><label><input type="checkbox" id="cv-edges" ${S.custom.edges ? 'checked' : ''}> Edges</label>
      <label>Smooth edges <select id="cv-smooth"><option value="full">visible</option><option value="half">half visible</option><option value="hidden">hidden</option></select></label>`;
    b.querySelector('#cv-smooth').value = S.custom.smooth;
    dialog('Customize View', b, [['OK', () => { S.custom = { fill: b.querySelector('#cv-fill').checked, edges: b.querySelector('#cv-edges').checked, smooth: b.querySelector('#cv-smooth').value }; S.style = 'custom'; redraw(); }], ['Cancel']]);
    return;
  }
  S.style = k; msg(STYLES[k].label); redraw();
}
function zoomStep(f) { if (!S.model) return; S.view = N.zoomAt(S.view, f, 0, 0, aspect()); moving(); }
function toggleTool(t) { S.tool = S.tool === t ? null : t; mouse.leftRotates = !S.tool && $('leftrot').checked; syncToolbar(); msg(S.tool ? `${t[0].toUpperCase() + t.slice(1)}: drag with the left button (Esc ends)` : 'Select an object or a command'); }
function normalView() {
  S.normalMode = !S.normalMode; cv.style.cursor = S.normalMode ? 'crosshair' : '';
  syncToolbar(); msg(S.normalMode ? 'Normal View: click a face' : 'Select an object or a command');
}
const SHORTCUTS = [
  ['File', 'Ctrl+O', 'Open files'], ['File', 'I', 'Notes and file information'],
  ['Edit', 'Ctrl+A', 'Select all'], ['Edit', 'Esc', 'Clear selection; end a command, a menu or a dialog'], ['Edit', 'Alt+Enter', 'Properties of the selection or the tree node'], ['Edit', 'H', 'Hide / Show the selection'], ['Edit', 'Enter', 'Close a polygon trap'],
  ['View', 'F', 'Fit All In'], ['View', 'Z', 'Zoom Area'], ['View', 'N', 'Normal View'], ['View', 'S', 'Next render style'],
  ['View', '1 2 3 4 5 6', 'Front, Back, Top, Bottom, Left, Right view'], ['View', '7', 'Isometric view'],
  ['Tree', 'Ctrl+wheel', 'Tree zoom'], ['Tree', 'Middle drag', 'Pan the tree'], ['Tree', 'Double click', 'Expand or collapse a branch; on a leaf: zoom to it'], ['Help', '?', 'This list'],
];
function helpShortcuts() {
  dialog('Keyboard shortcuts', '<table class="prt">' + SHORTCUTS.map(([g, k, d]) => `<tr><td>${g}</td><td><b>${esc(k)}</b></td><td>${esc(d)}</td></tr>`).join('') + '</table>');
}
const optionsDialog = () => {
  const o = $('optionsbody'); o.hidden = false;
  // the options live in the page always (their ids are read by the viewer); the dialog borrows them
  dialog('Options', o, [['OK']], '', () => { o.hidden = true; document.body.append(o); mouse.leftRotates = !S.tool && $('leftrot').checked; redraw(); });
};

// ---- capture: PNG at any size (drawn offscreen, in tiles when the GPU's limit is smaller) and saved views --------------------------
/** the model drawn at W x H as a PNG blob; the aspect of the picture decides the field: a narrower picture than the window shows the same width */
async function capturePng(W, H, { maxTile } = {}) {
  if (!S.model) throw new Error('nothing is open');
  W = Math.round(W); H = Math.round(H);
  if (!(W >= 1 && H >= 1 && W * H <= 2e9)) throw new Error(`picture size ${W} x ${H} is not possible`);
  for (let i = 0; i < 600 && S.refining; i++) await new Promise(r => setTimeout(r, 50)); // the full mesh first
  const g = N.toGl(S.view), va = aspect(), ca = W / H;
  if (ca < va) g.tanHalf *= va / ca;
  const px = R.capture(g, { ...styleOpts(), level: 0, hover: false, hidden: S.hidden, selected: S.selected && S.selected.some(x => x) ? S.selected : null }, W, H, maxTile ? { maxTile } : {});
  const c = typeof OffscreenCanvas === 'function' ? new OffscreenCanvas(W, H) : Object.assign(document.createElement('canvas'), { width: W, height: H });
  c.getContext('2d').putImageData(new ImageData(new Uint8ClampedArray(px.buffer), W, H), 0, 0);
  return c.convertToBlob ? c.convertToBlob({ type: 'image/png' }) : new Promise((res, rej) => c.toBlob(b => (b ? res(b) : rej(new Error('PNG encoding failed'))), 'image/png'));
}
function download(blob, fileName) { const a = el('a'); a.href = URL.createObjectURL(blob); a.download = fileName; a.click(); setTimeout(() => URL.revokeObjectURL(a.href), 10000); }
function pictureDialog() {
  if (!S.model) return;
  const b = el('div'), vw = Math.round(cv.width), vh = Math.round(cv.height);
  b.innerHTML = `<div class="row2"><label>Size <select id="pc-size"><option value="${vw}x${vh}">As shown (${vw} x ${vh})</option><option value="1920x1080">1920 x 1080</option><option value="3840x2160">3840 x 2160 (4K)</option><option value="7680x4320">7680 x 4320 (8K)</option><option value="custom">Custom</option></select></label></div>
    <div class="row2"><label>Width <input type="number" id="pc-w" min="1" max="16384" value="${vw}"></label><label>Height <input type="number" id="pc-h" min="1" max="16384" value="${vh}"></label></div>
    <div style="color:#666">Drawn offscreen with the current view and render style; large pictures are drawn in tiles.</div>`;
  const sel = b.querySelector('#pc-size'), iw = b.querySelector('#pc-w'), ih = b.querySelector('#pc-h');
  sel.onchange = () => { if (sel.value !== 'custom') [iw.value, ih.value] = sel.value.split('x'); };
  dialog('Save picture', b, [['Save', async () => {
    const W = +iw.value, H = +ih.value; msg(`Drawing ${W} x ${H} ...`);
    try { const t = performance.now(), blob = await capturePng(W, H); download(blob, base(S.name || 'view').replace(/\.[^.]*$/, '') + `_${W}x${H}.png`); msg(`Picture ${W} x ${H} saved (${fmtBytes(blob.size)}, ${((performance.now() - t) / 1000).toFixed(1)} s)`); }
    catch (e) { failure('Cannot save the picture', e.message || String(e)); }
  }], ['Cancel']]);
}
// saved views: the camera (and the render style) under a name, kept in localStorage per file name
const viewsKey = () => 'viewer3d.views:' + base(S.name);
function loadViews() { try { const v = JSON.parse(localStorage.getItem(viewsKey()) || '[]'); return Array.isArray(v) ? v : []; } catch { return []; } }
function storeViews() { try { localStorage.setItem(viewsKey(), JSON.stringify(S.savedViews)); } catch (e) { msg('Saved views cannot be kept in this browser: ' + e.message, true); } }
const views = {
  list: () => S.savedViews.map(v => v.name),
  save(name) {
    name = String(name || '').trim(); if (!name || !S.model) return false;
    const v = { name, view: structuredClone(S.view), style: S.style }, k = S.savedViews.findIndex(x => x.name === name);
    if (k >= 0) S.savedViews[k] = v; else S.savedViews.push(v);
    storeViews(); return true;
  },
  restore(name) {
    const v = S.savedViews.find(x => x.name === name); if (!v || !S.model) return false;
    S.view = structuredClone(v.view); if (STYLES[v.style]) S.style = v.style; msg(`View "${name}"`); moving(); return true;
  },
  remove(name) { const n = S.savedViews.length; S.savedViews = S.savedViews.filter(x => x.name !== name); storeViews(); return S.savedViews.length < n; },
};
function viewsDialog() {
  if (!S.model) return;
  const b = el('div');
  const draw = () => {
    b.innerHTML = `<div class="row2"><input type="text" id="sv-name" placeholder="Name of the view" style="flex:1"><button id="sv-save">Save current view</button></div><div class="vlist"></div>`;
    const L = b.querySelector('.vlist');
    if (!S.savedViews.length) L.append(el('div', 'v', '<span style="color:#777">No saved views for this file</span>'));
    for (const v of S.savedViews) {
      const r = el('div', 'v'), n = el('span'); n.textContent = v.name;
      const go = el('button', '', 'Restore'), del = el('button', '', 'Delete');
      go.onclick = () => views.restore(v.name); del.onclick = () => { views.remove(v.name); draw(); };
      r.ondblclick = go.onclick; r.append(n, go, del); L.append(r);
    }
    const nm = b.querySelector('#sv-name'); nm.value = `View ${S.savedViews.length + 1}`;
    b.querySelector('#sv-save').onclick = () => { if (views.save(nm.value)) { msg(`View "${nm.value.trim()}" saved`); draw(); } };
    nm.onkeydown = e => { if (e.key === 'Enter') b.querySelector('#sv-save').onclick(); };
  };
  draw(); dialog('Saved Views', b, [['Close']]);
}
const helpMouse = () => dialog('Mouse controls', `<b>CATIA V5 mouse</b><br>Pan: middle button drag<br>Rotate: hold the middle button, then hold the left (or right) button and drag<br>Zoom: hold the middle button, click and release the left (or right) button, then drag; or Ctrl + middle drag<br>Recentre: middle click on a point of the model<br>Select: left click (Ctrl adds); Esc clears<br><br><b>Keys</b>: F fit all, 1 front, 2 back, 3 top, 4 bottom, 5 left, 6 right, 7 isometric, N normal view, S next render style, H hide / show selection`);


// ---- sections (T4.7): a clipping plane by a standard plane (compass, Alt + click on a plane square, this panel) or on a picked face, movable and flippable
// The plane is kept in the page's unit sphere (n . x <= d keeps that side); the offset shown is in file units: n . (file coordinates).
const unitMap = () => { const m = S.model; return m.scene ? { s: m.scene.s, c: m.scene.c } : { s: m.sc, c: m.org }; };
/** the plane's offset in file units along its normal (what the panel shows) */
function sectionFile() { const { s, c } = unitMap(), n = S.section.n; return S.section.d / s + n[0] * c[0] + n[1] * c[1] + n[2] * c[2]; }
function sectionChanged() { const k = S.section; k.key++; sel.invalidate(); syncSection(); syncToolbar(); redraw(); }
/** the section plane normal to world axis k through the middle of the model (the model's centre); returns it */
function sectionPlane(k) {
  if (!S.model) return null;
  const n = [0, 0, 0]; n[k] = 1;
  Object.assign(S.section, { on: true, n, d: 0 }); sectionChanged();
  msg(`Section: plane ${'YZ XZ XY'.split(' ')[k]}`); return S.section;
}
/** the plane through point p (unit sphere coordinates) with normal n: the side n points to is cut away */
function sectionAt(p, n) {
  const l = Math.hypot(...n) || 1, u = n.map(x => x / l);
  Object.assign(S.section, { on: true, n: u, d: u[0] * p[0] + u[1] * p[1] + u[2] * p[2] }); sectionChanged(); return S.section;
}
function sectionOff() { S.section.on = false; S.secMove = false; S.secPick = false; cv.style.cursor = ''; sectionChanged(); msg('Section off'); }
function sectionFlip() { if (!S.section.on) return; const k = S.section; k.n = k.n.map(x => -x); k.d = -k.d; sectionChanged(); }
/** the plane moved by `dd` in the unit sphere along its normal */
function sectionMove(dd) { if (!S.section.on) return; S.section.d += dd; sectionChanged(); }
/** the plane at offset `v` (file units) along its normal */
function sectionOffset(v) { if (!S.section.on || !Number.isFinite(v)) return; const { s, c } = unitMap(), n = S.section.n; S.section.d = (v - (n[0] * c[0] + n[1] * c[1] + n[2] * c[2])) * s; sectionChanged(); }
function setSectionOptions(o) { Object.assign(S.section, o); sectionChanged(); }
function sectionPick() { if (!S.model) return; S.secPick = true; S.secMove = false; cv.style.cursor = 'crosshair'; syncSection(); msg('Section: click a face to place the plane on it'); }
/** a drag of (dx, dy) pixels moves the plane along its normal as the normal shows on the screen */
function sectionDrag(dx, dy) {
  const k = S.section, r = S.view.r, n = k.n;
  let ux = r[0] * n[0] + r[1] * n[1] + r[2] * n[2], uy = -(r[3] * n[0] + r[4] * n[1] + r[5] * n[2]);
  if (Math.hypot(ux, uy) < 0.2) { ux = 0; uy = -0.5; }   // looking along the normal: a drag up moves the plane on
  const l2 = ux * ux + uy * uy, perPx = 2 * N.TAN_HALF * S.view.dist / cv.clientHeight;
  sectionMove((dx * ux + dy * uy) / l2 * perPx);
}
function sectionMenu() {
  const on = S.section.on, no = !S.model;
  return [
    ...[0, 1, 2].map(k => ({ label: `Plane ${'YZ XZ XY'.split(' ')[k]}`, disabled: no, checked: on && S.section.n[k] !== 0, act: () => sectionPlane(k) })),
    { label: 'On a picked face', disabled: no, checked: S.secPick, act: sectionPick }, { sep: 1 },
    { label: 'Move with the mouse', disabled: !on, checked: S.secMove, act: () => { S.secMove = !S.secMove; syncSection(); } },
    { label: 'Flip', disabled: !on, act: sectionFlip }, { label: 'Capped sections', disabled: !on, checked: S.section.caps, act: () => setSectionOptions({ caps: !S.section.caps }) },
    { label: 'Section curves', disabled: !on, checked: S.section.curves, act: () => setSectionOptions({ curves: !S.section.curves }) }, { sep: 1 },
    { label: 'Panel...', disabled: no, act: () => { $('secpanel').classList.toggle('on'); syncSection(); } }, { label: 'Section off', disabled: !on, act: sectionOff },
  ];
}
function buildSectionPanel() {
  const P = $('secpanel');
  P.innerHTML = `<h3><span>Sectioning</span><button id="sec-x" title="Close the panel">&times;</button></h3>
    <div class="sb">
      <div class="r2"><button id="sec-0">YZ</button><button id="sec-1">XZ</button><button id="sec-2">XY</button><button id="sec-face">On face</button></div>
      <div class="r2">Offset <input type="number" id="sec-off" step="any" value="0"><button id="sec-m" title="one step back">-</button><button id="sec-p" title="one step on">+</button></div>
      <div class="r2"><button id="sec-flip">Flip</button><button id="sec-move">Move</button><button id="sec-off-btn">Off</button></div>
      <label><input type="checkbox" id="sec-caps" checked> Capped (solid cut)</label><label><input type="checkbox" id="sec-curves" checked> Section curves</label>
    </div>`;
  for (let k = 0; k < 3; k++) P.querySelector('#sec-' + k).onclick = () => sectionPlane(k);
  P.querySelector('#sec-face').onclick = sectionPick; P.querySelector('#sec-flip').onclick = sectionFlip;
  P.querySelector('#sec-move').onclick = () => { if (S.section.on) { S.secMove = !S.secMove; syncSection(); } };
  P.querySelector('#sec-off-btn').onclick = sectionOff;
  P.querySelector('#sec-x').onclick = () => P.classList.remove('on');
  const off = P.querySelector('#sec-off'), step = () => { const { s } = S.model ? unitMap() : { s: 1 }; return 0.05 / s; };
  off.onchange = () => sectionOffset(parseFloat(off.value));
  P.querySelector('#sec-m').onclick = () => sectionOffset(sectionFile() - step()); P.querySelector('#sec-p').onclick = () => sectionOffset(sectionFile() + step());
  P.querySelector('#sec-caps').onchange = e => setSectionOptions({ caps: e.target.checked }); P.querySelector('#sec-curves').onchange = e => setSectionOptions({ curves: e.target.checked });
  P.onmousedown = e => e.stopPropagation();
}
function syncSection() {
  const P = $('secpanel'), k = S.section;
  if (k.on) P.classList.add('on');
  P.querySelector('#sec-off').value = k.on && S.model ? +sectionFile().toPrecision(7) : 0;
  P.querySelector('#sec-caps').checked = k.caps; P.querySelector('#sec-curves').checked = k.curves;
  P.querySelector('#sec-move').classList.toggle('act', S.secMove); P.querySelector('#sec-face').classList.toggle('act', S.secPick);
  syncStatus();
  for (const id of ['sec-off', 'sec-m', 'sec-p', 'sec-flip', 'sec-move', 'sec-off-btn']) P.querySelector('#' + id).disabled = !k.on;
}

// ---- menus and toolbar --------------------------------------------------------------------------------------------------
const noModel = () => !S.model;
const MENUS = {
  Start: [{ label: 'Viewer', checked: true, act: () => msg('Workbench: Viewer (examine, select, section, measure; no editing)') }, { sep: 1 }, { label: 'Mechanical Design', disabled: true }, { label: 'Shape', disabled: true }, { label: 'Analysis & Simulation', disabled: true }],
  File: [
    { label: 'Open...', key: 'Ctrl+O', act: () => $('pickfiles').click() }, { label: 'Open folder...', act: () => $('pickdir').click() },
    { sep: 1 }, { label: 'Notes and file information', key: 'I', disabled: () => !S.info, checked: () => $('notes').classList.contains('on'), act: toggleNotes }, { label: 'Save picture (PNG)...', disabled: noModel, act: pictureDialog },
  ],
  Edit: [
    { label: 'Select all', key: 'Ctrl+A', disabled: noModel, act: () => select(S.inst.map((_, i) => i), false) },
    { label: 'Clear selection', key: 'Esc', disabled: () => !sel.count(), act: () => select([], false) },
    { head: 'Selection filter' }, ...FILTERS.map(f => ({ label: f[0].toUpperCase() + f.slice(1), checked: () => sel.filter === f, disabled: noModel, act: () => sel.setFilter(f) })),
    { head: 'Selection trap' }, ...Object.entries(TRAPS).map(([k, v]) => ({ label: v, checked: () => sel.trap === k, disabled: noModel, act: () => { sel.setTrap(sel.trap === k ? null : k); syncToolbar(); } })),
    { sep: 1 },
    { label: 'Properties...', key: 'Alt+Enter', disabled: () => !S.model || !selectedIds().length, act: propertiesDialog }, { label: 'Reset colour and transparency', disabled: () => !S.look.active, act: () => { resetLook(); msg('Colours and transparency reset'); } },
    { label: 'Hide / Show', key: 'H', disabled: noModel, act: hideShow }, { label: 'Swap visible space', disabled: noModel, act: swapVisible }, { label: 'Show all', disabled: () => !S.hidden, act: showAll },
  ],
  View: [
    { label: 'Fit All In', key: 'F', disabled: noModel, act: fitAll }, { label: 'Zoom Area', key: 'Z', disabled: noModel, checked: () => S.zoomArea, act: zoomAreaMode },
    { label: 'Normal View', key: 'N', disabled: noModel, checked: () => S.normalMode, act: normalView }, { sep: 1 }, { head: 'Render Style' },
    ...Object.entries(STYLES).map(([k, v]) => ({ label: v.label, checked: () => S.style === k, disabled: noModel, act: () => setStyle(k) })),
    { sep: 1 }, { label: 'Saved Views...', disabled: noModel, act: viewsDialog }, { head: 'Named Views' }, ...Object.entries(VIEW_NAMES).map(([k, v], i) => ({ label: v, key: String(k === 'iso' ? 7 : ['front', 'back', 'top', 'bottom', 'left', 'right'].indexOf(k) + 1), disabled: noModel, act: () => setView(k) })),
    { sep: 1 }, { label: 'Hide / Show', key: 'H', disabled: noModel, act: hideShow }, { label: 'Swap visible space', disabled: noModel, act: swapVisible },
    { sep: 1 }, { head: 'Specification tree' },
    { label: 'Expand first level', disabled: () => !treeRoot || !S.treeShown, act: () => expandLevels(1) }, { label: 'Expand second level', disabled: () => !treeRoot || !S.treeShown, act: () => expandLevels(2) },
    { label: 'Expand all levels', disabled: () => !treeRoot || !S.treeShown, act: () => expandLevels(Infinity) }, { label: 'Collapse tree', disabled: () => !treeRoot || !S.treeShown, act: () => expandLevels(0) },
    { label: 'Tree zoom in', key: 'Ctrl+wheel', disabled: () => !treeRoot || !S.treeShown, act: () => treeZoom(1.2) }, { label: 'Tree zoom out', disabled: () => !treeRoot || !S.treeShown, act: () => treeZoom(1 / 1.2) }, { label: 'Tree zoom 100 %', disabled: () => !treeRoot || !S.treeShown, act: () => treeZoom(1) },
    { sep: 1 }, { label: 'Show specification tree', checked: () => S.treeShown, act: () => { S.treeShown = !S.treeShown; $('main').classList.toggle('notree', !S.treeShown); redraw(); } },
    { label: 'Animate view changes', checked: () => S.animate, act: () => { S.animate = !S.animate; if (!S.animate) finishAnim(); } },
    { label: 'Colours from the file', checked: () => S.fileColors, disabled: noModel, act: () => { S.fileColors = !S.fileColors; redraw(); } },
    { label: 'Compass', checked: () => S.compass, act: () => { S.compass = !S.compass; $('compass').style.display = S.compass ? '' : 'none'; } },
    { label: 'Axis triad', checked: () => S.triad, act: () => { S.triad = !S.triad; $('triad').style.display = S.triad ? '' : 'none'; } },
  ],
  Insert: [{ label: 'Existing Component...', disabled: true }, { label: 'New Part', disabled: true }, { label: 'Geometrical Set', disabled: true }, { sep: 1 }, { head: 'The Viewer workbench does not edit' }],
  Tools: [{ label: 'Sectioning...', disabled: noModel, checked: () => S.section.on, act: () => (S.section.on ? sectionOff() : sectionPlane(2)) }, { sep: 1 }, { label: 'Options...', act: optionsDialog }, { label: 'Customize View...', disabled: noModel, act: () => setStyle('custom') }, { label: 'Save picture (PNG)...', disabled: noModel, act: pictureDialog }],
  Window: [{ label: 'Tile Horizontally', disabled: true }, { label: 'Tile Vertically', disabled: true }, { label: 'Cascade', disabled: true }, { sep: 1 }, { label: () => S.name ? base(S.name) : '(no document)', checked: true, disabled: true }],
  Help: [{ label: 'Shortcuts...', key: '?', act: helpShortcuts }, { label: 'Mouse controls', act: helpMouse }, { label: 'About', act: () => dialog('About', 'Mesh preview: a viewer for the kernel\'s display files and for the files cadcore decodes.<br>Own code; the look follows the common CAD viewing conventions.') }],
};
function buildMenubar() {
  const bar = $('menubar');
  for (const [name, items] of Object.entries(MENUS)) {
    const b = el('div', '', name);
    const open = () => { closePopup(); b.classList.add('open'); const r = b.getBoundingClientRect(); showMenu(items.map(i => typeof i.label === 'function' ? { ...i, label: i.label() } : i), r.left, r.bottom); };
    b.onmousedown = e => { e.stopPropagation(); if (b.classList.contains('open')) closePopup(); else open(); };
    b.onmouseenter = () => { if (popup && document.querySelector('#menubar .open') && !b.classList.contains('open')) open(); };
    bar.append(b);
  }
}
const TB = [
  { id: 'fly', icon: 'fly', tip: 'Fly mode (not available: this viewer examines)', disabled: true },
  { id: 'fit', icon: 'fit', tip: 'Fit All In (F)', act: fitAll },
  { id: 'pan', icon: 'pan', tip: 'Pan (or the middle button)', act: () => toggleTool('pan') },
  { id: 'rotate', icon: 'rotate', tip: 'Rotate (or middle + left button)', act: () => toggleTool('rotate') },
  { id: 'zin', icon: 'zoomin', tip: 'Zoom In', act: () => zoomStep(0.8) },
  { id: 'zout', icon: 'zoomout', tip: 'Zoom Out', act: () => zoomStep(1.25) },
  { id: 'zarea', icon: 'zoomarea', tip: 'Zoom Area: drag a rectangle (Z)', act: zoomAreaMode },
  { id: 'normal', icon: 'normal', tip: 'Normal View: click a face (N)', act: normalView },
  { sep: 1 },
  { id: 'iso', icon: 'cube', tip: 'Isometric View (7)', act: () => setView('iso') },
  { id: 'quick', icon: 'cube', tip: 'Quick View (standard views)', dd: () => Object.entries(VIEW_NAMES).map(([k, v]) => ({ label: v, disabled: noModel, act: () => setView(k) })) },
  { id: 'mode', icon: 'shade', tip: 'View Mode', dd: () => Object.entries(STYLES).map(([k, v]) => ({ label: v.short || v.label, checked: S.style === k, disabled: noModel, act: () => setStyle(k) })) },
  { sep: 1, dock: 'right' },
  { dock: 'right', id: 'section', icon: 'section', tip: 'Sectioning: a plane through the model (drop-down: the plane, a picked face, flip, move)', dd: () => sectionMenu() },
  { dock: 'right', id: 'hide', icon: 'eye', tip: 'Hide / Show (H)', act: hideShow },
  { dock: 'right', id: 'swap', icon: 'swap', tip: 'Swap visible space', act: swapVisible },
  { sep: 1, dock: 'right' },
  { dock: 'right', id: 'filter', icon: 'select', tip: 'Selection filter (what a click picks)', dd: () => FILTERS.map(f => ({ label: f[0].toUpperCase() + f.slice(1), checked: sel.filter === f, disabled: noModel, act: () => sel.setFilter(f) })) },
  { dock: 'right', id: 'trap', icon: 'trap', tip: 'Selection trap: rectangle, polygon or freehand (Esc ends)', dd: () => Object.entries(TRAPS).map(([k, v]) => ({ label: v, checked: sel.trap === k, disabled: noModel, act: () => { sel.setTrap(sel.trap === k ? null : k); syncToolbar(); } })) },
];
function buildToolbar() {
  for (const t of TB) {
    const bar = $(t.dock === 'right' ? 'rtb' : 'vtb'), right = t.dock === 'right';
    if (t.sep) { bar.append(el('div', 'sep')); continue; }
    const b = el('button', 'tb', icon(t.icon, 22) + (t.dd ? '<span class="dd">&#9660;</span>' : ''));
    b.id = t.id; b.title = t.tip; b.disabled = !!t.disabled;
    b.onmousedown = e => e.stopPropagation();
    b.onclick = t.dd ? () => { const r = b.getBoundingClientRect(); popup && popup._for === t.id ? closePopup() : (showMenu(t.dd(), right ? r.left : r.left, right ? r.top : r.top, !right, right)._for = t.id); } : t.act;
    bar.append(b);
  }
}
/** the status bar's prompt for the active command (what to do next); empty when no command is active */
function cmdPrompt() {
  if (S.secPick) return ['Section', 'click a face to place the plane on it (Esc cancels)'];
  if (S.secMove) return ['Section: Move', 'drag with the left button to move the plane (Esc ends)'];
  if (S.zoomArea) return ['Zoom Area', 'drag a rectangle to zoom to (Esc cancels)'];
  if (S.normalMode) return ['Normal View', 'click a face to look at it head-on (Esc cancels)'];
  if (sel.trap) return [TRAPS[sel.trap], sel.trap === 'poly' ? 'click the corners, double click or Enter closes (Esc ends)' : 'drag to draw the trap (Esc ends)'];
  if (S.tool) return [S.tool === 'pan' ? 'Pan' : 'Rotate', 'drag with the left button (Esc ends)'];
  return null;
}
function syncStatus() { const c = cmdPrompt(); $('cmd').textContent = c ? c[0] : ''; $('cmd').title = c ? c[1] : ''; if (c && !S.cmdOn) msg(c[1]); S.cmdOn = !!c; }
function syncToolbar() { syncStatus();  for (const [id, on] of [['pan', S.tool === 'pan'], ['rotate', S.tool === 'rotate'], ['normal', S.normalMode], ['zarea', S.zoomArea], ['trap', !!sel.trap], ['section', S.section.on]]) $(id).classList.toggle('on', on); }

// ---- the mouse and keys ------------------------------------------------------------------------------------------------
function gesture(g, e) {
  if (!g || !S.model) return;
  cancelAnim();
  const { w, h } = size();
  if (g.type === 'pan') S.view = N.pan(S.view, g.dx, g.dy, w, h);
  else if (g.type === 'rotate') { const k = 1 / (0.5 * Math.min(w, h)); S.view = N.rotate(S.view, g.dy * k, g.dx * k); }
  else if (g.type === 'zoom') { const [x, y] = ndc(e); S.view = N.zoomAt(S.view, Math.exp(g.dy * 0.005), x, y, aspect()); }
  moving();
}
const ndc = e => { const r = cv.getBoundingClientRect(); return [2 * (e.clientX - r.left) / r.width - 1, 1 - 2 * (e.clientY - r.top) / r.height]; };
const pos = e => { const r = cv.getBoundingClientRect(); return [e.clientX - r.left, e.clientY - r.top]; };
/** the pointer in the canvas's own (device) pixels, as the id buffer has them */
const devpos = e => { const r = cv.getBoundingClientRect(); return [(e.clientX - r.left) * cv.width / r.width, (e.clientY - r.top) * cv.height / r.height]; };
const mods = e => ({ ctrl: e.ctrlKey || e.metaKey, shift: e.shiftKey });
function pick(e) {
  if (!S.model) return null;
  const [x, y] = ndc(e), r = N.ray(S.view, x, y, aspect());
  // hidden instances are not hit, nor is what the section cuts away (a triangle whose middle is beyond the plane)
  const sc = S.section.on ? S.section : null, { V, T } = S.model;
  const clipped = t => { if (!sc) return false; let q = 0; for (let k = 0; k < 3; k++) { const v = 3 * T[3 * t + k]; q += sc.n[0] * V[v] + sc.n[1] * V[v + 1] + sc.n[2] * V[v + 2]; } return q / 3 > sc.d; };
  const hit = N.raycast(S.model, r.o, r.d, S.hidden || sc ? (t => { const i = instOfTri(t); return !(i >= 0 && S.hidden && S.hidden[i]) && !clipped(t); }) : null);
  return hit && { ...hit, p: N.hitPoint(r.o, r.d, hit.t) };
}
let down = null, toolDrag = null, secDrag = null;
cv.oncontextmenu = e => e.preventDefault();
cv.onmousedown = e => {
  e.preventDefault(); closePopup(); cancelAnim();
  if (S.zoomArea && e.button === 0) { zrDrag = { x: e.clientX, y: e.clientY, rect: cv.getBoundingClientRect() }; return; }
  if (e.button === 0) down = { x: e.clientX, y: e.clientY };
  if (S.secPick && e.button === 0) {
    const hit = pick(e);
    if (hit) { sectionAt(hit.p, hit.n); msg('Section placed on the face'); } else msg('No face under the cursor', true);
    S.secPick = false; cv.style.cursor = ''; syncSection(); down = null; return;
  }
  if (S.secMove && e.button === 0 && S.section.on && !mouse.mid) { secDrag = { x: e.clientX, y: e.clientY }; down = null; return; }
  if (S.normalMode && e.button === 0) {
    const hit = pick(e);
    if (hit) { goTo(N.normalTo(S.view, hit, aspect())); msg('Normal View'); } else msg('No face under the cursor', true);
    normalView(); down = null; return;
  }
  if (e.button === 0 && S.tool && !mouse.mid) { toolDrag = { x: e.clientX, y: e.clientY }; return; }
  // a selection gesture: a trap tool, Shift + drag, or a plain left drag when the left button does not rotate
  if (e.button === 0 && S.model && !mouse.mid && sel.ready() && (sel.trap || e.shiftKey || !mouse.leftRotates)) { sel.dragStart(...devpos(e), mods(e)); down = null; return; }
  const [x, y] = pos(e);
  mouse.down(e.button, x, y, e.ctrlKey);
  S.busy = mouse.mode() ? 1 : S.busy;
};
onmousemove = e => {
  if (compassDrag) return compassMove(e);
  if (zrDrag) { const r = cv.getBoundingClientRect(), z = $('zrect').style, x0 = Math.min(zrDrag.x, e.clientX) - r.left, y0 = Math.min(zrDrag.y, e.clientY) - r.top; Object.assign(z, { display: 'block', left: x0 + 'px', top: y0 + 'px', width: Math.abs(e.clientX - zrDrag.x) + 'px', height: Math.abs(e.clientY - zrDrag.y) + 'px' }); return; }
  if (secDrag) { sectionDrag(e.clientX - secDrag.x, e.clientY - secDrag.y); secDrag = { x: e.clientX, y: e.clientY }; return; }
  if (toolDrag) { const g = { type: S.tool, dx: e.clientX - toolDrag.x, dy: e.clientY - toolDrag.y }; toolDrag = { x: e.clientX, y: e.clientY }; return gesture(g, e); }
  if (sel.drawing) return sel.dragMove(...devpos(e));
  const [x, y] = pos(e); gesture(mouse.move(x, y), e);
  // the pre-highlight follows the pointer while nothing is pressed
  if (e.target === cv && !e.buttons && !mouse.mid && !mouse.held.size && S.model) sel.hoverAt(...devpos(e)); else if (e.target !== cv) sel.hoverOut();
};
cv.onmouseleave = () => sel.hoverOut();
cv.ondblclick = () => { sel.closePoly(); };
onmouseup = e => {
  if (compassDrag) return compassUp(e);
  if (zrDrag) return zoomAreaEnd(e);
  const [x, y] = pos(e);
  if (e.button === 0 && sel.dragging) { sel.dragEnd(...devpos(e), mods(e)); revealSelected(); down = null; return; }
  if (secDrag) { secDrag = null; return; }
  if (toolDrag) { toolDrag = null; S.busy = 0; redraw(); return; }
  const g = mouse.up(e.button, x, y);
  if (g && g.type === 'recentre') { const hit = pick(e); if (hit) { S.view = N.recentre(S.view, hit.p); redraw(); msg('Recentred'); } }
  // a left click that did not move selects the instance under the cursor
  if (e.button === 0 && down && Math.hypot(e.clientX - down.x, e.clientY - down.y) <= 3 && e.target === cv && S.model) {
    if (sel.ready()) { sel.click(...devpos(e), mods(e)); revealSelected(); }
    else { const hit = pick(e), i = hit ? instOfTri(hit.tri) : -1; if (i >= 0) select([i], e.ctrlKey ? true : e.shiftKey ? 'add' : false); else if (!e.ctrlKey && !e.shiftKey) select([], false); }
  }
  if (e.button === 0) down = null;
  if (!mouse.mid && !mouse.held.size) { S.busy = 0; sel.invalidate(); redraw(); }
};
cv.onwheel = e => {
  if (!$('wheel').checked || !S.model) return;
  e.preventDefault(); cancelAnim();
  const [x, y] = ndc(e);
  S.view = N.zoomAt(S.view, Math.exp(e.deltaY * 0.0015), x, y, aspect());
  moving();
};
onkeydown = e => {
  if (e.target.tagName === 'SELECT' || e.target.tagName === 'INPUT') return;
  if (e.key === 'Escape') { if (modalClose) modalClose(); else if (popup) closePopup(); else if (S.secPick || S.secMove) { S.secPick = false; S.secMove = false; cv.style.cursor = ''; syncSection(); } else if (sel.cancel()) { /* a selection gesture ended */ } else if (S.zoomArea) zoomAreaMode(); else if (S.normalMode) normalView(); else if (S.tool) toggleTool(S.tool); else if (sel.trap) { sel.setTrap(null); syncToolbar(); } else select([], false); return; }
  if (e.key === 'Enter' && sel.closePoly()) return;
  if (e.key === 'Enter' && e.altKey) { e.preventDefault(); if (S.model && selectedIds().length) propertiesDialog(); return; }
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'a') { e.preventDefault(); if (S.model) select(S.inst.map((_, i) => i), false); return; }
  if (e.key === '?') { helpShortcuts(); return; }
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'o') { e.preventDefault(); $('pickfiles').click(); return; }
  if (e.ctrlKey || e.metaKey || e.altKey) return;
  const k = e.key.toLowerCase(), v = { 1: 'front', 2: 'back', 3: 'top', 4: 'bottom', 5: 'left', 6: 'right', 7: 'iso' }[k];
  if (v) setView(v); else if (k === 'f') fitAll(); else if (k === 'n') normalView(); else if (k === 'z') zoomAreaMode(); else if (k === 'h') hideShow(); else if (k === 'i') toggleNotes();
  else if (k === 's') { const ks = Object.keys(STYLES).filter(x => x !== 'custom'); setStyle(ks[(ks.indexOf(S.style) + 1) % ks.length]); }
};
onresize = redraw;
$('leftrot').onchange = () => { mouse.leftRotates = !S.tool && $('leftrot').checked; };

// ---- measurement: ?bench=1 -> 120 frames of a turning view, synchronised by a pixel read --------------------------------
async function bench() {
  const px = new Uint8Array(4), gl = R.gl, raf = () => new Promise(r => requestAnimationFrame(r));
  const tq = gl.getExtension('EXT_disjoint_timer_query_webgl2'), gpu = [], pending = [];
  const harvest = () => { while (pending.length && gl.getQueryParameter(pending[0], gl.QUERY_RESULT_AVAILABLE)) { const x = pending.shift(); if (!gl.getParameter(tq.GPU_DISJOINT_EXT)) gpu.push(gl.getQueryParameter(x, gl.QUERY_RESULT) / 1e6); } };
  // per frame: JS before the draw (`pre`), the draw calls' submission (`submit`), the compass and triad (`extra`), the wait for the GPU
  // (`sync`, a 1-pixel readback), the GPU's own time (timer query), the frame in total and the requestAnimationFrame gap
  const turn = async (n, lod) => {
    const prof = S.prof = { pre: [], submit: [], extra: [] }, sync = [], tot = [], gap = [];
    let last = performance.now();
    for (let i = 0; i < n; i++) {
      const a = performance.now(); S.view = N.rotate(S.view, 0, 0.02); S.busy = lod ? 1 : 0;
      const x = tq && gl.createQuery(); if (tq) gl.beginQuery(tq.TIME_ELAPSED_EXT, x);
      frame();
      if (tq) { gl.endQuery(tq.TIME_ELAPSED_EXT); pending.push(x); }
      const b = performance.now(); gl.readPixels(0, 0, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, px); const c = performance.now();
      sync.push(c - b); tot.push(c - a); if (tq) harvest();
      await raf(); const t = performance.now(); gap.push(t - last); last = t;
    }
    for (let i = 0; i < 30 && pending.length; i++) { await raf(); harvest(); }
    S.prof = null; S.busy = 0;
    const st = v => { const s = [...v].sort((p, q) => p - q), at = f => s[Math.min(s.length - 1, Math.floor(f * s.length))]; return { median: +at(0.5).toFixed(2), p95: +at(0.95).toFixed(2), max: +s[s.length - 1].toFixed(2) }; };
    return { total: st(tot), pre: st(prof.pre), submit: st(prof.submit), extra: st(prof.extra), sync: st(sync), gpu: gpu.length ? st(gpu.splice(0)) : null, rafGap: st(gap) };
  };
  await turn(10, false);
  const full = await turn(120, false), lod = await turn(120, true);
  const out = { first: window.__first, fetchMs: window.__fetch, levels: window.__levels, full, level: lod, renderer: (e => e ? gl.getParameter(e.UNMASKED_RENDERER_WEBGL) : '?')(gl.getExtension('WEBGL_debug_renderer_info')), canvas: `${cv.width}x${cv.height}`, glBytes: R.memory(), instanced: Q.get('expand') !== '1', aa: Q.get('aa') !== '0', style: S.style, edges: R.loadEdges() };
  window.__bench = out;
  $('stat').textContent = JSON.stringify(out);
  fetch('/result', { method: 'POST', body: JSON.stringify(out) }).catch(() => {});
}

// ---- start ------------------------------------------------------------------------------------------------------------------
buildSectionPanel(); buildMenubar(); buildToolbar(); syncToolbar();
if (Q.get('anim') === '0') S.animate = false;
if (Q.get('compass') === '0') { S.compass = false; $('compass').style.display = 'none'; }
if (Q.get('triad') === '0') { S.triad = false; $('triad').style.display = 'none'; }
if (STYLES[Q.get('mode')]) S.style = Q.get('mode');
if (!R) failure('WebGL 2', 'this browser has no WebGL 2: the viewer cannot draw');
window.__app = { MENUS, TB, SHORTCUTS, expandLevels, setOpen, treeZoom, treeOpenCount, currentNode, nodeUi: () => nodeUi, helpShortcuts, syncStatus, closePopup, showMenu, sectionPlane, sectionAt, sectionOff, sectionOffset, sectionFlip, sectionMove, setSectionOptions, sectionPick, sectionFile, sectionInfo: () => R.sectionInfo(), setLook, resetLook, propertiesDialog, S, sel, goTo, finishAnim, cancelAnim, viewAlongAxis, zoomAreaMode, normalView, compassAt, get compassTips() { return compassTips; }, get compassPlanes() { return compassPlanes; }, frame, capturePng, views, renderNotes, toggleNotes, R, N, setView, fitAll, select, hideShow, swapVisible, showAll, setStyle, view: () => S.view, openBuffer, openItems };
window.__view = () => S.view; // for tests
if (Q.get('url')) { const t = performance.now(); decoderReady.then(() => fetch(Q.get('url'))).then(async r => { if (!r.ok) throw new Error(`${r.status} ${r.statusText}`); const b = await r.arrayBuffer(); window.__fetch = performance.now() - t; return openBuffer(b, Q.get('url'), '', { readMs: window.__fetch }); }).catch(e => failure('Cannot open ' + Q.get('url'), e.message)); }
