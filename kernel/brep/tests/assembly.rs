//! STEP assemblies: placements of NAUOs and MAPPED_ITEMs, nesting, repeated and mirrored parts, and the placed mesh.
//! The files are written by hand below: one triangular face (0,0,0) (2,0,0) (0,2,0) as a product's shape, products
//! placed by the standard's entities.
use brep::assembly::{placed_mesh, structure, Xf};
use brep::geom::*;
use brep::step::model;

/// a STEP file under construction; entity ids are handed out in order
struct File { ents: Vec<String>, next: u32 }
impl File {
    fn new() -> File { File { ents: vec![], next: 1 } }
    fn add(&mut self, body: &str) -> u32 { let id = self.next; self.next += 1; self.ents.push(format!("#{id}={body};")); id }
    fn point(&mut self, p: V) -> u32 { self.add(&format!("CARTESIAN_POINT('',({:?},{:?},{:?}))", p[0], p[1], p[2])) }
    fn dir(&mut self, p: V) -> u32 { self.add(&format!("DIRECTION('',({:?},{:?},{:?}))", p[0], p[1], p[2])) }
    fn axis(&mut self, o: V, z: V, x: V) -> u32 { let (o, z, x) = (self.point(o), self.dir(z), self.dir(x)); self.add(&format!("AXIS2_PLACEMENT_3D('',#{o},#{z},#{x})")) }
    fn text(&self) -> String {
        format!("ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('t','',(''),(''),'','','');\nFILE_SCHEMA(('AP214'));\nENDSEC;\nDATA;\n{}\nENDSEC;\nEND-ISO-10303-21;\n", self.ents.join("\n"))
    }
}

/// the representation context, and the one application context everything shares
struct Base { ctx: u32, app: u32, pdctx: u32 }
fn base(f: &mut File) -> Base {
    let ctx = f.add("(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT(()) REPRESENTATION_CONTEXT('',''))");
    let app = f.add("APPLICATION_CONTEXT('')");
    let pdctx = f.add(&format!("PRODUCT_DEFINITION_CONTEXT('part definition',#{app},'design')"));
    Base { ctx, app, pdctx }
}

