//! The viewer's geometry of a B-rep (cgmir::view): triangles sorted into face groups.
use cgmir::view::geometry;

const CUBE: &[u8] = include_bytes!("data/synthetic_cube.cgmir");

#[test]
fn the_cube_is_triangles_in_six_face_groups() {
    let g = geometry(CUBE, 1).unwrap();
    assert!(g.tri.len() / 3 >= 12);
    assert_eq!(g.face_tris.len(), 6);
    assert_eq!(g.face_tris.iter().sum::<u32>() as usize, g.tri.len() / 3);
    assert!(g.tri.iter().all(|&i| (i as usize) < g.pos.len() / 3));
    assert_eq!(g.failed, 0);
}

#[test]
fn the_same_input_gives_the_same_geometry() {
    let (a, b) = (geometry(CUBE, 1).unwrap(), geometry(CUBE, 4).unwrap());
    assert_eq!((a.pos, a.tri, a.face_tris), (b.pos, b.tri, b.face_tris));
}

#[test]
fn damaged_ir_is_an_error() {
    assert!(geometry(&CUBE[..CUBE.len() / 2], 1).is_err());
    assert!(geometry(b"", 1).is_err());
}
