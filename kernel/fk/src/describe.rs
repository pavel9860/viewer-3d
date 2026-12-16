//! Geometry as text for a reader without images (an LLM): what the part is, by feature, and exact plane sections.
//!
//! `describe` groups the faces of a solid by their analytic surface (faces on the same plane, the same cylinder, ...
//! are one feature, however the kernel split them) and states each feature by what it means to a designer:
//! - planes: outward normal, offset, extent, area, number of openings (inner loops);
//! - cylinders, cones, spheres, tori: concave (hole, pocket wall, inside fillet) or convex (boss, outside fillet),
//!   axis, radius, the position of the axis, the extent along it, the angle it sweeps (360 = full), and for full
//!   concave cylinders how each end is closed (open into a face, or a floor: blind);
//! - other surfaces: count and area.
//!
//! `section` cuts the solid with a plane and lists the contours on it: lines and arcs with exact end points, centres
//! and radii, the area of each loop, outer or hole. It uses the boolean (intersection with a half-space block), so the
//! contours are the kernel's own intersection curves.
use crate::ops::{bbox_of, fail, volume_of, R};
use brep::geom::*;
use brep::topo::{Body, Edge, Face, Id};

/// number with at most 4 decimals and no "-0"
fn f(x: f64) -> String {
    let r = (x * 1e4).round() / 1e4;
    format!("{}", if r == 0.0 { 0.0 } else { r })
}
fn fv(v: V) -> String { format!("({}, {}, {})", f(v[0]), f(v[1]), f(v[2])) }
/// unit vector named by its axis when it is one ("+z"), else its components
fn dir(v: V) -> String {
    for (k, n) in ["x", "y", "z"].iter().enumerate() {
        if (v[k].abs() - 1.0).abs() < 1e-9 { return format!("{}{}", if v[k] > 0.0 { "+" } else { "-" }, n); }
    }
    fv(v)
}
/// axis direction with a canonical sign (first nonzero component positive)
fn canon(a: V) -> V {
    let s = a.iter().find(|x| x.abs() > 1e-12).map_or(1.0, |x| x.signum());
    mulv(unit(a), s)
}

/// points along each boundary edge of a face, in order along the edge (16 steps per edge)
fn boundary(b: &Body, f: Id<Face>) -> Vec<Vec<V>> {
    b.face_loops(f).into_iter().flatten().filter_map(|(e, _)| {
        let ed = b.edges.get(e);
        let c = ed.curve.as_deref()?;
        Some((0..=16).map(|i| c.point(ed.t[0] + (ed.t[1] - ed.t[0]) * i as f64 / 16.0)).collect())
    }).collect()
}
/// outward unit normal of a face at a point on it
fn outward(fc: &Face, p: V) -> V {
    let [u, v] = fc.surface.uv_of(p);
    let d = fc.surface.ev(u, v);
    let n = unit(cross(d.u, d.v));
    if fc.sense { n } else { mulv(n, -1.0) }
}
/// concave (material outside the surface's centre side): the outward normal at `p` points towards `centre`
fn concave(fc: &Face, p: V, centre: V) -> bool { dot(outward(fc, p), sub(p, centre)) < 0.0 }

/// angle swept around an axis by a set of boundary edges, each given by its angles in order along the edge: every
/// edge covers the interval it runs through (unwrapped), and the sweep is the union of the intervals on the circle
fn sweep_deg(edges: &[Vec<f64>]) -> f64 {
    use std::f64::consts::{PI, TAU};
    let mut iv: Vec<(f64, f64)> = vec![];
    for a in edges {
        let Some(&a0) = a.first() else { continue };
        let (mut lo, mut hi, mut cur) = (a0, a0, a0);
        for w in a.windows(2) { cur += (w[1] - w[0] + PI).rem_euclid(TAU) - PI; lo = lo.min(cur); hi = hi.max(cur); }
        if hi - lo >= TAU - 1e-9 { return 360.0; }
        let s = lo.rem_euclid(TAU);
        let e = s + (hi - lo);
        if e > TAU { iv.push((s, TAU)); iv.push((0.0, e - TAU)); } else { iv.push((s, e)); }
    }
    iv.sort_by(|x, y| x.0.total_cmp(&y.0));
    let (mut total, mut end) = (0.0, f64::MIN);
    for (s, e) in iv { if e > end { total += e - s.max(end); end = e; } }
    let d = total.to_degrees();
    if d > 360.0 - 1e-6 { 360.0 } else { (d * 10.0).round() / 10.0 }
}

