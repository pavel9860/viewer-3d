//! Results that must not depend on the worker count or on timing (parallel map, STEP import, tessellation, sewing,
//! detail levels), the tessellation's chord guarantee, copy-on-write bodies, and the mesh file's byte layout.
#[path = "../../brep/tests/common/mod.rs"]
mod common;
use brep::boolean::{boolean, Op};
use brep::geom::*;
use brep::make::*;
use brep::tess::{open_edges, tessellate, Mesh, Opts};
use brep::topo::*;
use common::*;
use testkit::{range, rng};

fn all_faces(b: &Body) -> Vec<Id<Face>> { b.shell_faces().collect() }
fn bits(m: &Mesh) -> (Vec<[u64; 3]>, Vec<[u32; 3]>, Vec<u32>) { (m.pos.iter().map(|p| p.map(f64::to_bits)).collect(), m.tri.clone(), m.face.clone()) }
fn mesh(b: &Body, chord: f64, workers: usize) -> (Mesh, brep::tess::Stats) { tessellate(b, &all_faces(b), &Opts { chord, ..Default::default() }, workers) }

#[test]
fn par_map_is_ordered_for_any_worker_count_and_nests() {
    let want: Vec<u64> = (0..500u64).map(|i| i * i + 7).collect();
    for w in [1, 2, 3, 4, 8, 64] {
        assert_eq!(brep::par::map(500, w, |i| (i * i) as u64 + 7), want, "workers {w}");
    }
    assert!(brep::par::map(0, 4, |i| i).is_empty());
    assert_eq!(brep::par::map(1, 4, |i| i + 1), vec![1]);
    // nested maps (a job calling map) finish: the caller always works too
    let nested = brep::par::map(40, 4, |i| brep::par::map(30, 4, |j| i * 100 + j).iter().sum::<usize>());
    assert_eq!(nested, (0..40).map(|i| (0..30).map(|j| i * 100 + j).sum::<usize>()).collect::<Vec<_>>());
    // uneven work: results still in order
    let r = brep::par::map(64, 4, |i| { let mut x = 0u64; for k in 0..(i % 7) * 20_000 { x = x.wrapping_add(k as u64 * 3); } (i, x) });
    assert!(r.iter().enumerate().all(|(k, p)| p.0 == k));
}

#[test]
fn par_map_reports_a_panicking_job_and_stays_usable() {
    // the panic may hit the caller or a helper: many rounds, and slow jobs so that helpers still run when it does
    for round in 0..200 {
        let r = std::panic::catch_unwind(|| brep::par::map(100, 4, |i| {
            if i == round % 100 { panic!("job {i}") }
            let v = vec![i; 1000];
            std::hint::black_box(&v).iter().sum::<usize>()
        }));
        assert!(r.is_err(), "the panic reaches the caller");
    }
    assert_eq!(brep::par::map(100, 4, |i| i), (0..100).collect::<Vec<_>>(), "the pool works after a panic");
}

#[test]
fn import_is_identical_for_1_and_4_workers() {
    let mut r = rng(41);
    let boxes: Vec<(V, V)> = (0..80).map(|i| ([3.0 * i as f64, range(&mut r, -1.0, 1.0), 0.0], rand_vec(&mut r, 0.2, 1.0))).collect();
    let text = step_boxes(&boxes);
    let imp = |w| step::from_bytes_in(text.as_bytes(), w, step::Units::Model).unwrap();
    let (a, b) = (imp(1), imp(4));
    assert_eq!((a.body.shells.len(), a.body.faces.len()), (80, 480));
    assert!(a.unsupported.is_empty() && a.diag == b.diag);
    assert_eq!(fingerprint(&a.body), fingerprint(&b.body), "bodies differ between 1 and 4 workers");
    assert_eq!(brep::check::check(&a.body, 5, 1).violations(), 0);
    let want: f64 = boxes.iter().map(|(_, h)| 8.0 * h[0] * h[1] * h[2]).sum();
    let (v, _) = exact_va(&a.body);
    assert!((v - want).abs() < 1e-10 * want, "volume {v} vs {want}");
    // the same through the part-21 parser alone
    let (m1, m4) = (step::p21::parse(text.as_bytes(), 1).unwrap(), step::p21::parse(text.as_bytes(), 4).unwrap());
    assert_eq!(m1.ents().len(), m4.ents().len());
    for (x, y) in m1.ents().iter().zip(m4.ents()) { assert_eq!((x.id, x.ty, x.at), (y.id, y.ty, y.at)); assert_eq!(m1.args_of(x).iter().collect::<Vec<_>>(), m4.args_of(y).iter().collect::<Vec<_>>()); }
}

