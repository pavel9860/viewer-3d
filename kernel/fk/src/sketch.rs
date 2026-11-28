//! Sketches: planar closed profiles (an outer loop of lines and circular arcs, optional holes) that `extrude` and
//! `revolve` turn into solids through `brep::make::Profile`.
//!
//! Language forms (one way each):
//! - `rect(w, h, at:)`, `circle(r, at:)`, `polygon(points)`: a closed loop in 2D; `at` is the centre (rect, circle).
//! - a path: `path(start) |> line_to(p) |> arc_to(p, center: c, dir: "ccw") |> close()`. A chain of pipes reads in the
//!   order the outline is drawn and every step is a plain function call, so no list of mixed segment records is needed.
//!   Until `close()` the sketch is *open*: it can only be extended, never extruded.
//! - `subtract(outer, holes)`: holes are closed sketches in the same plane (same `on` and `origin`).
//! - placement: every constructor takes `on: "xy" | "yz" | "zx"` (the plane's x and y axes are the cyclic pair, so
//!   the normal x × y is +z, +x, +y) and `origin` (the 3D point the plane passes through; 2D points are relative to it).
use crate::ops::{fail, positive, Args, R};
use crate::value::Value;
use brep::geom::*;
use brep::make::{extrude, revolve, Profile, Ring, Seg};
use brep::topo::Body;
use kcore::mix;
use std::sync::Arc;

/// A profile in its plane. `closed` is false while a path is being built (`outer` is then the path so far).
#[derive(Clone)]
pub struct Sketch { pub prof: Profile, pub closed: bool }

pub const PLANES: [&str; 3] = ["xy", "yz", "zx"];
/// two points closer than this are the same point (brep's own tolerance for closing loops)
const TOL: f64 = 1e-9;

/// x and y axes of a named plane.
fn plane_axes(on: &str) -> R<(V, V)> {
    match on {
        "xy" => Ok(([1.0, 0.0, 0.0], [0.0, 1.0, 0.0])),
        "yz" => Ok(([0.0, 1.0, 0.0], [0.0, 0.0, 1.0])),
        "zx" => Ok(([0.0, 0.0, 1.0], [1.0, 0.0, 0.0])),
        o => {
            let key = |s: &str| { let mut c: Vec<char> = s.chars().collect(); c.sort_unstable(); c };
            let note = PLANES.iter().find(|p| key(p) == key(o)).map_or(String::new(), |p| format!("; the plane with axes {o} is written \"{p}\" (x and y run cyclically, so the normal x \u{d7} y is +z, +x, +y)"));
            fail("E_PARAM", format!("`on` must be one of {PLANES:?}, got \"{o}\"{note}"))
        }
    }
}

/// New sketch from a loop; `on_ix` is the argument index of `on`, followed by `origin`.
fn placed(a: &Args, on_ix: usize, outer: Ring, closed: bool) -> R {
    let (x, y) = plane_axes(a.str(on_ix)?)?;
    Ok(Value::Sketch(Arc::new(Sketch { prof: Profile { o: a.vec3(on_ix + 1)?, x, y, outer, holes: vec![] }, closed })))
}

pub fn op_rect(a: &Args) -> R {
    let (w, h, [cx, cy]) = (positive("w", a.num(0)?)? / 2.0, positive("h", a.num(1)?)? / 2.0, a.vec2(2)?);
    placed(a, 3, Ring::polygon(&[[cx - w, cy - h], [cx + w, cy - h], [cx + w, cy + h], [cx - w, cy + h]]), true)
}
pub fn op_circle(a: &Args) -> R { placed(a, 2, Ring::circle(a.vec2(1)?, positive("r", a.num(0)?)?), true) }
pub fn op_polygon(a: &Args) -> R {
    let pts = a.points(0)?;
    if pts.len() < 3 { return fail("E_PARAM", format!("`points` needs at least 3 points, got {}", pts.len())); }
    placed(a, 1, Ring::polygon(&pts), true)
}
pub fn op_path(a: &Args) -> R { let start = a.vec2(0)?; placed(a, 1, Ring { start, segs: vec![] }, false) }

