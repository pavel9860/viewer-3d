//! Lowering: syntax tree to a DAG of op nodes, with kind checking and constant folding.
//!
//! Everything that does not depend on a solid is computed here (arithmetic, ranges, comprehension bounds, pure math
//! ops), so the graph holds only real work. User functions are inlined at each call. A node key is the 128-bit hash of
//! (op name, argument count, per argument: constant bits or input key); equal sub-expressions get the same node.
use crate::diag::{nearest, Diag, Span};
use crate::lang::ast::{self, BinOp, Expr, ExprKind};
use crate::ops::{self, OpDef, OPS};
use crate::value::{Hasher, Kind, Value};
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Clone, Debug)]
pub enum Arg { Const(Arc<Value>), Node(usize) }
#[derive(Clone, Copy, Debug)]
pub enum NodeOp { Call(usize), Bin(BinOp), Neg, List, Approx }
impl NodeOp {
    fn name(self) -> &'static str { match self { NodeOp::Call(i) => OPS[i].name, NodeOp::Bin(o) => o.symbol(), NodeOp::Neg => "neg", NodeOp::List => "list", NodeOp::Approx => "approx" } }
}
pub struct Node { pub op: NodeOp, pub args: Vec<Arg>, pub kind: Kind, pub key: u128, pub span: Span }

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
    pub fn kind(&self, a: &Arg) -> Kind { match a { Arg::Const(v) => v.kind(), Arg::Node(i) => self.nodes[*i].kind.clone() } }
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
}

/// Lower a program. Items with errors are dropped (their names stay bound to "failed" so uses do not cascade).
pub fn lower(p: &ast::Program) -> (Graph, Vec<Diag>) {
    let mut l = Lowerer { nodes: vec![], index: HashMap::new(), frames: vec![HashMap::new()], floor: 0, fns: HashMap::new(), diags: vec![], budget: BUDGET, depth: 0 };
    l.frames[0].insert("pi".into(), Some(konst(Value::Num(std::f64::consts::PI))));
    let mut items = Vec::new();
    for it in &p.items { if let Some(i) = l.item(it) { items.push(i); } }
    (Graph { nodes: l.nodes, items }, l.diags)
}

fn konst(v: Value) -> Arg { Arg::Const(Arc::new(v)) }