#[test]
fn tessellation_and_boolean_are_identical_for_1_and_4_workers() {
    let mut r = rng(42);
    let (b, _) = boolean(&block(O, [1.5; 3]), &cyl([0.2, 0.1, 0.0], 0.7, 2.0), Op::Difference, 1);
    let bodies = [b, sphere(O, 1.0).unwrap(), torus(O, 2.0, 0.5, X, Y, Z).unwrap(), cone(O, 1.0, 0.3, 2.0, X, Y, Z).unwrap(), moved(&cylinder(O, 0.5, 1.0, X, Y, Z), &mut r)];
    for (k, b) in bodies.iter().enumerate() {
        let (m1, s1) = mesh(b, 1e-2, 1);
        let (m4, s4) = mesh(b, 1e-2, 4);
        assert_eq!(bits(&m1), bits(&m4), "body {k}: mesh differs between 1 and 4 workers");
        assert_eq!(m1.edges.iter().map(|e| (e.id, e.kind as u8, e.faces, e.pts.len())).collect::<Vec<_>>(), m4.edges.iter().map(|e| (e.id, e.kind as u8, e.faces, e.pts.len())).collect::<Vec<_>>());
        assert_eq!(m1.nrm, m4.nrm);
        assert_eq!((s1.faces, s1.coarse, s1.empty), (s4.faces, s4.coarse, s4.empty));
        // and the same call twice gives the same bits (no timing dependence)
        assert_eq!(bits(&m1), bits(&mesh(b, 1e-2, 1).0));
    }
}

/// every triangle of the tessellation stays within the chord of the exact surface (vertices on it; centroid and edge
/// midpoints within `chord`), the mesh is closed, and refining the chord adds triangles
fn chord_kept(mut bodies: Vec<(&str, Body)>) {
    for (name, b) in bodies.drain(..) {
        let b = &b;
        let faces = all_faces(b);
        let mut last = 0;
        for chord in [0.1, 0.02, 0.004] {
            let (m, st) = tessellate(b, &faces, &Opts { chord, ..Default::default() }, 2);
            assert_eq!((open_edges(&m), st.coarse, st.empty), ((0, 0), 0, 0), "{name} at {chord}");
            let mut worst: f64 = 0.0;
            for (t, &f) in m.tri.iter().zip(&m.face) {
                let s = b.faces.get(faces[f as usize]).surface.as_ref();
                let p = t.map(|i| m.pos[i as usize]);
                for q in p { assert!(dist(s, q) < 1e-9, "{name}: vertex {} off the surface", dist(s, q)); }
                let mids = [mulv(addv(addv(p[0], p[1]), p[2]), 1.0 / 3.0), mulv(addv(p[0], p[1]), 0.5), mulv(addv(p[1], p[2]), 0.5), mulv(addv(p[2], p[0]), 0.5)];
                for q in mids { worst = worst.max(dist(s, q)); }
            }
                    assert!(worst <= chord, "{name}: deviation {worst:.3e} over the chord {chord}");
            assert!(m.tri.len() > last, "{name}: refining the chord must add triangles ({} <= {last})", m.tri.len());
            last = m.tri.len();
            let (ev, ea) = exact_va(b);
            let v = brep::tess::mesh_volume(&m);
            assert!((v - ev).abs() <= ea * chord, "{name}: mesh volume {v} vs exact {ev}");
        }
    }
}
#[test]
fn tessellation_keeps_its_chord() {
    let mut r = rng(43);
    chord_kept(vec![
        ("sphere", sphere([0.3, 0.2, 0.1], 1.0).unwrap()),
        ("cylinder", moved(&cylinder(O, 0.8, 1.2, X, Y, Z), &mut r)),
        ("cone", cone(O, 1.0, 0.2, 2.0, X, Y, Z).unwrap()),
        ("pointed cone", moved(&cone(O, 1.2, 0.0, 1.5, X, Y, Z).unwrap(), &mut r)),
    ]);
}