/// a product: its definition and its shape representation (`items` besides the placement of its own origin)
struct Product { pd: u32, rep: u32, origin: u32 }
fn product(f: &mut File, b: &Base, name: &str, items: &[u32]) -> Product {
    let prod = f.add(&format!("PRODUCT('{name}','{name}','',(#{}))", b.app));
    let pdf = f.add(&format!("PRODUCT_DEFINITION_FORMATION('',' ',#{prod})"));
    let pd = f.add(&format!("PRODUCT_DEFINITION('design','',#{pdf},#{})", b.pdctx));
    let pds = f.add(&format!("PRODUCT_DEFINITION_SHAPE('','',#{pd})"));
    let origin = f.axis([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let list: Vec<String> = std::iter::once(origin).chain(items.iter().copied()).map(|i| format!("#{i}")).collect();
    let rep = f.add(&format!("SHAPE_REPRESENTATION('',({}),#{})", list.join(","), b.ctx));
    f.add(&format!("SHAPE_DEFINITION_REPRESENTATION(#{pds},#{rep})"));
    Product { pd, rep, origin }
}

/// the triangle (0,0,0) (2,0,0) (0,2,0) as a shell-based surface model, its representation item
fn triangle(f: &mut File) -> u32 {
    let p = [[0.0, 0.0, 0.0], [2.0, 0.0, 0.0], [0.0, 2.0, 0.0]];
    let pt: Vec<u32> = p.iter().map(|&q| f.point(q)).collect();
    let vt: Vec<u32> = pt.iter().map(|&q| f.add(&format!("VERTEX_POINT('',#{q})"))).collect();
    let mut oes = vec![];
    for k in 0..3 {
        let (a, b) = (p[k], p[(k + 1) % 3]);
        let d = sub(b, a);
        let l = norm(d);
        let dd = f.dir(unit(d));
        let v = f.add(&format!("VECTOR('',#{dd},{:?})", l));
        let line = f.add(&format!("LINE('',#{},#{v})", pt[k]));
        let ec = f.add(&format!("EDGE_CURVE('',#{},#{},#{line},.T.)", vt[k], vt[(k + 1) % 3]));
        oes.push(f.add(&format!("ORIENTED_EDGE('',*,*,#{ec},.T.)")));
    }
    let lp = f.add(&format!("EDGE_LOOP('',({}))", oes.iter().map(|o| format!("#{o}")).collect::<Vec<_>>().join(",")));
    let bd = f.add(&format!("FACE_OUTER_BOUND('',#{lp},.T.)"));
    let ax = f.axis([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let pl = f.add(&format!("PLANE('',#{ax})"));
    let face = f.add(&format!("ADVANCED_FACE('',(#{bd}),#{pl},.T.)"));
    let sh = f.add(&format!("OPEN_SHELL('',(#{face}))"));
    f.add(&format!("SHELL_BASED_SURFACE_MODEL('',(#{sh}))"))
}

/// `child` placed in `parent` by a NAUO with placement `target` (a frame item of the parent's representation); the
/// relationship lists the child first, or the parent first when `swapped` (then the transformation is the inverse)
fn place(f: &mut File, parent: &Product, child: &Product, target: u32, swapped: bool) -> u32 {
    let n = f.add(&format!("NEXT_ASSEMBLY_USAGE_OCCURRENCE('n','n','',#{},#{},'')", parent.pd, child.pd));
    let pds = f.add(&format!("PRODUCT_DEFINITION_SHAPE('','',#{n})"));
    let (i1, i2, r1, r2) = if swapped { (target, child.origin, parent.rep, child.rep) } else { (child.origin, target, child.rep, parent.rep) };
    let idt = f.add(&format!("ITEM_DEFINED_TRANSFORMATION('','',#{i1},#{i2})"));
    let rr = f.add(&format!("(REPRESENTATION_RELATIONSHIP('','',#{r1},#{r2}) REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#{idt}) SHAPE_REPRESENTATION_RELATIONSHIP())"));
    f.add(&format!("CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#{rr},#{pds})"));
    n
}

/// the part: product P with its geometry in a related representation, as exporters write it
fn part(f: &mut File, b: &Base) -> Product {
    let tri = triangle(f);
    let p = product(f, b, "P", &[]);
    let brep = f.add(&format!("ADVANCED_BREP_SHAPE_REPRESENTATION('',(#{tri}),#{})", b.ctx));
    f.add(&format!("SHAPE_REPRESENTATION_RELATIONSHIP('','',#{},#{brep})", p.rep));
    p
}

fn rz(a: f64, t: V) -> Xf { let (s, c) = a.sin_cos(); Xf { r: [[c, -s, 0.0], [s, c, 0.0], [0.0, 0.0, 1.0]], t } }
fn same(a: &Xf, b: &Xf) -> bool { a.r.iter().flatten().zip(b.r.iter().flatten()).chain(a.t.iter().zip(&b.t)).all(|(x, y)| (x - y).abs() < 1e-12) }

/// A contains S placed by a quarter turn about z and (10,0,0), and P at (0,5,0); S contains P at (0,0,3) and at (4,0,0)
/// (the second listed parent first with the inverse transformation)
fn nested() -> String {
    let mut f = File::new();
    let b = base(&mut f);
    let p = part(&mut f, &b);
    let t1 = f.axis([0.0, 0.0, 3.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let t2 = f.axis([4.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let s = product(&mut f, &b, "S", &[t1, t2]);
    place(&mut f, &s, &p, t1, false);
    // the inverse: parent frame -> child frame, item 1 the target in the parent, item 2 the child's origin
    {
        let n = f.add(&format!("NEXT_ASSEMBLY_USAGE_OCCURRENCE('n','n','',#{},#{},'')", s.pd, p.pd));
        let pds = f.add(&format!("PRODUCT_DEFINITION_SHAPE('','',#{n})"));
        // rep_1 = the parent's: item_1 = the child's frame in the parent, item_2 = the identity frame of the child, and the
        // transformation maps the parent's coordinates to the child's: the inverse of the placement
        let idt = f.add(&format!("ITEM_DEFINED_TRANSFORMATION('','',#{t2},#{})", p.origin));
        let rr = f.add(&format!("(REPRESENTATION_RELATIONSHIP('','',#{},#{}) REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#{idt}) SHAPE_REPRESENTATION_RELATIONSHIP())", s.rep, p.rep));
        f.add(&format!("CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#{rr},#{pds})"));
    }
    let ta = f.axis([10.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]);
    let tb = f.axis([0.0, 5.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let a = product(&mut f, &b, "A", &[ta, tb]);
    place(&mut f, &a, &s, ta, false);
    place(&mut f, &a, &p, tb, false);
    f.text()
}

#[test]
fn nested_assembly_composes_placements_and_repeats_parts() {
    let raw = nested().into_bytes();
    let (m, _) = model(&raw, 1).unwrap();
    let st = structure(&raw, &m).unwrap();
    assert!(st.notes.is_empty(), "{:?}", st.notes);
    assert_eq!(st.occurrences.len(), 4);
    // one part, three instances: in S at (0,0,3) and (4,0,0) under S's placement, and directly at (0,5,0)
    let a_s = rz(std::f64::consts::FRAC_PI_2, [10.0, 0.0, 0.0]);
    let want = [a_s.after(&rz(0.0, [0.0, 0.0, 3.0])), a_s.after(&rz(0.0, [4.0, 0.0, 0.0])), rz(0.0, [0.0, 5.0, 0.0])];
    assert_eq!(st.instances.len(), 3);
    for w in &want { assert!(st.instances.iter().any(|i| same(&i.xf, w)), "no instance at {w:?}; have {:?}", st.instances.iter().map(|i| i.xf).collect::<Vec<_>>()); }
    // all three share the one node: the part's faces are listed once
    assert!(st.instances.iter().all(|i| i.node == st.instances[0].node));
    assert_eq!(st.nodes[&st.instances[0].node].len(), 1);
    assert_eq!(st.instances.iter().filter(|i| i.path.len() == 2).count(), 2);
}

#[test]
fn placed_mesh_bakes_each_instance_once_tessellated() {
    let raw = nested().into_bytes();
    let pl = placed_mesh(&raw, 1e-3, 0.1, 2).unwrap().expect("an assembly");
    let m = &pl.mesh;
    assert_eq!(pl.parts, 1);
    assert_eq!((m.tri.len(), m.nrm.len(), m.edges.len()), (3, 3, 9));
    // face ids are unique per instance; every edge belongs to one face (an open triangle)
    let mut faces = m.face.clone();
    faces.sort_unstable();
    assert_eq!(faces, vec![0, 1, 2]);
    for e in &m.edges { assert!(e.faces[0] < 3 && e.faces[1] == u32::MAX); }
    // the world vertices: instance transforms applied to (0,0,0) (2,0,0) (0,2,0)
    let world = |i: usize| m.tri[i].map(|v| { let p = m.pos[v as usize]; let q = mulv(p, pl.diag); addv(q, pl.off) });
    let mut got: Vec<V> = (0..3).flat_map(|i| world(i)).map(|p| p.map(|x| (x * 1e9).round() / 1e9)).collect();
    got.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let a_s = rz(std::f64::consts::FRAC_PI_2, [10.0, 0.0, 0.0]);
    let mut want: Vec<V> = [a_s.after(&rz(0.0, [0.0, 0.0, 3.0])), a_s.after(&rz(0.0, [4.0, 0.0, 0.0])), rz(0.0, [0.0, 5.0, 0.0])].iter()
        .flat_map(|x| [[0.0, 0.0, 0.0], [2.0, 0.0, 0.0], [0.0, 2.0, 0.0]].map(|p| x.apply(p))).map(|p| p.map(|x| (x * 1e9).round() / 1e9)).collect();
    want.sort_by(|a, b| a.partial_cmp(b).unwrap());
    // -0.0 and 0.0 compare equal
    assert_eq!(got.len(), want.len());
    for (g, w) in got.iter().zip(&want) { assert!(g.iter().zip(w).all(|(x, y)| (x - y).abs() < 1e-8), "{g:?} vs {w:?}"); }
    // every triangle's winding agrees with its stored normals (+z: the rotations are about z)
    for t in 0..3 {
        let p = |k: usize| m.pos[m.tri[t][k] as usize];
        let g = unit(cross(sub(p(1), p(0)), sub(p(2), p(0))));
        for c in 0..3 { assert!(dot(g, m.nrm[t][c].map(|x| x as f64)) > 0.999999); }
    }
}

/// a part placed twice by MAPPED_ITEMs, once through a mirroring CARTESIAN_TRANSFORMATION_OPERATOR_3D
fn mapped() -> String {
    let mut f = File::new();
    let b = base(&mut f);
    let p = part(&mut f, &b);
    let origin = f.axis([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let map = f.add(&format!("REPRESENTATION_MAP(#{origin},#{})", p.rep));
    let t1 = f.axis([0.0, 0.0, 7.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let (ax1, ax2, ax3, o) = (f.dir([-1.0, 0.0, 0.0]), f.dir([0.0, 1.0, 0.0]), f.dir([0.0, 0.0, 1.0]), f.point([5.0, 0.0, 0.0]));
    let t2 = f.add(&format!("CARTESIAN_TRANSFORMATION_OPERATOR_3D('',#{ax1},#{ax2},#{o},1.,#{ax3})"));
    let m1 = f.add(&format!("MAPPED_ITEM('',#{map},#{t1})"));
    let m2 = f.add(&format!("MAPPED_ITEM('',#{map},#{t2})"));
    let _ = product(&mut f, &b, "ASM", &[m1, m2]);
    f.text()
}

#[test]
fn mapped_items_place_and_mirror() {
    let raw = mapped().into_bytes();
    let (m, _) = model(&raw, 1).unwrap();
    let st = structure(&raw, &m).unwrap();
    assert!(st.notes.is_empty(), "{:?}", st.notes);
    assert_eq!(st.instances.len(), 2);
    let flat = |x: &Xf| x.t[2] == 0.0;
    let (t, mir) = (st.instances.iter().find(|i| !flat(&i.xf)).unwrap(), st.instances.iter().find(|i| flat(&i.xf)).unwrap());
    assert!(same(&t.xf, &rz(0.0, [0.0, 0.0, 7.0])));
    assert!((mir.xf.det() + 1.0).abs() < 1e-12 && mir.xf.t == [5.0, 0.0, 0.0] && mir.xf.r[0] == [-1.0, 0.0, 0.0]);
    // the mirrored triangle keeps an outward (+z) normal and a matching winding
    let pl = placed_mesh(&raw, 1e-3, 0.1, 2).unwrap().unwrap();
    assert_eq!(pl.mesh.tri.len(), 2);
    for t in 0..2 {
        let p = |k: usize| pl.mesh.pos[pl.mesh.tri[t][k] as usize];
        let g = unit(cross(sub(p(1), p(0)), sub(p(2), p(0))));
        for c in 0..3 { assert!(dot(g, pl.mesh.nrm[t][c].map(|x| x as f64)) > 0.999999, "triangle {t}: winding {g:?} vs normal {:?}", pl.mesh.nrm[t][c]); }
    }
}

#[test]
fn a_file_without_structure_is_not_an_assembly() {
    let mut f = File::new();
    let b = base(&mut f);
    let tri = triangle(&mut f);
    let _ = product(&mut f, &b, "ONE", &[tri]);
    let raw = f.text().into_bytes();
    let (m, _) = model(&raw, 1).unwrap();
    assert!(structure(&raw, &m).unwrap().instances.is_empty());
    assert!(placed_mesh(&raw, 1e-3, 0.1, 1).unwrap().is_none());
}

/// the occurrence tables of cadcore/tools/step_assembly_gt.py, when the samples are present (BREP_GT=DIR)
#[test]
fn placements_equal_the_ground_truth_tables() {
    let Ok(dir) = std::env::var("BREP_GT") else { return };
    // "TABLE.tsv=FILE.stp" pairs from BREP_GT_FILES, ';' separated
    for pair in std::env::var("BREP_GT_FILES").unwrap_or_default().split(';').filter(|p| !p.is_empty()) {
        let (tab, file) = pair.split_once('=').unwrap();
        let raw = std::fs::read(file).unwrap();
        let (m, _) = model(&raw, 2).unwrap();
        let st = structure(&raw, &m).unwrap();
        let rows: Vec<Vec<f64>> = std::fs::read_to_string(format!("{dir}/{tab}")).unwrap().lines().filter(|l| !l.starts_with('#') && !l.is_empty())
            .map(|l| l.split('\t').nth(3).unwrap().split_whitespace().map(|x| x.parse().unwrap()).collect()).collect();
        assert_eq!(st.occurrences.len(), rows.len(), "{tab}");
        let mut used = vec![false; rows.len()];
        for o in &st.occurrences {
            let r = o.local.r;
            let ours = [r[0][0], r[1][0], r[2][0], r[0][1], r[1][1], r[2][1], r[0][2], r[1][2], r[2][2], o.local.t[0], o.local.t[1], o.local.t[2]];
            let k = (0..rows.len()).find(|&k| !used[k] && rows[k].iter().zip(&ours).all(|(a, b)| (a - b).abs() < 1e-9)).unwrap_or_else(|| panic!("{tab}: occurrence #{} has no equal row", o.nauo));
            used[k] = true;
        }
    }
}

/// a unit context in centimetres for the base of a test file
fn base_cm(f: &mut File) -> Base {
    let cm = f.add("(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.CENTI.,.METRE.))");
    let ctx = f.add(&format!("(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#{cm})) REPRESENTATION_CONTEXT('',''))"));
    let app = f.add("APPLICATION_CONTEXT('')");
    let pdctx = f.add(&format!("PRODUCT_DEFINITION_CONTEXT('part definition',#{app},'design')"));
    Base { ctx, app, pdctx }
}

#[test]
fn placements_are_in_millimetres_whatever_the_file_unit() {
    let mut f = File::new();
    let b = base_cm(&mut f);
    let p = part(&mut f, &b);
    let t = f.axis([1.0, 2.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let a = product(&mut f, &b, "A", &[t]);
    place(&mut f, &a, &p, t, false);
    let raw = f.text().into_bytes();
    let (m, _) = model(&raw, 1).unwrap();
    let st = structure(&raw, &m).unwrap();
    assert_eq!(st.occurrences.len(), 1);
    assert_eq!(st.occurrences[0].local.t, [10.0, 20.0, 0.0], "1 cm, 2 cm");
    // the part's own vertices too: the placed mesh is in millimetres (the triangle's legs are 2 cm)
    let pl = placed_mesh(&raw, 1e-3, 0.1, 1).unwrap().unwrap();
    let xs: Vec<f64> = pl.mesh.pos.iter().map(|p| p[0] * pl.diag + pl.off[0]).collect();
    let (lo, hi) = (xs.iter().cloned().fold(f64::MAX, f64::min), xs.iter().cloned().fold(f64::MIN, f64::max));
    assert!((hi - lo - 20.0).abs() < 1e-6, "{lo} {hi}");
}

#[test]
fn an_instance_colour_overrides_and_the_face_colour_carries_into_the_placed_mesh() {
    let mut f = File::new();
    let b = base(&mut f);
    let p = part(&mut f, &b);
    let origin = f.axis([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let map = f.add(&format!("REPRESENTATION_MAP(#{origin},#{})", p.rep));
    let (t1, t2) = (f.axis([0.0, 0.0, 7.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]), f.axis([5.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]));
    let (m1, m2) = (f.add(&format!("MAPPED_ITEM('',#{map},#{t1})")), f.add(&format!("MAPPED_ITEM('',#{map},#{t2})")));
    let _ = product(&mut f, &b, "ASM", &[m1, m2]);
    let (m0, _) = model(&f.text().into_bytes(), 1).unwrap();
    let face = m0.e.ents().iter().find(|x| m0.e.kind(x) == "ADVANCED_FACE").unwrap().id;
    let style = |f: &mut File, c: V| {
        let col = f.add(&format!("COLOUR_RGB('',{:?},{:?},{:?})", c[0], c[1], c[2]));
        let fac = f.add(&format!("FILL_AREA_STYLE_COLOUR('',#{col})"));
        let fas = f.add(&format!("FILL_AREA_STYLE('',(#{fac}))"));
        let sfa = f.add(&format!("SURFACE_STYLE_FILL_AREA(#{fas})"));
        let sss = f.add(&format!("SURFACE_SIDE_STYLE('',(#{sfa}))"));
        let ssu = f.add(&format!("SURFACE_STYLE_USAGE(.BOTH.,#{sss})"));
        f.add(&format!("PRESENTATION_STYLE_ASSIGNMENT((#{ssu}))"))
    };
    let (green, red) = (style(&mut f, [0.0, 1.0, 0.0]), style(&mut f, [1.0, 0.0, 0.0]));
    f.add(&format!("STYLED_ITEM('',(#{green}),#{face})"));
    f.add(&format!("STYLED_ITEM('',(#{red}),#{m2})"));
    let pl = placed_mesh(&f.text().into_bytes(), 1e-3, 0.1, 1).unwrap().unwrap();
    assert_eq!(pl.colors.len(), 2);
    let mut got = pl.colors.clone();
    got.sort_unstable();
    assert_eq!(got, vec![0xFF0000FF, 0xFF00FF00], "the instance without a style keeps the face's green, the styled one is red");
}

/// the part's shape also holds a triangulated set with no exact geometry; a PMI symbol (a set drawn by an annotation
/// occurrence, in the same representation) must not be placed with it
#[test]
fn triangulated_shape_is_placed_with_its_instances_and_annotation_sets_are_not() {
    let mut f = File::new();
    let b = base(&mut f);
    let tri = triangle(&mut f);
    let cl = f.add("COORDINATES_LIST('',3,((0.,0.,0.),(1.,0.,0.),(0.,1.,0.)))");
    let shape = f.add(&format!("TRIANGULATED_SURFACE_SET('',#{cl},3,((0.,0.,1.)),(),((1,2,3)))"));
    let note_set = f.add(&format!("TRIANGULATED_SURFACE_SET('',#{cl},3,((0.,0.,1.)),(),((1,2,3)))"));
    let group = f.add(&format!("TESSELLATED_GEOMETRIC_SET('',(#{note_set}))"));
    let note = f.add(&format!("TESSELLATED_ANNOTATION_OCCURRENCE('',(),#{group})"));
    let p = product(&mut f, &b, "P", &[]);
    let brep = f.add(&format!("ADVANCED_BREP_SHAPE_REPRESENTATION('',(#{tri},#{shape},#{note}),#{})", b.ctx));
    f.add(&format!("SHAPE_REPRESENTATION_RELATIONSHIP('','',#{},#{brep})", p.rep));
    let t1 = f.axis([0.0, 0.0, 3.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let t2 = f.axis([4.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let a = product(&mut f, &b, "A", &[t1, t2]);
    place(&mut f, &a, &p, t1, false);
    place(&mut f, &a, &p, t2, false);
    let raw = f.text().into_bytes();
    let (m, _) = model(&raw, 1).unwrap();
    let im = brep::step::import(&raw_path(&raw)).unwrap();
    assert_eq!(im.tess.iter().filter(|t| t.annotation).map(|t| t.id).collect::<Vec<_>>(), vec![note_set]);
    assert_eq!(im.loose_tess().map(|t| t.id).collect::<Vec<_>>(), vec![shape]);
    let st = structure(&raw, &m).unwrap();
    assert!(!st.nodes[&st.instances[0].node].contains(&note_set));
    let pl = placed_mesh(&raw, 1e-3, 0.1, 1).unwrap().expect("an assembly");
    // two instances of (the exact triangle + the triangulated set), no annotation triangle
    assert_eq!(pl.mesh.tri.len(), 4);
    assert_eq!(pl.mesh.nrm.len(), 4);
    let mut faces = pl.mesh.face.clone();
    faces.sort_unstable();
    assert_eq!(faces, vec![0, 1, 2, 3]);
    assert_eq!(pl.colors.len(), 4);
    assert!(pl.levels.iter().all(|l| l.tri.len() >= 2 && l.nrm.len() == l.tri.len() && l.tag.len() == l.tri.len()));
}

fn raw_path(raw: &[u8]) -> String {
    let p = std::env::temp_dir().join(format!("brep_asm_{}.stp", std::process::id()));
    std::fs::write(&p, raw).unwrap();
    p.to_string_lossy().into_owned()
}
