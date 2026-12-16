//! kcore::raster: the frame does not depend on how triangles are split into chunks or rows into bands, a closed mesh
//! leaves no crack, the shading is the WebGL fragment shader's (checked against an f64 evaluation of it), and edges
//! are depth-tested.
#![allow(clippy::approx_constant)] // 1.5707963 is a deliberate f32-rounded test angle, not FRAC_PI_2
use kcore::raster::*;

/// UV sphere of radius r, outward counter-clockwise triangles; positions, triangles, unit normals
fn sphere(r: f64, nu: usize, nv: usize) -> (Vec<f64>, Vec<u32>, Vec<f64>) {
    let mut v = vec![0.0, 0.0, r];
    for i in 1..nv {
        let th = std::f64::consts::PI * i as f64 / nv as f64;
        for j in 0..nu {
            let ph = 2.0 * std::f64::consts::PI * j as f64 / nu as f64;
            v.extend([r * th.sin() * ph.cos(), r * th.sin() * ph.sin(), r * th.cos()]);
        }
    }
    v.extend([0.0, 0.0, -r]);
    let (top, bot) = (0u32, (v.len() / 3 - 1) as u32);
    let ring = |i: usize, j: usize| (1 + (i - 1) * nu + j % nu) as u32;
    let mut t = vec![];
    for j in 0..nu { t.extend([top, ring(1, j), ring(1, j + 1)]); }
    for i in 1..nv - 1 {
        for j in 0..nu {
            t.extend([ring(i, j), ring(i + 1, j), ring(i + 1, j + 1)]);
            t.extend([ring(i, j), ring(i + 1, j + 1), ring(i, j + 1)]);
        }
    }
    for j in 0..nu { t.extend([ring(nv - 1, j), bot, ring(nv - 1, j + 1)]); }
    let mut n = vec![];
    for k in 0..t.len() / 3 {
        let p = |q: usize| [v[3 * t[3 * k + q] as usize], v[3 * t[3 * k + q] as usize + 1], v[3 * t[3 * k + q] as usize + 2]];
        let (a, b, c) = (p(0), p(1), p(2));
        let (u, w) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
        let x = [u[1] * w[2] - u[2] * w[1], u[2] * w[0] - u[0] * w[2], u[0] * w[1] - u[1] * w[0]];
        let l = (x[0] * x[0] + x[1] * x[1] + x[2] * x[2]).sqrt();
        n.extend(x.map(|q| if l > 0.0 { q / l } else { 0.0 }));
    }
    (v, t, n)
}

struct Out { color: Vec<u32>, depth: Vec<f32>, id: Vec<i32> }

fn render(v: &[f64], t: &[u32], n: &[f64], cam: Cam, nch: usize) -> Out { render_with(v, t, n, &[], None, cam, nch) }

/// render with the triangles split into `nch` chunks (the frame is drawn tile by tile); `nc`: corner normals (snorm), `ed`:
/// edge polylines (points, four words per edge)
#[allow(clippy::too_many_arguments)]
fn render_with(v: &[f64], t: &[u32], n: &[f64], nc: &[i16], ed: Option<(&[f32], &[u32])>, cam: Cam, nch: usize) -> Out {
    render_caps(v, t, n, nc, ed, cam, nch, false)
}