struct Group { kind: &'static str, key: Vec<f64>, faces: Vec<Id<Face>>, surf: Analytic }

/// the analytic surfaces of a solid, faces on the same surface together
fn groups(b: &Body) -> (Vec<Group>, Vec<Id<Face>>) {
    let size = bbox_of(b).map(|bb| norm(sub(bb[1], bb[0]))).unwrap_or(1.0).max(1e-9);
    let tol = 1e-7 * size;
    let (mut gs, mut other): (Vec<Group>, Vec<Id<Face>>) = (vec![], vec![]);
    for f in b.shell_faces() {
        let fc = b.faces.get(f);
        let Some(s) = fc.surface.analytic() else { other.push(f); continue };
        // key: what identifies the surface (for a plane also the outward side, so a thin wall's two faces stay apart)
        let (kind, key) = match s {
            Analytic::Plane { o, n } => { let n = if fc.sense { n } else { mulv(n, -1.0) }; ("plane", vec![n[0], n[1], n[2], dot(o, n)]) }
            Analytic::Cylinder { o, axis, r } => { let a = canon(axis); let c = sub(o, mulv(a, dot(o, a))); ("cylinder", vec![a[0], a[1], a[2], c[0], c[1], c[2], r]) }
            Analytic::Cone { apex, axis, half_angle } => { let a = canon(axis); ("cone", vec![a[0], a[1], a[2], apex[0], apex[1], apex[2], half_angle]) }
            Analytic::Sphere { c, r } => ("sphere", vec![c[0], c[1], c[2], r]),
            Analytic::Torus { c, axis, big, r } => { let a = canon(axis); ("torus", vec![a[0], a[1], a[2], c[0], c[1], c[2], big, r]) }
        };
        let lim = |i: usize| if i < 3 || (kind == "cone" && i == 6) { 1e-9 } else { tol };
        let same = |g: &Group| g.kind == kind && g.key.iter().zip(&key).enumerate().all(|(i, (x, y))| (x - y).abs() <= lim(i));
        match gs.iter_mut().find(|g| same(g)) { Some(g) => g.faces.push(f), None => gs.push(Group { kind, key, faces: vec![f], surf: s }) }
    }
    (gs, other)
}

/// faces that use an edge
fn edge_faces(b: &Body) -> std::collections::HashMap<usize, Vec<Id<Face>>> {
    let mut m: std::collections::HashMap<usize, Vec<Id<Face>>> = Default::default();
    for f in b.shell_faces() { for lp in b.face_loops(f) { for (e, _) in lp { m.entry(e.ix()).or_default().push(f); } } }
    m
}

/// how one end of a full concave cylinder (a hole) is closed: the faces met along the boundary edges at that end
fn hole_end(b: &Body, g: &Group, a: V, at: f64, ef: &std::collections::HashMap<usize, Vec<Id<Face>>>, tol: f64) -> String {
    let mut met: Vec<Id<Face>> = vec![];
    for &f in &g.faces {
        for lp in b.face_loops(f) {
            for (e, _) in lp {
                let ed: &Edge = b.edges.get(e);
                let Some(c) = ed.curve.as_deref() else { continue };
                let on_end = (0..=4).all(|i| (dot(c.point(ed.t[0] + (ed.t[1] - ed.t[0]) * i as f64 / 4.0), a) - at).abs() <= tol);
                if !on_end { continue; }
                for &o in ef.get(&e.ix()).into_iter().flatten() { if !g.faces.contains(&o) && !met.contains(&o) { met.push(o); } }
            }
        }
    }
    if met.is_empty() { return "free".into(); }
    // a floor: the faces met (however the kernel split them) are bounded only by this end and by each other
    let inside = |e: usize| ef.get(&e).is_some_and(|fs| fs.iter().all(|x| g.faces.contains(x) || met.contains(x)));
    let closed = met.iter().all(|&o| b.face_loops(o).iter().flatten().all(|(e, _)| inside(e.ix())));
    let mut kinds: Vec<&str> = met.iter().map(|&o| match b.faces.get(o).surface.analytic() { Some(Analytic::Plane { .. }) => "plane", Some(Analytic::Cone { .. }) => "cone", Some(Analytic::Sphere { .. }) => "sphere", Some(Analytic::Torus { .. }) => "torus", Some(Analytic::Cylinder { .. }) => "cylinder", None => "free-form" }).collect();
    kinds.sort();
    kinds.dedup();
    format!("{} {}", if closed { "closed by a floor:" } else { "opens into" }, kinds.join(" and "))
}

/// one feature line: its text, what makes it the same feature elsewhere (`sig`), and where it is (`c`: the middle of
/// the axis for round features, the centre of the boundary for planes)
struct Feat { text: String, sig: String, c: V }

/// Features with the same signature placed in a pattern become one line: a circular pattern (centres at one radius
/// and height about an axis, in equal angular steps, possibly several features per step), a grid or a row (equal
/// steps along x, y, z). Anything else stays one line per feature. Returns (features covered, line), sorted.
fn compact(feats: Vec<Feat>, axes: &[(V, V)], tol: f64) -> Vec<(usize, String)> {
    let mut groups: Vec<Vec<Feat>> = vec![];
    for x in feats { match groups.iter_mut().find(|g| g[0].sig == x.sig) { Some(g) => g.push(x), None => groups.push(vec![x]) } }
    let mut out = vec![];
    for mut g in groups {
        g.sort_by(|a, b| a.text.cmp(&b.text));
        let n = g.len();
        // an evenly spaced circle first, then a grid, then a circle with several features per step
        let pattern = if n >= 3 { let c = circular(&g, axes, tol); match c { Some((1, t)) => Some(t), _ => grid(&g, tol).or(c.map(|x| x.1)) } } else { None };
        match pattern {
            Some(p) => out.push((n, format!("{n} x [{}] ({p}; the line shows one of them)", g[0].text))),
            None => out.extend(g.into_iter().map(|x| (1, x.text))),
        }
    }
    out.sort_by(|a, b| a.1.cmp(&b.1));
    out
}

/// a circular pattern of the centres about one of `axes` (or a coordinate axis through their mean): (features per
/// step, text)
fn circular(g: &[Feat], axes: &[(V, V)], tol: f64) -> Option<(usize, String)> {
    let n = g.len();
    let mean = mulv(g.iter().fold([0.0; 3], |a, x| addv(a, x.c)), 1.0 / n as f64);
    let coord: Vec<(V, V)> = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]].iter().map(|&a| (mean, a)).collect();
    for &(o, a) in axes.iter().chain(&coord) {
        let (u, w) = { let u = unit(cross(a, if a[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] })); (u, cross(a, u)) };
        let rad: Vec<(f64, f64, f64)> = g.iter().map(|x| { let d = sub(x.c, o); let h = dot(d, a); let r = sub(d, mulv(a, h)); (norm(r), h, dot(r, w).atan2(dot(r, u)).rem_euclid(std::f64::consts::TAU)) }).collect();
        let (r0, h0) = (rad[0].0, rad[0].1);
        if r0 <= 100.0 * tol || rad.iter().any(|x| (x.0 - r0).abs() > 100.0 * tol || (x.1 - h0).abs() > 100.0 * tol) { continue; }
        let mut ang: Vec<f64> = rad.iter().map(|x| x.2).collect();
        ang.sort_by(f64::total_cmp);
        let d: Vec<f64> = (0..n).map(|i| if i + 1 < n { ang[i + 1] - ang[i] } else { ang[0] + std::f64::consts::TAU - ang[n - 1] }).collect();
        // the smallest period of the steps: k features per step, n / k steps around the full circle
        let eq = |x: f64, y: f64| (x - y).abs() <= 1e-6;
        let Some(k) = (1..=n / 2).chain(std::iter::once(n)).find(|&k| n.is_multiple_of(k) && (0..n).all(|i| eq(d[i], d[(i + k) % n]))) else { continue };
        if k == n { continue; }
        let at = match dir(a).as_str() { "+x" => format!("(y, z) = ({}, {})", f(o[1]), f(o[2])), "+y" => format!("(x, z) = ({}, {})", f(o[0]), f(o[2])), "+z" => format!("(x, y) = ({}, {})", f(o[0]), f(o[1])), _ => format!("through {}", fv(o)) };
        return Some((k, format!("circular pattern about axis {} at {at}: {} steps of {}°, {} per step, centres at radius {}", dir(a), n / k, f(360.0 / (n / k) as f64), k, f(r0))));
    }
    None
}