fn seg_end(s: &Seg) -> [f64; 2] { match *s { Seg::Line { end } | Seg::Arc { end, .. } => end } }
fn dist(p: [f64; 2], q: [f64; 2]) -> f64 { (p[0] - q[0]).hypot(p[1] - q[1]) }
/// the path's current point
fn current(r: &Ring) -> [f64; 2] { r.segs.last().map_or(r.start, seg_end) }
/// the open sketch to extend (`what`: the op's name for the message)
fn open<'a>(a: &'a Args, what: &str) -> R<&'a Sketch> {
    let s = a.sketch(0)?;
    if s.closed { fail("E_SKETCH", format!("`{what}` extends an open path, but this sketch is already closed")) } else { Ok(s) }
}
fn extended(s: &Sketch, seg: Seg, closed: bool) -> Value {
    let mut n = s.clone();
    n.prof.outer.segs.push(seg);
    n.closed = closed;
    Value::Sketch(Arc::new(n))
}
pub fn op_line_to(a: &Args) -> R {
    let (s, to) = (open(a, "line_to")?, a.vec2(1)?);
    if dist(current(&s.prof.outer), to) <= TOL { return fail("E_SKETCH", format!("line_to: the end point {to:?} equals the current point (zero-length line)")); }
    Ok(extended(s, Seg::Line { end: to }, false))
}
pub fn op_arc_to(a: &Args) -> R {
    let (s, to, center) = (open(a, "arc_to")?, a.vec2(1)?, a.vec2(2)?);
    let ccw = match a.str(3)? { "ccw" => true, "cw" => false, o => return fail("E_PARAM", format!("`dir` must be \"ccw\" or \"cw\", got \"{o}\"")) };
    let (from, r0, r1) = (current(&s.prof.outer), dist(current(&s.prof.outer), center), dist(to, center));
    if r0 <= TOL || (r0 - r1).abs() > 1e-9 * r0.max(1.0) {
        return fail("E_SKETCH", format!("arc_to: both ends of an arc must lie on one circle about `center`; from {from:?} the distance to the centre {center:?} is {r0}, from the end point {to:?} it is {r1}"));
    }
    if dist(from, to) <= TOL && !s.prof.outer.segs.is_empty() { return fail("E_SKETCH", "arc_to: a full circle must be the path's only segment (use `circle`, or end the arc before the start point)"); }
    Ok(extended(s, Seg::Arc { end: to, center, ccw }, false))
}
/// Close the path: a straight line back to the start unless it already ends there.
pub fn op_close(a: &Args) -> R {
    let s = open(a, "close")?;
    let r = &s.prof.outer;
    if r.segs.is_empty() { return fail("E_SKETCH", "close: the path has no segments yet; add `line_to` / `arc_to` first"); }
    let mut n = s.clone();
    if dist(current(r), r.start) <= TOL { if let Some(Seg::Line { end } | Seg::Arc { end, .. }) = n.prof.outer.segs.last_mut() { *end = r.start; } }
    else { n.prof.outer.segs.push(Seg::Line { end: r.start }); }
    n.closed = true;
    Ok(Value::Sketch(Arc::new(n)))
}
fn closed<'a>(s: &'a Sketch, what: &str) -> R<&'a Sketch> {
    if s.closed { Ok(s) } else { fail("E_SKETCH", format!("{what}: the path is still open; end it with `close()`")) }
}
/// Subtract closed sketches (each without holes of its own, in the same plane) from the outer sketch.
pub fn op_subtract(a: &Args) -> R {
    let outer = closed(a.sketch(0)?, "subtract")?;
    let mut n = outer.clone();
    for h in a.sketches(1)? {
        let h = closed(&h, "subtract")?;
        if !h.prof.holes.is_empty() { return fail("E_SKETCH", "subtract: a hole must not have holes of its own"); }
        if (h.prof.o, h.prof.x, h.prof.y) != (outer.prof.o, outer.prof.x, outer.prof.y) {
            return fail("E_SKETCH", format!("subtract: a hole lies in another plane or origin ({:?} vs {:?}); give it the same `on` and `origin` as the outer sketch", h.prof.o, outer.prof.o));
        }
        n.prof.holes.push(h.prof.outer.clone());
    }
    Ok(Value::Sketch(Arc::new(n)))
}

fn solid(r: Result<Body, brep::make::MakeError>) -> R { r.map(|b| Value::Solid(Arc::new(b))).or_else(|e| fail("E_MAKE", e.to_string())) }
/// Extrude along the plane normal (or `dir`) by `h`; a negative `h` goes the other way.
pub fn op_extrude(a: &Args) -> R {
    let s = closed(a.sketch(0)?, "extrude")?;
    let (h, dir) = (a.num(1)?, a.vec3(2)?);
    if h == 0.0 || !h.is_finite() { return fail("E_PARAM", format!("`h` must be non-zero, got {h}")); }
    let d = if norm(dir) > 0.0 { unit(dir) } else { cross(s.prof.x, s.prof.y) };
    solid(extrude(&s.prof, mulv(d, h)))
}
/// Revolve about the line through `axis_origin` along `axis_dir` (both in world coordinates, the line in the sketch plane).
pub fn op_revolve(a: &Args) -> R {
    let s = closed(a.sketch(0)?, "revolve")?;
    solid(revolve(&s.prof, a.vec3(2)?, a.vec3(1)?, a.num(3)?))
}

