//! Lowering: syntax tree to a DAG of op nodes, with kind checking and constant folding.
//!
//! Everything that does not depend on a solid is computed here (arithmetic, ranges, comprehension bounds, pure math
//! ops, logic on constants), so the graph holds only real work. User functions are inlined at each call. A node key is the 128-bit hash of
//! (op name, argument count, per argument: constant bits or input key); equal sub-expressions get the same node.
use crate::diag::{nearest, Diag, Span};
use crate::lang::ast::{self, BinOp, Expr, ExprKind};
use crate::ops::{self, OpDef, OPS};
use crate::units::{Dim, UNIT_HINT};
use crate::value::{Hasher, Kind, Value};
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Clone, Debug)]
/// A constant carries its static kind (the dimension of a number is not part of the value).
pub enum Arg { Const(Arc<Value>, Kind), Node(usize) }
#[derive(Clone, Copy, Debug)]
/// `If` has arguments `[condition, then, else]`; the branch it does not take is never evaluated (see `Node::guards`).
pub enum NodeOp { Call(usize), Bin(BinOp), Neg, Not, List, Approx, If }
impl NodeOp {
    pub fn name(self) -> &'static str { match self { NodeOp::Call(i) => OPS[i].name, NodeOp::Bin(o) => o.symbol(), NodeOp::Neg => "neg", NodeOp::Not => "not", NodeOp::List => "list", NodeOp::Approx => "approx", NodeOp::If => "if" } }
}
/// `guards`: the node is only evaluated when every `(condition node, wanted value)` holds. Nodes lowered inside a branch
/// of a run-time `if` carry the branch's condition; the guards are part of the key, so a node used both inside and
/// outside a branch exists twice and the one outside is always evaluated.
pub struct Node { pub op: NodeOp, pub args: Vec<Arg>, pub kind: Kind, pub key: u128, pub span: Span, pub guards: Vec<(usize, bool)> }

