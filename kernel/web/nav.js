// CATIA V5 style navigation: the camera maths and the mouse state machine, with no DOM or GL (tested by nav_test.html).
//
// The model fits in a sphere of radius 1 about the origin (raster.js `prepare`). The view is
//   camera point = R (p - c) + [pan x, pan y, -dist]
// with R the 9 rows of the world -> camera rotation (camera looks down -z, y up), c the centre the view turns about
// and zooms toward, and dist the camera-space depth of c. World z is up.
export const TAN_HALF = Math.tan(0.4); // vertical half field of view, as raster.js `camera`
const PI = Math.PI;

// ---- 3x3 matrices, rows in a flat array ------------------------------------------------------------------------
export const IDENTITY = [1, 0, 0, 0, 1, 0, 0, 0, 1];
export const mul = (a, b) => { const o = new Array(9); for (let i = 0; i < 3; i++) for (let j = 0; j < 3; j++) o[3 * i + j] = a[3 * i] * b[j] + a[3 * i + 1] * b[3 + j] + a[3 * i + 2] * b[6 + j]; return o; };
export const apply = (a, v) => [0, 1, 2].map(i => a[3 * i] * v[0] + a[3 * i + 1] * v[1] + a[3 * i + 2] * v[2]);
export const transpose = a => [a[0], a[3], a[6], a[1], a[4], a[7], a[2], a[5], a[8]];
export const rotX = t => { const c = Math.cos(t), s = Math.sin(t); return [1, 0, 0, 0, c, -s, 0, s, c]; };
export const rotY = t => { const c = Math.cos(t), s = Math.sin(t); return [c, 0, s, 0, 1, 0, -s, 0, c]; };
const sub = (a, b) => [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
const dot = (a, b) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
const cross = (a, b) => [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
const unit = a => { const l = Math.hypot(...a) || 1; return [a[0] / l, a[1] / l, a[2] / l]; };

/** the rotation of a camera at direction `eye` from the centre (looking at it), `up` up on the screen */
export function lookFrom(eye, up = [0, 0, 1]) {
  const z = unit(eye);
  // looking along the up axis (top and bottom views): take another up
  if (Math.abs(dot(z, unit(up))) > 0.999) up = Math.abs(z[2]) > 0.5 ? [0, 1, 0] : [0, 0, 1];
  const x = unit(cross(up, z)), y = cross(z, x);
  return [...x, ...y, ...z];
}

/** CATIA's standard views: the direction the camera sits in */
export const VIEWS = {
  front: [0, -1, 0], back: [0, 1, 0], top: [0, 0, 1], bottom: [0, 0, -1], left: [-1, 0, 0], right: [1, 0, 0], iso: [1, -1, 1],
};

// ---- the view --------------------------------------------------------------------------------------------------
export function newView() { return { r: lookFrom(VIEWS.iso), c: [0, 0, 0], pan: [0, 0], dist: 3 }; }

/** camera-space position of the origin (the model's centre), what gl.js `drawView` wants as `t` */
export function toGl(v) {
  const rc = apply(v.r, v.c);
  return { r: v.r, t: [v.pan[0] - rc[0], v.pan[1] - rc[1], -v.dist - rc[2]], tanHalf: TAN_HALF };
}

/** distance at which a sphere of radius `rad` fits the window (width / height = `aspect`) */
export const fitDist = (aspect, rad = 1) => rad / Math.sin(Math.atan(TAN_HALF * Math.min(1, aspect)));

/** Fit All: the whole model, centred, the rotation kept */
export function fitAll(v, aspect) { return { ...v, c: [0, 0, 0], pan: [0, 0], dist: fitDist(aspect) }; }

/** a standard view of the whole model */
export function standardView(v, name, aspect) { return fitAll({ ...v, r: lookFrom(VIEWS[name]) }, aspect); }

/** turn about c by screen angles (about the camera's y for a horizontal drag, its x for a vertical one); c stays put on the screen */
export function rotate(v, ax, ay) { return { ...v, r: mul(mul(rotX(ax), rotY(ay)), v.r) }; }

/** pan by a drag of (dx, dy) pixels in a window of w x h pixels: the point under the cursor follows it */
export function pan(v, dx, dy, w, h) {
  const k = 2 * TAN_HALF * v.dist / h;
  return { ...v, pan: [v.pan[0] + dx * k, v.pan[1] - dy * k] };
}

/** zoom by `f` (>1: farther) keeping the point of c's plane under the cursor (ndc x, y in -1..1; aspect w / h) fixed */
export function zoomAt(v, f, x, y, aspect) {
  const q = [x * TAN_HALF * aspect * v.dist, y * TAN_HALF * v.dist];
  return { ...v, dist: v.dist * f, pan: [v.pan[0] + q[0] * (f - 1), v.pan[1] + q[1] * (f - 1)] };
}

/** the eye's position and the direction of the ray through (ndc x, y), in world coordinates */
export function ray(v, x, y, aspect) {
  const g = toGl(v), rt = transpose(v.r);
  const eye = apply(rt, [-g.t[0], -g.t[1], -g.t[2]]);
  return { o: eye, d: unit(apply(rt, [x * TAN_HALF * aspect, y * TAN_HALF, -1])) };
}

/** make world point p the centre, in the middle of the screen at its present depth */
export function recentre(v, p) {
  const c = apply(v.r, p), e = apply(v.r, v.c);
  // the camera-space depth of p
  const z = -(c[2] - e[2]) + v.dist;
  return { ...v, c: p, pan: [0, 0], dist: Math.max(z, 1e-3) };
}

/** nearest hit of a ray with the triangles of a prepared mesh (raster.js `build`): { t, tri, n } or null; `accept(tri)` skips triangles */
export function raycast(m, o, d, accept = null) {
  const { V, T, nt } = m;
  let best = null;
  for (let i = 0; i < nt; i++) {
    const a = 3 * T[3 * i], b = 3 * T[3 * i + 1], c = 3 * T[3 * i + 2];
    const e1 = [V[b] - V[a], V[b + 1] - V[a + 1], V[b + 2] - V[a + 2]], e2 = [V[c] - V[a], V[c + 1] - V[a + 1], V[c + 2] - V[a + 2]];
    const p = cross(d, e2), det = dot(e1, p);
    if (Math.abs(det) < 1e-18) continue;
    const s = [o[0] - V[a], o[1] - V[a + 1], o[2] - V[a + 2]], u = dot(s, p) / det;
    if (u < 0 || u > 1) continue;
    const q = cross(s, e1), w = dot(d, q) / det;
    if (w < 0 || u + w > 1) continue;
    const t = dot(e2, q) / det;
    if (t > 0 && (!best || t < best.t) && (!accept || accept(i))) best = { t, tri: i, n: unit(cross(e1, e2)) };
  }
  return best;
}
export const hitPoint = (o, d, t) => [o[0] + t * d[0], o[1] + t * d[1], o[2] + t * d[2]];

/** "Normal to": look at the face hit along its outward normal (the triangle's, from the winding) */
export function normalTo(v, hit, aspect) {
  const e = dot(hit.n, [0, 0, 1]) > 0.999 || dot(hit.n, [0, 0, 1]) < -0.999 ? [0, 1, 0] : [0, 0, 1];
  return { ...v, r: lookFrom(hit.n, e) };
}

// ---- compass, zoom area, animation -------------------------------------------------------------------------------
/** the world axis k (0 x, 1 y, 2 z) seen head on, from the side the camera is on now (or `sign`); centre, pan and distance kept */
export function viewAlong(v, k, sign = 0) {
  const e = [0, 0, 0]; e[k] = sign || (v.r[6 + k] < -1e-9 ? -1 : 1); // v.r[6 + k]: the axis's depth towards the camera
  return { ...v, r: lookFrom(e) };
}
/** which axis the camera looks along within `tolDeg` degrees: `{ k, sign }` or null */
export function nearAxis(v, tolDeg = 5) {
  const c = Math.cos(tolDeg * PI / 180);
  for (let k = 0; k < 3; k++) if (Math.abs(v.r[6 + k]) >= c) return { k, sign: v.r[6 + k] < 0 ? -1 : 1 };
  return null;
}
/** turn the model about world axis k by `ang` radians (the compass handle drag); the centre stays put on the screen */
export function rotateAbout(v, k, ang) {
  const c = Math.cos(ang), s = Math.sin(ang), a = [0, 0, 0]; a[k] = 1;
  const [x, y, z] = a, t = 1 - c;
  const R = [t * x * x + c, t * x * y - s * z, t * x * z + s * y, t * x * y + s * z, t * y * y + c, t * y * z - s * x, t * x * z - s * y, t * y * z + s * x, t * z * z + c];
  return { ...v, r: mul(v.r, R) };
}
/**
 * Zoom Area: the rectangle (ndc corners x0, y0, x1, y1) fills the window. The point of c's plane under its centre goes to the
 * screen's centre; the distance shrinks by the larger of its half width and half height (as fractions of the window).
 */
export function zoomRect(v, x0, y0, x1, y1, aspect) {
  const xc = (x0 + x1) / 2, yc = (y0 + y1) / 2, a = Math.abs(x1 - x0) / 2, b = Math.abs(y1 - y0) / 2;
  const f = Math.max(a, b, 1e-6);
  return { ...v, pan: [v.pan[0] - xc * TAN_HALF * aspect * v.dist, v.pan[1] - yc * TAN_HALF * v.dist], dist: v.dist * f };
}
const quatOf = m => {
  const t = m[0] + m[4] + m[8];
  let q;
  if (t > 0) { const s = Math.sqrt(t + 1) * 2; q = [s / 4, (m[7] - m[5]) / s, (m[2] - m[6]) / s, (m[3] - m[1]) / s]; }
  else if (m[0] > m[4] && m[0] > m[8]) { const s = Math.sqrt(1 + m[0] - m[4] - m[8]) * 2; q = [(m[7] - m[5]) / s, s / 4, (m[1] + m[3]) / s, (m[2] + m[6]) / s]; }
  else if (m[4] > m[8]) { const s = Math.sqrt(1 + m[4] - m[0] - m[8]) * 2; q = [(m[2] - m[6]) / s, (m[1] + m[3]) / s, s / 4, (m[5] + m[7]) / s]; }
  else { const s = Math.sqrt(1 + m[8] - m[0] - m[4]) * 2; q = [(m[3] - m[1]) / s, (m[2] + m[6]) / s, (m[5] + m[7]) / s, s / 4]; }
  const l = Math.hypot(...q); return q.map(x => x / l);
};
const matOf = ([w, x, y, z]) => [1 - 2 * (y * y + z * z), 2 * (x * y - w * z), 2 * (x * z + w * y), 2 * (x * y + w * z), 1 - 2 * (x * x + z * z), 2 * (y * z - w * x), 2 * (x * z - w * y), 2 * (y * z + w * x), 1 - 2 * (x * x + y * y)];
/** the rotation between two rotation matrices, t in 0..1 (shortest way, constant angular speed) */
export function slerpR(a, b, t) {
  const p = quatOf(a); let q = quatOf(b), d = p[0] * q[0] + p[1] * q[1] + p[2] * q[2] + p[3] * q[3];
  if (d < 0) { q = q.map(x => -x); d = -d; }
  let k0 = 1 - t, k1 = t;
  if (d < 0.9995) { const th = Math.acos(d), s = Math.sin(th); k0 = Math.sin((1 - t) * th) / s; k1 = Math.sin(t * th) / s; }
  const o = p.map((x, i) => k0 * x + k1 * q[i]), l = Math.hypot(...o);
  return matOf(o.map(x => x / l));
}
/** a view between two views: rotation by slerp, centre and pan linear, distance geometric; t >= 1 gives `b` itself */
export function lerpView(a, b, t) {
  if (t >= 1) return b;
  if (t <= 0) return a;
  const l = (x, y) => x + (y - x) * t;
  return { r: slerpR(a.r, b.r, t), c: a.c.map((x, i) => l(x, b.c[i])), pan: [l(a.pan[0], b.pan[0]), l(a.pan[1], b.pan[1])], dist: a.dist * Math.pow(b.dist / a.dist, t) };
}
/** ease in and out (smoothstep) */
export const ease = t => t <= 0 ? 0 : t >= 1 ? 1 : t * t * (3 - 2 * t);

// ---- the mouse -------------------------------------------------------------------------------------------------
/**
 * CATIA V5 mouse buttons as a state machine. Feed it `down(button, x, y, ctrl)`, `up(button)` and `move(x, y)` (button
 * numbers as DOM events: 0 left, 1 middle, 2 right); it returns the gestures:
 *   middle drag                                  { type: 'pan', dx, dy }
 *   middle held + left or right held, drag       { type: 'rotate', dx, dy }
 *   middle held, click and release left or right, then drag, or ctrl + middle drag   { type: 'zoom', dx, dy, x, y }
 *   middle click without moving                  { type: 'recentre', x, y }
 *   left drag (when `leftRotates`)                { type: 'rotate', dx, dy }
 * `down` and `move` return a gesture or null. A press followed by movement of at most `slop` pixels is a click.
 */
export class Mouse {
  constructor({ slop = 3, leftRotates = true } = {}) {
    this.slop = slop; this.leftRotates = leftRotates;
    this.mid = false; this.held = new Set(); this.zoom = false; this.ctrl = false;
    this.x = 0; this.y = 0; this.moved = 0; this.sideMoved = 0; this.from = [0, 0];
  }
  mode() {
    if (this.mid) return this.zoom || this.ctrl ? 'zoom' : this.held.size ? 'rotate' : 'pan';
    return this.leftRotates && this.held.has(0) ? 'rotate' : null;
  }
  down(button, x, y, ctrl = false) {
    this.ctrl = ctrl;
    if (button === 1) { this.mid = true; this.zoom = false; this.moved = 0; this.from = [x, y]; this.held.clear(); }
    else if (button === 0 || button === 2) { this.held.add(button); this.sideMoved = 0; if (!this.mid) this.moved = 0; }
    this.x = x; this.y = y;
    return null;
  }
  move(x, y) {
    const dx = x - this.x, dy = y - this.y;
    this.x = x; this.y = y;
    const m = this.mode();
    if (!m || (!dx && !dy)) return null;
    this.moved += Math.hypot(dx, dy); this.sideMoved += Math.hypot(dx, dy);
    return { type: m, dx, dy, x, y };
  }
  /** returns a recentre gesture for a middle click */
  up(button, x = this.x, y = this.y) {
    if (button === 1) {
      const click = this.mid && this.moved <= this.slop && !this.zoom;
      this.mid = false; this.zoom = false; this.held.clear();
      return click ? { type: 'recentre', x, y } : null;
    }
    if (this.held.delete(button) && this.mid && this.sideMoved <= this.slop) this.zoom = true; // click-release: zoom follows
    return null;
  }
}
