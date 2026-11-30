// WebGL 2 renderer for prepared meshes (raster.js `prepare`): what one frame costs on an integrated GPU at 4K.
// - Indexed geometry; a vertex is shared only inside one B-rep face, so the face colour and the surface normal are
//   vertex attributes (the exact normals of the file; without them, flat shading from screen-space derivatives).
// - Closed meshes are drawn with back faces culled.
// - B-rep edges, never triangle edges: the file's edge polylines (tessellated finer than the surfaces) in one indexed
//   line draw. Sharp and boundary edges come first, tangent (smooth) edges after them, so hiding them is a shorter draw.
import { camera, hue } from './raster.js';

// CATIA V5 look: every colour and light constant is here (RGB 0-255).
export const LOOK = {
  part: [210, 210, 255],        // default solid colour
  edge: [0, 0, 0],              // sharp and boundary edges
  bgTop: [50, 70, 110],         // graduated background, top
  bgBottom: [200, 210, 225],    // and bottom
  light: [0.4, 0.6, 1.0],       // direction toward the light, view space (a headlight from the upper right)
  ambient: 0.35,                // diffuse = ambient + (1 - ambient) * max(n.l, 0)
  specular: 0.3, shininess: 40, // Blinn-Phong highlight (strength, exponent)
  select: [255, 150, 30],       // selected instances (mixed into the part colour)
  selectMix: 0.7,
};
const rgb = c => c.map(x => x / 255);

const VS = `#version 300 es
in vec3 p; in vec3 col; in vec3 nrm; uniform mat4 mv, proj; out vec3 vp; out vec3 vc; out vec3 vn;
void main() { vec4 q = mv * vec4(p, 1.0); vp = q.xyz; vc = col; vn = mat3(mv) * nrm; gl_Position = proj * q; }`;
const FS = `#version 300 es
precision highp float; in vec3 vp; in vec3 vc; in vec3 vn; uniform float wire, hl; uniform vec3 plain, edgeCol, lightDir, selCol; uniform float ambient, spec, shine; uniform bool faces, smooth_; out vec4 o;
void main() {
  vec3 base = mix(faces ? vc : plain, selCol, hl);
  // wire: how far the edge colour replaces the face colour (1: fully; a tangent edge shown half visible: half)
  if (wire > 0.0) { o = vec4(mix(base, edgeCol, wire), 1.0); return; }
  vec3 n = smooth_ ? normalize(vn) : normalize(cross(dFdx(vp), dFdy(vp)));
  vec3 v = normalize(-vp);
  if (dot(n, v) < 0.0) n = -n; // two-sided
  vec3 l = normalize(lightDir);
  float d = ambient + (1.0 - ambient) * max(dot(n, l), 0.0);
  float h = spec * pow(max(dot(n, normalize(l + v)), 0.0), shine);
  o = vec4(base * d + h, 1.0);
}`;

const BGVS = `#version 300 es
out float t; void main() { vec2 q = vec2((gl_VertexID << 1) & 2, gl_VertexID & 2); t = q.y; gl_Position = vec4(q * 2.0 - 1.0, 1.0, 1.0); }`;
const BGFS = `#version 300 es
precision highp float; in float t; uniform vec3 top, bottom; out vec4 o; void main() { o = vec4(mix(bottom, top, t), 1.0); }`;

/** how tangent edges are drawn */
export const SMOOTH_EDGES = { hidden: 0, half: 0.5, full: 1 };