/// Signed area of a ring (counter-clockwise positive): shoelace over the vertices plus, per arc, the circular
/// segment r^2/2 (theta - sin theta) with the signed sweep theta (exact; a full circle is the one-arc loop).
fn ring_area(r: &Ring) -> f64 {
    let mut p = r.start;
    let mut sum = 0.0;
    for s in &r.segs {
        let q = seg_end(s);
        sum += (p[0] * q[1] - q[0] * p[1]) / 2.0;
        if let Seg::Arc { center: c, ccw, .. } = *s {
            let (u, v) = ([p[0] - c[0], p[1] - c[1]], [q[0] - c[0], q[1] - c[1]]);
            let (cr, dt) = (u[0] * v[1] - u[1] * v[0], u[0] * v[0] + u[1] * v[1]);
            let r2 = u[0].hypot(u[1]).powi(2);
            let mut ang = cr.atan2(dt);
            if dist(p, q) <= TOL { ang = if ccw { 2.0 } else { -2.0 } * std::f64::consts::PI; }
            else if !ccw && ang > 0.0 { ang -= 2.0 * std::f64::consts::PI; }
            else if ccw && ang < 0.0 { ang += 2.0 * std::f64::consts::PI; }
            sum += r2 / 2.0 * (ang - ang.sin());
        }
        p = q;
    }
    sum
}
/// Enclosed area of a closed sketch: outer loop minus holes. An open path encloses nothing: 0.
pub fn area(s: &Sketch) -> f64 {
    if !s.closed { return 0.0; }
    ring_area(&s.prof.outer).abs() - s.prof.holes.iter().map(|h| ring_area(h).abs()).sum::<f64>()
}
/// Loops and segments (outer loop plus holes).
pub fn counts(s: &Sketch) -> (usize, usize) { (1 + s.prof.holes.len(), s.prof.outer.segs.len() + s.prof.holes.iter().map(|h| h.segs.len()).sum::<usize>()) }

/// Determinism digest: the construction data (bit-exact coordinates), no derived trigonometry.
pub fn digest(s: &Sketch) -> u64 {
    let w = |h: u64, x: f64| mix(h, x.to_bits());
    let ring = |h: u64, r: &Ring| r.segs.iter().fold(r.start.iter().fold(mix(h, r.segs.len() as u64), |h, &x| w(h, x)), |h, g| match *g {
        Seg::Line { end } => end.iter().fold(mix(h, 1), |h, &x| w(h, x)),
        Seg::Arc { end, center, ccw } => end.iter().chain(&center).fold(mix(h, 2 + ccw as u64), |h, &x| w(h, x)),
    });
    let h = [s.prof.o, s.prof.x, s.prof.y].iter().flatten().fold(mix(9, s.closed as u64), |h, &x| w(h, x));
    s.prof.holes.iter().fold(ring(h, &s.prof.outer), |h, r| ring(h, r))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn areas_are_closed_form() {
        let pi = std::f64::consts::PI;
        let c = Sketch { prof: Profile { o: [0.0; 3], x: [1.0, 0.0, 0.0], y: [0.0, 1.0, 0.0], outer: Ring::circle([1.0, 2.0], 3.0), holes: vec![Ring::circle([1.0, 2.0], 1.0)] }, closed: true };
        assert!((area(&c) - 8.0 * pi).abs() < 1e-12);
        let half = Ring { start: [1.0, 0.0], segs: vec![Seg::Arc { end: [-1.0, 0.0], center: [0.0, 0.0], ccw: true }, Seg::Line { end: [1.0, 0.0] }] };
        assert!((ring_area(&half) - pi / 2.0).abs() < 1e-12);
        let cw = Ring { start: [1.0, 0.0], segs: vec![Seg::Arc { end: [-1.0, 0.0], center: [0.0, 0.0], ccw: false }, Seg::Line { end: [1.0, 0.0] }] };
        assert!((ring_area(&cw) + pi / 2.0).abs() < 1e-12);
    }
}
