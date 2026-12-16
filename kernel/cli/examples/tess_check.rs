//! Tessellation check on STEP files: per file the largest distance of mesh vertices and triangle centroids to their face's
//! exact surface (fraction of the diagonal), and the share of triangles whose winding disagrees with the surface normal.
//! Usage: tess_check LIST.tsv|FILE.stp [--edge-ratio R] [--sag S] [--max-tris N] [--faces] [--open] [--dump SRC]
use brep::geom::*;
use brep::topo::*;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let arg = |k: &str, d: f64| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).and_then(|s| s.parse().ok()).unwrap_or(d);
    let (er, sag) = (arg("--edge-ratio", 0.1), arg("--sag", brep::tess::SAG_REL));
    let files: Vec<String> = if args[1].ends_with(".tsv") { std::fs::read_to_string(&args[1]).unwrap().lines().filter(|l| !l.is_empty()).map(|l| l.rsplit('\t').next().unwrap().to_string()).collect() } else { vec![args[1].clone()] };
    for (n, f) in files.iter().enumerate() {
        let Ok(mut im) = step::import(f) else { println!("#{n} import failed"); continue };
        let tol = im.body.tol;
        brep::sew::sew(&mut im.body, tol);
        let b = &im.body;
        let faces: Vec<Id<Face>> = b.shells.iter().flat_map(|(_, s)| s.faces.iter().copied()).collect();
        let o = brep::tess::Opts { chord: sag, edge_ratio: er, max_tris: arg("--max-tris", 200_000.0) as usize, ..Default::default() };
        let (m, st) = brep::tess::tessellate(b, &faces, &o, 4);
        let mut worst = vec![(0.0f64, 0.0f64, 0usize, 0usize); faces.len()]; // vertex dist, centroid dist, flipped tris, tris
        for (t, &fi) in m.tri.iter().zip(&m.face) {
            let s = b.faces.get(faces[fi as usize]).surface.as_ref();
            let [a, bb, c] = t.map(|i| m.pos[i as usize]);
            let w = &mut worst[fi as usize];
            for p in [a, bb, c] { let q = s.uv_of(p); w.0 = w.0.max(norm(sub(p, s.point(q[0], q[1])))); }
            let g = scale3(addv(addv(a, bb), c), 1.0 / 3.0);
            let q = s.uv_of(g);
            w.1 = w.1.max(norm(sub(g, s.point(q[0], q[1]))));
            w.3 += 1;
            // winding against the exact outward normal at the centroid's parameters
            let d = s.ev1(q[0], q[1]);
            let mut sn = cross(d.u, d.v);
            if !b.faces.get(faces[fi as usize]).sense { sn = [-sn[0], -sn[1], -sn[2]]; }
            let tn = cross(sub(bb, a), sub(c, a));
            if dot(sn, tn) < 0.0 { w.2 += 1; }
        }
        let (vd, cd) = worst.iter().fold((0.0f64, 0.0f64), |a, w| (a.0.max(w.0), a.1.max(w.1)));
        let (fl, nt) = worst.iter().fold((0, 0), |a, w| (a.0 + w.2, a.1 + w.3));
        let (_, _, _, flipped) = brep::tess::normal_deviation(&m);
        let oe = brep::tess::open_edges(&m);
        println!("#{n} {} faces {} tris {} open {}/{} vdist {:.2e} cdist {:.2e} (of diag) winding-flipped {fl}/{nt} flipped-corners {:.2e} coarse {} maxdev {:.2e}", im.body.faces.len(), m.tri.len(), "", oe.0, oe.1, vd, cd, flipped, st.coarse, st.max_dev);
        if let Some(src) = args.iter().position(|a| a == "--dump").and_then(|i| args.get(i + 1)).and_then(|s| s.parse::<u32>().ok()) {
            for (t, &fi) in m.tri.iter().zip(&m.face) {
                if b.faces.get(faces[fi as usize]).origin.src != src { continue; }
                let s = b.faces.get(faces[fi as usize]).surface.as_ref();
                let [a, bb, c] = t.map(|i| m.pos[i as usize]);
                let g = scale3(addv(addv(a, bb), c), 1.0 / 3.0);
                let q = s.uv_of(g);
                println!("tri d={:.2e} {}", norm(sub(g, s.point(q[0], q[1]))), t.map(|i| { let q = s.uv_of(m.pos[i as usize]); format!("({:.4},{:.4})", q[0], q[1]) }).join(" "));
            }
        }
        if args.iter().any(|a| a == "--open") {
            // the directed edges without their reverse: the face (source id) and the end points
            let mut d: std::collections::HashMap<(u32, u32), Vec<u32>> = Default::default();
            for (t, &fi) in m.tri.iter().zip(&m.face) { for k in 0..3 { d.entry((t[k], t[(k + 1) % 3])).or_default().push(fi); } }
            for (&(a, c), v) in &d {
                if d.contains_key(&(c, a)) && v.len() == d[&(c, a)].len() { continue; }
                let src = b.faces.get(faces[v[0] as usize]).origin.src;
                println!("   open edge face #{src} x{} rev x{} {:?} -> {:?}", v.len(), d.get(&(c, a)).map_or(0, |r| r.len()), m.pos[a as usize], m.pos[c as usize]);
            }
        }
        if args.iter().any(|a| a == "--faces") {
            let mut v: Vec<_> = worst.iter().enumerate().map(|(i, w)| (i, *w)).collect();
            v.sort_by(|a, b| b.1.0.max(b.1.1).total_cmp(&a.1.0.max(a.1.1)));
            v.sort_by(|a, b| (b.1.2 as f64 / b.1.3.max(1) as f64).total_cmp(&(a.1.2 as f64 / a.1.3.max(1) as f64)).then(b.1.0.max(b.1.1).total_cmp(&a.1.0.max(a.1.1))));
            for (i, w) in v.iter().take(8) { let fc = b.faces.get(faces[*i]); println!("   face src #{} {} v {:.2e} c {:.2e} flipped {}/{}", fc.origin.src, kind_name(fc.surface.as_ref()), w.0, w.1, w.2, w.3); }
        }
    }
}
fn scale3(a: V, k: f64) -> V { [a[0] * k, a[1] * k, a[2] * k] }
fn kind_name(s: &dyn Surf) -> &'static str { match s.kind() { SurfKind::Plane { .. } => "plane", SurfKind::Cylinder { .. } => "cyl", SurfKind::Sphere { .. } => "sphere", SurfKind::Cone { .. } => "cone", SurfKind::Torus { .. } => "torus", _ => "other" } }