/// a grid (or row) of the centres: equal steps along each coordinate that varies, every combination present
fn grid(g: &[Feat], tol: f64) -> Option<String> {
    let mut dims = vec![];
    for k in 0..3 {
        let mut v: Vec<f64> = g.iter().map(|x| x.c[k]).collect();
        v.sort_by(f64::total_cmp);
        v.dedup_by(|a, b| (*a - *b).abs() <= 100.0 * tol);
        if v.len() < 2 { continue; }
        let step = v[1] - v[0];
        if v.windows(2).any(|w| (w[1] - w[0] - step).abs() > 100.0 * tol) { return None; }
        dims.push(format!("{}: {} at spacing {} from {}", ["x", "y", "z"][k], v.len(), f(step), f(v[0])));
    }
    let cells: usize = dims.iter().map(|d| d.split(' ').nth(1).and_then(|n| n.parse::<usize>().ok()).unwrap_or(1)).product();
    (cells == g.len() && !dims.is_empty()).then(|| format!("grid: {}", dims.join("; ")))
}

/// Text description of a solid by feature (see the module comment).
pub fn describe(b: &Body) -> R<String> {
    let bb = bbox_of(b)?;
    let size = norm(sub(bb[1], bb[0])).max(1e-9);
    let tol = 1e-6 * size;
    let mut out = format!("solid: volume {}, bbox {} .. {}, size {}\n", f(volume_of(b)?), fv(bb[0]), fv(bb[1]), fv(sub(bb[1], bb[0])));
    let (gs, other) = groups(b);
    let ef = edge_faces(b);
    let mut planes: Vec<Feat> = vec![];
    let mut round: Vec<Feat> = vec![];
    for g in &gs {
        let edges: Vec<Vec<V>> = g.faces.iter().flat_map(|&f| boundary(b, f)).collect();
        let pts: Vec<V> = edges.iter().flatten().copied().collect();
        let area = brep::mesh::area_of(b, &g.faces).0;
        let c = mulv(pts.iter().fold([0.0; 3], |a, p| addv(a, *p)), 1.0 / pts.len().max(1) as f64);
        match g.surf {
            Analytic::Plane { .. } => {
                let n = [g.key[0], g.key[1], g.key[2]];
                let holes: usize = g.faces.iter().map(|&f| b.face_loops(f).len().saturating_sub(1)).sum();
                let at = match dir(n).as_str() { d if d.len() == 2 => format!("{} = {}", &d[1..], f(g.key[3] * if d.starts_with('-') { -1.0 } else { 1.0 })), _ => format!("offset {}", f(g.key[3])) };
                let (lo, hi) = pts.iter().fold(([f64::MAX; 3], [f64::MIN; 3]), |(l, h), p| ([0, 1, 2].map(|k| l[k].min(p[k])), [0, 1, 2].map(|k| h[k].max(p[k]))));
                let ext: Vec<String> = (0..3).filter(|&k| hi[k] - lo[k] > tol).map(|k| format!("{} {} .. {}", ["x", "y", "z"][k], f(lo[k]), f(hi[k]))).collect();
                let tail = format!("area {}{}{}", f(area), if g.faces.len() > 1 { format!(", {} pieces", g.faces.len()) } else { String::new() }, if holes > 0 { format!(", {holes} openings") } else { String::new() });
                planes.push(Feat { text: format!("plane, outward {}, at {}, spans {}: {tail}", dir(n), at, ext.join(", ")), sig: format!("plane|{}|{tail}", f(g.key[3].abs())), c });
            }
            Analytic::Cylinder { axis, r, .. } | Analytic::Torus { axis, r, .. } | Analytic::Cone { axis, half_angle: r, .. } => {
                let a = canon(axis);
                let base = [g.key[3], g.key[4], g.key[5]];
                let ts: Vec<f64> = pts.iter().map(|p| dot(*p, a)).collect();
                let (t0, t1) = ts.iter().fold((f64::MAX, f64::MIN), |(l, h), &t| (l.min(t), h.max(t)));
                let (u, w) = { let u = unit(cross(a, if a[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] })); (u, cross(a, u)) };
                let centre_at = |t: f64| match g.surf { Analytic::Cylinder { .. } => addv(sub(base, mulv(a, dot(base, a))), mulv(a, t)), _ => addv(base, mulv(a, t - dot(base, a))) };
                let ang: Vec<Vec<f64>> = edges.iter().map(|e| e.iter().map(|p| { let d = sub(*p, centre_at(dot(*p, a))); dot(d, w).atan2(dot(d, u)) }).collect()).collect();
                let sweep = sweep_deg(&ang);
                let mid = centre_at((t0 + t1) / 2.0);
                let p0 = pts[pts.len() / 2];
                let cav = concave(b.faces.get(g.faces[0]), p0, centre_at(dot(p0, a)));
                let at = match dir(a).as_str() { "+x" => format!("(y, z) = ({}, {})", f(mid[1]), f(mid[2])), "+y" => format!("(x, z) = ({}, {})", f(mid[0]), f(mid[2])), "+z" => format!("(x, y) = ({}, {})", f(mid[0]), f(mid[1])), _ => format!("through {}", fv(mid)) };
                let span = { let k = match dir(a).as_str() { "+x" => "x", "+y" => "y", "+z" => "z", _ => "t" }; format!("{k} {} .. {}", f(t0), f(t1)) };
                let text = match g.surf {
                    Analytic::Cylinder { .. } => {
                        let what = match (cav, sweep >= 360.0) { (true, true) => "hole", (true, false) => "concave cylinder (inside fillet or pocket wall)", (false, true) => "cylinder (boss or shaft)", (false, false) => "convex cylinder (outside fillet or rounded edge)" };
                        let mut s = format!("{what}: diameter {}, axis {}, at {}, {}, length {}", f(2.0 * r), dir(a), at, span, f(t1 - t0));
                        if sweep < 360.0 { s += &format!(", sweeps {}°", sweep); }
                        if cav && sweep >= 360.0 { s += &format!("; end {}: {}; end {}: {}", f(t0), hole_end(b, g, a, t0, &ef, tol), f(t1), hole_end(b, g, a, t1, &ef, tol)); }
                        s
                    }
                    Analytic::Torus { big, .. } => format!("{} torus (fillet around an axis): tube radius {}, ring radius {}, axis {}, at {}, {}{}", if cav { "concave" } else { "convex" }, f(r), f(big), dir(a), at, span, if sweep < 360.0 { format!(", sweeps {}°", sweep) } else { String::new() }),
                    _ => format!("{} cone: half angle {}°, axis {}, apex {}, {}{}", if cav { "concave" } else { "convex" }, f(r.to_degrees()), dir(a), fv(base), span, if sweep < 360.0 { format!(", sweeps {}°", sweep) } else { String::new() }),
                };
                // the same feature elsewhere: kind, size, extent along the axis, sweep, area (not where it is)
                let sig = format!("{:?}|{cav}|{}|{}|{}|{}", std::mem::discriminant(&g.surf), f(r), f(t1 - t0), sweep, f(area));
                round.push(Feat { text: format!("{text}; area {}", f(area)), sig, c: mid });
            }
            Analytic::Sphere { c, r } => {
                let p0 = pts.first().copied().unwrap_or(c);
                let cav = concave(b.faces.get(g.faces[0]), p0, c);
                round.push(Feat { text: format!("{} sphere: radius {}, centre {}; area {}", if cav { "concave" } else { "convex" }, f(r), fv(c), f(area)), sig: format!("sphere|{cav}|{}|{}", f(r), f(area)), c });
            }
        }
    }
    let axes: Vec<(V, V)> = gs.iter().filter_map(|g| match g.surf { Analytic::Cylinder { o, axis, .. } => Some((o, canon(axis))), _ => None }).collect();
    let (planes, round) = (compact(planes, &axes, tol), compact(round, &axes, tol));
    out += &format!("{} plane groups:\n", planes.iter().map(|x| x.0).sum::<usize>());
    for (_, p) in &planes { out += &format!("  {p}\n"); }
    out += &format!("{} curved features:\n", round.iter().map(|x| x.0).sum::<usize>());
    for (_, r) in &round { out += &format!("  {r}\n"); }
    if !other.is_empty() { out += &format!("{} faces on free-form surfaces (B-spline, extrusion, revolution, blend): area {}\n", other.len(), f(brep::mesh::area_of(b, &other).0)); }
    Ok(out)
}

