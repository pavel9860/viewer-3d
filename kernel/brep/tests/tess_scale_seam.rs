//! Exact integrals and tessellation of faces whose boundary is a seam only (sphere, torus), at very different model
//! scales: the integrals follow the exact edge curves (not polylines of a fixed absolute sag) and every tolerance is
//! relative to the face, so the results do not depend on the units.
use brep::tess::{open_edges, tessellate, Opts};
use brep::topo::{Body, Face, Id};
use std::f64::consts::PI;

fn check(name: &str, b: &Body, vol: f64, area: f64, scale: f64) {
    let faces: Vec<Id<Face>> = b.faces.ids().collect();
    let (v, bad_v) = brep::mesh::volume(b, &faces);
    let (a, bad_a) = brep::mesh::area_of(b, &faces);
    assert_eq!((bad_v, bad_a), (0, 0), "{name} at {scale}: faces not integrated");
    assert!((v - vol).abs() <= 1e-11 * vol, "{name} at {scale}: volume {v} vs {vol}");
    assert!((a - area).abs() <= 1e-11 * area, "{name} at {scale}: area {a} vs {area}");
    for workers in [1, 4] {
        let (m, st) = tessellate(b, &faces, &Opts { chord: 1e-3 * scale, ..Default::default() }, workers);
        assert_eq!((st.empty, st.coarse), (0, 0), "{name} at {scale}: empty or coarse faces");
        assert!(!m.tri.is_empty(), "{name} at {scale}: no triangles");
        assert_eq!(open_edges(&m), (0, 0), "{name} at {scale}: mesh not closed");
        assert!(st.max_dev <= 1e-3 * scale * (1.0 + 1e-9), "{name} at {scale}: deviation {}", st.max_dev);
    }
}

#[test]
fn seam_only_faces_integrate_and_mesh_at_any_scale() {
    for s in [1e-3, 1.0, 1e3] {
        let r = 1.25 * s;
        check("sphere", &brep::make::sphere([1.0 * s, -2.0 * s, 3.0 * s], r).unwrap(), 4.0 / 3.0 * PI * r * r * r, 4.0 * PI * r * r, s);
        let (big, small) = (0.6 * s, 0.25 * s);
        let t = brep::make::torus([0.5 * s, s, -s], big, small, [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]).unwrap();
        check("torus", &t, 2.0 * PI * PI * big * small * small, 4.0 * PI * PI * big * small, s);
    }
}

#[test]
fn cylinder_with_disc_caps_integrates_exactly_at_any_scale() {
    for s in [1e-3, 1.0, 1e3] {
        let (r, h) = (0.5 * s, 1.0 * s); // h: half the height
        let b = brep::make::cylinder([0.0; 3], r, h, [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
        let faces: Vec<Id<Face>> = b.faces.ids().collect();
        let (v, _) = brep::mesh::volume(&b, &faces);
        let (a, _) = brep::mesh::area_of(&b, &faces);
        assert!((v - 2.0 * PI * r * r * h).abs() <= 1e-11 * 2.0 * PI * r * r * h, "volume at {s}: {v}");
        let area = 4.0 * PI * r * h + 2.0 * PI * r * r;
        assert!((a - area).abs() <= 1e-11 * area, "area at {s}: {a} vs {area}");
    }
}
