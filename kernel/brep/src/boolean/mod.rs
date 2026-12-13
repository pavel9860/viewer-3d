//! Boolean operations on bodies: union, intersection, difference.
//!
//! 1. All bodies (the first, then the tools) are merged into one working body (ids offset).
//! 2. Face pairs of different bodies whose boxes overlap (sweep over the sorted boxes), in parallel: SSI curves
//!    restricted to both faces, with exact points (edge curve ∩ other surface) where they cross or touch either
//!    face's edges. Closed-form curves (lines, conics) stay exact curves; only their sampling is coarse.
//!    Faces on one surface (coincident planes, same sphere, cylinder, cone, torus) have no intersection curves: each
//!    face's boundary edges, restricted to the other face, are the cuts (`imprint`).
//! 3. Vertices of different bodies at one point are one vertex; event points are welded; original edges are split at
//!    them (also where a piece runs along an edge, `along_events`); curve pieces become edges shared by the two
//!    faces (or are identified with an existing edge); edges on the same curve between the same vertices are one.
//! 4. Per face, in parallel: arrangement of its split boundary and its cuts in UV (half-edges) -> regions;
//!    each region is classified against every other body and kept by the operation: a region on another body's
//!    boundary (coincident faces) by the material on its two sides (`boundary_rule`), any other by its probe point.
//! 5. Kept regions become the faces of the result (the tools' reversed for a difference).
//!
//! The topology steps (events, arrangement, classification) work on polylines sampled at `TOPO_REL` of each
//! edge's extent: they decide sides, never distances, and every distance comes from the exact curves.
use crate::classify::{Side, Solid};
use crate::face_cache::FaceCache;
use crate::geom::*;
use crate::nurbs::{t_of, tess, Crv, PolyC};
use crate::par;
use crate::ssi::{intersect, solve_n, End, Kind, SAG as SSI_SAG};
use crate::ssi_analytic::Cut;
use crate::topo::*;
use crate::trim::{area, in_poly, seg_cross, seg_dist, topo_sag, Item, Trim, P2};
use std::collections::HashMap;
use std::f64::consts::PI;
use std::sync::Arc;

mod arrange;
mod contact;
mod events;
mod pass;
mod rules;
mod weld;
use pass::many;
#[cfg(test)]
use rules::{boundary_rule, keeps};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Op { Union, Intersection, Difference }

/// provenance op id of the edges a boolean creates (intersection curves, `src` 0); every other entity of the result
/// keeps the origin of the input entity it comes from (a piece of a split edge is that edge, a region of a face is
/// that face), so `Origin` always names the operation that created the geometry
pub const OP_BOOLEAN: u32 = 1;

/// UV distance below which a curve segment counts as touching a boundary segment
const TOUCH: f64 = 1e-4;
/// residual accepted for an edge/surface point
const ACC: f64 = 1e-9;
/// UV distance for points on a face boundary, and for arrangement nodes of the same vertex
const UV_ON: f64 = 1e-9;
const NODE: f64 = 1e-6;

/// side tolerance of the classification (distance from a body's boundary within which a point is on it)
const CLASSIFY_TOL: f64 = 1e3 * ACC;

#[derive(Default, Debug, Clone)]
pub struct Stats {
    pub pairs: usize,
    pub pieces: usize,
    pub cut_edges: usize,
    pub regions: usize,
    pub kept: usize,
    /// cut ends that meet nothing in the arrangement (must be 0)
    pub dangling: usize,
    /// regions on another body's boundary that the boundary rule cannot decide (a point just off the face is on a boundary too)
    pub on: usize,
}

/// boolean of two closed bodies
pub fn boolean(a: &Body, b: &Body, op: Op, workers: usize) -> (Body, Stats) { boolean_many(a, &[b], op, workers) }
/// `boolean` reusing the face data of `cache` (pass the same cache along a sequence of operations)
pub fn boolean_with(a: &Body, b: &Body, op: Op, workers: usize, cache: &FaceCache) -> (Body, Stats) { boolean_many_with(a, &[b], op, workers, cache) }