/// `render_with`; with `grow` the record and segment arrays start with one entry each and are grown as the page does, until
/// the frame fits
#[allow(clippy::too_many_arguments)]
fn render_caps(v: &[f64], t: &[u32], n: &[f64], nc: &[i16], ed: Option<(&[f32], &[u32])>, cam: Cam, nch: usize, grow: bool) -> Out {
    let (nv, nt) = (v.len() / 3, t.len() / 3);
    let c = vec![0.6f32; 3 * nt];
    let m = Mesh { v32: &[], org: [0.0; 3], sc: 1.0, v, t, n, c: &c, nc };
    // the tests give four words per edge; the bounding spheres are added here
    let mut words: Vec<u32> = ed.map_or(&[][..], |e| e.1).chunks(4).flat_map(|w| [w[0], w[1], w[2], w[3], 0, 0, 0, 0]).collect();
    edge_bounds(ed.map_or(&[], |e| e.0), &mut words);
    let edges = Edges { p: ed.map_or(&[], |e| e.0), e: &words };
    let ne = edges.e.len() / EW;
    let mut cl = vec![Cluster::default(); nt.div_ceil(CL)];
    clusters(&m, &[], &mut cl);
    let (ntx, nty) = ((cam.w as usize).div_ceil(TW), (cam.h as usize).div_ceil(TH));
    let cam = Cam { ntx: ntx as u32, nty: nty as u32, flags: cam.flags | KEEP_DEPTH, ..cam };
    let ncl = nt.div_ceil(CL);
    let ranges: Vec<(usize, usize)> = (0..nch).map(|i| ((CL * (ncl * i / nch)).min(nt), (CL * (ncl * (i + 1) / nch)).min(nt))).collect();
    let nseg: usize = (0..ne).map(|e| edges.e[EW * e + 1] as usize).sum::<usize>() + 64;
    // per chunk: records, tile starts, list, need, segments, tile starts, list, need
    type Store = (Vec<Rec>, Vec<u32>, Vec<u32>, u32, Vec<Seg>, Vec<u32>, Vec<u32>, u32);
    let nt_ = ntx * nty;
    let mut store: Vec<Store> = ranges.iter().map(|&(a, b)| (vec![Rec::default(); RECS_PER_TRI * (b - a)], vec![0; nt_ + 1], vec![0; 8 * (b - a) * nt_ + 64], 0, vec![Seg::default(); nseg], vec![0; nt_ + 1], vec![0; nseg * nt_ + 64], 0)).collect();
    let mut chunks = vec![];
    for (i, (s, &(a, b))) in store.iter_mut().zip(&ranges).enumerate() {
        let mut cache = vec![Vtx::default(); nv];
        if grow {
            s.0 = vec![Rec::default(); 1];
            s.4 = vec![Seg::default(); 1];
            loop {
                let mut bins = Bins { rec: &mut s.0, start: &mut s.1, list: &mut s.2, need: &mut s.3, seg: &mut s.4, sstart: &mut s.5, slist: &mut s.6, sneed: &mut s.7 };
                bin(&m, &cl, &cam, &mut cache, &mut bins, a, b);
                bin_edges(&edges, &cam, &mut bins, ne * i / nch, ne * (i + 1) / nch);
                let (rn, sn) = (*bins.need, *bins.sneed);
                if rn & OVER == 0 && sn & OVER == 0 { break; }
                if rn & OVER != 0 { s.0 = vec![Rec::default(); (rn & !OVER) as usize * 3 / 2]; }
                if sn & OVER != 0 { s.4 = vec![Seg::default(); (sn & !OVER) as usize * 3 / 2]; }
            }
        }
        let mut bins = Bins { rec: &mut s.0, start: &mut s.1, list: &mut s.2, need: &mut s.3, seg: &mut s.4, sstart: &mut s.5, slist: &mut s.6, sneed: &mut s.7 };
        bin(&m, &cl, &cam, &mut cache, &mut bins, a, b);
        assert!(*bins.need as usize <= bins.list.len(), "list too small in the test");
        bin_edges(&edges, &cam, &mut bins, ne * i / nch, ne * (i + 1) / nch);
        assert!(*bins.sneed as usize <= bins.slist.len(), "segment list too small in the test");
        chunks.push(bins);
    }
    let npx = (cam.w * cam.h) as usize;
    let mut o = Out { color: vec![0; npx], depth: vec![0.0; npx], id: vec![0; npx] };
    let mut fr = Frame { color: &mut o.color, depth: &mut o.depth, id: &mut o.id, clean: &mut [] };
    for tile in 0..ntx * nty { draw_tile(&cam, &chunks, &mut fr, tile); }
    o
}

fn cam(ax: f64, ay: f64, dist: f64, w: u32, h: u32, flags: u32) -> Cam {
    let (cx, sx, cy, sy) = (ax.cos(), ax.sin(), ay.cos(), ay.sin());
    Cam { r: [cy, 0.0, sy, sx * sy, cx, -sx * cy, -cx * sy, sx, cx * cy], t: [0.0, 0.0, -dist], f: (h as f64 / 2.0) / 0.4f64.tan(), w, h, flags, frame: 1, ntx: 0, nty: 0, look: Look::default() }
}

#[test]
fn split_independent() {
    let (v, t, n) = sphere(0.8, 40, 23);
    for (k, &(ax, ay, dist, flags)) in [(0.3, 0.2, 2.5, 7), (1.1, -0.7, 1.0, 7), (0.0, 0.0, 0.5, 6), (2.0, 1.0, 3.0, 3)].iter().enumerate() {
        let c = cam(ax, ay, dist, 173, 129, flags);
        let a = render(&v, &t, &n, c, 1);
        for nch in [3, 4, 7, 2] {
            let b = render(&v, &t, &n, c, nch);
            assert!(a.color == b.color && a.id == b.id && a.depth == b.depth, "view {k}: {nch} chunks differ");
        }
    }
}

