// Headless benchmark of the CPU path at a given size (default 4K): frame time median / p95 / worst of
// render + copy-out + putImageData while the view rotates. Every frame is a full frame (no incremental redraw).
import { prepare, camera, createLodRenderer } from './raster.js';
const q = new URLSearchParams(location.search);
const W = +(q.get('w') || 3840), H = +(q.get('h') || 2160), frames = +(q.get('frames') || 120), threads = +(q.get('threads') || 4);
const names = (q.get('m') || 'small.mesh,bracket.mesh,assembly.mesh,board.mesh').split(',');
const opts = { edges: q.get('edges') !== '0', faces: q.get('faces') !== '0' };
if (q.has('level')) opts.level = +q.get('level');
if (q.has('smooth')) opts.smooth = q.get('smooth');
const profile = q.get('profile') === '1';
const cv = document.getElementById('c'), ctx = cv.getContext('2d'), out = document.getElementById('o');
cv.width = W; cv.height = H;
const lines = [];
const log = s => { lines.push(s); out.textContent = lines.join('\n'); };
const pct = (a, p) => { const s = [...a].sort((x, y) => x - y); return s[Math.min(s.length - 1, Math.floor(p * s.length))]; };
const stat = a => `${pct(a, 0.5).toFixed(2)} / ${pct(a, 0.95).toFixed(2)} / ${Math.max(...a).toFixed(2)}`;
log(`${navigator.userAgent}\nisolated ${self.crossOriginIsolated} cores ${navigator.hardwareConcurrency} canvas ${W}x${H} threads ${threads} opts ${JSON.stringify(opts)}\ncolumns: median / p95 / worst ms`);
for (const name of names) {
  const m = prepare(await (await fetch('meshes/' + name)).arrayBuffer());
  const R = await createLodRenderer(m, profile ? 1 : threads);
  if (profile) {
    // one thread, phase by phase (ms, median over the frames)
    const acc = {};
    let info = '';
    for (let i = -5; i < frames; i++) {
      const cam = camera([0.5 * Math.sin(i * 0.05), i * 0.04], [0, 0], 2.6);
      const p = await R.profile(cam, W, H, opts);
      info = `level ${p.level}: ${p.nt} tris`;
      if (i >= 0) for (const k of ['bin', 'tris', 'shade', 'edges']) (acc[k] ||= []).push(p[k]);
    }
    log(`${name.padEnd(14)} ${info} | one thread median ms: ` + Object.entries(acc).map(([k, v]) => `${k} ${pct(v, 0.5).toFixed(2)}`).join(' | ') + ` | sum ${Object.values(acc).reduce((s, v) => s + pct(v, 0.5), 0).toFixed(2)}`);
    continue;
  }
  const img = new ImageData(W, H);
  const tot = [], rnd = [], cpy = [], put = [], phase = {};
  let lvl = 0, nt = 0;
  for (let i = -10; i < frames; i++) {
    // turn about both axes; the distance fits the model (diagonal 2) in the view
    const cam = camera([0.5 * Math.sin(i * 0.05), i * 0.04], [0, 0], 2.6);
    const t0 = performance.now();
    const fr = await R.render(cam, W, H, opts);
    const t1 = performance.now();
    img.data.set(new Uint8Array(fr.color.buffer, fr.color.byteOffset, 4 * W * H));
    const t2 = performance.now();
    ctx.putImageData(img, 0, 0);
    const t3 = performance.now();
    lvl = fr.level; nt = fr.nt;
    if (i >= 0) { tot.push(t3 - t0); rnd.push(t1 - t0); cpy.push(t2 - t1); put.push(t3 - t2); for (const k in fr.phases || {}) (phase[k] ||= []).push(fr.phases[k]); }
    if (i % 10 === 0) await new Promise(r => setTimeout(r, 0));
  }
  log(`${name.padEnd(14)} ${String(m.levels[0].nt).padStart(7)} tris (level ${lvl}: ${nt}) total ${stat(tot)} | render ${stat(rnd)} | copy ${stat(cpy)} | putImageData ${stat(put)}` + Object.entries(phase).map(([k, v]) => ` | ${k} ${pct(v, 0.5).toFixed(2)}`).join(''));
}
await fetch('/result', { method: 'POST', body: lines.join('\n') }).catch(() => {});
log('DONE');
document.title = 'DONE';