/// one boundary curve of a section as text: a line from-to, or an arc (centre, radius, from-to), or a full circle
fn curve_text(e: &Edge, rev: bool, n: V) -> String {
    let Some(c) = e.curve.as_deref() else { return "?".into() };
    let (t0, t1) = if rev { (e.t[1], e.t[0]) } else { (e.t[0], e.t[1]) };
    let (p, q, m) = (c.point(t0), c.point(t1), c.point((t0 + t1) / 2.0));
    let chord = sub(q, p);
    // straight: the midpoint lies on the chord
    if norm(cross(sub(m, p), chord)) <= 1e-9 * norm(chord).max(1e-12) * norm(chord).max(1e-12) + 1e-12 && norm(chord) > 1e-12 {
        return format!("line {} -> {}", fv(p), fv(q));
    }
    // circle through p, m and a quarter point (exact for the kernel's conics)
    let k = c.point(t0 + (t1 - t0) * 0.25);
    let (a, bb) = (sub(k, p), sub(m, p));
    let w = cross(a, bb);
    let w2 = dot(w, w);
    if w2 < 1e-30 { return format!("curve {} -> {}", fv(p), fv(q)); }
    let ctr = addv(p, mulv(addv(mulv(cross(w, a), dot(bb, bb)), mulv(cross(bb, w), dot(a, a))), 0.5 / w2));
    let r = norm(sub(p, ctr));
    let full = norm(chord) < 1e-9 * r.max(1e-12);
    // arc angle by the sign of the turn about the plane normal
    let sweep = { let (a0, a1, am) = (sub(p, ctr), sub(q, ctr), sub(m, ctr)); let s = |u: V, v: V| dot(cross(u, v), n).atan2(dot(u, v)); let h = s(a0, am) + s(am, a1); h.to_degrees() };
    let on_circle = (0..=8).all(|i| (norm(sub(c.point(t0 + (t1 - t0) * i as f64 / 8.0), ctr)) - r).abs() <= 1e-7 * r.max(1.0));
    if !on_circle { return format!("curve {} -> {} (free-form)", fv(p), fv(q)); }
    if full { format!("circle centre {} radius {}", fv(ctr), f(r)) } else { format!("arc centre {} radius {} from {} to {} ({}°)", fv(ctr), f(r), fv(p), fv(q), f(sweep)) }
}

