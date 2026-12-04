//! Surface colours of a STEP file (ISO 10303-46 presentation: `STYLED_ITEM` -> `PRESENTATION_STYLE_ASSIGNMENT` ->
//! `SURFACE_STYLE_USAGE` -> `SURFACE_SIDE_STYLE` -> fill area or rendering -> `COLOUR_RGB` or a predefined colour, with
//! `SURFACE_STYLE_TRANSPARENT` for transparency).
//!
//! A styled item colours the faces below its item. The most specific item wins: a face over its shell over its solid
//! over a representation; at the same level an `OVER_RIDING_STYLED_ITEM` wins, then the later instance. A styled
//! item on a `MAPPED_ITEM` colours the whole placed instance (`Styles::mapped`).
use crate::p21::*;
use crate::step::first_string;
use std::collections::{HashMap, HashSet};

/// red | green << 8 | blue << 16 | alpha << 24; alpha 0 means no colour
pub type Rgba = u32;
pub fn rgba(r: f64, g: f64, b: f64, opacity: f64) -> Rgba {
    let q = |x: f64| (x.clamp(0.0, 1.0) * 255.0).round() as u32;
    q(r) | q(g) << 8 | q(b) << 16 | q(opacity).max(1) << 24
}

#[derive(Default)]
pub struct Styles {
    /// face (or triangulated face) id -> colour
    pub leaf: HashMap<u32, Rgba>,
    /// MAPPED_ITEM id -> colour of the instance
    pub mapped: HashMap<u32, Rgba>,
    pub warnings: Vec<String>,
}

/// the entities a colour is finally applied to
pub fn is_leaf(name: &str) -> bool {
    matches!(name, "ADVANCED_FACE" | "FACE_SURFACE" | "TRIANGULATED_FACE" | "COMPLEX_TRIANGULATED_FACE" | "TRIANGULATED_SURFACE_SET" | "COMPLEX_TRIANGULATED_SURFACE_SET")
}

/// ISO 10303-46 pre-defined colours
fn named(n: &str) -> Option<(f64, f64, f64)> {
    Some(match n.to_ascii_lowercase().as_str() {
        "red" => (1.0, 0.0, 0.0), "green" => (0.0, 1.0, 0.0), "blue" => (0.0, 0.0, 1.0), "yellow" => (1.0, 1.0, 0.0),
        "magenta" => (1.0, 0.0, 1.0), "cyan" => (0.0, 1.0, 1.0), "black" => (0.0, 0.0, 0.0), "white" => (1.0, 1.0, 1.0),
        _ => return None,
    })
}

/// what a style says about a surface: its colour and its transparency (0 opaque .. 1 invisible)
#[derive(Clone, Copy, Default)]
struct Look { rgb: Option<(f64, f64, f64)>, transparency: Option<f64> }
impl Look {
    /// the first statement of each kind wins
    fn merge(&mut self, o: Look) { self.rgb = self.rgb.or(o.rgb); self.transparency = self.transparency.or(o.transparency); }
    fn rgba(&self) -> Option<Rgba> { self.rgb.map(|(r, g, b)| rgba(r, g, b, 1.0 - self.transparency.unwrap_or(0.0))) }
}

struct Reader<'a> { raw: &'a [u8], e: &'a Model, memo: HashMap<u32, Look>, warnings: Vec<String>, back_only: usize }