#[test]
fn closed_sphere_has_no_crack() {
    let (v, t, n) = sphere(0.8, 57, 31);
    let (w, h, dist) = (201u32, 151u32, 2.5);
    for &(ax, ay) in &[(0.0, 0.0), (0.4, 1.3), (-1.2, 0.5), (1.5707963, 0.0)] {
        let c = cam(ax, ay, dist, w, h, 7);
        let o = render(&v, &t, &n, c, 3);
        // the silhouette of the inscribed polyhedron contains the disk of radius r cos(pi / nu) (and of the rings'
        // angular spacing) seen from the eye: every pixel centre well inside must be drawn
        let r_in = 0.8 * (std::f64::consts::PI / 57.0).cos() * (std::f64::consts::PI / 31.0).cos();
        let rad = c.f * r_in / (dist * dist - r_in * r_in).sqrt() - 1.0;
        for y in 0..h {
            for x in 0..w {
                let (dx, dy) = (x as f64 + 0.5 - w as f64 / 2.0, y as f64 + 0.5 - h as f64 / 2.0);
                if dx * dx + dy * dy < rad * rad {
                    assert!(o.id[(y * w + x) as usize] >= 0, "crack at ({x}, {y}) for view ({ax}, {ay})");
                }
            }
        }
    }
}

/// snorm corner normals of a sphere (the unit direction of every corner)
fn sphere_nc(v: &[f64], t: &[u32]) -> Vec<i16> {
    let mut nc = vec![];
    for &i in t {
        let p = &v[3 * i as usize..3 * i as usize + 3];
        let l = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt();
        nc.extend(p.iter().map(|x| (x / l * 32767.0).round() as i16));
    }
    nc
}

/// the WebGL fragment shader (gl.js FS) in f64: normal n (view space, any length), fragment position vp (view space)
fn gl_shade(look: &Look, n: [f64; 3], vp: [f64; 3], base: [f64; 3]) -> [f64; 3] {
    let norm = |a: [f64; 3]| { let l = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt(); [a[0] / l, a[1] / l, a[2] / l] };
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let mut n = norm(n);
    let v = norm([-vp[0], -vp[1], -vp[2]]);
    if dot(n, v) < 0.0 { n = [-n[0], -n[1], -n[2]]; }
    let l = norm(look.light.map(|x| x as f64));
    let d = look.ambient as f64 + (1.0 - look.ambient as f64) * dot(n, l).max(0.0);
    let h = norm([l[0] + v[0], l[1] + v[1], l[2] + v[2]]);
    let s = look.spec as f64 * dot(n, h).max(0.0).powi(look.shine as i32);
    base.map(|b| (b * d + s).clamp(0.0, 1.0))
}

