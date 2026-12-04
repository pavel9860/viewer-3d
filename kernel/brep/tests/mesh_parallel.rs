//! `mesh::volume` and `mesh::area_of` integrate the faces in parallel and add them in face order: the bits are those
//! of the one-by-one sum, and the parallel call is faster than the sequential one (printed, asserted loosely)
mod common;
use brep::topo::*;
use common::*;
use std::time::Instant;

#[test]
fn area_is_the_ordered_sum_of_the_faces_bit_for_bit() {
    let boxes: Vec<_> = (0..40).map(|i| ([3.0 * i as f64, 0.0, 0.0], [1.0 + 0.01 * i as f64; 3])).collect();
    let b = brep::step::from_bytes_in(step_boxes(&boxes).as_bytes(), 1, brep::step::Units::Model).unwrap().body;
    let faces: Vec<Id<Face>> = b.shell_faces().collect();
    let whole = brep::mesh::area_of(&b, &faces);
    let mut sum = 0.0;
    for &f in &faces { sum += brep::mesh::area_of(&b, &[f]).0; }
    assert_eq!(whole.1, 0);
    // a one-face call runs inline: the same additions, in the same order
    assert_eq!(whole.0.to_bits(), faces.iter().map(|&f| brep::mesh::area_of(&b, &[f]).0).sum::<f64>().to_bits());
    assert!((whole.0 - sum).abs() <= 1e-9 * sum);
    let v = brep::mesh::volume(&b, &faces);
    let exact: f64 = boxes.iter().map(|(_, s)| 8.0 * s[0] * s[1] * s[2]).sum(); // sizes are half extents
    assert!((v.0 - exact).abs() < 1e-9 * exact, "{} {}", v.0, exact);
}

#[test]
fn parallel_integrals_are_faster_than_one_face_at_a_time() {
    let boxes: Vec<_> = (0..150).map(|i| ([3.0 * i as f64, 0.0, 0.0], [1.0; 3])).collect();
    let b = brep::step::from_bytes_in(step_boxes(&boxes).as_bytes(), 1, brep::step::Units::Model).unwrap().body;
    let faces: Vec<Id<Face>> = b.shell_faces().collect();
    let best = |f: &dyn Fn()| (0..3).map(|_| { let t = Instant::now(); f(); t.elapsed().as_secs_f64() }).fold(f64::MAX, f64::min);
    let par = best(&|| { std::hint::black_box(brep::mesh::area_of(&b, &faces)); });
    let seq = best(&|| { for &f in &faces { std::hint::black_box(brep::mesh::area_of(&b, &[f])); } });
    println!("area of {} faces: {:.1} ms parallel, {:.1} ms one by one", faces.len(), par * 1e3, seq * 1e3);
    assert!(par < seq, "parallel {par} s, sequential {seq} s");
}