impl<'a> Reader<'a> {
    fn colour(&mut self, id: u32) -> Option<(f64, f64, f64)> {
        let x = self.e.ent(id).ok()?;
        match self.e.kind(x).as_ref() {
            "COLOUR_RGB" => { let a = self.e.args_of(x); Some((a.num(1).ok()?, a.num(2).ok()?, a.num(3).ok()?)) }
            "DRAUGHTING_PRE_DEFINED_COLOUR" | "PRE_DEFINED_COLOUR" => {
                let n = first_string(self.raw, x.at as usize)?;
                let c = named(&n);
                if c.is_none() { self.warnings.push(format!("colour `{n}` is not a pre-defined colour")); }
                c
            }
            k => { self.warnings.push(format!("colour kind {k} not interpreted")); None }
        }
    }
    /// every style in the list `l`, merged (a side style lists a fill area and a rendering with its transparency)
    fn all(&mut self, l: Args, depth: u32) -> Look {
        let mut look = Look::default();
        for v in l.iter() { if let Arg::Ref(r) = v { look.merge(self.look(r, depth + 1)); } }
        look
    }
    /// colour and transparency below a style entity of the surface-style chain
    fn look(&mut self, id: u32, depth: u32) -> Look {
        if depth > 8 { return Look::default(); }
        let Ok(x) = self.e.ent(id) else { return Look::default() };
        let a = self.e.args_of(x);
        match self.e.kind(x).as_ref() {
            "SURFACE_STYLE_USAGE" => {
                if a.is_enum(0, self.e.ty("NEGATIVE").unwrap_or(u32::MAX)) { self.back_only += 1; return Look::default(); }
                a.rf(1).map_or(Look::default(), |r| self.look(r, depth + 1))
            }
            "SURFACE_SIDE_STYLE" | "FILL_AREA_STYLE" => a.list(1).map_or(Look::default(), |l| self.all(l, depth)),
            "SURFACE_STYLE_FILL_AREA" => a.rf(0).map_or(Look::default(), |r| self.look(r, depth + 1)),
            "FILL_AREA_STYLE_COLOUR" => Look { rgb: a.rf(1).ok().and_then(|c| self.colour(c)), transparency: None },
            "SURFACE_STYLE_RENDERING" | "SURFACE_STYLE_RENDERING_WITH_PROPERTIES" => {
                let rgb = a.rf(1).ok().and_then(|c| self.colour(c));
                let transparency = a.try_list(2).ok().flatten().and_then(|l| l.iter().find_map(|v| match v {
                    Arg::Ref(r) => { let p = self.e.ent(r).ok()?; if self.e.kind(p) == "SURFACE_STYLE_TRANSPARENT" { self.e.args_of(p).num(0).ok() } else { None } }
                    _ => None,
                }));
                Look { rgb, transparency }
            }
            _ => Look::default(),
        }
    }
    /// the look of a presentation style assignment (memoized: styles are shared by many items)
    fn style(&mut self, id: u32) -> Look {
        if let Some(c) = self.memo.get(&id) { return *c; }
        let look = match self.e.ent(id).ok().map(|x| self.e.args_of(x)).and_then(|a| a.list(0).ok()) { Some(l) => self.all(l, 0), None => Look::default() };
        self.memo.insert(id, look);
        look
    }
}

/// rank of a target: how specific it is (a face is the most specific)
fn rank(name: &str) -> u8 { if is_leaf(name) { 3 } else if name.ends_with("SHELL") { 2 } else { 1 } }

pub fn read(raw: &[u8], e: &Model) -> Styles {
    let mut st = Styles::default();
    let item_names = ["STYLED_ITEM", "OVER_RIDING_STYLED_ITEM", "TESSELLATED_ANNOTATION_OCCURRENCE", "ANNOTATION_FILL_AREA_OCCURRENCE"];
    let tys: Vec<u32> = item_names.iter().filter_map(|n| e.ty(n)).collect();
    let over = e.ty("OVER_RIDING_STYLED_ITEM");
    if let Some(cd) = e.ty("CONTEXT_DEPENDENT_OVER_RIDING_STYLED_ITEM") {
        let n = e.ents().iter().filter(|x| x.ty == cd).count();
        if n > 0 { st.warnings.push(format!("{n} CONTEXT_DEPENDENT_OVER_RIDING_STYLED_ITEM not applied (colour of an instance by a style context)")); }
    }
    let mut rd = Reader { raw, e, memo: HashMap::new(), warnings: vec![], back_only: 0 };
    // (rank, overriding, id) -> target and colour
    let mut items: Vec<((u8, bool, u32), u32, Rgba)> = vec![];
    for x in e.ents().iter().filter(|x| tys.contains(&x.ty)) {
        let Ok(a) = e.ent(x.id).map(|x| e.args_of(x)) else { continue };
        let (Ok(styles), Ok(target)) = (a.list(1), a.rf(2)) else { continue };
        let mut look = Look::default();
        for v in styles.iter() { if let Arg::Ref(r) = v { look.merge(rd.style(r)); } }
        let Some(c) = look.rgba() else { continue };
        let Some(t) = e.peek(target) else { continue };
        let name = e.kind(t);
        let r = if name == "MAPPED_ITEM" { 0 } else { rank(&name) };
        items.push(((r, Some(x.ty) == over, x.id), target, c));
    }
    items.sort_unstable_by_key(|i| i.0);
    for ((r, _, _), target, c) in items {
        if r == 0 { st.mapped.insert(target, c); continue; }
        let mut seen = HashSet::new();
        let mut todo = vec![target];
        while let Some(i) = todo.pop() {
            let Some(x) = e.peek(i) else { continue };
            if !seen.insert(i) { continue; }
            let name = e.kind(x);
            if is_leaf(&name) { st.leaf.insert(i, c); } else if name != "MAPPED_ITEM" { todo.extend(e.refs_of(x)); }
        }
    }
    if rd.back_only > 0 { rd.warnings.push(format!("{} surface styles for the negative side only ignored", rd.back_only)); }
    rd.warnings.sort();
    rd.warnings.dedup();
    st.warnings.extend(rd.warnings);
    st
}