/// the distance of a facet to the surface, not the offset along one normal, is what the chord bounds: a torus
/// (and a thin one) used to leave the surface by up to 2.7 x the chord while `Stats::max_dev` said <= chord
#[test]
fn torus_tessellation_keeps_its_chord() { chord_kept(vec![("torus", torus(O, 2.0, 0.6, X, Y, Z).unwrap()), ("thin torus", torus(O, 2.0, 0.15, X, Y, Z).unwrap())]); }


#[test]
fn levels_do_not_depend_on_the_worker_count() {
    let b = sphere(O, 1.0).unwrap();
    let (m, _) = mesh(&b, 2e-3, 2);
    let tols = [5e-3, 2e-2];
    let (a, c) = (brep::simplify::levels(&m.pos, &m.tri, &m.face, &tols, 1), brep::simplify::levels(&m.pos, &m.tri, &m.face, &tols, 4));
    assert_eq!(a.len(), c.len());
    for (x, y) in a.iter().zip(&c) { assert_eq!((&x.tri, &x.tag, x.err.to_bits()), (&y.tri, &y.tag, y.err.to_bits())); assert_eq!(x.pos, y.pos); }
    let (a, c) = (brep::simplify::levels_each(&m.pos, &m.tri, &m.face, &tols, 1), brep::simplify::levels_each(&m.pos, &m.tri, &m.face, &tols, 4));
    for (x, y) in a.iter().zip(&c) { assert_eq!((&x.tri, &x.tag), (&y.tri, &y.tag)); }
    // deviation of a mesh from itself is 0, from a uniformly larger one the radius difference
    assert!(brep::simplify::deviation(&m.pos, &m.tri, &m.pos, &m.tri, 2) < 1e-12);
    let big: Vec<V> = m.pos.iter().map(|p| mulv(*p, 1.05)).collect();
    let d = brep::simplify::deviation(&big, &m.tri, &m.pos, &m.tri, 2);
    assert!((d - 0.05).abs() < 2e-3, "deviation {d}");
}

#[test]
fn extract_copies_only_what_the_faces_use_and_shares_geometry() {
    let b = block(O, [1.0, 2.0, 3.0]);
    let faces = all_faces(&b);
    let e = b.extract(&faces[..2]);
    assert_eq!((e.faces.len(), e.shells.len()), (2, 1));
    // two adjacent block faces: 4 + 4 vertices with 1 edge shared (6 edges, 6 vertices)
    assert!(e.vertices.len() <= 8 && e.edges.len() <= 8 && e.edges.len() >= 7 - 1);
    for (i, f) in e.faces.iter() { assert!(std::sync::Arc::ptr_eq(&f.surface, &b.faces.get(faces[i.ix()]).surface), "geometry is shared, not copied"); }
    let all = b.extract(&faces);
    assert_eq!((all.faces.len(), all.edges.len(), all.vertices.len()), (6, 12, 8));
    assert_eq!(brep::check::check(&all, 5, 1).violations(), 0);
    let (v, a) = exact_va(&all);
    assert!((v - 48.0).abs() < 1e-9 && (a - 88.0).abs() < 1e-9);
}

