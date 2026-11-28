//! Evaluator: memoised, wave-parallel, deterministic.
//!
//! Nodes are grouped by level (1 + the highest level of an input). Levels run in order; inside a level the nodes that
//! are not in the memo run on up to `workers` threads and their results are stored by node index, so the output never
//! depends on timing. A failed node yields an error value; its dependants yield poisoned errors without running.
//! A node with guards (inside a branch of a run-time `if`) is skipped, not computed, when a guard condition is not met;
//! a skipped node is a poisoned error that nothing reports, and the `If` node reads only the branch it takes.
use crate::graph::{Arg, Graph, Node, NodeOp};
use crate::ops::{self, Args, OPS};
use crate::value::{Failure, Value};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

/// Memo entries not used during this many evaluations are dropped.
pub const KEEP_GENERATIONS: u64 = 8;

/// Node key to value, kept across evaluations. Only `evaluate` mutates it.
#[derive(Default)]
pub struct Memo { map: HashMap<u128, (Arc<Value>, u64)>, generation: u64, /** face data shared by the geometric ops */ faces: Arc<brep::face_cache::FaceCache> }
impl Memo {
    pub fn new() -> Memo { Memo::default() }
    pub fn len(&self) -> usize { self.map.len() }
    pub fn is_empty(&self) -> bool { self.map.is_empty() }
    fn get(&mut self, key: u128) -> Option<Arc<Value>> {
        let g = self.generation;
        self.map.get_mut(&key).map(|e| { e.1 = g; e.0.clone() })
    }
    fn put(&mut self, key: u128, v: Arc<Value>) { self.map.insert(key, (v, self.generation)); }
    /// Start a new generation and drop entries unused for `KEEP_GENERATIONS` generations.
    fn begin(&mut self) {
        self.generation += 1;
        let g = self.generation;
        self.map.retain(|_, e| g - e.1 <= KEEP_GENERATIONS);
    }
}

/// Result of one evaluation; every vector is indexed by node.
pub struct Evaluation {
    pub values: Vec<Arc<Value>>,
    /// time spent computing the node (0 when reused)
    pub ms: Vec<f64>,
    pub cached: Vec<bool>,
    pub computed: usize,
    pub reused: usize,
    /// nodes not evaluated because the branch of an `if` they belong to was not taken
    pub skipped: usize,
}
impl Evaluation {
    pub fn arg(&self, a: &Arg) -> Arc<Value> { match a { Arg::Const(v, _) => v.clone(), Arg::Node(i) => self.values[*i].clone() } }
}

fn poisoned() -> Value { Value::Err(Arc::new(Failure { code: "E_DEP", message: "depends on a failed computation".into(), poisoned: true })) }
fn skipped() -> Value { Value::Err(Arc::new(Failure { code: "E_SKIP", message: "in a branch that is not taken".into(), poisoned: true })) }

/// Compute one node from its input values (pure).
fn run_node(n: &Node, inputs: &[Arc<Value>], workers: usize, faces: &brep::face_cache::FaceCache) -> Value {
    if let NodeOp::If = n.op {
        return match &*inputs[0] {
            Value::Bool(c) => match &*inputs[if *c { 1 } else { 2 }] { Value::Err(_) => poisoned(), v => v.clone() },
            _ => poisoned(),
        };
    }
    if inputs.iter().any(|v| matches!(**v, Value::Err(_))) { return poisoned(); }
    let r = ops::guard(|| match n.op {
        NodeOp::Call(i) => (OPS[i].run)(&Args { v: inputs, workers, faces }),
        NodeOp::Bin(o) => ops::binary(o, &inputs[0], &inputs[1]),
        NodeOp::Neg => ops::negate(&inputs[0]),
        NodeOp::Not => ops::not(&inputs[0]),
        NodeOp::List => Ok(Value::List(inputs.iter().map(|v| (**v).clone()).collect())),
        NodeOp::Approx => ops::approx(&inputs[0], &inputs[1], &inputs[2]),
        NodeOp::If => ops::fail("E_KERNEL", "`if` node evaluated as a plain op"),
    });
    r.unwrap_or_else(ops::Fail::into_value)
}

/// Evaluate every node of `g`, reusing and filling `memo`. Inputs of a node always have a lower index.
pub fn evaluate(g: &Graph, memo: &mut Memo, workers: usize) -> Evaluation {
    memo.begin();
    let n = g.nodes.len();
    let mut level = vec![0usize; n];
    let mut waves: Vec<Vec<usize>> = Vec::new();
    for (i, node) in g.nodes.iter().enumerate() {
        level[i] = node.args.iter().filter_map(|a| if let Arg::Node(j) = a { Some(level[*j] + 1) } else { None }).chain(node.guards.iter().map(|g| level[g.0] + 1)).max().unwrap_or(0);
        if waves.len() <= level[i] { waves.resize(level[i] + 1, Vec::new()); }
        waves[level[i]].push(i);
    }
    let hole = Arc::new(Value::Bool(false));
    let mut values: Vec<Arc<Value>> = vec![hole; n];
    let (mut ms, mut cached) = (vec![0.0; n], vec![false; n]);
    let (mut computed, mut reused, mut nskipped) = (0, 0, 0);
    let faces = memo.faces.clone();
    for wave in &waves {
        let mut todo = Vec::new();
        for &i in wave {
            // a guard that is not met (or failed) means the branch is not taken: nothing to compute or reuse
            if let Some(off) = g.nodes[i].guards.iter().find(|(c, want)| !matches!(&*values[*c], Value::Bool(b) if b == want)) {
                values[i] = Arc::new(if matches!(&*values[off.0], Value::Err(_)) { poisoned() } else { skipped() });
                nskipped += 1;
                continue;
            }
            match memo.get(g.nodes[i].key) {
                Some(v) => { values[i] = v; cached[i] = true; reused += 1; }
                None => todo.push(i),
            }
        }
        let inner = if todo.len() == 1 { workers } else { 1 };
        let results = brep::par::map(todo.len(), if todo.len() > 1 { workers } else { 1 }, |k| {
            let node = &g.nodes[todo[k]];
            let inputs: Vec<Arc<Value>> = node.args.iter().map(|a| match a { Arg::Const(v, _) => v.clone(), Arg::Node(j) => values[*j].clone() }).collect();
            let t = Instant::now();
            let v = run_node(node, &inputs, inner, &faces);
            (Arc::new(v), t.elapsed().as_secs_f64() * 1e3)
        });
        for (&i, (v, t)) in todo.iter().zip(results) {
            memo.put(g.nodes[i].key, v.clone());
            values[i] = v;
            ms[i] = t;
            computed += 1;
        }
    }
    Evaluation { values, ms, cached, computed, reused, skipped: nskipped }
}

