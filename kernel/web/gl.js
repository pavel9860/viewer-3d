// WebGL 2 renderer for prepared meshes (raster.js `prepare`): what one frame costs on an integrated GPU at 4K.
// - Indexed geometry; a vertex is shared only inside one B-rep face, so the face colour is a vertex attribute.
// - Flat shading from screen-space derivatives of the view position (no per-triangle vertex copies).
// - Closed meshes are drawn with back faces culled; triangle edges are drawn once each (not once per triangle), or only
//   the edges between B-rep faces.
import { camera } from './raster.js';

const VS = `#version 300 es
in vec3 p; in vec3 col; uniform mat4 mv, proj; out vec3 vp; out vec3 vc;
void main() { vec4 q = mv * vec4(p, 1.0); vp = q.xyz; vc = col; gl_Position = proj * q; }`;
const FS = `#version 300 es
precision highp float; in vec3 vp; in vec3 vc; uniform float wire; uniform vec3 plain; uniform bool faces; out vec4 o;
void main() {
  if (wire > 0.5) { o = vec4(0.05, 0.05, 0.06, 1.0); return; }
  vec3 n = normalize(cross(dFdx(vp), dFdy(vp)));
  float d = abs(dot(n, normalize(vec3(0.4, 0.6, 1.0))));
  o = vec4((faces ? vc : plain) * (0.25 + 0.75 * d), 1.0);
}`;