#[test]
fn bodies_are_copy_on_write() {
    let (b, _) = boolean(&block(O, [1.0; 3]), &cyl(O, 0.4, 2.0), Op::Difference, 1);
    let mut c = b.clone();
    assert_eq!(c.vertices.shared_chunks(&b.vertices), b.vertices.len().div_ceil(256));
    let v = Id::<Vertex>::new(0);
    let before = b.vertices.get(v).p;
    c.vertices.get_mut(v).p[0] += 5.0;
    assert_eq!(b.vertices.get(v).p, before, "the original is untouched");
    assert_eq!(c.vertices.get(v).p[0], before[0] + 5.0);
    assert_eq!((c.edges.shared_chunks(&b.edges), c.faces.shared_chunks(&b.faces)), (1, 1), "other arenas stay shared");
    // a worker thread reads the shared body while the clone is edited
    let b2 = b.clone();
    let h = std::thread::spawn(move || exact_va(&b2).0);
    c.vertices.get_mut(Id::new(1)).p[1] -= 1.0;
    assert!((h.join().unwrap() - exact_va(&b).0).abs() < 1e-12);
}

/// the display file of one triangle (normals, an edge, a tree): header, table and section sizes exactly, the whole file by its hash
#[test]
fn display_file_layout_is_exact() {
    use brep::mesh_attr::{EdgeKind, MeshEdge};
    use meshio::kins2::{self, Scene};
    let m = Mesh {
        pos: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 2.0, 0.0]], tri: vec![[0, 1, 2]], face: vec![7],
        nrm: vec![[[0.0, 0.0, 1.0]; 3]],
        edges: vec![MeshEdge { id: 9, kind: EdgeKind::Boundary, faces: [0, u32::MAX], pts: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]] }],
    };
    let dir = std::env::temp_dir().join(format!("kernel_display_file_{}", std::process::id()));
    let d = dir.to_str().unwrap();
    let scene = || Scene::flat(&m, 0.5, vec![], 10.0, Some("{\"t\":1}"), &[]);
    kins2::write(d, "b.kin2", &scene()).unwrap();
    kins2::write(d, "a.kin2", &scene()).unwrap();
    kins2::write(d, "b.kin2", &scene()).unwrap();
    let f = std::fs::read(dir.join("b.kin2")).unwrap();
    let idx = std::fs::read_to_string(dir.join("index.json")).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(idx, "[\"a.kin2\",\"b.kin2\"]", "sorted, no duplicates");
    let u = |o: usize| u32::from_le_bytes(f[o..o + 4].try_into().unwrap());
    let fl = |o: usize| f64::from_le_bytes(f[o..o + 8].try_into().unwrap());
    // KIN2, version, parts, instances, levels, faces (the triangle's face 7 needs 8), quantization bits
    assert_eq!((&f[..4], u(4), u(8), u(12), u(16), u(20), u(24), u(28)), (&b"KIN2"[..], 2, 1, 1, 1, 8, 16, 12));
    assert_eq!(f32::from_le_bytes(f[32..36].try_into().unwrap()), 5.0, "the chord is scaled with the lengths");
    assert_eq!(([fl(36), fl(44), fl(52)], [fl(60), fl(68), fl(76)]), ([0.0; 3], [10.0, 20.0, 0.0]));
    let t = kins2::table(&f).unwrap();
    let tags: Vec<&[u8; 4]> = t.iter().map(|e| &e.tag).collect();
    assert_eq!(tags, [b"PBOX", b"CHNK", b"EDGE", b"INST", b"TREE"]);
    assert_eq!((t[0].len, t[3].len, t[4].len), (48, 104, 7));
    assert_eq!((t[1].a, t[1].b), (3, 1), "three vertices (one normal class), one triangle");
    assert_eq!(&f[t[4].at..t[4].at + 7], b"{\"t\":1}");
    assert_eq!(t.last().map(|e| (e.at + e.len + 3) & !3), Some(f.len()));
    let fnv = f.iter().fold(0xcbf29ce484222325u64, |h, &b| (h ^ b as u64).wrapping_mul(0x100000001b3));
    assert_eq!(fnv, 1754476509070466751, "golden hash of the file");
}