export function createGlRenderer(cv, { desynchronized = false } = {}) {
  const gl = cv.getContext('webgl2', { antialias: true, powerPreference: 'high-performance', desynchronized });
  if (!gl) return null;
  const sh = (t, src) => { const x = gl.createShader(t); gl.shaderSource(x, src); gl.compileShader(x); if (!gl.getShaderParameter(x, gl.COMPILE_STATUS)) throw gl.getShaderInfoLog(x); return x; };
  const prog = gl.createProgram();
  gl.attachShader(prog, sh(gl.VERTEX_SHADER, VS)); gl.attachShader(prog, sh(gl.FRAGMENT_SHADER, FS));
  gl.bindAttribLocation(prog, 0, 'p'); gl.bindAttribLocation(prog, 1, 'col'); gl.bindAttribLocation(prog, 2, 'nrm'); gl.linkProgram(prog);
  const bg = gl.createProgram();
  gl.attachShader(bg, sh(gl.VERTEX_SHADER, BGVS)); gl.attachShader(bg, sh(gl.FRAGMENT_SHADER, BGFS)); gl.linkProgram(bg);
  const vaoBg = gl.createVertexArray();
  const U = Object.fromEntries(['mv', 'proj', 'wire', 'plain', 'faces', 'smooth_', 'edgeCol', 'lightDir', 'ambient', 'spec', 'shine', 'hl', 'selCol'].map(n => [n, gl.getUniformLocation(prog, n)]));
  let mesh = null;
  const buf = (target, data) => { const x = gl.createBuffer(); gl.bindBuffer(target, x); gl.bufferData(target, data, gl.STATIC_DRAW); return x; };

  /** the file's edges as indexed lines over their own points, sharp and boundary first; the colour is the first face's */
  function loadEdges(ed, bufs) {
    const { P, E, ne } = ed, kinds = { sharp: 0, boundary: 0, smooth: 0 };
    const big = ed.np > 65535, IX = big ? Uint32Array : Uint16Array;
    const colour = new Uint8Array(ed.np * 4);
    for (let e = 0; e < ne; e++) {
      const first = E[6 * e], n = E[6 * e + 1], kind = E[6 * e + 2];
      kinds[['sharp', 'smooth', 'boundary'][kind]]++;
      const c = hue(E[6 * e + 3]);
      for (let i = 0; i < n; i++) for (let k = 0; k < 3; k++) colour[4 * (first + i) + k] = Math.round(c[k] * 255);
    }
    const vao = gl.createVertexArray(); gl.bindVertexArray(vao);
    const bp = buf(gl.ARRAY_BUFFER, P); gl.enableVertexAttribArray(0); gl.vertexAttribPointer(0, 3, gl.FLOAT, false, 0, 0);
    const bc = buf(gl.ARRAY_BUFFER, colour); gl.enableVertexAttribArray(1); gl.vertexAttribPointer(1, 3, gl.UNSIGNED_BYTE, true, 4, 0);
    const bl = gl.createBuffer();
    gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, bl);
    gl.bindVertexArray(null);
    bufs.push(bp, bc, bl);
    const out = { vao, nSharp: 0, nSmooth: 0, type: big ? gl.UNSIGNED_INT : gl.UNSIGNED_SHORT, kinds, points: ed.np };
    // the line indices of the visible edges (`visible`: a flag per edge, or null for all): sharp and boundary first, then tangent
    out.rebuild = visible => {
      const cnt = [0, 0];
      for (let e = 0; e < ne; e++) if (!visible || visible[e]) cnt[E[6 * e + 2] === 1 ? 1 : 0] += E[6 * e + 1] - 1;
      const lines = new IX((cnt[0] + cnt[1]) * 2), at = [0, 2 * cnt[0]];
      for (let e = 0; e < ne; e++) {
        if (visible && !visible[e]) continue;
        const first = E[6 * e], n = E[6 * e + 1], g = E[6 * e + 2] === 1 ? 1 : 0;
        for (let i = 0; i + 1 < n; i++) { lines[at[g]++] = first + i; lines[at[g]++] = first + i + 1; }
      }
      gl.bindVertexArray(vao); gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, bl); gl.bufferData(gl.ELEMENT_ARRAY_BUFFER, lines, gl.STATIC_DRAW); gl.bindVertexArray(null);
      out.nSharp = 2 * cnt[0]; out.nSmooth = 2 * cnt[1];
    };
    out.rebuild(null);
    return out;
  }

  /** one triangle set as a vertex array: split by face, with colours and the file's normals */
  function buildMesh(m) {
    const { nt, V, T, F, C, NC, closed } = m;
    // split vertices by face: key (vertex, face) -> new index; the first corner's normal stands for the vertex
    const map = new Map(), P = [], col = [], nrm = [], tri = new Uint32Array(nt * 3);
    for (let t = 0; t < nt; t++) for (let k = 0; k < 3; k++) {
      const v = T[3 * t + k], key = v * 4294967296 + F[t];
      let i = map.get(key);
      if (i === undefined) {
        i = P.length / 3; map.set(key, i);
        P.push(V[3 * v], V[3 * v + 1], V[3 * v + 2]); col.push(C[3 * t], C[3 * t + 1], C[3 * t + 2]);
        if (NC) nrm.push(NC[9 * t + 3 * k], NC[9 * t + 3 * k + 1], NC[9 * t + 3 * k + 2], 0);
      }
      tri[3 * t + k] = i;
    }
    const n = P.length / 3, big = n > 65535, IX = big ? Uint32Array : Uint16Array;
    const bufs = [];
    const vao = gl.createVertexArray(); gl.bindVertexArray(vao);
    const bp = buf(gl.ARRAY_BUFFER, new Float32Array(P)); gl.enableVertexAttribArray(0); gl.vertexAttribPointer(0, 3, gl.FLOAT, false, 0, 0);
    const bc = buf(gl.ARRAY_BUFFER, new Uint8Array(col.map(x => Math.round(x * 255)))); gl.enableVertexAttribArray(1); gl.vertexAttribPointer(1, 3, gl.UNSIGNED_BYTE, true, 0, 0);
    bufs.push(bp, bc);
    if (NC) { bufs.push(buf(gl.ARRAY_BUFFER, new Int16Array(nrm))); gl.enableVertexAttribArray(2); gl.vertexAttribPointer(2, 3, gl.SHORT, true, 8, 0); }
    bufs.push(buf(gl.ELEMENT_ARRAY_BUFFER, new IX(tri)));
    gl.bindVertexArray(null);
    return { vao, nt, vertices: n, type: big ? gl.UNSIGNED_INT : gl.UNSIGNED_SHORT, closed, bufs, smooth: !!NC };
  }

  /** the full mesh and the edges (the first frame needs nothing else) */
  function load(m) {
    if (mesh) for (const b of [...mesh.levels.flatMap(l => l.bufs), ...(mesh.edges ? mesh.edges.bufs : [])]) gl.deleteBuffer(b);
    const full = buildMesh(m), bufs = [];
    const edges = m.edges ? loadEdges(m.edges, bufs) : null;
    if (edges) edges.bufs = bufs;
    mesh = { levels: [full], edges, source: m };
    return { vertices: full.vertices, edges: edges ? edges.kinds : null, edgePoints: edges ? edges.points : 0, normals: full.smooth };
  }

  /** the coarser levels (m.levels[1..]), built on demand: call after the first frame */
  function loadLevels() {
    if (!mesh) return;
    for (let i = mesh.levels.length; i < mesh.source.levels.length; i++) mesh.levels.push(buildMesh(mesh.source.levels[i]));
  }
  const levelCount = () => (mesh ? mesh.levels.length : 0);

  /**
   * The instances of the loaded mesh: `inst[i]` = { tri: [first, count], edge: [first, count] } ranges of the triangle
   * list and of the edge list. Hiding and highlighting work on them; they need the full mesh (level 0).
   */
  function setScene(inst) { if (mesh) { mesh.inst = inst; mesh.hidden = null; mesh.edgeKey = ''; } }
  /** hide the instances flagged in `hidden` (a Uint8Array per instance, or null): the triangles and edges are skipped */
  function setHidden(hidden) {
    if (!mesh || !mesh.edges) return;
    const key = hidden ? hidden.join('') : '';
    if (key === mesh.edgeKey) return;
    mesh.edgeKey = key;
    if (!hidden || !mesh.inst) { mesh.edges.rebuild(null); return; }
    const vis = new Uint8Array(mesh.source.edges.ne).fill(1);
    mesh.inst.forEach((x, i) => { if (hidden[i]) vis.fill(0, x.edge[0], x.edge[0] + x.edge[1]); });
    mesh.edges.rebuild(vis);
  }

  /**
   * One frame. `view`: { r: the 9 rows of the world -> camera rotation, t: camera-space position of the model's
   * centre (the origin) } and the model fits in a sphere of radius 1 about the origin.
   * opts: `fill` draw the triangles (false: only their depth, so edges are hidden-line); `edges` the B-rep edges;
   * `smooth` tangent edges, one of SMOOTH_EDGES' keys; `faces` per-face colours; `level` the detail level.
   */
  function drawView(view, { edges = true, smooth = 'half', faces = false, fill = true, level = 0, hidden = null, selected = null } = {}) {
    if (!mesh) return;
    const me = mesh.levels[Math.min(level, mesh.levels.length - 1)];
    const w = cv.width, h = cv.height, r = view.r, t = view.t, tanHalf = view.tanHalf || Math.tan(0.4);
    const mv = new Float32Array([r[0], r[3], r[6], 0, r[1], r[4], r[7], 0, r[2], r[5], r[8], 0, t[0], t[1], t[2], 1]);
    const d0 = -t[2], f = 1 / tanHalf, a = w / h, fr = d0 + 1.1, nr = Math.max(d0 - 1.1, fr * 1e-4);
    const proj = new Float32Array([f / a, 0, 0, 0, 0, f, 0, 0, 0, 0, (fr + nr) / (nr - fr), -1, 0, 0, 2 * fr * nr / (nr - fr), 0]);
    gl.viewport(0, 0, w, h);
    gl.clear(gl.DEPTH_BUFFER_BIT);
    gl.disable(gl.DEPTH_TEST); gl.disable(gl.CULL_FACE); gl.useProgram(bg);
    gl.uniform3fv(gl.getUniformLocation(bg, 'top'), rgb(LOOK.bgTop)); gl.uniform3fv(gl.getUniformLocation(bg, 'bottom'), rgb(LOOK.bgBottom));
    gl.bindVertexArray(vaoBg); gl.drawArrays(gl.TRIANGLES, 0, 3);
    gl.enable(gl.DEPTH_TEST);
    gl.useProgram(prog);
    gl.uniformMatrix4fv(U.mv, false, mv); gl.uniformMatrix4fv(U.proj, false, proj);
    gl.uniform3fv(U.plain, rgb(LOOK.part)); gl.uniform3fv(U.selCol, rgb(LOOK.select)); gl.uniform1f(U.hl, 0); gl.uniform3fv(U.edgeCol, rgb(LOOK.edge)); gl.uniform3fv(U.lightDir, LOOK.light);
    gl.uniform1f(U.ambient, LOOK.ambient); gl.uniform1f(U.spec, LOOK.specular); gl.uniform1f(U.shine, LOOK.shininess); gl.uniform1i(U.faces, faces ? 1 : 0); gl.uniform1i(U.smooth_, me.smooth ? 1 : 0);
    if (me.closed) gl.enable(gl.CULL_FACE); else gl.disable(gl.CULL_FACE);
    gl.enable(gl.POLYGON_OFFSET_FILL); gl.polygonOffset(1, 1);
    gl.uniform1f(U.wire, 0);
    if (!fill) gl.colorMask(false, false, false, false);
    gl.bindVertexArray(me.vao);
    if (!hidden && !selected || !mesh.inst) gl.drawElements(gl.TRIANGLES, me.nt * 3, me.type, 0);
    else {
      // the visible instances' triangle ranges (adjacent ones merged), the selected ones highlighted
      const ib = me.type === gl.UNSIGNED_INT ? 4 : 2;
      for (const pass of [0, 1]) {
        gl.uniform1f(U.hl, pass * LOOK.selectMix);
        let from = -1, to = -1;
        const flush = () => { if (from >= 0) gl.drawElements(gl.TRIANGLES, (to - from) * 3, me.type, from * 3 * ib); from = -1; };
        mesh.inst.forEach((x, i) => {
          const on = !(hidden && hidden[i]) && (selected && selected[i] ? 1 : 0) === pass;
          if (!on) return;
          if (from >= 0 && to === x.tri[0]) to += x.tri[1]; else { flush(); from = x.tri[0]; to = from + x.tri[1]; }
        });
        flush();
      }
      gl.uniform1f(U.hl, 0);
    }
    if (!fill) gl.colorMask(true, true, true, true);
    const ed = mesh.edges;
    if (edges && ed) {
      gl.bindVertexArray(ed.vao);
      const ib = ed.type === gl.UNSIGNED_INT ? 4 : 2, half = SMOOTH_EDGES[smooth];
      gl.uniform1f(U.wire, 1); gl.drawElements(gl.LINES, ed.nSharp, ed.type, 0);
      if (half > 0 && ed.nSmooth) { gl.uniform1f(U.wire, half); gl.drawElements(gl.LINES, ed.nSmooth, ed.type, ed.nSharp * ib); }
    }
    gl.bindVertexArray(null);
  }

  /** the viewer's drag angles (`rot`: about x, about y) or the 9 rotation rows, with a pan and a distance */
  function draw(rot, pan, dist, opts) {
    const cam = camera(rot.length === 9 ? [0, 0] : rot, pan, dist);
    drawView({ r: rot.length === 9 ? rot : cam.r, t: cam.t, tanHalf: cam.tanHalf }, opts);
  }
  return { gl, load, loadLevels, levelCount, draw, drawView, setScene, setHidden };
}