#[test]
fn smooth_shading_matches_the_gl_shader() {
    // a coarse sphere seen from several views: the interpolated corner normals vary strongly across each triangle
    let (sv, st, sn) = sphere(0.8, 24, 13);
    // and a tilted plane (flat normals: the planar-face fast path), normal (1, 2, 3) / |.|
    let pn = [1.0 / 14f64.sqrt(), 2.0 / 14f64.sqrt(), 3.0 / 14f64.sqrt()];
    let pv = vec![-0.9, -0.9, -(pn[0] * -0.9 + pn[1] * -0.9) / pn[2], 0.9, -0.9, -(pn[0] * 0.9 + pn[1] * -0.9) / pn[2], 0.9, 0.9, -(pn[0] * 0.9 + pn[1] * 0.9) / pn[2], -0.9, 0.9, -(pn[0] * -0.9 + pn[1] * 0.9) / pn[2]];
    let pt = vec![0u32, 1, 2, 0, 2, 3];
    let pnn: Vec<f64> = (0..2).flat_map(|_| pn).collect();
    let pnc: Vec<i16> = (0..6).flat_map(|_| pn.map(|x| (x * 32767.0).round() as i16)).collect();
    for (v, t, n, nc) in [(sv.clone(), st.clone(), sn.clone(), sphere_nc(&sv, &st)), (pv, pt, pnn, pnc)] {
    let look = Look::default();
    let (w, h) = (160u32, 120u32);
    let mut worst = 0.0f64;
    let (mut total, mut over) = (0usize, 0usize);
    for &(ax, ay, dist) in &[(0.3, 0.2, 2.5), (1.1, -0.7, 1.6), (-0.5, 2.5, 3.0)] {
        let c = cam(ax, ay, dist, w, h, 1);
        let o = render_with(&v, &t, &n, &nc, None, c, 3);
        let r = c.r;
        let rt = |p: [f64; 3]| [r[0] * p[0] + r[3] * p[1] + r[6] * p[2], r[1] * p[0] + r[4] * p[1] + r[7] * p[2], r[2] * p[0] + r[5] * p[1] + r[8] * p[2]];
        let eye = rt([-c.t[0], -c.t[1], -c.t[2]]);
        for y in 0..h {
            for x in 0..w {
                let id = o.id[(y * w + x) as usize];
                if id < 0 { continue; }
                let tr = id as usize;
                // ray through the pixel centre in world space
                let dc = [(x as f64 + 0.5 - w as f64 / 2.0) / c.f, -(y as f64 + 0.5 - h as f64 / 2.0) / c.f, -1.0];
                let dw = rt(dc);
                let p = |k: usize| { let i = 3 * t[3 * tr + k] as usize; [v[i], v[i + 1], v[i + 2]] };
                let (a, b, cc) = (p(0), p(1), p(2));
                let sub = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
                let cross = |a: [f64; 3], b: [f64; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
                let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
                let (e1, e2) = (sub(b, a), sub(cc, a));
                let pv = cross(dw, e2);
                let det = dot(e1, pv);
                let tv = sub(eye, a);
                let (u, vv) = (dot(tv, pv) / det, dot(dw, cross(tv, e1)) / det);
                let tt = dot(e2, cross(tv, e1)) / det;
                let wts = [1.0 - u - vv, u, vv];
                let mut nw = [0.0; 3];
                for k in 0..3 { for q in 0..3 { nw[q] += wts[k] * nc[9 * tr + 3 * k + q] as f64 / 32767.0; } }
                let nv = [r[0] * nw[0] + r[1] * nw[1] + r[2] * nw[2], r[3] * nw[0] + r[4] * nw[1] + r[5] * nw[2], r[6] * nw[0] + r[7] * nw[1] + r[8] * nw[2]];
                let vp = [dc[0] * tt, dc[1] * tt, dc[2] * tt];
                let want = gl_shade(&look, nv, vp, [0.6, 0.6, 0.6]);
                let got = o.color[(y * w + x) as usize];
                #[allow(clippy::needless_range_loop)] for q in 0..3 {
                    let g = ((got >> (8 * q)) & 255) as f64 / 255.0;
                    let e = (g - want[q]).abs();
                    worst = worst.max(e);
                    total += 1;
                    if e > 2.0 / 255.0 { over += 1; }
                }
            }
        }
    }
    eprintln!("shading: {over} of {total} channels over 2/255, worst {worst:.4}");
    // the reference's hit point and weights differ from the rasterizer's snapped coverage only at triangle borders
    assert!(over * 1000 <= total, "{over} of {total} channels differ by more than 2/255 (worst {worst})");
    }
}

#[test]
fn smooth_and_edges_do_not_depend_on_the_split() {
    let (v, t, n) = sphere(0.8, 30, 17);
    let nc = sphere_nc(&v, &t);
    // two circles as edges: the equator (visible and hidden halves) and a meridian
    let circle = |f: &dyn Fn(f64) -> [f32; 3]| (0..=64).flat_map(|i| f(2.0 * std::f64::consts::PI * i as f64 / 64.0)).collect::<Vec<f32>>();
    let mut p = circle(&|a| [0.8 * a.cos() as f32, 0.8 * a.sin() as f32, 0.0]);
    p.extend(circle(&|a| [0.8 * a.cos() as f32, 0.0, 0.8 * a.sin() as f32]));
    let e = [0u32, 65, 0, 0x00ff_00ff, 65, 65, 1, 0x00ff_ffff];
    for (k, &(ax, ay, dist)) in [(0.3, 0.2, 2.5), (1.1, -0.7, 1.6), (0.0, 1.0, 2.0)].iter().enumerate() {
        let mut c = cam(ax, ay, dist, 171, 133, 3);
        c.look.bias = 0.02;
        let a = render_with(&v, &t, &n, &nc, Some((&p, &e)), c, 1);
        // edges are drawn: some pixels have the edge colour or its mix with the face colour
        let drawn = a.color.iter().filter(|&&q| q == 0xff00_0000 || q == 0xff7f_007f).count();
        assert!(drawn > 20, "view {k}: only {drawn} edge pixels");
        for nch in [3, 4, 2] {
            let b = render_with(&v, &t, &n, &nc, Some((&p, &e)), c, nch);
            assert!(a.color == b.color && a.id == b.id && a.depth == b.depth, "view {k}: {nch} chunks differ");
        }
    }
}

