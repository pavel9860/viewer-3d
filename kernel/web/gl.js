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
};
const rgb = c => c.map(x => x / 255);

const VS = `#version 300 es
in vec3 p; in vec3 col; in vec3 nrm; uniform mat4 mv, proj; out vec3 vp; out vec3 vc; out vec3 vn;
void main() { vec4 q = mv * vec4(p, 1.0); vp = q.xyz; vc = col; vn = mat3(mv) * nrm; gl_Position = proj * q; }`;
const FS = `#version 300 es
precision highp float; in vec3 vp; in vec3 vc; in vec3 vn; uniform float wire; uniform vec3 plain, edgeCol, lightDir; uniform float ambient, spec, shine; uniform bool faces, smooth_; out vec4 o;
void main() {
  vec3 base = faces ? vc : plain;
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
  const U = Object.fromEntries(['mv', 'proj', 'wire', 'plain', 'faces', 'smooth_', 'edgeCol', 'lightDir', 'ambient', 'spec', 'shine'].map(n => [n, gl.getUniformLocation(prog, n)]));
  let mesh = null;
  const buf = (target, data) => { const x = gl.createBuffer(); gl.bindBuffer(target, x); gl.bufferData(target, data, gl.STATIC_DRAW); return x; };

  /** the file's edges as indexed lines over their own points, sharp and boundary first; the colour is the first face's */
  function loadEdges(ed, bufs) {
    const { P, E, ne } = ed, cnt = [0, 0];
    for (let e = 0; e < ne; e++) cnt[E[6 * e + 2] === 1 ? 1 : 0] += E[6 * e + 1] - 1;
    const big = ed.np > 65535, IX = big ? Uint32Array : Uint16Array, lines = new IX((cnt[0] + cnt[1]) * 2);
    const at = [0, 2 * cnt[0]], kinds = { sharp: 0, boundary: 0, smooth: 0 };
    const colour = new Uint8Array(ed.np * 4);
    for (let e = 0; e < ne; e++) {
      const first = E[6 * e], n = E[6 * e + 1], kind = E[6 * e + 2], g = kind === 1 ? 1 : 0;
      kinds[['sharp', 'smooth', 'boundary'][kind]]++;
      for (let i = 0; i + 1 < n; i++) { lines[at[g]++] = first + i; lines[at[g]++] = first + i + 1; }
      const c = hue(E[6 * e + 3]);
      for (let i = 0; i < n; i++) for (let k = 0; k < 3; k++) colour[4 * (first + i) + k] = Math.round(c[k] * 255);
    }
    const vao = gl.createVertexArray(); gl.bindVertexArray(vao);
    const bp = buf(gl.ARRAY_BUFFER, P); gl.enableVertexAttribArray(0); gl.vertexAttribPointer(0, 3, gl.FLOAT, false, 0, 0);
    const bc = buf(gl.ARRAY_BUFFER, colour); gl.enableVertexAttribArray(1); gl.vertexAttribPointer(1, 3, gl.UNSIGNED_BYTE, true, 4, 0);
    const bl = buf(gl.ELEMENT_ARRAY_BUFFER, lines);
    gl.bindVertexArray(null);
    bufs.push(bp, bc, bl);
    return { vao, nSharp: 2 * cnt[0], nSmooth: 2 * cnt[1], type: big ? gl.UNSIGNED_INT : gl.UNSIGNED_SHORT, kinds, points: ed.np };
  }

  function load(m) {
    if (mesh) for (const b of mesh.bufs) gl.deleteBuffer(b);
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
    const edges = m.edges ? loadEdges(m.edges, bufs) : null;
    mesh = { vao, nt, type: big ? gl.UNSIGNED_INT : gl.UNSIGNED_SHORT, closed, bufs, edges, smooth: !!NC };
    return { vertices: n, edges: edges ? edges.kinds : null, edgePoints: edges ? edges.points : 0, normals: !!NC };
  }

  /** `edges`: draw the B-rep edges; `smooth`: tangent edges, one of SMOOTH_EDGES' keys */
  function draw(rot, pan, dist, { edges = true, smooth = 'half', faces = false } = {}) {
    if (!mesh) return;
    // `rot`: [about x, about y] (the viewer's drag angles), or the 9 rows of a world -> camera rotation
    const w = cv.width, h = cv.height, cam = camera(rot.length === 9 ? [0, 0] : rot, pan, dist), r = rot.length === 9 ? rot : cam.r, t = cam.t;
    const mv = new Float32Array([r[0], r[3], r[6], 0, r[1], r[4], r[7], 0, r[2], r[5], r[8], 0, t[0], t[1], t[2], 1]);
    const f = 1 / cam.tanHalf, a = w / h, fr = dist + 2, nr = Math.max(dist - 2, fr * 1e-4); // the model fits in a sphere of radius 1
    const proj = new Float32Array([f / a, 0, 0, 0, 0, f, 0, 0, 0, 0, (fr + nr) / (nr - fr), -1, 0, 0, 2 * fr * nr / (nr - fr), 0]);
    gl.viewport(0, 0, w, h);
    gl.clear(gl.DEPTH_BUFFER_BIT);
    gl.disable(gl.DEPTH_TEST); gl.disable(gl.CULL_FACE); gl.useProgram(bg);
    gl.uniform3fv(gl.getUniformLocation(bg, 'top'), rgb(LOOK.bgTop)); gl.uniform3fv(gl.getUniformLocation(bg, 'bottom'), rgb(LOOK.bgBottom));
    gl.bindVertexArray(vaoBg); gl.drawArrays(gl.TRIANGLES, 0, 3);
    gl.enable(gl.DEPTH_TEST);
    gl.useProgram(prog);
    gl.uniformMatrix4fv(U.mv, false, mv); gl.uniformMatrix4fv(U.proj, false, proj);
    gl.uniform3fv(U.plain, rgb(LOOK.part)); gl.uniform3fv(U.edgeCol, rgb(LOOK.edge)); gl.uniform3fv(U.lightDir, LOOK.light);
    gl.uniform1f(U.ambient, LOOK.ambient); gl.uniform1f(U.spec, LOOK.specular); gl.uniform1f(U.shine, LOOK.shininess); gl.uniform1i(U.faces, faces ? 1 : 0); gl.uniform1i(U.smooth_, mesh.smooth ? 1 : 0);
    if (mesh.closed) gl.enable(gl.CULL_FACE); else gl.disable(gl.CULL_FACE);
    gl.enable(gl.POLYGON_OFFSET_FILL); gl.polygonOffset(1, 1);
    gl.uniform1f(U.wire, 0);
    gl.bindVertexArray(mesh.vao); gl.drawElements(gl.TRIANGLES, mesh.nt * 3, mesh.type, 0);
    const ed = mesh.edges;
    if (edges && ed) {
      gl.bindVertexArray(ed.vao);
      const ib = ed.type === gl.UNSIGNED_INT ? 4 : 2, half = SMOOTH_EDGES[smooth];
      gl.uniform1f(U.wire, 1); gl.drawElements(gl.LINES, ed.nSharp, ed.type, 0);
      if (half > 0 && ed.nSmooth) { gl.uniform1f(U.wire, half); gl.drawElements(gl.LINES, ed.nSmooth, ed.type, ed.nSharp * ib); }
    }
    gl.bindVertexArray(null);
  }
  return { gl, load, draw };
}
