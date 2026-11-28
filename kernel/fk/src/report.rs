//! JSON report: what the evaluation produced, in the form an LLM (or any caller) can check and repair against.
//! The serializer is hand-written (no serde).
use crate::diag::{Diag, Lines, Span};
use crate::eval::Evaluation;
use crate::graph::{Arg, Graph, Item, NodeOp};
use crate::ops;
use crate::units::Dim;
use crate::value::{Kind, Value};

pub enum Json { Null, Bool(bool), Num(f64), Str(String), Arr(Vec<Json>), Obj(Vec<(String, Json)>) }
impl Json {
    pub fn obj(fields: Vec<(&str, Json)>) -> Json { Json::Obj(fields.into_iter().map(|(k, v)| (k.to_string(), v)).collect()) }
    pub fn str(s: impl Into<String>) -> Json { Json::Str(s.into()) }
    /// Member of an object.
    pub fn get(&self, key: &str) -> Option<&Json> { if let Json::Obj(f) = self { f.iter().find(|(k, _)| k == key).map(|(_, v)| v) } else { None } }
    /// Compact JSON when `pretty` is false; otherwise objects are indented and scalar arrays stay on one line.
    pub fn render(&self, pretty: bool) -> String { let mut s = String::new(); self.write(&mut s, pretty.then_some(0)); s }
    fn write(&self, o: &mut String, ind: Option<usize>) {
        match self {
            Json::Null => o.push_str("null"),
            Json::Bool(b) => o.push_str(if *b { "true" } else { "false" }),
            Json::Num(x) => if x.is_finite() { o.push_str(&format!("{x}")) } else { o.push_str("null") },
            Json::Str(s) => {
                o.push('"');
                for c in s.chars() {
                    match c { '"' => o.push_str("\\\""), '\\' => o.push_str("\\\\"), '\n' => o.push_str("\\n"), '\t' => o.push_str("\\t"), c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)), c => o.push(c) }
                }
                o.push('"');
            }
            Json::Arr(v) => {
                let flat = v.iter().all(|x| !matches!(x, Json::Arr(_) | Json::Obj(_)));
                o.push('[');
                for (i, x) in v.iter().enumerate() {
                    if i > 0 { o.push(','); if ind.is_some() && flat { o.push(' '); } }
                    if let (Some(n), false) = (ind, flat) { o.push('\n'); o.push_str(&" ".repeat(2 * n + 2)); }
                    x.write(o, if flat { None } else { ind.map(|n| n + 1) });
                }
                if let (Some(n), false, false) = (ind, flat, v.is_empty()) { o.push('\n'); o.push_str(&" ".repeat(2 * n)); }
                o.push(']');
            }
            Json::Obj(f) => {
                o.push('{');
                for (i, (k, x)) in f.iter().enumerate() {
                    if i > 0 { o.push(','); }
                    if let Some(n) = ind { o.push('\n'); o.push_str(&" ".repeat(2 * n + 2)); }
                    Json::Str(k.clone()).write(o, None);
                    o.push(':');
                    if ind.is_some() { o.push(' '); }
                    x.write(o, ind.map(|n| n + 1));
                }
                if let (Some(n), false) = (ind, f.is_empty()) { o.push('\n'); o.push_str(&" ".repeat(2 * n)); }
                o.push('}');
            }
        }
    }
}

/// Wall times of the phases, in ms.
#[derive(Clone, Copy, Default)]
pub struct Timings { pub parse_ms: f64, pub lower_ms: f64, pub eval_ms: f64 }

fn num(x: f64) -> Json { Json::Num(x) }
fn kind_name(v: &Value) -> String { match v { Value::Err(_) => "error".into(), v => v.kind().to_string() } }