impl<'a> Lowerer<'a> {
    fn err<T>(&mut self, code: &'static str, msg: impl Into<String>, span: Span, hint: Option<String>) -> Option<T> {
        let mut d = Diag::new(code, msg, span);
        d.hint = hint;
        self.diags.push(d);
        None
    }
    fn kind(&self, a: &Arg) -> Kind { match a { Arg::Const(v) => v.kind(), Arg::Node(i) => self.nodes[*i].kind.clone() } }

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
                for (x, e) in [(&a, cond), (&w, want), (&t, tol)] {
                    let k = self.kind(x);
                    if k != Kind::Num { return self.err("E_TYPE", format!("`~ ±` compares numbers, got {k}"), e.span, Some("expected number".into())); }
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
            Some((*n, self.node(NodeOp::Call(i), vec![a.clone()], (OPS[i].ret)(), span)))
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
            ExprKind::Num(x) => Some(konst(Value::Num(*x))),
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
                if bin_kind_err(BinOp::Mul, &Kind::Num, &k).is_some() { return self.err("E_TYPE", format!("cannot negate {k}"), e.span, Some("expected number or vec3".into())); }
                self.fold_or_node(NodeOp::Neg, vec![a], k, e.span)
            }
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
        let Some(Arg::Const(r)) = self.expr(&gens[level].range) else {
            if self.diags.iter().all(|d| d.span != gens[level].range.span) { self.diags.push(Diag::new("E_PARAM", "loop range must be constant", gens[level].range.span)); }
            return false;
        };
        let Value::List(vals) = &*r else { self.diags.push(Diag::new("E_TYPE", "`for` needs a range or a list", gens[level].range.span).hint("write `for i in 0..n`")); return false; };
        let mut ok = true;
        for v in vals {
            if out.len() >= MAX_RANGE { self.diags.push(Diag::new("E_PARAM", format!("comprehension exceeds {MAX_RANGE} elements"), body.span)); return false; }
            self.frames.push(HashMap::from([(gens[level].var.clone(), Some(konst(v.clone())))]));
            if level + 1 < gens.len() { ok &= self.iterate(gens, level + 1, body, out); }
            else { match self.expr(body) { Some(a) => out.push(a), None => ok = false } }
            self.frames.pop();
            if !ok { return false; }
        }
        true
    }

    fn range(&mut self, a: Arg, b: Arg, span: Span) -> Option<Arg> {
        let (Arg::Const(a), Arg::Const(b)) = (&a, &b) else { return self.err("E_PARAM", "range bounds must be constants", span, Some("ranges cannot depend on solids".into())); };
        let (Value::Num(lo), Value::Num(hi)) = (&**a, &**b) else { return self.err("E_TYPE", "range bounds must be numbers", span, None); };
        if lo.fract() != 0.0 || hi.fract() != 0.0 { return self.err("E_PARAM", "range bounds must be whole numbers", span, None); }
        if hi - lo > MAX_RANGE as f64 { return self.err("E_PARAM", format!("range longer than {MAX_RANGE}"), span, None); }
        Some(konst(Value::List((0..(hi - lo).max(0.0) as usize).map(|k| Value::Num(lo + k as f64)).collect())))
    }

    fn bin(&mut self, op: BinOp, l: Arg, r: Arg, span: Span) -> Option<Arg> {
        let (kl, kr) = (self.kind(&l), self.kind(&r));
        match ops::bin_kind(op, &kl, &kr) {
            Ok(k) => self.fold_or_node(NodeOp::Bin(op), vec![l, r], k, span),
            Err(m) => self.err("E_TYPE", m, span, Some(format!("expected {} operands of the same kind (number or vec3)", op.symbol()))),
        }
    }

    fn list(&mut self, args: Vec<Arg>, span: Span) -> Option<Arg> {
        let kinds: Vec<Kind> = args.iter().map(|a| self.kind(a)).collect();
        if let Some(i) = kinds.iter().position(|k| *k != kinds[0]) {
            return self.err("E_TYPE", format!("list elements differ: element 0 is {}, element {i} is {}", kinds[0], kinds[i]), span, Some("a list holds one kind of value".into()));
        }
        let kind = Kind::List(Box::new(kinds.first().cloned().unwrap_or(Kind::Any)), args.len());
        if args.iter().all(|a| matches!(a, Arg::Const(_))) {
            return Some(konst(Value::List(args.iter().map(|a| match a { Arg::Const(v) => (**v).clone(), Arg::Node(_) => Value::Bool(false) }).collect())));
        }
        Some(self.node(NodeOp::List, args, kind, span))
    }

    /// Constant arguments fold through the pure op now; otherwise a node is created.
    fn fold_or_node(&mut self, op: NodeOp, args: Vec<Arg>, kind: Kind, span: Span) -> Option<Arg> {
        if args.iter().all(|a| matches!(a, Arg::Const(_))) {
            let vs: Vec<Arc<Value>> = args.iter().map(|a| match a { Arg::Const(v) => v.clone(), Arg::Node(_) => Arc::new(Value::Bool(false)) }).collect();
            let r = match op {
                NodeOp::Bin(o) => ops::binary(o, &vs[0], &vs[1]),
                NodeOp::Neg => ops::negate(&vs[0]),
                NodeOp::Approx => ops::approx(&vs[0], &vs[1], &vs[2]),
                NodeOp::Call(i) => (OPS[i].run)(&ops::Args { v: &vs, workers: 1, faces: &brep::face_cache::FaceCache::none() }),
                NodeOp::List => return None,
            };
            return match r { Ok(v) => Some(konst(v)), Err(f) => self.err(f.code, f.message, span, None) };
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
                Arg::Const(v) => { h.word(0); v.feed(&mut h); }
                Arg::Node(i) => { h.word(1); h.word((self.nodes[*i].key >> 64) as u64); h.word(self.nodes[*i].key as u64); }
            }
        }
        // a file is an input too: its content (or its absence) is part of the key, so an edited file is read again
        if let (NodeOp::Call(i), Some(Arg::Const(c))) = (op, args.first()) {
            if let (true, Value::Str(path)) = (OPS[i].name == "import", &**c) { match std::fs::read(&**path) { Ok(b) => { h.word(1); h.bytes(&b); } Err(_) => h.word(0) } }
        }
        let key = h.key();
        if let Some(&i) = self.index.get(&key) { return Arg::Node(i); }
        self.nodes.push(Node { op, args, kind, key, span });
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
            if !p.kind.accepts(&k) {
                let sp = args.iter().find(|x| x.name.as_ref().is_some_and(|n| n.0 == p.name)).map_or(span, |x| x.value.span);
                self.diags.push(Diag::new("E_TYPE", format!("argument `{}` of `{}`: expected {}, got {k}", p.name, op.name, p.kind.name()), sp).hint(sig.clone()));
                ok = false;
            }
            vals.push(a);
        }
        if !ok { return None; }
        let folds = op.fold && vals.iter().all(|a| matches!(a, Arg::Const(_)));
        if folds { return self.fold_or_node(NodeOp::Call(oi), vals, (op.ret)(), span); }
        Some(self.node(NodeOp::Call(oi), vals, (op.ret)(), span))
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

fn find_fn(name: &str, fns: &HashMap<&str, FnDef>) -> bool { fns.contains_key(name) }
fn bin_kind_err(op: BinOp, a: &Kind, b: &Kind) -> Option<String> { ops::bin_kind(op, a, b).err() }