#[test]
fn sewing_results_are_repeatable_and_report_what_it_could_not_join() {
    // a random jitter inside the tolerance sews; outside it the free edges are reported, not silently merged
    let mut r = rng(44);
    for case in 0..6 {
        let c = rand_vec(&mut r, -1.0, 1.0);
        let solid = if case % 2 == 0 { block(c, rand_vec(&mut r, 0.3, 1.0)) } else { cylinder(c, range(&mut r, 0.3, 1.0), range(&mut r, 0.3, 1.0), X, Y, Z) };
        let tol = 1e-6;
        let run = |jitter: f64| { let mut b = explode_jittered(&solid, jitter, case as u64); let st = brep::sew::sew(&mut b, tol); (b, st) };
        let (b1, s1) = run(0.3 * tol);
        assert_eq!((s1.free_after, s1.shells_after, s1.closed_after, s1.conflicts), (0, 1, 1, 0), "case {case}: {s1:?}");
        let (b2, s2) = run(0.3 * tol);
        assert_eq!((fingerprint(&b1), format!("{s1:?}")), (fingerprint(&b2), format!("{s2:?}")), "case {case}: not repeatable");
        let (_, far) = run(50.0 * tol);
        assert!(far.free_after > 0 && far.closed_after == 0, "case {case}: faces 50 tolerances apart must stay unjoined and be reported: {far:?}");
    }
}

/// every face as its own open shell with its own vertices moved by up to `jitter` (a seeded direction per vertex)
fn explode_jittered(b: &Body, jitter: f64, seed: u64) -> Body {
    let mut o = Body { tol: b.tol, ..Default::default() };
    let mut g = rng(seed);
    for (_, sh) in b.shells.iter() {
        for &f in &sh.faces {
            let fc = b.faces.get(f);
            let mut vmap = std::collections::HashMap::new();
            let loops = fc.loops.iter().map(|&l| {
                let cs = b.loops.get(l).coedges.iter().map(|&c| {
                    let (ce, ed) = (b.coedges.get(c), b.edges.get(b.coedges.get(c).edge));
                    let v = ed.v.map(|v| *vmap.entry(v.0).or_insert_with(|| { let d = unit(rand_vec(&mut g, -1.0, 1.0)); o.vertices.push(Vertex { p: addv(b.vertices.get(v).p, mulv(d, jitter)), tol: b.tol }) }));
                    let e = o.edges.push(Edge { curve: ed.curve.clone(), v, t: ed.t, tol: ed.tol, origin: ed.origin });
                    o.coedges.push(Coedge { edge: e, sense: ce.sense })
                }).collect();
                o.loops.push(Loop { coedges: cs })
            }).collect();
            let nf = o.faces.push(Face { surface: fc.surface.clone(), sense: fc.sense, loops, tol: fc.tol, origin: fc.origin });
            o.shells.push(Shell { faces: vec![nf], closed: false });
        }
    }
    o
}

/// curved STEP entities (CIRCLE, CYLINDRICAL_SURFACE, seam LINE) through the importer: exact volume and area, checker
/// clean, closed mesh, and the same body as the primitive builder makes
#[test]
fn step_cylinder_imports_as_the_primitive() {
    let (c, r, h) = ([1.0, -2.0, 0.5], 1.25, 0.75);
    let text = step_cylinder(c, r, h);
    let imp = step::from_bytes_in(text.as_bytes(), 1, step::Units::Model).unwrap();
    assert!(imp.unsupported.is_empty(), "{:?}", imp.unsupported);
    assert_eq!((imp.body.shells.len(), imp.body.faces.len()), (1, 3));
    assert_eq!(brep::check::check(&imp.body, 9, 1).violations(), 0);
    let (v, a) = exact_va(&imp.body);
    let (wv, wa) = (2.0 * PI * r * r * h, 2.0 * PI * r * (r + 2.0 * h));
    assert!((v - wv).abs() < 1e-11 * wv && (a - wa).abs() < 1e-11 * wa, "volume {v} vs {wv}, area {a} vs {wa}");
    let (m, st) = mesh(&imp.body, 1e-3, 1);
    assert_eq!((open_edges(&m), st.empty, st.coarse), ((0, 0), 0, 0));
    assert!((brep::tess::mesh_volume(&m) - wv).abs() < wa * 1e-3);
    let (made_v, made_a) = exact_va(&cylinder(c, r, h, X, Y, Z));
    assert!((made_v - v).abs() < 1e-11 * v && (made_a - a).abs() < 1e-11 * a);
}
