//! Rigid motions of bodies: p -> R p + t with R a proper rotation (det +1).
//!
//! The result shares nothing mutable with the input: vertices are moved, every edge curve and face surface is
//! wrapped in a placement over the shared original (`MovedC`, `Moved`), topology, tolerances and provenance are
//! kept. Reflections are rejected (they would reverse every face's orientation).
use kcore::dmath::Det;
use crate::geom::*;
use crate::nurbs::{Crv, MovedC};
use crate::topo::Body;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq)]
pub enum XformError { NotRotation(String) }

/// rows of the rotation about unit axis `a` by `angle` (right-handed)
pub fn axis_angle(a: V, angle: f64) -> [V; 3] {
    let a = unit(a);
    let (s, c) = angle.dsin_cos();
    let k = 1.0 - c;
    [[c + a[0] * a[0] * k, a[0] * a[1] * k - a[2] * s, a[0] * a[2] * k + a[1] * s],
     [a[1] * a[0] * k + a[2] * s, c + a[1] * a[1] * k, a[1] * a[2] * k - a[0] * s],
     [a[2] * a[0] * k - a[1] * s, a[2] * a[1] * k + a[0] * s, c + a[2] * a[2] * k]]
}

/// the body moved by p -> R p + t
pub fn transform(b: &Body, r: [V; 3], t: V) -> Result<Body, XformError> {
    let ortho = (0..3).all(|i| (0..3).all(|j| (dot(r[i], r[j]) - if i == j { 1.0 } else { 0.0 }).abs() < 1e-12));
    if !ortho || !t.iter().chain(r.iter().flatten()).all(|x| x.is_finite()) { return Err(XformError::NotRotation("not orthonormal or not finite".into())); }
    if dot(r[0], cross(r[1], r[2])) < 0.0 { return Err(XformError::NotRotation("a reflection (det -1)".into())); }
    let mut o = b.clone();
    for id in b.vertices.ids() { let v = o.vertices.get_mut(id); v.p = addv(rot(&r, v.p), t); }
    for id in b.edges.ids() {
        let e = o.edges.get_mut(id);
        if let Some(c) = e.curve.take() { e.curve = Some(Arc::new(MovedC { c, r, t }) as Arc<dyn Crv>); }
    }
    for id in b.faces.ids() {
        let f = o.faces.get_mut(id);
        f.surface = Arc::new(Moved { s: Box::new(f.surface.clone()), r, t });
    }
    Ok(o)
}

pub fn translate(b: &Body, d: V) -> Result<Body, XformError> { transform(b, [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], d) }

/// rotation by `angle` about the line through `o` along `axis`
pub fn rotate(b: &Body, o: V, axis: V, angle: f64) -> Result<Body, XformError> {
    if !(norm(axis) > 0.0) { return Err(XformError::NotRotation("zero axis".into())); }
    let r = axis_angle(axis, angle);
    transform(b, r, sub(o, rot(&r, o)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{boolean::*, check::check, make::*};
    #[test]
    fn moved_bodies_stay_valid_and_booleans_see_their_closed_forms() {
        let (x, y, z) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
        let c = cylinder([0.0; 3], 4.0, 15.0, x, y, z);
        let b = rotate(&translate(&block([0.0; 3], [10.0; 3]), [1.0, 2.0, 3.0]).unwrap(), [1.0, 2.0, 3.0], [1.0, 1.0, 0.0], 0.3).unwrap();
        assert_eq!(check(&b, 5, 1).violations(), 0);
        let cm = rotate(&c, [0.0; 3], [0.0, 1.0, 0.0], 0.2).unwrap();
        assert_eq!(check(&cm, 5, 1).violations(), 0);
        assert!(cm.faces.iter().all(|(_, f)| f.surface.analytic().is_some()));
        let (r, _) = boolean(&translate(&block([0.0; 3], [10.0; 3]), [0.5, 0.0, 0.0]).unwrap(), &translate(&c, [0.5, 0.0, 0.0]).unwrap(), Op::Difference, 1);
        assert_eq!(check(&r, 5, 1).violations(), 0);
        assert_eq!(r.faces.len(), 7);
    }
    #[test]
    fn reflections_and_bad_matrices_are_errors() {
        let b = block([0.0; 3], [1.0; 3]);
        assert!(transform(&b, [[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], [0.0; 3]).is_err());
        assert!(transform(&b, [[2.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], [0.0; 3]).is_err());
        assert!(rotate(&b, [0.0; 3], [0.0; 3], 1.0).is_err());
    }
}