/// What the document asks for, in source order.
pub enum Item {
    /// `probes`: the metrics nodes (faces, edges, volume, bbox, valid) of a solid result, shared with user calls
    Let { name: String, span: Span, arg: Arg, probes: Vec<(&'static str, Arg)> },
    Export { span: Span, arg: Arg, probes: Vec<(&'static str, Arg)> },
    /// `cond` is the verdict; for `a ~ want ± tol`, `approx` holds `[a, want, tol]`
    Assert { span: Span, cond: Arg, approx: Option<[Arg; 3]> },
}
#[derive(Default)]
pub struct Graph { pub nodes: Vec<Node>, pub items: Vec<Item> }
impl Graph {
    pub fn kind(&self, a: &Arg) -> Kind { match a { Arg::Const(_, k) => k.clone(), Arg::Node(i) => self.nodes[*i].kind.clone() } }
}

const MAX_RANGE: usize = 100_000;
const MAX_CALL_DEPTH: usize = 32;
const BUDGET: usize = 1_000_000;

enum Slot { Missing, Bad, Got(Arg) }
type FnDef<'a> = (&'a [(String, Span)], &'a Expr);
struct Lowerer<'a> {
    nodes: Vec<Node>,
    index: HashMap<u128, usize>,
    frames: Vec<HashMap<String, Option<Arg>>>,
    /// lookups see `frames[floor..]` and the global frame 0 (functions do not see their caller's locals)
    floor: usize,
    fns: HashMap<&'a str, FnDef<'a>>,
    diags: Vec<Diag>,
    budget: usize,
    depth: usize,
    /// inside the branch of a run-time `if` that is not taken (constant condition): errors of constant folding are not errors
    dead: usize,
    guards: Vec<(usize, bool)>,
}

/// Lower a program. Items with errors are dropped (their names stay bound to "failed" so uses do not cascade).
pub fn lower(p: &ast::Program) -> (Graph, Vec<Diag>) {
    let mut l = Lowerer { nodes: vec![], index: HashMap::new(), frames: vec![HashMap::new()], floor: 0, fns: HashMap::new(), diags: vec![], budget: BUDGET, depth: 0, dead: 0, guards: vec![] };
    l.frames[0].insert("pi".into(), Some(konst(Value::Num(std::f64::consts::PI))));
    let mut items = Vec::new();
    for it in &p.items { if let Some(i) = l.item(it) { items.push(i); } }
    (Graph { nodes: l.nodes, items }, l.diags)
}

fn konst(v: Value) -> Arg { let k = v.kind(); Arg::Const(Arc::new(v), k) }
fn konst_k(v: Value, k: Kind) -> Arg { Arg::Const(Arc::new(v), k) }

impl<'a> Lowerer<'a> {
    fn err<T>(&mut self, code: &'static str, msg: impl Into<String>, span: Span, hint: Option<String>) -> Option<T> {
        let mut d = Diag::new(code, msg, span);
        d.hint = hint;
        self.diags.push(d);
        None
    }
    fn kind(&self, a: &Arg) -> Kind { match a { Arg::Const(_, k) => k.clone(), Arg::Node(i) => self.nodes[*i].kind.clone() } }

    fn item(&mut self, it: &'a ast::Item) -> Option<Item> {
        match it {
            ast::Item::Let { name, value, span, .. } => {
                let a = self.expr(value);
                self.frames[0].insert(name.clone(), a.clone());
                let a = a?;
                let probes = self.probes(&a, *span);
                Some(Item::Let { name: name.clone(), span: *span, arg: a, probes })
            }
            ast::Item::Fn { name, name_span, params, body, .. } => {
                if find_fn(name, &self.fns) || ops::find_op(name).is_some() {
                    return self.err("E_REDEF", format!("`{name}` is already defined as a function"), *name_span, Some("pick another name".into()));
                }
                self.fns.insert(name, (params, body));
                None
            }
            ast::Item::Export { value, span } => {
                let a = self.expr(value)?;
                let probes = self.probes(&a, *span);
                Some(Item::Export { span: *span, arg: a, probes })
            }
            ast::Item::Assert { cond, approx: None, span } => {
                let c = self.expr(cond)?;
                if self.kind(&c) != Kind::Bool {
                    let k = self.kind(&c);
                    return self.err("E_TYPE", format!("assert needs a bool condition, got {k}"), cond.span, Some("compare with `<`, `==`, ... or write `assert x ~ target ± tolerance`".into()));
                }
                Some(Item::Assert { span: *span, cond: c, approx: None })
            }
            ast::Item::Assert { cond, approx: Some((want, tol)), span } => {
                let (a, w, t) = (self.expr(cond), self.expr(want), self.expr(tol));
                let (a, w, t) = (a?, w?, t?);
                let mut ks: Vec<Kind> = [&a, &w, &t].iter().map(|x| self.kind(x)).collect();
                // vectors (and lists of them) compare elementwise: `size(p) ~ [80, 50, 6] ± 1e-6`, `bbox(p) ~ [[0, 0, 0], [8, 5, 6]] ± 1e-6`
                while let (Kind::List(ea, n), Kind::List(ew, m)) = (&ks[0], &ks[1]) {
                    if n != m { return self.err("E_TYPE", format!("`~ ±` compares vectors of the same length, got {n} and {m}"), *span, None); }
                    let (ea, ew) = ((**ea).clone(), (**ew).clone());
                    ks[0] = ea; ks[1] = ew;
                }
                for (k, e) in ks.iter().zip([cond, want, tol]) {
                    if !matches!(k, Kind::Num(_)) { return self.err("E_TYPE", format!("`~ ±` compares numbers or vectors of numbers, got {k}"), e.span, Some("expected number".into())); }
                }
                if ks[0].unify(&ks[1]).and_then(|k| k.unify(&ks[2])).is_none() {
                    return self.err("E_UNIT", format!("`~ ±` compares quantities of different dimensions: {} ~ {} \u{b1} {}", ks[0], ks[1], ks[2]), *span, Some(UNIT_HINT.into()));
                }
                let c = self.fold_or_node(NodeOp::Approx, vec![a.clone(), w.clone(), t.clone()], Kind::Bool, *span)?;
                Some(Item::Assert { span: *span, cond: c, approx: Some([a, w, t]) })
            }
        }
    }

    /// Metrics nodes for a solid result; their keys equal those of `volume(x)` etc. written by the user.
    fn probes(&mut self, a: &Arg, span: Span) -> Vec<(&'static str, Arg)> {
        if self.kind(a) != Kind::Solid { return vec![]; }
        ["faces", "edges", "volume", "bbox", "valid"].iter().filter_map(|n| {
            let i = ops::find_op(n)?;
            let kind = (OPS[i].ret)(&[self.kind(a)]).ok()?;
            Some((*n, self.node(NodeOp::Call(i), vec![a.clone()], kind, span)))
        }).collect()
    }

    fn tick(&mut self, span: Span) -> bool {
        if self.budget == 0 { return false; }
        self.budget -= 1;
        if self.budget == 0 { self.diags.push(Diag::new("E_BUDGET", "document expands to too many operations", span).hint("reduce loop sizes or function nesting")); return false; }
        true
    }

    fn expr(&mut self, e: &'a Expr) -> Option<Arg> {
        if !self.tick(e.span) { return None; }
        match &e.kind {
            ExprKind::Num(x, d) => Some(konst_k(Value::Num(*x), Kind::Num(*d))),
            ExprKind::Bool(b) => Some(konst(Value::Bool(*b))),
            ExprKind::Str(s) => Some(konst(Value::Str(s.as_str().into()))),
            ExprKind::Error => None,
            ExprKind::Name(n) => self.lookup(n, e.span),
            ExprKind::List(xs) => {
                let args: Vec<Option<Arg>> = xs.iter().map(|x| self.expr(x)).collect();
                self.list(args.into_iter().collect::<Option<Vec<_>>>()?, e.span)
            }
            ExprKind::Range(a, b) => { let (a, b) = (self.expr(a), self.expr(b)); self.range(a?, b?, e.span) }
            ExprKind::Neg(x) => {
                let a = self.expr(x)?;
                let k = self.kind(&a);
                if bin_kind_err(BinOp::Mul, &Kind::NUM, &k).is_some() { return self.err("E_TYPE", format!("cannot negate {k}"), e.span, Some("expected number or vec3".into())); }
                self.fold_or_node(NodeOp::Neg, vec![a], k, e.span)
            }
            ExprKind::Not(x) => { let a = self.cond(x)?; self.fold_or_node(NodeOp::Not, vec![a], Kind::Bool, e.span) }
            ExprKind::And(l, r) => self.ite(l, Br::Expr(r), Br::Lit(false), e.span),
            ExprKind::Or(l, r) => self.ite(l, Br::Lit(true), Br::Expr(r), e.span),
            ExprKind::If(c, t, f) => self.ite(c, Br::Expr(t), Br::Expr(f), e.span),
            ExprKind::Bin(op, l, r) => { let (l, r) = (self.expr(l), self.expr(r)); self.bin(*op, l?, r?, e.span) }
            ExprKind::Call { name, name_span, args } => self.call(name, *name_span, args, e.span),
            ExprKind::For { gens, body } => {
                let mut out = Vec::new();
                let ok = self.iterate(gens, 0, body, &mut out);
                if !ok { return None; }
                self.list(out, e.span)
            }
        }
    }

    /// A condition: lowered, and it must be a bool.
    fn cond(&mut self, e: &'a Expr) -> Option<Arg> {
        let c = self.expr(e)?;
        let k = self.kind(&c);
        if k != Kind::Bool { return self.err("E_TYPE", format!("a condition must be a bool, got {k}"), e.span, Some("compare with `<`, `==`, ... or combine bools with `and`, `or`, `not`".into())); }
        Some(c)
    }
    fn branch(&mut self, b: &Br<'a>) -> Option<Arg> { match b { Br::Expr(e) => self.expr(e), Br::Lit(v) => Some(konst(Value::Bool(*v))) } }

    /// `if c then t else f` (and `and` / `or`, which are `if a then b else false` / `if a then true else b`).
    /// Both branches are lowered, so every type and unit error is found. A constant condition returns the chosen
    /// branch only: the nodes of the other one are removed again and errors of folding in it (`1 / 0`) are not
    /// errors. A run-time condition gives an `If` node whose branches are guarded by it, so only the chosen one is evaluated.
    fn ite(&mut self, c: &'a Expr, t: Br<'a>, f: Br<'a>, span: Span) -> Option<Arg> {
        let c = self.cond(c)?;
        let node_c = match &c {
            Arg::Const(v, _) => {
                let taken = matches!(**v, Value::Bool(true));
                let (live, dead) = if taken { (&t, &f) } else { (&f, &t) };
                let a = self.branch(live);
                let (mark, errors) = (self.nodes.len(), self.diags.len());
                self.dead += 1;
                let d = self.branch(dead);
                self.dead -= 1;
                let kd = d.map(|d| self.kind(&d));
                self.discard(mark);
                if self.diags.len() > errors { return None; }
                let a = a?;
                let ka = self.kind(&a);
                let Some(k) = kd.as_ref().map_or(Some(ka.clone()), |kd| ka.unify(kd)) else { return self.branch_mismatch(span, &ka, &kd) };
                return Some(match a { Arg::Const(v, _) => Arg::Const(v, k), n => n });
            }
            Arg::Node(i) => *i,
        };
        let mut lowered = Vec::new();
        for (want, b) in [(true, &t), (false, &f)] {
            self.guards.push((node_c, want));
            lowered.push(self.branch(b));
            self.guards.pop();
        }
        let (a, b) = (lowered[0].take()?, lowered[1].take()?);
        let (ka, kb) = (self.kind(&a), self.kind(&b));
        let Some(k) = ka.unify(&kb) else { return self.branch_mismatch(span, &ka, &Some(kb)) };
        Some(self.node(NodeOp::If, vec![c, a, b], k, span))
    }
    fn branch_mismatch<T>(&mut self, span: Span, ka: &Kind, kb: &Option<Kind>) -> Option<T> {
        let kb = kb.clone().unwrap_or(Kind::Any);
        let (code, hint) = if matches!((ka, &kb), (Kind::Num(_), Kind::Num(_))) { ("E_UNIT", UNIT_HINT) } else { ("E_TYPE", "both branches of `if` must be the same kind of value") };
        self.err(code, format!("the branches of `if` differ: then is {ka}, else is {kb}"), span, Some(hint.into()))
    }
    /// Remove the nodes from `mark` on (they were lowered for checking only).
    fn discard(&mut self, mark: usize) {
        for n in self.nodes.drain(mark..) { self.index.remove(&n.key); }
    }

    fn lookup(&mut self, name: &str, span: Span) -> Option<Arg> {
        let found = self.frames[self.floor..].iter().rev().chain(self.frames[..1].iter()).find_map(|f| f.get(name));
        if let Some(a) = found { return a.clone(); }
        let vars: Vec<&str> = self.frames[self.floor..].iter().chain(self.frames[..1].iter()).flat_map(|f| f.keys().map(String::as_str)).collect();
        let mut hint = nearest(name, vars.into_iter()).join(", ");
        if hint.is_empty() { hint = "define it earlier with `let`".into(); } else { hint = format!("did you mean: {hint}?"); }
        if ops::find_op(name).is_some() || find_fn(name, &self.fns) { hint = format!("`{name}` is a function: call it as {name}(...)"); }
        self.err("E_NAME", format!("unknown name `{name}`"), span, Some(hint))
    }

    /// Comprehension: bind `gens[level]` over its (constant) range, recurse, lower the body at the innermost level.
    fn iterate(&mut self, gens: &'a [ast::Gen], level: usize, body: &'a Expr, out: &mut Vec<Arg>) -> bool {
        let Some(Arg::Const(r, rk)) = self.expr(&gens[level].range) else {
            if self.diags.iter().all(|d| d.span != gens[level].range.span) { self.diags.push(Diag::new("E_PARAM", "loop range must be constant", gens[level].range.span)); }
            return false;
        };
        let Value::List(vals) = &*r else { self.diags.push(Diag::new("E_TYPE", "`for` needs a range or a list", gens[level].range.span).hint("write `for i in 0..n`")); return false; };
        let ek = match rk { Kind::List(e, _) => *e, _ => Kind::NUM };
        let mut ok = true;
        for v in vals {
            if out.len() >= MAX_RANGE { self.diags.push(Diag::new("E_PARAM", format!("comprehension exceeds {MAX_RANGE} elements"), body.span)); return false; }
            self.frames.push(HashMap::from([(gens[level].var.clone(), Some(konst_k(v.clone(), ek.clone())))]));
            if level + 1 < gens.len() { ok &= self.iterate(gens, level + 1, body, out); }
            else { match self.expr(body) { Some(a) => out.push(a), None => ok = false } }
            self.frames.pop();
            if !ok { return false; }
        }
        true
    }

    fn range(&mut self, a: Arg, b: Arg, span: Span) -> Option<Arg> {
        let (Arg::Const(a, _), Arg::Const(b, _)) = (&a, &b) else { return self.err("E_PARAM", "range bounds must be constants", span, Some("ranges cannot depend on solids".into())); };
        let (Value::Num(lo), Value::Num(hi)) = (&**a, &**b) else { return self.err("E_TYPE", "range bounds must be numbers", span, None); };
        if lo.fract() != 0.0 || hi.fract() != 0.0 { return self.err("E_PARAM", "range bounds must be whole numbers", span, None); }
        if hi - lo > MAX_RANGE as f64 { return self.err("E_PARAM", format!("range longer than {MAX_RANGE}"), span, None); }
        Some(konst(Value::List((0..(hi - lo).max(0.0) as usize).map(|k| Value::Num(lo + k as f64)).collect())))
    }

    fn bin(&mut self, op: BinOp, l: Arg, r: Arg, span: Span) -> Option<Arg> {
        let (kl, kr) = (self.kind(&l), self.kind(&r));
        match ops::bin_kind(op, &kl, &kr) {
            Ok(k) => self.fold_or_node(NodeOp::Bin(op), vec![l, r], k, span),
            Err((code, m, hint)) => self.err(code, m, span, Some(hint)),
        }
    }

    fn list(&mut self, args: Vec<Arg>, span: Span) -> Option<Arg> {
        let kinds: Vec<Kind> = args.iter().map(|a| self.kind(a)).collect();
        let mut elem = kinds.first().cloned().unwrap_or(Kind::Any);
        for (i, k) in kinds.iter().enumerate().skip(1) {
            let Some(u) = elem.unify(k) else {
                let code = if matches!((&elem, k), (Kind::Num(_), Kind::Num(_))) { "E_UNIT" } else { "E_TYPE" };
                return self.err(code, format!("list elements differ: element 0 is {}, element {i} is {k}", kinds[0]), span, Some("a list holds one kind of value (and one dimension: all lengths, or all angles)".into()));
            };
            elem = u;
        }
        let kind = Kind::List(Box::new(elem), args.len());
        if args.iter().all(|a| matches!(a, Arg::Const(..))) {
            return Some(konst_k(Value::List(args.iter().map(|a| match a { Arg::Const(v, _) => (**v).clone(), Arg::Node(_) => Value::Bool(false) }).collect()), kind));
        }
        Some(self.node(NodeOp::List, args, kind, span))
    }

    /// Constant arguments fold through the pure op now; otherwise a node is created.
    fn fold_or_node(&mut self, op: NodeOp, args: Vec<Arg>, kind: Kind, span: Span) -> Option<Arg> {
        if args.iter().all(|a| matches!(a, Arg::Const(..))) {
            let vs: Vec<Arc<Value>> = args.iter().map(|a| match a { Arg::Const(v, _) => v.clone(), Arg::Node(_) => Arc::new(Value::Bool(false)) }).collect();
            let r = match op {
                NodeOp::Bin(o) => ops::binary(o, &vs[0], &vs[1]),
                NodeOp::Neg => ops::negate(&vs[0]),
                NodeOp::Not => ops::not(&vs[0]),
                NodeOp::Approx => ops::approx(&vs[0], &vs[1], &vs[2]),
                NodeOp::Call(i) => (OPS[i].run)(&ops::Args { v: &vs, workers: 1, faces: &brep::face_cache::FaceCache::none() }),
                NodeOp::List | NodeOp::If => return None,
            };
            return match r { Ok(v) => Some(konst_k(v, kind)), Err(_) if self.dead > 0 => None, Err(f) => self.err(f.code, f.message, span, None) };
        }
        Some(self.node(op, args, kind, span))
    }

    /// Hash-consing node constructor.
    fn node(&mut self, op: NodeOp, args: Vec<Arg>, kind: Kind, span: Span) -> Arg {
        let mut h = Hasher::new();
        h.bytes(op.name().as_bytes());
        h.word(args.len() as u64);
        for a in &args {
            match a {
                Arg::Const(v, _) => { h.word(0); v.feed(&mut h); }
                Arg::Node(i) => { h.word(1); h.word((self.nodes[*i].key >> 64) as u64); h.word(self.nodes[*i].key as u64); }
            }
        }
        h.word(self.guards.len() as u64);
        for (c, want) in &self.guards { h.word(*want as u64); h.word((self.nodes[*c].key >> 64) as u64); h.word(self.nodes[*c].key as u64); }
        // a file is an input too: its content (or its absence) is part of the key, so an edited file is read again
        if let (NodeOp::Call(i), Some(Arg::Const(c, _))) = (op, args.first()) {
            if let (true, Value::Str(path)) = (OPS[i].name == "import", &**c) { match std::fs::read(&**path) { Ok(b) => { h.word(1); h.bytes(&b); } Err(_) => h.word(0) } }
        }
        let key = h.key();
        if let Some(&i) = self.index.get(&key) { return Arg::Node(i); }
        self.nodes.push(Node { op, args, kind, key, span, guards: self.guards.clone() });
        self.index.insert(key, self.nodes.len() - 1);
        Arg::Node(self.nodes.len() - 1)
    }

    fn call(&mut self, name: &str, name_span: Span, args: &'a [ast::Arg], span: Span) -> Option<Arg> {
        if let Some(&(params, body)) = self.fns.get(name) {
            let names: Vec<&str> = params.iter().map(|p| p.0.as_str()).collect();
            let sig = format!("{name}({})", names.join(", "));
            let (slots, mut ok) = self.bind(name, &names, names.len(), args, &sig);
            let mut frame = HashMap::new();
            for (n, s) in names.iter().zip(slots) {
                match s { Slot::Got(a) => { frame.insert(n.to_string(), Some(a)); } Slot::Bad => { frame.insert(n.to_string(), None); } Slot::Missing => { self.diags.push(Diag::new("E_MISSING", format!("`{name}` is missing argument `{n}`"), span).hint(sig.clone())); ok = false; } }
            }
            if !ok { return None; }
            if self.depth >= MAX_CALL_DEPTH { return self.err("E_RECURSION", format!("calls to `{name}` nest deeper than {MAX_CALL_DEPTH}"), span, Some("functions cannot call themselves".into())); }
            self.frames.push(frame);
            let saved = std::mem::replace(&mut self.floor, self.frames.len() - 1);
            self.depth += 1;
            let r = self.expr(body);
            self.depth -= 1;
            self.floor = saved;
            self.frames.pop();
            return r;
        }
        let Some(oi) = ops::find_op(name) else {
            let cands = OPS.iter().map(|o| o.name).chain(self.fns.keys().copied());
            let near = nearest(name, cands);
            let hint = if near.is_empty() { format!("operations: {}", OPS.iter().map(|o| o.name).collect::<Vec<_>>().join(", ")) } else { format!("did you mean: {}?", near.join(", ")) };
            return self.err("E_NAME", format!("unknown function `{name}`"), name_span, Some(hint));
        };
        self.call_op(&OPS[oi], oi, args, span)
    }

    fn call_op(&mut self, op: &'static OpDef, oi: usize, args: &'a [ast::Arg], span: Span) -> Option<Arg> {
        let names: Vec<&str> = op.params.iter().map(|p| p.name).collect();
        let sig = op.signature();
        let (slots, mut ok) = self.bind(op.name, &names, op.npos, args, &sig);
        let mut vals = Vec::new();
        for (p, s) in op.params.iter().zip(slots) {
            let a = match s {
                Slot::Bad => { ok = false; continue; }
                Slot::Got(a) => a,
                Slot::Missing => match p.def.value() {
                    Some(v) => konst(v),
                    None => { self.diags.push(Diag::new("E_MISSING", format!("`{}` is missing argument `{}`", op.name, p.name), span).hint(sig.clone())); ok = false; continue; }
                },
            };
            let k = self.kind(&a);
            let sp = arg_expr(args, &names, p.name, op.npos).map_or(span, |x| x.value.span);
            if !p.kind.accepts(&k) {
                let (code, hint) = (p.kind.mismatch_code(&k), if p.kind.mismatch_code(&k) == "E_UNIT" { UNIT_HINT.to_string() } else { sig.clone() });
                self.diags.push(Diag::new(code, format!("argument `{}` of `{}`: expected {}, got {k}", p.name, op.name, p.kind.name()), sp).hint(hint));
                ok = false;
            } else if let Some(m) = literal_degrees(&a, &p.kind, arg_expr(args, &names, p.name, op.npos)) {
                self.diags.push(Diag::new("E_UNIT", format!("argument `{}` of `{}`: {m}", p.name, op.name), sp).hint(UNIT_HINT));
                ok = false;
            }
            vals.push(a);
        }
        if !ok { return None; }
        let kinds: Vec<Kind> = vals.iter().map(|a| self.kind(a)).collect();
        let ret = match (op.ret)(&kinds) { Ok(k) => k, Err(m) => return self.err("E_UNIT", format!("`{}`: {m}", op.name), span, Some(UNIT_HINT.into())) };
        let folds = op.fold && vals.iter().all(|a| matches!(a, Arg::Const(..)));
        if folds { return self.fold_or_node(NodeOp::Call(oi), vals, ret, span); }
        Some(self.node(NodeOp::Call(oi), vals, ret, span))
    }

    /// Match call arguments to parameters: positional ones fill the first `npos`, keywords fill by name.
    fn bind(&mut self, callee: &str, params: &[&str], npos: usize, args: &'a [ast::Arg], sig: &str) -> (Vec<Slot>, bool) {
        let mut slots: Vec<Slot> = params.iter().map(|_| Slot::Missing).collect();
        let mut ok = true;
        let mut next = 0;
        for a in args {
            let lowered = self.expr(&a.value);
            let idx = match &a.name {
                None => {
                    let i = next;
                    next += 1;
                    if i >= params.len() { self.diags.push(Diag::new("E_ARGS", format!("`{callee}` takes at most {} arguments", params.len()), a.value.span).hint(sig.to_string())); ok = false; continue; }
                    if i >= npos { self.diags.push(Diag::new("E_ARGS", format!("`{}` must be passed by keyword", params[i]), a.value.span).hint(format!("write `{}: ...`; {sig}", params[i]))); ok = false; continue; }
                    i
                }
                Some((n, nspan)) => match params.iter().position(|p| p == n) {
                    Some(i) => i,
                    None => {
                        let near = nearest(n, params.iter().copied());
                        let hint = if near.is_empty() { format!("valid keywords: {}", params.join(", ")) } else { format!("did you mean `{}`? valid keywords: {}", near[0], params.join(", ")) };
                        self.diags.push(Diag::new("E_KEYWORD", format!("`{callee}` has no parameter `{n}`"), *nspan).hint(hint));
                        ok = false;
                        continue;
                    }
                },
            };
            if !matches!(slots[idx], Slot::Missing) { self.diags.push(Diag::new("E_ARGS", format!("argument `{}` given twice", params[idx]), a.value.span)); ok = false; continue; }
            slots[idx] = match lowered { Some(v) => Slot::Got(v), None => Slot::Bad };
        }
        (slots, ok)
    }
}

/// A branch of `if`: an expression, or the constant of `and` / `or`.
enum Br<'a> { Expr(&'a Expr), Lit(bool) }

/// The call argument given for parameter `name` (by keyword, or by position when it is one of the first `npos`).
fn arg_expr<'e>(args: &'e [ast::Arg], names: &[&str], name: &str, npos: usize) -> Option<&'e ast::Arg> {
    let ix = names.iter().position(|n| *n == name)?;
    args.iter().find(|a| a.name.as_ref().is_some_and(|n| n.0 == name)).or_else(|| if ix < npos { args.iter().filter(|a| a.name.is_none()).nth(ix) } else { None })
}
/// An angle written as a bare number far beyond two turns is almost surely degrees (`angle: 90`): refuse it.
/// Only literals are checked; a computed plain number is taken as radians.
fn literal_degrees(a: &Arg, want: &ops::PK, e: Option<&ast::Arg>) -> Option<String> {
    let (ops::PK::Num(Dim::ANG), Arg::Const(v, Kind::Num(Dim::NONE)), Some(e)) = (want, a, e) else { return None };
    let literal = match &e.value.kind { ExprKind::Num(..) => true, ExprKind::Neg(x) => matches!(x.kind, ExprKind::Num(..)), _ => false };
    let Value::Num(x) = **v else { return None };
    (literal && x.abs() > 4.0 * std::f64::consts::PI).then(|| format!("the plain number {x} would be {x} radians ({:.1} turns); write {x}deg for degrees (or {x}rad if radians are meant)", x.abs() / (2.0 * std::f64::consts::PI)))
}

fn find_fn(name: &str, fns: &HashMap<&str, FnDef>) -> bool { fns.contains_key(name) }
fn bin_kind_err(op: BinOp, a: &Kind, b: &Kind) -> Option<String> { ops::bin_kind(op, a, b).err().map(|e| e.1) }