/// record and segment arrays that start too small and grow on overflow give the frame the worst-case arrays give
#[test]
fn grown_record_and_segment_arrays_draw_the_same_frame() {
    let (v, t, n) = sphere(0.8, 30, 17);
    let nc = sphere_nc(&v, &t);
    let circle = |f: &dyn Fn(f64) -> [f32; 3]| (0..=64).flat_map(|i| f(2.0 * std::f64::consts::PI * i as f64 / 64.0)).collect::<Vec<f32>>();
    let mut p = circle(&|a| [0.8 * a.cos() as f32, 0.8 * a.sin() as f32, 0.0]);
    p.extend(circle(&|a| [0.8 * a.cos() as f32, 0.0, 0.8 * a.sin() as f32]));
    let e = [0u32, 65, 0, 0x00ff_00ff, 65, 65, 1, 0x00ff_ffff];
    for (k, &(ax, ay, dist)) in [(0.3, 0.2, 2.5), (1.1, -0.7, 1.6), (0.0, 1.0, 0.9)].iter().enumerate() {
        let mut c = cam(ax, ay, dist, 171, 133, 3);
        c.look.bias = 0.02;
        let a = render_with(&v, &t, &n, &nc, Some((&p, &e)), c, 1);
        for nch in [1, 3] {
            let b = render_caps(&v, &t, &n, &nc, Some((&p, &e)), c, nch, true);
            assert!(a.color == b.color && a.id == b.id && a.depth == b.depth, "view {k}: grown arrays with {nch} chunks differ");
        }
    }
}

#[test]
fn hidden_edges_are_not_drawn() {
    // a square at z = 0 (two triangles, facing +z) seen from the front
    let v = vec![-1.0, -1.0, 0.0, 1.0, -1.0, 0.0, 1.0, 1.0, 0.0, -1.0, 1.0, 0.0];
    let t = vec![0u32, 1, 2, 0, 2, 3];
    let n = vec![0.0, 0.0, 1.0, 0.0, 0.0, 1.0];
    // edge 0 on the surface (y = 0), edge 1 behind it (z = -0.5, y = 0.25), edge 2 in front of it (z = 0.5, y = -0.25)
    let p = vec![-0.5f32, 0.0, 0.0, 0.5, 0.0, 0.0, -0.5, 0.25, -0.5, 0.5, 0.25, -0.5, -0.5, -0.25, 0.5, 0.5, -0.25, 0.5];
    let mut c = cam(0.0, 0.0, 3.0, 128, 128, 2);
    c.look.bias = 0.01;
    let black = |q: u32| q == 0xff00_0000;
    let rows = |ey: f64| ((c.h as f64 / 2.0) - c.f * ey / 3.0) as usize;
    let count = |o: &Out, ey: f64| (rows(ey) - 3..=rows(ey) + 3).map(|r| (0..128).filter(|&x| black(o.color[r * 128 + x])).count()).sum::<usize>();
    let e = [0u32, 2, 0, 0, 2, 2, 0, 0, 4, 2, 0, 0];
    let o = render_with(&v, &t, &n, &[], Some((&p, &e)), c, 1);
    assert!(count(&o, 0.0) > 30, "the edge on the surface is missing");
    assert_eq!(count(&o, 0.25), 0, "the edge behind the surface is drawn");
    assert!(count(&o, -0.25) > 30, "the edge in front of the surface is missing");
}

/// a seeded shuffle of the triangle order changes nothing visible: the depth buffer and the coverage are those of
/// the original order (the depth test, not the draw order, decides)
#[test]
fn triangle_order_does_not_change_depth_or_coverage() {
    let (v, t, n) = sphere(0.8, 36, 19);
    let mut order: Vec<usize> = (0..t.len() / 3).collect();
    let mut r = testkit::rng(71);
    for i in (1..order.len()).rev() { order.swap(i, testkit::below(&mut r, i + 1)); }
    let t2: Vec<u32> = order.iter().flat_map(|&k| t[3 * k..3 * k + 3].to_vec()).collect();
    let n2: Vec<f64> = order.iter().flat_map(|&k| n[3 * k..3 * k + 3].to_vec()).collect();
    for &(ax, ay, dist) in &[(0.3, 0.2, 2.5), (1.1, -0.7, 1.6)] {
        let c = cam(ax, ay, dist, 133, 101, 3);
        let (a, b) = (render(&v, &t, &n, c, 2), render(&v, &t2, &n2, c, 3));
        assert_eq!(a.depth, b.depth, "depth differs");
        assert!(a.id.iter().zip(&b.id).all(|(x, y)| (*x < 0) == (*y < 0)), "coverage differs");
    }
}