/// Value as plain JSON (solids, meshes and sketches by name only; selections by size).
fn plain(v: &Value) -> Json {
    match v {
        Value::Num(x) => num(*x), Value::Bool(b) => Json::Bool(*b), Value::Str(s) => Json::str(&**s),
        Value::List(l) => Json::Arr(l.iter().map(plain).collect()),
        Value::Solid(_) => Json::str("solid"), Value::Mesh(_) => Json::str("mesh"), Value::Edges(e) => Json::obj(vec![("edges", num(e.edges.len() as f64))]),
        Value::Faces(f) => Json::obj(vec![("faces", num(f.faces.len() as f64))]), Value::Sketch(_) => Json::str("sketch"), Value::Err(_) => Json::Null,
    }
}
/// `(fields, hash)` describing a binding's value: its plain value, or metrics (from the probe nodes) for solids/meshes.
fn describe(v: &Value, probes: &[(&'static str, Arg)], ev: &Evaluation) -> (Vec<(&'static str, Json)>, u64) {
    let hash = |h0: u64| probes.iter().fold(h0, |h, (_, a)| kcore::mix(h, ops::digest(&ev.arg(a))));
    match v {
        Value::Solid(_) => {
            let mut met = vec![];
            let mut valid = Json::Null;
            for (n, a) in probes {
                let pv = ev.arg(a);
                match (&*pv, *n) {
                    (Value::Err(e), _) if !e.poisoned => met.push((n.to_string(), Json::obj(vec![("error", Json::str(&e.message))]))),
                    (Value::Err(_), _) => {}
                    (v, "valid") => valid = plain(v),
                    (v, n) => met.push((n.to_string(), plain(v))),
                }
            }
            (vec![("metrics", Json::Obj(met)), ("valid", valid)], hash(ops::digest(v)))
        }
        Value::Mesh(m) => (vec![("metrics", Json::obj(vec![("triangles", num(m.triangles as f64)), ("volume", num(m.volume)), ("closed", Json::Bool(m.closed())), ("open_edges", num(m.open_edges as f64)), ("nonmanifold_edges", num(m.nonmanifold as f64))]))], ops::digest(v)),
        Value::Sketch(s) => {
            let (loops, segments) = crate::sketch::counts(s);
            let mut m = vec![("loops", num(loops as f64)), ("segments", num(segments as f64)), ("closed", Json::Bool(s.closed))];
            if s.closed { m.push(("area", num(crate::sketch::area(s)))); }
            m.push(("normal", plain(&Value::List(brep::geom::cross(s.prof.x, s.prof.y).iter().map(|x| Value::Num(*x)).collect()))));
            (vec![("metrics", Json::obj(m))], ops::digest(v))
        }
        v => (vec![("value", plain(v))], ops::digest(v)),
    }
}

type Binding<'a> = (&'a str, Span, &'a Arg, &'a [(&'static str, Arg)], bool);
/// Every let and export in source order (the name is empty for exports).
fn bindings(g: &Graph) -> impl Iterator<Item = Binding<'_>> {
    g.items.iter().filter_map(|i| match i { Item::Let { name, span, arg, probes } => Some((name.as_str(), *span, arg, probes.as_slice(), true)), Item::Export { span, arg, probes } => Some(("", *span, arg, probes.as_slice(), false)), _ => None })
}

/// Digest of every let/export result in source order: the determinism fingerprint of an evaluation.
pub fn hashes(g: &Graph, ev: &Evaluation) -> Vec<u64> { bindings(g).map(|(_, _, a, p, _)| describe(&ev.arg(a), p, ev).1).collect() }

fn diag_json(d: &Diag, lines: &Lines) -> Json {
    let (line, col) = lines.pos(d.span.lo as usize);
    Json::obj(vec![
        ("code", Json::str(d.code)), ("message", Json::str(&d.message)), ("span", Json::str(lines.range(d.span))),
        ("line", num(line as f64)), ("col", num(col as f64)), ("source", Json::str(lines.text(line))),
        ("hint", d.hint.as_ref().map_or(Json::Null, |h| Json::str(h))),
    ])
}

/// Build the full report. `diags` are the parse/lowering diagnostics; evaluation failures and failed asserts are added.
pub fn report(src: &str, g: &Graph, ev: &Evaluation, diags: &[Diag], t: Timings, workers: usize) -> Json {
    let lines = Lines::new(src);
    let mut all: Vec<Diag> = diags.to_vec();
    for (i, n) in g.nodes.iter().enumerate() {
        if let Value::Err(f) = &*ev.values[i] { if !f.poisoned { all.push(Diag::new(f.code, f.message.clone(), n.span)); } }
    }
    let ref_of = |a: &Arg| -> (Json, Json, Json, Json) {
        match a {
            Arg::Const(..) => (Json::Null, num(0.0), Json::Bool(false), Json::str("const")),
            Arg::Node(i) => (Json::str(format!("{:032x}", g.nodes[*i].key)), num(ev.ms[*i]), Json::Bool(ev.cached[*i]), Json::Null),
        }
    };
    let (mut bs, mut es, mut asserts) = (vec![], vec![], vec![]);
    for (name, span, arg, probes, is_let) in bindings(g) {
        let v = ev.arg(arg);
        let (key, ms, cached, _) = ref_of(arg);
        let mut f: Vec<(&str, Json)> = vec![];
        if is_let { f.push(("name", Json::str(name))); }
        f.extend([("kind", Json::str(kind_name(&v)))]);
        // the static dimension of a number (volume, length, ...), when it has one
        if let Kind::Num(d) = g.kind(arg) { if d != Dim::NONE { f.push(("unit", Json::str(d.name()))); } }
        f.push(("span", Json::str(lines.range(span))));
        match &*v {
            Value::Err(e) => f.push(("error", Json::obj(vec![("code", Json::str(e.code)), ("message", Json::str(&e.message)), ("poisoned", Json::Bool(e.poisoned))]))),
            v => { let (d, h) = describe(v, probes, ev); f.extend(d); f.push(("hash", Json::str(format!("{h:016x}")))); }
        }
        f.extend([("key", key), ("ms", ms), ("cached", cached)]);
        (if is_let { &mut bs } else { &mut es }).push(Json::obj(f));
    }
    for it in &g.items {
        let Item::Assert { span, cond, approx } = it else { continue };
        let pass = matches!(&*ev.arg(cond), Value::Bool(true));
        let mut f = vec![("span", Json::str(lines.range(*span))), ("pass", Json::Bool(pass))];
        if let Some([a, w, tol]) = approx {
            let (va, vw, vt) = (ev.arg(a), ev.arg(w), ev.arg(tol));
            if let (Value::List(_), Value::List(_), Value::Num(tl)) = (&*va, &*vw, &*vt) {
                f.extend([("actual", plain(&va)), ("expected", plain(&vw)), ("tol", num(*tl))]);
                if !pass { all.push(Diag::new("E_ASSERT", format!("assert failed: actual {} differs from {} by more than {tl} in some element", plain(&va).render(false), plain(&vw).render(false)), *span)); }
            } else if let (Value::Num(a), Value::Num(w), Value::Num(tl)) = (&*va, &*vw, &*vt) {
                f.extend([("actual", num(*a)), ("expected", num(*w)), ("tol", num(*tl)), ("delta", num(a - w))]);
                if !pass { all.push(Diag::new("E_ASSERT", format!("assert failed: actual {a} differs from {w} by {} (tolerance {tl})", a - w), *span).hint("fix the model or the expected value")); }
            } else if let Value::Err(e) = &*va {
                // the failure is reported once, at its root; here the assert is only marked as blocked
                if !e.poisoned { f.push(("error", Json::str(&e.message))); }
                f.push(("blocked", Json::Bool(true)));
            }
        } else if !pass {
            let cv = ev.arg(cond);
            let msg = match (&*cv, cond) {
                // an input failed: its own diagnostic is the root cause, reported once; the assert is only marked as blocked
                (Value::Err(_), _) => { asserts.push(Json::obj({ f.push(("blocked", Json::Bool(true))); f })); continue; }
                // a comparison: show both sides
                (_, Arg::Node(i)) if matches!(g.nodes[*i].op, NodeOp::Bin(_)) => {
                    let n = &g.nodes[*i];
                    let side = |k: usize| plain(&ev.arg(&n.args[k])).render(false);
                    f.extend([("left", plain(&ev.arg(&n.args[0]))), ("right", plain(&ev.arg(&n.args[1])))]);
                    format!("assert failed: {} {} {} is false", side(0), n.op.name(), side(1))
                }
                _ => "assert failed: the condition is false".to_string(),
            };
            all.push(Diag::new("E_ASSERT", msg, *span));
        }
        asserts.push(Json::obj(f));
    }
    all.sort_by_key(|d| (d.span.lo, d.span.hi));
    Json::obj(vec![
        ("ok", Json::Bool(all.is_empty())),
        ("bindings", Json::Arr(bs)), ("exports", Json::Arr(es)), ("asserts", Json::Arr(asserts)),
        ("diagnostics", Json::Arr(all.iter().map(|d| diag_json(d, &lines)).collect())),
        ("stats", Json::obj(vec![
            ("nodes", num(g.nodes.len() as f64)), ("computed", num(ev.computed as f64)), ("reused", num(ev.reused as f64)), ("workers", num(workers as f64)),
            ("parse_ms", num(t.parse_ms)), ("lower_ms", num(t.lower_ms)), ("eval_ms", num(t.eval_ms)),
        ])),
    ])
}
