//! A full torus (one vertex, two closed edges) written as STEP and read back: the importer normalizes a body by the diagonal of
//! its vertex box, which is zero here. It used to scale by 1e9, which made every edge sample hit the refinement limits and the
//! mesh run to the triangle budget (200000 triangles, minutes).
use brep::geom::*;
use brep::topo::*;

fn torus_step() -> Vec<u8> {
    let b = brep::make::torus([0.0; 3], 3.0, 1.0, [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]).unwrap();
    step::step_write::write(&b, &Default::default()).unwrap().bytes
}

#[test]
fn a_body_with_one_vertex_is_normalized_by_its_radii() {
    let im = step::from_bytes(&torus_step(), 1).unwrap();
    // a vertex box of no extent: the box of the radii (4 round the vertex) gives the scale
    assert!((im.diag - 8.0 * 3f64.sqrt()).abs() < 1e-9, "diag {}", im.diag);
    assert!(im.body.tol > 0.0 && im.body.tol < 1e-3, "tol {}", im.body.tol);
}

#[test]
fn a_torus_meshes_within_a_few_thousand_triangles_on_its_surface() {
    let im = step::from_bytes(&torus_step(), 1).unwrap();
    let b = &im.body;
    let faces: Vec<Id<Face>> = b.shells.iter().flat_map(|(_, s)| s.faces.iter().copied()).collect();
    assert_eq!(faces.len(), 1);
    for (sag, max_tris) in [(1e-3, 6_000), (0.02, 400)] {
        let (m, st) = brep::tess::tessellate(b, &faces, &brep::tess::Opts { chord: sag, ..Default::default() }, 1);
        assert!(m.tri.len() > 100 && m.tri.len() < max_tris, "sag {sag}: {} triangles", m.tri.len());
        assert_eq!(st.coarse, 0, "sag {sag}");
        assert_eq!(brep::tess::open_edges(&m).0, 0, "sag {sag}: open edges");
        let s = b.faces.get(faces[0]).surface.as_ref();
        let sense = b.faces.get(faces[0]).sense;
        let (mut worst, mut flipped) = (0.0f64, 0usize);
        for t in &m.tri {
            let [a, bb, c] = t.map(|i| m.pos[i as usize]);
            for p in [a, bb, c] { let q = s.uv_of(p); worst = worst.max(norm(sub(p, s.point(q[0], q[1])))); }
            let g = [(a[0] + bb[0] + c[0]) / 3.0, (a[1] + bb[1] + c[1]) / 3.0, (a[2] + bb[2] + c[2]) / 3.0];
            let q = s.uv_of(g);
            worst = worst.max(norm(sub(g, s.point(q[0], q[1]))));
            let d = s.ev1(q[0], q[1]);
            let mut sn = cross(d.u, d.v);
            if !sense { sn = [-sn[0], -sn[1], -sn[2]]; }
            if dot(sn, cross(sub(bb, a), sub(c, a))) < 0.0 { flipped += 1; }
        }
        assert!(worst <= 1.1 * sag, "sag {sag}: mesh {worst:e} off the surface");
        assert_eq!(flipped, 0, "sag {sag}: flipped triangles");
        assert_eq!(brep::tess::normal_deviation(&m).3, 0.0, "sag {sag}: flipped corners");
    }
}