#[test]
fn empty_and_degenerate_meshes_render_the_background() {
    let c = cam(0.0, 0.0, 3.0, 64, 48, 3);
    let o = render(&[], &[], &[], c, 1);
    assert!(o.id.iter().all(|&i| i < 0));
    // zero-area, behind the camera, and off screen triangles draw nothing
    let v = vec![0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 9.0, 1.0, 0.0, 9.0, 0.0, 1.0, 9.0, 50.0, 50.0, 0.0, 51.0, 50.0, 0.0, 50.0, 51.0, 0.0];
    let o = render(&v, &[0, 1, 2, 3, 4, 5, 6, 7, 8], &[0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0], c, 1);
    assert!(o.id.iter().all(|&i| i < 0), "{} pixels drawn", o.id.iter().filter(|&&i| i >= 0).count());
}

/// random triangles of every kind (huge, tiny, across the near plane, outside the view, both windings): rendering
/// never panics and is repeatable; a triangle fully inside the view and in front covers its centre
#[test]
fn random_triangles_never_break_the_rasterizer() {
    let mut r = testkit::rng(72);
    for case in 0..40 {
        let nt = 1 + testkit::below(&mut r, 400);
        let scale = [1e-6, 1e-3, 1.0, 50.0, 1e4][case % 5];
        let v: Vec<f64> = (0..nt * 9).map(|_| r.f() * scale).collect();
        let t: Vec<u32> = (0..nt as u32 * 3).collect();
        let n: Vec<f64> = (0..nt).flat_map(|_| [0.0, 0.0, 1.0]).collect();
        let c = cam(r.f(), r.f(), 1.0 + 3.0 * (r.f() * 0.5 + 0.5), 97, 61, [3, 7, 0, 1][case % 4]);
        let (a, b) = (render(&v, &t, &n, c, 1 + case % 3), render(&v, &t, &n, c, 2));
        assert!(a.color == b.color && a.depth == b.depth && a.id == b.id, "case {case}: not repeatable across chunkings");
        assert!(a.id.iter().all(|&i| i < nt as i32), "case {case}: id out of range");
        assert!(a.depth.iter().all(|d| !d.is_nan()));
    }
    // one clean triangle in front of the camera covers the centre pixel
    let v = vec![-0.5, -0.5, 0.0, 0.5, -0.5, 0.0, 0.0, 0.5, 0.0];
    let o = render(&v, &[0, 1, 2], &[0.0, 0.0, 1.0], cam(0.0, 0.0, 3.0, 64, 64, 2), 1);
    assert_eq!(o.id[32 * 64 + 32], 0);
}

#[test]
fn draw_order_and_renumbering_are_permutations() {
    let (v, t, _) = sphere(1.0, 24, 13);
    let nt = t.len() / 3;
    let mut r = testkit::rng(73);
    let face: Vec<u32> = (0..nt).map(|k| (k * 4 / nt) as u32).collect();
    let (mut keys, mut perm) = (vec![0u128; nt], vec![0u32; nt]);
    order(&v, &t, &face, &mut keys, &mut perm);
    let mut seen = perm.clone();
    seen.sort_unstable();
    assert!(seen.iter().enumerate().all(|(i, &p)| p as usize == i), "perm is a permutation");
    assert!(perm.windows(2).all(|w| face[w[0] as usize] <= face[w[1] as usize]), "grouped by face");
    // renumber: vertices numbered in order of first use, round trip through old/new
    let nv = v.len() / 3;
    let mut tt: Vec<u32> = (0..t.len()).map(|_| testkit::below(&mut r, nv) as u32).collect();
    let orig = tt.clone();
    let (mut new, mut old) = (vec![0u32; nv], vec![0u32; nv]);
    renumber(&mut tt, &mut new, &mut old);
    assert!(tt.iter().zip(&orig).all(|(&a, &b)| old[a as usize] == b && new[b as usize] == a));
    let mut firsts = vec![];
    for &i in &tt { if i as usize >= firsts.len() { firsts.push(i); } }
    assert!(firsts.iter().enumerate().all(|(k, &i)| i as usize == k), "first use in increasing order");
    let mut o2 = old.clone();
    o2.sort_unstable();
    assert!(o2.iter().enumerate().all(|(i, &p)| p as usize == i), "unused vertices are numbered last, nothing lost");
}

