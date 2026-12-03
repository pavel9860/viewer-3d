//! Which regions of a body the result keeps.
use super::Op;

/// whether a region of body `own` that is `inside` (or outside) the other body `j` may be kept: outside every other
/// body, except inside all for an intersection, and inside the first for a tool's face of a difference
pub(super) fn keeps(op: Op, own: usize, j: usize, inside: bool) -> bool {
    inside == match op { Op::Union => false, Op::Intersection => true, Op::Difference => own > 0 && j == 0 }
}

/// result material at a point, from the bodies that contain it: any (union), all (intersection), the first and no tool
pub(super) fn material(op: Op, inside: &[bool]) -> bool {
    match op { Op::Union => inside.iter().any(|&x| x), Op::Intersection => inside.iter().all(|&x| x), Op::Difference => inside[0] && !inside[1..].iter().any(|&x| x) }
}

/// The boundary rule for a region on the boundary of other bodies. `minus` / `plus`: which bodies contain a point
/// just behind / in front of the region (its outward normal; its own body contains only the point behind). The
/// region lies on the result's boundary exactly where the material differs on its two sides; the face is reversed
/// when the material is in front of it. For a region on no other body's boundary it agrees with `keeps`.
pub(super) fn boundary_rule(op: Op, minus: &[bool], plus: &[bool]) -> Option<bool> {
    let (m, p) = (material(op, minus), material(op, plus));
    (m != p).then_some(p)
}