export function createGlRenderer(cv, { desynchronized = false } = {}) {
  const gl = cv.getContext('webgl2', { antialias: true, powerPreference: 'high-performance', desynchronized });
  if (!gl) return null;
  const sh = (t, src) => { const x = gl.createShader(t); gl.shaderSource(x, src); gl.compileShader(x); if (!gl.getShaderParameter(x, gl.COMPILE_STATUS)) throw gl.getShaderInfoLog(x); return x; };
  const prog = gl.createProgram();
  gl.attachShader(prog, sh(gl.VERTEX_SHADER, VS)); gl.attachShader(prog, sh(gl.FRAGMENT_SHADER, FS));
  gl.bindAttribLocation(prog, 0, 'p'); gl.bindAttribLocation(prog, 1, 'col'); gl.linkProgram(prog);
  const U = Object.fromEntries(['mv', 'proj', 'wire', 'plain', 'faces'].map(n => [n, gl.getUniformLocation(prog, n)]));
  let mesh = null;

  function load(m) {
    if (mesh) for (const b of mesh.bufs) gl.deleteBuffer(b);
    const { nv, nt, V, T, F, C, closed } = m;
    // split vertices by face: key (vertex, face) -> new index
    const map = new Map(), P = [], col = [], tri = new Uint32Array(nt * 3);
    for (let t = 0; t < nt; t++) for (let k = 0; k < 3; k++) {
      const v = T[3 * t + k], key = v * 4294967296 + F[t];
      let i = map.get(key);
      if (i === undefined) { i = P.length / 3; map.set(key, i); P.push(V[3 * v], V[3 * v + 1], V[3 * v + 2]); col.push(C[3 * t], C[3 * t + 1], C[3 * t + 2]); }
      tri[3 * t + k] = i;
    }
    // each triangle edge once (by original vertex pair), drawn between split vertices of one of its faces; edges
    // between two B-rep faces (or on an open boundary) come first, so drawing only the face boundaries is a prefix
    const first = new Map(), pair = [];
    for (let t = 0; t < nt; t++) for (let k = 0; k < 3; k++) {
      const a = T[3 * t + k], b = T[3 * t + (k + 1) % 3], key = Math.min(a, b) * nv + Math.max(a, b), e = first.get(key);
      if (e === undefined) { first.set(key, pair.length); pair.push([tri[3 * t + k], tri[3 * t + (k + 1) % 3], F[t], true]); }
      else pair[e][3] = pair[e][2] !== F[t];
    }
    const lines = new Uint32Array(pair.length * 2);
    let nb = 0, back = lines.length;
    for (const [i, j, , border] of pair) if (border) { lines[nb++] = i; lines[nb++] = j; } else { lines[--back] = j; lines[--back] = i; }
    const n = P.length / 3, big = n > 65535, IX = big ? Uint32Array : Uint16Array;
    const vao = gl.createVertexArray(); gl.bindVertexArray(vao);
    const buf = (target, data) => { const x = gl.createBuffer(); gl.bindBuffer(target, x); gl.bufferData(target, data, gl.STATIC_DRAW); return x; };
    const bp = buf(gl.ARRAY_BUFFER, new Float32Array(P)); gl.enableVertexAttribArray(0); gl.vertexAttribPointer(0, 3, gl.FLOAT, false, 0, 0);
    const bc = buf(gl.ARRAY_BUFFER, new Uint8Array(col.map(x => Math.round(x * 255)))); gl.enableVertexAttribArray(1); gl.vertexAttribPointer(1, 3, gl.UNSIGNED_BYTE, true, 0, 0);
    const bt = buf(gl.ELEMENT_ARRAY_BUFFER, new IX(tri));
    const vaoL = gl.createVertexArray(); gl.bindVertexArray(vaoL);
    gl.bindBuffer(gl.ARRAY_BUFFER, bp); gl.enableVertexAttribArray(0); gl.vertexAttribPointer(0, 3, gl.FLOAT, false, 0, 0);
    const bl = buf(gl.ELEMENT_ARRAY_BUFFER, new IX(lines));
    gl.bindVertexArray(null);
    mesh = { vao, vaoL, nt, nl: lines.length, nb, type: big ? gl.UNSIGNED_INT : gl.UNSIGNED_SHORT, closed, bufs: [bp, bc, bt, bl], nv: n };
    return { vertices: n, edges: lines.length / 2, borders: nb / 2 };
  }

  function draw(rot, pan, dist, { edges = true, borders = false, faces = true } = {}) {
    if (!mesh) return;
    // `rot`: [about x, about y] (the viewer's drag angles), or the 9 rows of a world -> camera rotation
    const w = cv.width, h = cv.height, cam = camera(rot.length === 9 ? [0, 0] : rot, pan, dist), r = rot.length === 9 ? rot : cam.r, t = cam.t;
    const mv = new Float32Array([r[0], r[3], r[6], 0, r[1], r[4], r[7], 0, r[2], r[5], r[8], 0, t[0], t[1], t[2], 1]);
    const f = 1 / cam.tanHalf, a = w / h, fr = dist + 2, nr = Math.max(dist - 2, fr * 1e-4); // the model fits in a sphere of radius 1
    const proj = new Float32Array([f / a, 0, 0, 0, 0, f, 0, 0, 0, 0, (fr + nr) / (nr - fr), -1, 0, 0, 2 * fr * nr / (nr - fr), 0]);
    gl.viewport(0, 0, w, h);
    gl.clearColor(0.106, 0.114, 0.129, 1); gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
    gl.enable(gl.DEPTH_TEST);
    gl.useProgram(prog);
    gl.uniformMatrix4fv(U.mv, false, mv); gl.uniformMatrix4fv(U.proj, false, proj);
    gl.uniform3f(U.plain, 0.8, 0.8, 0.8); gl.uniform1i(U.faces, faces ? 1 : 0);
    if (mesh.closed) gl.enable(gl.CULL_FACE); else gl.disable(gl.CULL_FACE);
    gl.enable(gl.POLYGON_OFFSET_FILL); gl.polygonOffset(1, 1);
    gl.uniform1f(U.wire, 0);
    gl.bindVertexArray(mesh.vao); gl.drawElements(gl.TRIANGLES, mesh.nt * 3, mesh.type, 0);
    if (edges) { gl.uniform1f(U.wire, 1); gl.bindVertexArray(mesh.vaoL); gl.drawElements(gl.LINES, borders ? mesh.nb : mesh.nl, mesh.type, 0); }
    gl.bindVertexArray(null);
  }
  return { gl, load, draw };
}