/// speed budget of a frame (one thread: binning and drawing every tile) of a 9800-triangle sphere at 640 x 480; the
/// load-aware helper compares it with its calibration workload (see testkit::speed; SPEED_BASE=1 prints the ratio)
#[test]
fn frame_speed() {
    let (v, t, n) = sphere(0.8, 100, 50);
    assert_eq!(t.len() / 3, 9800);
    let c = cam(0.4, 0.3, 2.5, 640, 480, 3);
    let o = render(&v, &t, &n, c, 1);
    assert!(o.id.iter().filter(|&&i| i >= 0).count() > 100_000, "the sphere covers its disk");
    testkit::speed::assert_speed("raster frame (9800 triangles, 640x480, one thread)", 2.25, || { std::hint::black_box(render(&v, &t, &n, c, 1).color[0]); });
}

#[test]
fn out_of_range_vertex_indices_are_found_before_drawing() {
    assert_eq!(kcore::raster::bad_index(&[0, 1, 2, 2, 1, 0], 3), None);
    assert_eq!(kcore::raster::bad_index(&[0, 1, 2, 2, 3, 0], 3), Some(4));
    assert_eq!(kcore::raster::bad_index(&[], 0), None);
}

/// coverage of long thin and sliver triangles (whose bounding boxes cross many tiles they do not touch) is the exact
/// top-left-rule coverage of their snapped screen triangles, evaluated here per pixel centre by brute force
#[test]
fn thin_triangles_cover_exactly_their_pixel_centres() {
    let (w, h) = (200u32, 150u32);
    let c = cam(0.0, 0.0, 3.0, w, h, 2);
    let f = c.f;
    let mut r = testkit::rng(81);
    for case in 0..30 {
        let nt = 1 + testkit::below(&mut r, 6);
        // vertices on the z = 0 plane, spread over (and a little beyond) the view
        let v: Vec<f64> = (0..nt * 3).flat_map(|_| [r.f() * 1.2, r.f() * 0.9, 0.0]).collect();
        let t: Vec<u32> = (0..nt as u32 * 3).collect();
        let n: Vec<f64> = (0..nt).flat_map(|_| [0.0, 0.0, 1.0]).collect();
        let o = render(&v, &t, &n, c, 1);
        let snap = |p: &[f64]| -> (i64, i64) { (((w as f64 / 2.0 + f * p[0] / 3.0) * 16.0 + 0.5).floor() as i64, ((h as f64 / 2.0 - f * p[1] / 3.0) * 16.0 + 0.5).floor() as i64) };
        for y in 0..h as i64 {
            for x in 0..w as i64 {
                let (px, py) = (16 * x + 8, 16 * y + 8);
                let mut want = false;
                for k in 0..nt {
                    let (p0, mut p1, mut p2) = (snap(&v[9 * k..]), snap(&v[9 * k + 3..]), snap(&v[9 * k + 6..]));
                    let area = (p1.0 - p0.0) * (p2.1 - p0.1) - (p2.0 - p0.0) * (p1.1 - p0.1);
                    if area == 0 { continue; }
                    if area < 0 { std::mem::swap(&mut p1, &mut p2); }
                    let inside = |a: (i64, i64), b: (i64, i64)| {
                        let e = (b.0 - a.0) * (py - a.1) - (b.1 - a.1) * (px - a.0);
                        // top-left rule on counter-clockwise (y down) triangles, as the rasterizer
                        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                        e > 0 || (e == 0 && (dy < 0 || (dy == 0 && dx > 0)))
                    };
                    if inside(p1, p2) && inside(p2, p0) && inside(p0, p1) { want = true; }
                }
                assert_eq!(o.id[(y * w as i64 + x) as usize] >= 0, want, "case {case}: pixel ({x}, {y})");
            }
        }
    }
}