/// `a` − (⋃ tools) for a difference, ⋃ of all bodies for a union, ⋂ of all for an intersection. Every face pair of
/// different bodies is intersected once, every face gets one arrangement, every region is classified against every
/// other body (bodies far from the probe are rejected by their boxes). A face of body k is kept when its region is
/// outside all other bodies (union), inside all (intersection), or for a difference: a face of `a` outside all tools,
/// a face of a tool inside `a` and outside the other tools (reversed).
///
/// Curves of three bodies meet in points that no pair of faces knows about, so in one pass no two of the bodies
/// that are cut against each other may overlap: tools whose boxes overlap are united first (a difference), bodies
/// whose boxes overlap likewise (a union), and an intersection of several bodies is the fold of the pairwise ones.
pub fn boolean_many(a: &Body, tools: &[&Body], op: Op, workers: usize) -> (Body, Stats) { boolean_many_with(a, tools, op, workers, &FaceCache::none()) }
/// `boolean_many` reusing the face data of `cache` (see `face_cache`); the result does not depend on the cache
pub fn boolean_many_with(a: &Body, tools: &[&Body], op: Op, workers: usize, cache: &FaceCache) -> (Body, Stats) {
    cache.begin();
    let r = if op == Op::Intersection && tools.len() > 1 {
        tools.iter().fold((a.clone(), Stats::default()), |(acc, _), t| many(&acc, &[t], op, workers, false, cache))
    } else { many(a, tools, op, workers, true, cache) };
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::make::{block, cylinder};
    const X: V = [1.0, 0.0, 0.0];
    const Y: V = [0.0, 1.0, 0.0];
    const Z: V = [0.0, 0.0, 1.0];
    const O: V = [0.0; 3];

    fn run(name: &str, a: Body, b: Body, op: Op, want: f64, nonmanifold: usize) {
        let t0 = crate::clock::Instant::now();
        let (r, st) = boolean(&a, &b, op, 4);
        let faces: Vec<Id<Face>> = r.faces.ids().collect();
        let (v, bad) = crate::mesh::volume(&r, &faces);
        let rep = crate::check::check(&r, 5, 4);
        let rel = (v - want).abs() / want;
        eprintln!("{name:<40} {} | volume {v:.6} vs {want:.6} (rel {rel:.1e}) | {st:?} | {rep:?} | {:.0} ms", r.stats(), t0.elapsed().as_secs_f64() * 1e3);
        assert_eq!(st.dangling, 0, "{name}: dangling cut ends");
        assert_eq!(st.on, 0, "{name}: unclassified regions");
        assert_eq!(bad, 0, "{name}: triangulation lost area");
        assert_eq!(rep.violations(), 0, "{name}: checker {rep:?}");
        assert_eq!(rep.nonmanifold, nonmanifold, "{name}: non-manifold edges");
        assert!(rel < 1e-4, "{name}: volume {v} vs {want}");
    }
    /// the boundary rule (regions on other bodies' boundaries) agrees with the single-probe rule on regions that are on
    /// no other body's boundary: every operation, number of bodies, own body and combination of containing bodies
    #[test] fn boundary_rule_agrees_with_the_probe_rule_on_generic_regions() {
        for op in [Op::Union, Op::Intersection, Op::Difference] {
            for nb in 2..=4usize {
                for own in 0..nb {
                    for mask in 0..1u32 << nb {
                        let inside: Vec<bool> = (0..nb).map(|j| mask >> j & 1 == 1).collect();
                        let probe = (0..nb).filter(|&j| j != own).all(|j| keeps(op, own, j, inside[j])).then_some(op == Op::Difference && own > 0);
                        let (minus, plus): (Vec<bool>, Vec<bool>) = (0..nb).map(|j| if j == own { (true, false) } else { (inside[j], inside[j]) }).unzip();
                        assert_eq!(boundary_rule(op, &minus, &plus), probe, "{op:?} bodies {nb} own {own} inside {inside:?}");
                    }
                }
            }
        }
    }
    #[test] fn s1_disjoint_union() { run("S1 cube U far cube", block(O, [1.0; 3]), block([10.0, 0.0, 0.0], [1.0; 3]), Op::Union, 16.0, 0) }
    #[test] fn s2_cylinder_alone() { run("S2 cylinder U far cube", cylinder(O, 0.5, 2.0, X, Y, Z), block([10.0, 0.0, 0.0], [1.0; 3]), Op::Union, 8.0 + PI, 0) }
    #[test] fn b1_through_hole() { run("B1 cube - cylinder r0.5", block(O, [1.0; 3]), cylinder(O, 0.5, 2.0, X, Y, Z), Op::Difference, 8.0 - PI * 0.5, 0) }
    #[test] fn b2_offset_cubes() { run("B2 cube U offset cube", block(O, [1.0; 3]), block([0.5; 3], [1.0; 3]), Op::Union, 16.0 - 1.5f64.powi(3), 0) }
    #[test] fn b3_steinmetz() { run("B3 cyl ^ cyl (Steinmetz)", cylinder(O, 1.0, 2.0, X, Y, Z), cylinder(O, 1.0, 2.0, Y, Z, X), Op::Intersection, 16.0 / 3.0, 0) }
    #[test] fn b4_tangent_hole() { run("B4 cube - cylinder r1 (tangent)", block(O, [1.0; 3]), cylinder(O, 1.0, 2.0, X, Y, Z), Op::Difference, 8.0 - 2.0 * PI, 4) }
    #[test] fn b5_axis_on_face() { run("B5 cube ^ cylinder on face x=1", block(O, [1.0; 3]), cylinder(X, 0.8, 2.0, X, Y, Z), Op::Intersection, PI * 0.64, 0) }
}