/// Contours of the solid on the plane `axis` (0, 1, 2 = x, y, z) = `at`, as text.
pub fn section(b: &Body, axis: usize, at: f64, workers: usize) -> R<String> {
    let bb = bbox_of(b)?;
    if !(bb[0][axis] < at && at < bb[1][axis]) { return fail("E_PARAM", format!("the plane {} = {} misses the solid ({} .. {})", ["x", "y", "z"][axis], f(at), f(bb[0][axis]), f(bb[1][axis]))); }
    // the half-space below the plane, as a block larger than the solid
    let pad = norm(sub(bb[1], bb[0])) + 1.0;
    let mut c = mulv(addv(bb[0], bb[1]), 0.5);
    let mut h = [pad; 3];
    let lo = bb[0][axis] - pad;
    c[axis] = (lo + at) / 2.0;
    h[axis] = (at - lo) / 2.0;
    let half = brep::make::block(c, h);
    let (cut, st) = brep::boolean::boolean(b, &half, brep::boolean::Op::Intersection, workers);
    if st.dangling > 0 || st.on > 0 { return fail("E_BOOLEAN", format!("section failed: {} dangling cut ends, {} unclassified regions", st.dangling, st.on)); }
    let mut n = [0.0; 3];
    n[axis] = 1.0;
    let mut out = format!("section {} = {}:\n", ["x", "y", "z"][axis], f(at));
    let mut total = 0.0;
    let mut regions = 0;
    for fid in cut.shell_faces() {
        let fc = cut.faces.get(fid);
        let Some(Analytic::Plane { o, n: pn }) = fc.surface.analytic() else { continue };
        let on = (dot(o, n) - at).abs() < 1e-9 * pad && norm(cross(pn, n)) < 1e-9 && dot(if fc.sense { pn } else { mulv(pn, -1.0) }, n) > 0.0;
        if !on { continue; }
        regions += 1;
        let area = brep::mesh::area_of(&cut, &[fid]).0;
        total += area;
        out += &format!("  region {regions}: area {}\n", f(area));
        for (i, lp) in cut.face_loops(fid).iter().enumerate() {
            out += &format!("    {} loop:\n", if i == 0 { "outer" } else { "hole" });
            for (e, s) in lp { out += &format!("      {}\n", curve_text(cut.edges.get(*e), !*s, n)); }
        }
    }
    if regions == 0 { out += "  empty\n"; }
    out += &format!("  total area {}\n", f(total));
    Ok(out)
}