/// triangles of equal depth at a pixel: the lower triangle index wins, whatever the draw order of the records (the tiles
/// draw the nearest clusters first and merge the chunks' lists) and the chunking: a mesh whose triangles all appear
/// twice shows only the first copies
#[test]
fn equal_depths_go_to_the_lower_triangle_index() {
    // 1020 triangles: not a multiple of the cluster size, so the reversed copy's clusters differ from the first copy's
    let (v, t, n) = sphere(0.8, 30, 18);
    let nt = t.len() / 3;
    let (t2, n2): (Vec<u32>, Vec<f64>) = ([&t[..], &t[..]].concat(), [&n[..], &n[..]].concat());
    // a copy that is also reversed: the first copies still win
    let rev: Vec<u32> = (0..nt).rev().flat_map(|k| t[3 * k..3 * k + 3].to_vec()).collect();
    let nrev: Vec<f64> = (0..nt).rev().flat_map(|k| n[3 * k..3 * k + 3].to_vec()).collect();
    let (t3, n3): (Vec<u32>, Vec<f64>) = ([&t[..], &rev[..]].concat(), [&n[..], &nrev[..]].concat());
    for (k, &(ax, ay, dist)) in [(0.3, 0.2, 2.5), (1.1, -0.7, 1.6), (0.0, 0.0, 3.0)].iter().enumerate() {
        let c = cam(ax, ay, dist, 150, 110, 2);
        for nch in [1, 2, 3, 5] {
            for (name, tt, nn) in [("doubled", &t2, &n2), ("doubled with a reversed copy", &t3, &n3)] {
                let o = render(&v, tt, nn, c, nch);
                let drawn = o.id.iter().filter(|&&i| i >= 0).count();
                assert!(drawn > 1000);
                // ids are triangle indices: the sphere's front shows the first copy (the copy's index is nt + ...)
                let bad = o.id.iter().filter(|&&i| i >= nt as i32).count();
                assert_eq!(bad, 0, "view {k}, {nch} chunks, {name}: {bad} pixels show a second copy");
            }
        }
    }
}

/// the bounding sphere holds every point of its edge, and an edge whose sphere is under a pixel across is not drawn
#[test]
fn edges_under_a_pixel_are_rejected_by_their_sphere() {
    let p = vec![-0.3f32, 0.1, 0.2, 0.5, -0.4, 0.0, 0.0, 0.7, -0.6];
    let mut w = vec![0u32, 3, 0, 0, 0, 0, 0, 0];
    edge_bounds(&p, &mut w);
    let (c, r) = ([f32::from_bits(w[4]), f32::from_bits(w[5]), f32::from_bits(w[6])], f32::from_bits(w[7]));
    for q in p.chunks(3) { assert!((0..3).map(|k| (q[k] - c[k]).powi(2)).sum::<f32>().sqrt() <= r); }
    let v = vec![-1.0, -1.0, 0.0, 1.0, -1.0, 0.0, 1.0, 1.0, 0.0, -1.0, 1.0, 0.0];
    let (t, n) = (vec![0u32, 1, 2, 0, 2, 3], vec![0.0, 0.0, 1.0, 0.0, 0.0, 1.0]);
    let mut c = cam(0.0, 0.0, 3.0, 128, 128, 2);
    c.look.bias = 0.01;
    let black = |o: &Out| o.color.iter().filter(|&&q| q == 0xff00_0000).count();
    // one pixel is 3 / f long at distance 3: a segment of 0.4 of that is under a pixel, one of 4 pixels is drawn
    let px = 3.0 / c.f as f32;
    let seg = |len: f32| [0.0f32, 0.0, 0.01, len, 0.0, 0.01];
    let e = [0u32, 2, 0, 0];
    assert_eq!(black(&render_with(&v, &t, &n, &[], Some((&seg(0.4 * px), &e)), c, 1)), 0);
    assert!(black(&render_with(&v, &t, &n, &[], Some((&seg(4.0 * px), &e)), c, 1)) >= 3);
}

/// an edge on a surface seen at a grazing angle: the surface's depth changes by far more than `look.bias` between a
/// pixel's centre and the edge, and the edge must still be drawn along its whole length
#[test]
fn edge_on_a_grazing_surface_is_drawn() {
    // a large square at z = 0 facing +z, the camera turned about y almost edge-on (1.5 rad)
    let v = vec![-1.0, -1.0, 0.0, 1.0, -1.0, 0.0, 1.0, 1.0, 0.0, -1.0, 1.0, 0.0];
    let t = vec![0u32, 1, 2, 0, 2, 3];
    let n = vec![0.0, 0.0, 1.0, 0.0, 0.0, 1.0];
    // the edge runs along x on the surface at y = 0.3: across the screen it is a line of constant depth
    let p = vec![-0.9f32, 0.3, 0.0, 0.9, 0.3, 0.0];
    let e = [0u32, 2, 0, 0];
    let mut c = cam(1.5, 0.0, 3.0, 256, 256, 2);
    c.look.bias = 0.0;
    let o = render_with(&v, &t, &n, &[], Some((&p, &e)), c, 1);
    // every column the edge spans has a black pixel
    let cols: Vec<usize> = (0..256).filter(|&x| (0..256).any(|y| o.color[y * 256 + x] == 0xff00_0000)).collect();
    let span = cols.last().unwrap() - cols.first().unwrap() + 1;
    assert!(span > 40, "the edge spans only {span} columns");
    assert_eq!(cols.len(), span, "the edge has gaps: {} of {span} columns drawn", cols.len());
}
