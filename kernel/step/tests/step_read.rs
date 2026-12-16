//! STEP reading: units, colours, cavities, curve forms, triangulated sets and the entity use report, on small files
//! written by hand (a cube is a closed shell of six planes).
use brep::geom::*;
use step::{curve, curve_in, from_bytes_in, model, surface, Units};

struct File { ents: Vec<String>, next: u32 }
impl File {
    fn new() -> File { File { ents: vec![], next: 1 } }
    fn add(&mut self, body: &str) -> u32 { let id = self.next; self.next += 1; self.ents.push(format!("#{id}={body};")); id }
    fn point(&mut self, p: V) -> u32 { self.add(&format!("CARTESIAN_POINT('',({:?},{:?},{:?}))", p[0], p[1], p[2])) }
    fn dir(&mut self, p: V) -> u32 { self.add(&format!("DIRECTION('',({:?},{:?},{:?}))", p[0], p[1], p[2])) }
    fn bytes(&self) -> Vec<u8> {
        format!("ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('t','',(''),(''),'','','');\nFILE_SCHEMA(('AP242'));\nENDSEC;\nDATA;\n{}\nENDSEC;\nEND-ISO-10303-21;\n", self.ents.join("\n")).into_bytes()
    }
    /// SHAPE_REPRESENTATION of `items` in a new context with the given unit entities
    fn context(&mut self, units: &[u32]) -> u32 {
        let l: Vec<String> = units.iter().map(|u| format!("#{u}")).collect();
        self.add(&format!("(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT(({})) REPRESENTATION_CONTEXT('',''))", l.join(",")))
    }
    fn rep(&mut self, items: &[u32], ctx: u32) -> u32 {
        let l: Vec<String> = items.iter().map(|u| format!("#{u}")).collect();
        self.add(&format!("SHAPE_REPRESENTATION('',({}),#{ctx})", l.join(",")))
    }
    fn si(&mut self, prefix: &str, name: &str) -> u32 { self.add(&format!("(NAMED_UNIT(*) {}_UNIT() SI_UNIT({prefix},.{name}.))", if name == "METRE" { "LENGTH" } else { "PLANE_ANGLE" })) }
    /// a conversion based unit: `factor` of `base`
    fn conv(&mut self, name: &str, factor: f64, base: u32, angle: bool) -> u32 {
        let (kind, m) = if angle { ("PLANE_ANGLE", "PLANE_ANGLE_MEASURE") } else { ("LENGTH", "LENGTH_MEASURE") };
        let mu = self.add(&format!("{kind}_MEASURE_WITH_UNIT({m}({factor:?}),#{base})"));
        let dim = self.add("DIMENSIONAL_EXPONENTS(1.,0.,0.,0.,0.,0.,0.)");
        self.add(&format!("(CONVERSION_BASED_UNIT('{name}',#{mu}) NAMED_UNIT(#{dim}) {kind}_UNIT())"))
    }
    /// a cube [o, o+s]^3 with outward normals; returns (shell, faces in the order -z +z -y +y -x +x)
    fn cube(&mut self, o: V, s: f64) -> (u32, Vec<u32>) {
        let v: Vec<V> = (0..8).map(|i| [o[0] + s * (i & 1) as f64, o[1] + s * (i >> 1 & 1) as f64, o[2] + s * (i >> 2) as f64]).collect();
        let vp: Vec<u32> = v.iter().map(|&p| { let c = self.point(p); self.add(&format!("VERTEX_POINT('',#{c})")) }).collect();
        let mut edge = std::collections::HashMap::new();
        for a in 0..8usize { for b in a + 1..8 { if (a ^ b).count_ones() == 1 {
            let (c, d) = (self.point(v[a]), self.dir(sub(v[b], v[a])));
            let vec = self.add(&format!("VECTOR('',#{d},{s:?})"));
            let line = self.add(&format!("LINE('',#{c},#{vec})"));
            edge.insert((a, b), self.add(&format!("EDGE_CURVE('',#{},#{},#{line},.T.)", vp[a], vp[b])));
        } } }
        let cycles: [([usize; 4], V); 6] = [([0, 2, 3, 1], [0.0, 0.0, -1.0]), ([4, 5, 7, 6], [0.0, 0.0, 1.0]), ([0, 1, 5, 4], [0.0, -1.0, 0.0]), ([2, 6, 7, 3], [0.0, 1.0, 0.0]), ([0, 4, 6, 2], [-1.0, 0.0, 0.0]), ([1, 3, 7, 5], [1.0, 0.0, 0.0])];
        let mut faces = vec![];
        for (c, n) in cycles {
            let oes: Vec<String> = (0..4).map(|k| {
                let (a, b) = (c[k], c[(k + 1) % 4]);
                let (e, same) = if a < b { (edge[&(a, b)], true) } else { (edge[&(b, a)], false) };
                format!("#{}", self.add(&format!("ORIENTED_EDGE('',*,*,#{e},.{}.)", if same { "T" } else { "F" })))
            }).collect();
            let lp = self.add(&format!("EDGE_LOOP('',({}))", oes.join(",")));
            let fb = self.add(&format!("FACE_OUTER_BOUND('',#{lp},.T.)"));
            let (p, z) = (self.point(v[c[0]]), self.dir(n));
            let x = self.dir(unit(sub(v[c[1]], v[c[0]])));
            let ax = self.add(&format!("AXIS2_PLACEMENT_3D('',#{p},#{z},#{x})"));
            let pl = self.add(&format!("PLANE('',#{ax})"));
            faces.push(self.add(&format!("ADVANCED_FACE('',(#{fb}),#{pl},.T.)")));
        }
        let l: Vec<String> = faces.iter().map(|f| format!("#{f}")).collect();
        (self.add(&format!("CLOSED_SHELL('',({}))", l.join(","))), faces)
    }
    /// presentation style assignment with a surface fill of the colour entity
    fn style(&mut self, colour: u32) -> u32 {
        let fac = self.add(&format!("FILL_AREA_STYLE_COLOUR('',#{colour})"));
        let fas = self.add(&format!("FILL_AREA_STYLE('',(#{fac}))"));
        let sfa = self.add(&format!("SURFACE_STYLE_FILL_AREA(#{fas})"));
        self.usage(sfa)
    }
    fn usage(&mut self, style: u32) -> u32 {
        let sss = self.add(&format!("SURFACE_SIDE_STYLE('',(#{style}))"));
        let ssu = self.add(&format!("SURFACE_STYLE_USAGE(.BOTH.,#{sss})"));
        self.add(&format!("PRESENTATION_STYLE_ASSIGNMENT((#{ssu}))"))
    }
    fn rgb(&mut self, r: f64, g: f64, b: f64) -> u32 { self.add(&format!("COLOUR_RGB('',{r:?},{g:?},{b:?})")) }
}

fn mm_file(f: &mut File) -> u32 { let l = f.si(".MILLI.", "METRE"); let a = f.si("$", "RADIAN"); f.context(&[l, a]) }

#[test]
fn centimetres_become_millimetres_and_degrees_radians() {
    let mut f = File::new();
    let (cm, rad) = (f.si(".CENTI.", "METRE"), f.si("$", "RADIAN"));
    let deg = f.conv("DEGREE", std::f64::consts::PI / 180.0, rad, true);
    let ctx = f.context(&[cm, deg]);
    let (shell, _) = f.cube([0.0; 3], 1.0);
    let solid = f.add(&format!("MANIFOLD_SOLID_BREP('',#{shell})"));
    f.rep(&[solid], ctx);
    let im = from_bytes_in(&f.bytes(), 1, Units::Model).unwrap();
    let b = &im.body;
    let hi = b.vertices.iter().map(|(_, v)| v.p[0]).fold(f64::MIN, f64::max);
    assert!((hi - 10.0).abs() < 1e-9, "1 cm is {hi} mm");
    assert!((im.diag - 10.0 * 3f64.sqrt()).abs() < 1e-9);
    let faces: Vec<_> = b.faces.ids().collect();
    assert!((brep::mesh::volume(b, &faces).0 - 1000.0).abs() < 1e-6);
    // normalized: unit diagonal, the diagonal in mm
    let n = from_bytes_in(&f.bytes(), 1, Units::Normalized).unwrap();
    assert!((n.diag - im.diag).abs() < 1e-9);
    let (m, _) = model(&f.bytes(), 1).unwrap();
    assert!((m.rad(1) - std::f64::consts::PI / 180.0).abs() < 1e-15, "angles in radians");
    assert!(im.report.warnings.iter().all(|w| !w.contains("unit")), "{:?}", im.report.warnings);
}

#[test]
fn inch_through_a_millimetre_base_and_missing_units_are_reported() {
    let mut f = File::new();
    let mmu = f.si(".MILLI.", "METRE");
    let inch = f.conv("INCH", 25.4, mmu, false);
    let ctx = f.context(&[inch]);
    let p = f.point([1.0, 0.0, 0.0]);
    f.rep(&[p], ctx);
    let (m, _) = model(&f.bytes(), 1).unwrap();
    assert!((m.mm(p) - 25.4).abs() < 1e-12);
    assert!(m.u.warnings.iter().any(|w| w.contains("no plane angle unit")), "{:?}", m.u.warnings);
    // no unit at all: millimetres, with a warning
    let mut g = File::new();
    let ctx = g.context(&[]);
    let p = g.point([1.0, 0.0, 0.0]);
    g.rep(&[p], ctx);
    let (m, _) = model(&g.bytes(), 1).unwrap();
    assert_eq!(m.mm(p), 1.0);
    assert!(m.u.warnings.iter().any(|w| w.contains("no length unit")));
}

#[test]
fn a_file_that_mixes_units_converts_each_entity_by_its_representation() {
    let mut f = File::new();
    let c1 = mm_file(&mut f);
    let mmu = f.si(".MILLI.", "METRE");
    let inch = f.conv("INCH", 25.4, mmu, false);
    let c2 = f.context(&[inch]);
    let (a, b) = (f.point([1.0, 0.0, 0.0]), f.point([1.0, 0.0, 0.0]));
    f.rep(&[a], c1);
    f.rep(&[b], c2);
    let (m, _) = model(&f.bytes(), 1).unwrap();
    assert_eq!((m.mm(a), m.mm(b)), (1.0, 25.4));
    assert!(m.u.warnings.iter().any(|w| w.contains("different unit pairs")));
}

#[test]
fn cavities_have_reversed_faces_and_subtract_from_the_volume() {
    let mut f = File::new();
    let ctx = mm_file(&mut f);
    let (outer, _) = f.cube([0.0; 3], 10.0);
    let (cavity, _) = f.cube([4.0, 4.0, 4.0], 2.0);
    let wrapped = f.add(&format!("ORIENTED_CLOSED_SHELL('',*,#{cavity},.F.)"));
    let solid = f.add(&format!("BREP_WITH_VOIDS('',#{outer},(#{wrapped}))"));
    f.rep(&[solid], ctx);
    let im = from_bytes_in(&f.bytes(), 1, Units::Model).unwrap();
    assert_eq!(im.body.faces.len(), 12, "no face lost, none duplicated");
    assert_eq!(im.solids.len(), 1);
    let s = &im.solids[0];
    assert_eq!(s.voids.len(), 1);
    let vol = |sh: brep::topo::Id<brep::topo::Shell>| brep::mesh::volume(&im.body, &im.body.shells.get(sh).faces).0;
    assert!((vol(s.outer) - 1000.0).abs() < 1e-6 && (vol(s.voids[0]) + 8.0).abs() < 1e-6, "{} {}", vol(s.outer), vol(s.voids[0]));
    let all: Vec<_> = im.body.shell_faces().collect();
    assert!((brep::mesh::volume(&im.body, &all).0 - 992.0).abs() < 1e-6);
    let c = brep::check::check(&im.body, 3, 1);
    assert_eq!((c.loops_open, c.edge_use, c.orientation), (0, 0, 0));
}

#[test]
fn a_cavity_shell_used_both_ways_is_copied_not_shared() {
    let mut f = File::new();
    let ctx = mm_file(&mut f);
    let (cube, _) = f.cube([0.0; 3], 2.0);
    let (keep, flip) = (f.add(&format!("ORIENTED_CLOSED_SHELL('',*,#{cube},.T.)")), f.add(&format!("ORIENTED_CLOSED_SHELL('',*,#{cube},.F.)")));
    let solid = f.add(&format!("BREP_WITH_VOIDS('',#{cube},(#{flip}))"));
    let other = f.add(&format!("MANIFOLD_SOLID_BREP('',#{keep})"));
    f.rep(&[solid, other], ctx);
    let im = from_bytes_in(&f.bytes(), 1, Units::Model).unwrap();
    let vols: Vec<f64> = im.body.shells.iter().map(|(_, s)| brep::mesh::volume(&im.body, &s.faces).0).collect();
    let (pos, neg) = (vols.iter().filter(|&&v| (v - 8.0).abs() < 1e-9).count(), vols.iter().filter(|&&v| (v + 8.0).abs() < 1e-9).count());
    assert_eq!((pos, neg), (1, 1), "{vols:?}");
}

#[test]
fn colours_the_most_specific_item_wins_and_transparency_is_kept() {
    let mut f = File::new();
    let ctx = mm_file(&mut f);
    let (shell, faces) = f.cube([0.0; 3], 1.0);
    let solid = f.add(&format!("MANIFOLD_SOLID_BREP('',#{shell})"));
    f.rep(&[solid], ctx);
    let (red, green, blue) = (f.rgb(1.0, 0.0, 0.0), f.rgb(0.0, 1.0, 0.0), f.add("DRAUGHTING_PRE_DEFINED_COLOUR('blue')"));
    let (sr, sg, sb) = (f.style(red), f.style(green), f.style(blue));
    f.add(&format!("STYLED_ITEM('',(#{sr}),#{solid})"));
    f.add(&format!("STYLED_ITEM('',(#{sg}),#{})", faces[1]));
    // an over-riding item on another face, with transparency through a rendering with properties
    let tr = f.add("SURFACE_STYLE_TRANSPARENT(0.5)");
    let rend = f.add(&format!("SURFACE_STYLE_RENDERING_WITH_PROPERTIES(.NORMAL_SHADING.,#{blue},(#{tr}))"));
    let st = f.usage(rend);
    let base = f.add(&format!("STYLED_ITEM('',(#{sb}),#{})", faces[2]));
    f.add(&format!("OVER_RIDING_STYLED_ITEM('',(#{st}),#{},#{base})", faces[2]));
    let im = from_bytes_in(&f.bytes(), 1, Units::Model).unwrap();
    let c = |face: u32| im.styles.leaf[&face];
    let px = |c: u32| [c & 255, c >> 8 & 255, c >> 16 & 255, c >> 24];
    assert_eq!(px(c(faces[0])), [255, 0, 0, 255], "the solid's colour reaches its faces");
    assert_eq!(px(c(faces[1])), [0, 255, 0, 255], "a face's own colour wins");
    assert_eq!(px(c(faces[2])), [0, 0, 255, 128], "over-riding item, pre-defined colour, half transparent");
    let ids: Vec<_> = im.body.shell_faces().collect();
    assert_eq!(im.face_colors(&ids).len(), 6);
    assert!(im.report.warnings.is_empty(), "{:?}", im.report.warnings);
}

#[test]
fn triangulated_sets_strips_fans_point_numbers_and_links() {
    let mut f = File::new();
    let ctx = mm_file(&mut f);
    let (shell, faces) = f.cube([0.0; 3], 1.0);
    let solid = f.add(&format!("MANIFOLD_SOLID_BREP('',#{shell})"));
    let cl = f.add("COORDINATES_LIST('',4,((0.,0.,0.),(1.,0.,0.),(1.,1.,0.),(0.,1.,0.)))");
    // a strip, a fan and plain triangles over point numbers 2..4 (pnindex), the last one linked to a cube face
    let strip = f.add(&format!("COMPLEX_TRIANGULATED_SURFACE_SET('',#{cl},4,((0.,0.,1.)),(),((1,2,4,3)),())"));
    let fan = f.add(&format!("COMPLEX_TRIANGULATED_SURFACE_SET('',#{cl},4,((0.,0.,1.)),(),(),((1,2,3,4)))"));
    let plain = f.add(&format!("TRIANGULATED_FACE('',#{cl},4,((0.,0.,1.)),$,(2,3,4),((1,2,3)))"));
    let linked = f.add(&format!("TRIANGULATED_FACE('',#{cl},4,((0.,0.,1.)),#{},(),((1,2,3)))", faces[0]));
    // normals against the winding: the triangle is turned over
    let down = f.add(&format!("TRIANGULATED_SURFACE_SET('',#{cl},4,((0.,0.,-1.)),(),((1,2,3)))"));
    f.rep(&[solid, strip, fan, plain, linked, down], ctx);
    let im = from_bytes_in(&f.bytes(), 1, Units::Model).unwrap();
    let t = |id: u32| im.tess.iter().find(|t| t.id == id).unwrap();
    assert_eq!(t(strip).tri, vec![[0, 1, 3], [3, 1, 2]]);
    assert_eq!(t(fan).tri, vec![[0, 1, 2], [0, 2, 3]]);
    assert_eq!(t(plain).tri, vec![[1, 2, 3]]);
    assert_eq!(t(down).tri, vec![[0, 2, 1]]);
    let loose: Vec<u32> = im.loose_tess().map(|t| t.id).collect();
    assert_eq!(loose, vec![strip, fan, plain, down], "the face linked to an imported face is kept but not added");
    assert_eq!(t(linked).link, Some(faces[0]));
}

#[test]
fn the_report_lists_what_no_reader_used_and_nothing_else() {
    let mut f = File::new();
    let ctx = mm_file(&mut f);
    let (shell, _) = f.cube([0.0; 3], 1.0);
    let solid = f.add(&format!("MANIFOLD_SOLID_BREP('',#{shell})"));
    f.rep(&[solid], ctx);
    f.add("SOME_UNKNOWN_ENTITY('x')");
    f.add("(ALPHA_PART() BETA_PART(1.))");
    let im = from_bytes_in(&f.bytes(), 1, Units::Model).unwrap();
    let r = &im.report;
    assert_eq!(r.unconsumed.get("SOME_UNKNOWN_ENTITY"), Some(&1));
    assert_eq!(r.unconsumed.get("ALPHA_PART+BETA_PART"), Some(&1));
    assert_eq!(r.unconsumed.len(), 2, "{:?}", r.unconsumed);
    assert_eq!(r.entities - r.consumed, 2);
}

fn one_curve(extra: &[&str]) -> (step::M, Vec<u32>) {
    let mut f = File::new();
    let pts: Vec<u32> = [[0.0, 0.0, 0.0], [1.0, 2.0, 0.0], [3.0, 2.0, 0.0], [4.0, 0.0, 0.0]].iter().map(|&p| f.point(p)).collect();
    let l: Vec<String> = pts.iter().map(|p| format!("#{p}")).collect();
    let ids = extra.iter().map(|e| f.add(&e.replace("@P", &l.join(",")))).collect();
    let (mut m, _) = model(&f.bytes(), 1).unwrap();
    m.sc = 1.0;
    m.off = [0.0; 3];
    (m, ids)
}

#[test]
fn b_spline_forms_without_stated_knots() {
    let (m, ids) = one_curve(&["BEZIER_CURVE('',3,(@P),.UNSPECIFIED.,.F.,.F.)", "QUASI_UNIFORM_CURVE('',2,(@P),.UNSPECIFIED.,.F.,.F.)", "UNIFORM_CURVE('',2,(@P),.UNSPECIFIED.,.F.,.F.)"]);
    let [bez, quasi, uni] = [0, 1, 2].map(|i| curve(&m, ids[i]).unwrap().unwrap());
    let (a, b) = bez.range();
    assert_eq!((a, b), (0.0, 1.0));
    assert!(norm(sub(bez.point(0.5), [(0.0 + 3.0 + 9.0 + 4.0) / 8.0, (0.0 + 6.0 + 6.0 + 0.0) / 8.0, 0.0])) < 1e-12);
    // quasi-uniform: clamped, interpolates its end control points
    let (a, b) = quasi.range();
    assert!(norm(sub(quasi.point(a), [0.0; 3])) < 1e-12 && norm(sub(quasi.point(b), [4.0, 0.0, 0.0])) < 1e-12);
    // uniform: unclamped, starts inside the control polygon
    let (a, _) = uni.range();
    assert!(norm(sub(uni.point(a), [0.0; 3])) > 0.1);
}

#[test]
fn polylines_trimmed_curves_and_intersection_curves_are_edge_curves() {
    let mut f = File::new();
    let (c, z, x) = (f.point([0.0; 3]), f.dir([0.0, 0.0, 1.0]), f.dir([1.0, 0.0, 0.0]));
    let ax = f.add(&format!("AXIS2_PLACEMENT_3D('',#{c},#{z},#{x})"));
    let circle = f.add(&format!("CIRCLE('',#{ax},2.)"));
    let (p0, p1) = (f.point([2.0, 0.0, 0.0]), f.point([0.0, 2.0, 0.0]));
    let along = f.add(&format!("TRIMMED_CURVE('',#{circle},(#{p0}),(#{p1}),.T.,.CARTESIAN.)"));
    let against = f.add(&format!("TRIMMED_CURVE('',#{circle},(#{p0}),(#{p1}),.F.,.CARTESIAN.)"));
    let poly = f.add(&format!("POLYLINE('',(#{p0},#{p1},#{c}))"));
    let surfaces = f.add("SURFACE_CURVE('',#1,(),.CURVE_3D.)");
    let inter = f.add(&format!("INTERSECTION_CURVE('',#{circle},(#{surfaces}),.CURVE_3D.)"));
    let (mut m, _) = model(&f.bytes(), 1).unwrap();
    m.sc = 1.0;
    m.off = [0.0; 3];
    let (a, b, p, i) = (curve(&m, along).unwrap().unwrap(), curve(&m, against).unwrap().unwrap(), curve(&m, poly).unwrap().unwrap(), curve(&m, inter).unwrap().unwrap());
    assert!(norm(sub(a.point(0.5), [2.0 * 0.5f64.cos(), 2.0 * 0.5f64.sin(), 0.0])) < 1e-12);
    assert!(norm(sub(b.point(-0.5), a.point(0.5))) < 1e-12, "the reversed circle runs the other way");
    assert!(b.periodic() && (b.range().0 + 2.0 * std::f64::consts::PI).abs() < 1e-12);
    assert!((p.range().1 - (2.0 * 2f64.sqrt() + 2.0)).abs() < 1e-12);
    assert!(norm(sub(i.point(1.0), a.point(1.0))) < 1e-12);
}

#[test]
fn the_display_file_carries_colours_and_added_triangles() {
    use brep::tess::Mesh;
    let mut f = File::new();
    let ctx = mm_file(&mut f);
    let cl = f.add("COORDINATES_LIST('',3,((0.,0.,0.),(1.,0.,0.),(0.,1.,0.)))");
    let set = f.add(&format!("TRIANGULATED_SURFACE_SET('',#{cl},3,((0.,0.,1.)),(),((1,2,3)))"));
    f.rep(&[set], ctx);
    let im = from_bytes_in(&f.bytes(), 1, Units::Model).unwrap();
    let mut m = Mesh::default();
    let loose: Vec<_> = im.loose_tess().collect();
    step::tessellated::append(&mut m.pos, &mut m.tri, &mut m.face, Some(&mut m.nrm), 4, &loose);
    assert_eq!((m.pos.len(), m.tri.len(), m.face.clone(), m.nrm.len()), (3, 1, vec![4], 1));
    assert!(m.nrm[0][0][2] > 0.999);
    let colors = [0u32, 0, 0, 0, 0xFF0000FF];
    let file = |c: &[u32]| meshio::kins2::bytes(&meshio::kins2::Scene::flat(&m, 1.0, vec![], 1.0, None, c));
    let b = file(&colors);
    let t = meshio::kins2::table(&b).unwrap();
    let e = t.iter().find(|e| &e.tag == b"COLR").expect("COLR section");
    assert_eq!(e.len, 4 + 4 * colors.len());
    assert_eq!(u32::from_le_bytes(b[e.at..e.at + 4].try_into().unwrap()), 5);
    assert_eq!(u32::from_le_bytes(b[e.at + 4 + 16..e.at + 4 + 20].try_into().unwrap()), 0xFF0000FF);
    assert_eq!(meshio::kins2::read(&b).unwrap().colors, colors);
    // no colour at all: the section is left out
    assert!(!meshio::kins2::table(&file(&[0, 0])).unwrap().iter().any(|e| &e.tag == b"COLR"));
}

#[test]
fn transparency_stated_beside_the_fill_area_applies_to_its_colour() {
    let mut f = File::new();
    let ctx = mm_file(&mut f);
    let (shell, faces) = f.cube([0.0; 3], 1.0);
    let solid = f.add(&format!("MANIFOLD_SOLID_BREP('',#{shell})"));
    f.rep(&[solid], ctx);
    let red = f.rgb(1.0, 0.0, 0.0);
    let fac = f.add(&format!("FILL_AREA_STYLE_COLOUR('',#{red})"));
    let fas = f.add(&format!("FILL_AREA_STYLE('',(#{fac}))"));
    let sfa = f.add(&format!("SURFACE_STYLE_FILL_AREA(#{fas})"));
    let (tr, grey) = (f.add("SURFACE_STYLE_TRANSPARENT(0.75)"), f.rgb(0.5, 0.5, 0.5));
    let rend = f.add(&format!("SURFACE_STYLE_RENDERING_WITH_PROPERTIES(.NORMAL_SHADING.,#{grey},(#{tr}))"));
    let sss = f.add(&format!("SURFACE_SIDE_STYLE('',(#{sfa},#{rend}))"));
    let ssu = f.add(&format!("SURFACE_STYLE_USAGE(.BOTH.,#{sss})"));
    let psa = f.add(&format!("PRESENTATION_STYLE_ASSIGNMENT((#{ssu}))"));
    f.add(&format!("STYLED_ITEM('',(#{psa}),#{})", faces[0]));
    let im = from_bytes_in(&f.bytes(), 1, Units::Model).unwrap();
    let c = im.styles.leaf[&faces[0]];
    assert_eq!([c & 255, c >> 8 & 255, c >> 16 & 255, c >> 24], [255, 0, 0, 64], "the fill area's colour, a quarter opaque");
    assert!(im.report.unconsumed.get("SURFACE_STYLE_TRANSPARENT").is_none() && im.report.unconsumed.get("SURFACE_STYLE_RENDERING_WITH_PROPERTIES").is_none());
}

#[test]
fn an_unstated_angle_unit_is_degrees_only_when_a_cone_cannot_be_radians() {
    let file = |angle: &str| {
        let mut f = File::new();
        let mmu = f.si(".MILLI.", "METRE");
        let ctx = f.context(&[mmu]);
        let (o, z, x) = (f.point([0.0; 3]), f.dir([0.0, 0.0, 1.0]), f.dir([1.0, 0.0, 0.0]));
        let ax = f.add(&format!("AXIS2_PLACEMENT_3D('',#{o},#{z},#{x})"));
        let cone = f.add(&format!("CONICAL_SURFACE('',#{ax},1.,{angle})"));
        f.rep(&[cone], ctx);
        let (m, _) = model(&f.bytes(), 1).unwrap();
        (m.rad(cone), m.u.warnings.clone())
    };
    let (r, w) = file("45.");
    assert!((r - std::f64::consts::PI / 180.0).abs() < 1e-15 && w.iter().any(|w| w.contains("degrees assumed")), "{r} {w:?}");
    let (r, w) = file("0.5");
    assert_eq!(r, 1.0);
    assert!(w.iter().any(|w| w.contains("radians assumed")));
}

/// Part 42 lets a cone radius R + v tan(a) go negative and a torus have minor > major: both reach points on the far side
#[test]
fn cone_and_spindle_torus_cover_the_far_side() {
    use brep::geom::{dist, Cone, Surf, Torus};
    let cone = Cone { t: 1.0, v0: -5.0, v1: 5.0 };
    for (u, v) in [(0.3, -2.0), (4.0, 3.0), (1.0, -4.5)] {
        let p = cone.point(u, v);
        assert!(dist(&cone, p) < 1e-12);
        let uv = cone.uv_of(p);
        assert!(norm_diff(cone.point(uv[0], uv[1]), p) < 1e-12);
    }
    let torus = Torus { big: 2.0, r: 5.0 };
    for (u, v) in [(0.3, 2.5), (5.0, 3.0), (1.0, 0.5)] {
        let p = torus.point(u, v);
        assert!(dist(&torus, p) < 1e-12);
        let uv = torus.uv_of(p);
        assert!(norm_diff(torus.point(uv[0], uv[1]), p) < 1e-12);
    }
}
fn norm_diff(a: [f64; 3], b: [f64; 3]) -> f64 { ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt() }

/// a disc bounded by a closed B-spline circle (a closed curve that is not periodic): its seam vertex is both ends of the
/// parameter range, so the one edge runs the whole range and the face meshes
#[test]
fn an_edge_around_a_closed_b_spline_circle_runs_the_whole_range() {
    let mut f = File::new();
    let ctx = mm_file(&mut f);
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let r = 5.0;
    let ring = [[r, 0.0], [r, r], [0.0, r], [-r, r], [-r, 0.0], [-r, -r], [0.0, -r], [r, -r], [r, 0.0]];
    let pts: Vec<String> = ring.iter().map(|q| format!("#{}", f.point([q[0], q[1], 0.0]))).collect();
    let weights: Vec<String> = (0..9).map(|i| format!("{:?}", if i % 2 == 1 { w } else { 1.0 })).collect();
    let circle = f.add(&format!("(BOUNDED_CURVE() B_SPLINE_CURVE(2,({}),.UNSPECIFIED.,.T.,.F.) B_SPLINE_CURVE_WITH_KNOTS((3,2,2,2,3),(0.,1.,2.,3.,4.),.UNSPECIFIED.) CURVE() GEOMETRIC_REPRESENTATION_ITEM() RATIONAL_B_SPLINE_CURVE(({})) REPRESENTATION_ITEM(''))", pts.join(","), weights.join(",")));
    let v0 = { let p = f.point([r, 0.0, 0.0]); f.add(&format!("VERTEX_POINT('',#{p})")) };
    let edge = f.add(&format!("EDGE_CURVE('',#{v0},#{v0},#{circle},.T.)"));
    let oe = f.add(&format!("ORIENTED_EDGE('',*,*,#{edge},.T.)"));
    let lp = f.add(&format!("EDGE_LOOP('',(#{oe}))"));
    let fb = f.add(&format!("FACE_OUTER_BOUND('',#{lp},.T.)"));
    let (o, z, x) = (f.point([0.0; 3]), f.dir([0.0, 0.0, 1.0]), f.dir([1.0, 0.0, 0.0]));
    let ax = f.add(&format!("AXIS2_PLACEMENT_3D('',#{o},#{z},#{x})"));
    let pl = f.add(&format!("PLANE('',#{ax})"));
    let face = f.add(&format!("ADVANCED_FACE('',(#{fb}),#{pl},.T.)"));
    let sh = f.add(&format!("OPEN_SHELL('',(#{face}))"));
    f.rep(&[sh], ctx);
    let im = from_bytes_in(&f.bytes(), 1, Units::Model).unwrap();
    let (_, e) = im.body.edges.iter().next().unwrap();
    assert!((e.t[1] - e.t[0] - 4.0).abs() < 1e-9, "edge range {:?}", e.t);
    let faces: Vec<_> = im.body.faces.iter().map(|(i, _)| i).collect();
    let (mesh, st) = brep::tess::tessellate(&im.body, &faces, &brep::tess::Opts { chord: 1e-3, ..Default::default() }, 1);
    assert_eq!(st.empty, 0);
    let area: f64 = mesh.tri.iter().map(|t| { let p = |k: usize| mesh.pos[t[k] as usize]; let c = cross(sub(p(1), p(0)), sub(p(2), p(0))); 0.5 * norm(c) }).sum();
    assert!((area - std::f64::consts::PI * r * r).abs() < 0.01 * std::f64::consts::PI * r * r, "area {area}");
}

/// a hemisphere cut along a meridian that its loop uses in both directions: the loop winds once around the pole, and
/// the pole line between the two uses of the meridian takes up that period
#[test]
fn a_cap_cut_along_a_meridian_has_its_pole_line() {
    let mut f = File::new();
    let ctx = mm_file(&mut f);
    let r = 5.0;
    let axis = |f: &mut File, z: V, x: V| { let (o, z, x) = (f.point([0.0; 3]), f.dir(z), f.dir(x)); f.add(&format!("AXIS2_PLACEMENT_3D('',#{o},#{z},#{x})")) };
    let vertex = |f: &mut File, p: V| { let c = f.point(p); f.add(&format!("VERTEX_POINT('',#{c})")) };
    let (v0, pole) = (vertex(&mut f, [r, 0.0, 0.0]), vertex(&mut f, [0.0, 0.0, r]));
    let (a, b) = (axis(&mut f, [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]), axis(&mut f, [0.0, -1.0, 0.0], [1.0, 0.0, 0.0]));
    let (c0, c1) = (f.add(&format!("CIRCLE('',#{a},{r:?})")), f.add(&format!("CIRCLE('',#{b},{r:?})")));
    let equator = f.add(&format!("EDGE_CURVE('',#{v0},#{v0},#{c0},.T.)"));
    let meridian = f.add(&format!("EDGE_CURVE('',#{v0},#{pole},#{c1},.T.)"));
    let oe: Vec<String> = [(equator, "T"), (meridian, "T"), (meridian, "F")].iter().map(|(e, s)| format!("#{}", f.add(&format!("ORIENTED_EDGE('',*,*,#{e},.{s}.)")))).collect();
    let lp = f.add(&format!("EDGE_LOOP('',({}))", oe.join(",")));
    let fb = f.add(&format!("FACE_OUTER_BOUND('',#{lp},.T.)"));
    let ax = axis(&mut f, [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let sph = f.add(&format!("SPHERICAL_SURFACE('',#{ax},{r:?})"));
    let face = f.add(&format!("ADVANCED_FACE('',(#{fb}),#{sph},.T.)"));
    let sh = f.add(&format!("OPEN_SHELL('',(#{face}))"));
    f.rep(&[sh], ctx);
    let im = from_bytes_in(&f.bytes(), 1, Units::Model).unwrap();
    let faces: Vec<_> = im.body.faces.iter().map(|(i, _)| i).collect();
    let (mesh, st) = brep::tess::tessellate(&im.body, &faces, &brep::tess::Opts { chord: 1e-3, ..Default::default() }, 1);
    assert_eq!(st.empty, 0);
    let area: f64 = mesh.tri.iter().map(|t| { let p = |k: usize| mesh.pos[t[k] as usize]; 0.5 * norm(cross(sub(p(1), p(0)), sub(p(2), p(0)))) }).sum();
    let exact = 2.0 * std::f64::consts::PI * r * r;
    assert!((area - exact).abs() < 0.01 * exact, "area {area} of {exact}");
}

#[test]
fn malformed_knot_and_weight_lists_are_errors_not_truncated_or_allocated() {
    let bad = |mults: &str, knots: &str| format!("B_SPLINE_CURVE_WITH_KNOTS('',3,(@P),.UNSPECIFIED.,.F.,.F.,({mults}),({knots}),.UNSPECIFIED.)");
    let cases = [
        bad("4,4", "0.,1."),                    // the well-formed control
        bad("2000000000,4", "0.,1."),           // a multiplicity far beyond any knot vector
        bad("-1,9", "0.,1."),                   // negative multiplicity
        bad("0,8", "0.,1."),                    // multiplicity below one
        bad("4,4", "0.,1.,2."),                 // lists of different lengths
        bad("4,3", "0.,1."),                    // knot count is not points + degree + 1
        "(B_SPLINE_CURVE(3,(@P),.UNSPECIFIED.,.F.,.F.) B_SPLINE_CURVE_WITH_KNOTS((4,4),(0.,1.),.UNSPECIFIED.) RATIONAL_B_SPLINE_CURVE((1.,1.,1.)) REPRESENTATION_ITEM(''))".to_string(), // fewer weights than points
    ];
    let refs: Vec<&str> = cases.iter().map(|s| s.as_str()).collect();
    let (m, ids) = one_curve(&refs);
    assert!(curve(&m, ids[0]).unwrap().is_some(), "the control is a curve");
    for (i, &id) in ids.iter().enumerate().skip(1) { assert!(curve(&m, id).is_err(), "case {i} must be an error"); }
}

#[test]
fn one_invalid_curve_or_surface_is_reported_and_the_rest_of_the_file_imports() {
    let mut f = File::new();
    let ctx = mm_file(&mut f);
    let (shell, _) = f.cube([0.0; 3], 10.0);
    let p: Vec<u32> = (0..4).map(|i| f.point([i as f64, (i % 2) as f64, 0.0])).collect();
    let (v0, v1) = (f.add(&format!("VERTEX_POINT('',#{})", p[0])), f.add(&format!("VERTEX_POINT('',#{})", p[3])));
    let curve = f.add(&format!("B_SPLINE_CURVE_WITH_KNOTS('',3,(#{},#{},#{},#{}),.UNSPECIFIED.,.F.,.F.,(4,3),(0.,1.),.UNSPECIFIED.)", p[0], p[1], p[2], p[3]));
    let edge = f.add(&format!("EDGE_CURVE('',#{v0},#{v1},#{curve},.T.)"));
    let surf = f.add(&format!("B_SPLINE_SURFACE_WITH_KNOTS('',1,1,((#{},#{}),(#{},#{})),.UNSPECIFIED.,.F.,.F.,.F.,(2,3),(2,2),(0.,1.),(0.,1.),.UNSPECIFIED.)", p[0], p[1], p[2], p[3]));
    let face = f.add(&format!("ADVANCED_FACE('',(),#{surf},.T.)"));
    f.rep(&[shell], ctx);
    let im = from_bytes_in(&f.bytes(), 1, Units::Model).expect("one bad entity must not fail the file");
    assert_eq!(im.body.faces.len(), 6);
    let said = |id: u32| im.report.warnings.iter().any(|w| w.contains(&format!("#{id}")));
    assert!(said(edge) && said(face), "{:?}", im.report.warnings);
}

#[test]
fn triangles_that_cannot_be_used_are_counted_not_dropped_silently() {
    let mut f = File::new();
    let ctx = mm_file(&mut f);
    let cl = f.add("COORDINATES_LIST('',4,((0.,0.,0.),(1.,0.,0.),(1.,1.,0.),(0.,1.,0.)))");
    // point numbers are positions in the pnindex (2,3,4): 0, a negative number and 4 (past its end) are out of range
    let set = f.add(&format!("TRIANGULATED_SURFACE_SET('',#{cl},4,((0.,0.,1.)),(2,3,4),((1,2,3),(0,1,2),(-1,2,3),(1,2,4),(1,1,2),(1,2,3,4)))"));
    let strips = f.add(&format!("COMPLEX_TRIANGULATED_SURFACE_SET('',#{cl},4,((0.,0.,1.)),(),((1,2),(1,2,3)),((1,2)))"));
    f.rep(&[set, strips], ctx);
    let im = from_bytes_in(&f.bytes(), 1, Units::Model).unwrap();
    let t = |id: u32| im.tess.iter().find(|t| t.id == id).expect("the set is kept with its usable triangles");
    assert_eq!(t(set).tri, vec![[1, 2, 3]]);
    assert_eq!(t(strips).tri.len(), 1);
    let w = |id: u32| im.report.warnings.iter().find(|w| w.contains(&format!("#{id}"))).cloned().unwrap_or_default();
    assert!(w(set).contains("3 triangles refer to points outside") && w(set).contains("1 degenerate") && w(set).contains("1 malformed"), "{}", w(set));
    assert!(w(strips).contains("2 malformed"), "{}", w(strips));
}

/// a model of unit scale around the entities written by `build`
fn model_of(build: impl FnOnce(&mut File) -> Vec<u32>) -> (step::M, Vec<u32>) {
    let mut f = File::new();
    let ids = build(&mut f);
    let (mut m, _) = model(&f.bytes(), 1).unwrap();
    m.sc = 1.0;
    m.off = [0.0; 3];
    (m, ids)
}
fn frame(f: &mut File, o: V) -> u32 { let (o, z, x) = (f.point(o), f.dir([0.0, 0.0, 1.0]), f.dir([1.0, 0.0, 0.0])); f.add(&format!("AXIS2_PLACEMENT_3D('',#{o},#{z},#{x})")) }
fn close(a: V, b: V) -> bool { norm_diff(a, b) < 1e-9 }

#[test]
fn a_parabola_arc_between_its_hint_points() {
    let (m, ids) = model_of(|f| { let ax = frame(f, [0.0; 3]); vec![f.add(&format!("PARABOLA('',#{ax},2.)"))] });
    // y^2 = 4 F x for F = 2, through the points at t = -1 and t = 2 of (F t^2, 2 F t)
    let c = curve_in(&m, ids[0], &[[2.0, -4.0, 0.0], [8.0, 8.0, 0.0]]).unwrap().unwrap();
    let (a, b) = c.range();
    assert!(close(c.point(a), [2.0, -4.0, 0.0]) && close(c.point(b), [8.0, 8.0, 0.0]));
    for k in 0..=10 { let p = c.point(a + (b - a) * k as f64 / 10.0); assert!((p[1] * p[1] - 8.0 * p[0]).abs() < 1e-9, "{p:?}"); }
    assert!(curve(&m, ids[0]).unwrap().is_none(), "without points on it the arc has no extent: reported unsupported");
}

#[test]
fn a_hyperbola_arc_between_its_hint_points() {
    let (m, ids) = model_of(|f| { let ax = frame(f, [0.0; 3]); vec![f.add(&format!("HYPERBOLA('',#{ax},3.,2.)"))] });
    let at = |t: f64| [3.0 * f64::cosh(t), 2.0 * f64::sinh(t), 0.0];
    let c = curve_in(&m, ids[0], &[at(-0.5), at(1.5)]).unwrap().unwrap();
    let (a, b) = c.range();
    assert!(close(c.point(a), at(-0.5)) && close(c.point(b), at(1.5)));
    for k in 0..=10 { let p = c.point(a + (b - a) * k as f64 / 10.0); assert!((p[0] * p[0] / 9.0 - p[1] * p[1] / 4.0 - 1.0).abs() < 1e-9, "{p:?}"); }
}

#[test]
fn a_composite_curve_runs_its_trimmed_segments_in_order() {
    let (m, ids) = model_of(|f| {
        let (o, d) = (f.point([0.0; 3]), f.dir([1.0, 0.0, 0.0]));
        let v = f.add(&format!("VECTOR('',#{d},1.)"));
        let line = f.add(&format!("LINE('',#{o},#{v})"));
        let seg1 = f.add(&format!("TRIMMED_CURVE('',#{line},(PARAMETER_VALUE(0.)),(PARAMETER_VALUE(5.)),.T.,.PARAMETER.)"));
        let ax = frame(f, [5.0, 5.0, 0.0]);
        let circle = f.add(&format!("CIRCLE('',#{ax},5.)"));
        let (p0, p1) = (f.point([5.0, 0.0, 0.0]), f.point([10.0, 5.0, 0.0]));
        let seg2 = f.add(&format!("TRIMMED_CURVE('',#{circle},(#{p0}),(#{p1}),.T.,.CARTESIAN.)"));
        let (s1, s2) = (f.add(&format!("COMPOSITE_CURVE_SEGMENT(.CONTINUOUS.,.T.,#{seg1})")), f.add(&format!("COMPOSITE_CURVE_SEGMENT(.CONTINUOUS.,.T.,#{seg2})")));
        let back = f.add(&format!("COMPOSITE_CURVE_SEGMENT(.CONTINUOUS.,.F.,#{seg2})"));
        vec![f.add(&format!("COMPOSITE_CURVE('',(#{s1},#{s2}),.F.)")), f.add(&format!("COMPOSITE_CURVE('',(#{back}),.F.)"))]
    });
    let c = curve(&m, ids[0]).unwrap().unwrap();
    assert_eq!(c.range(), (0.0, 2.0));
    let q = std::f64::consts::FRAC_1_SQRT_2;
    for (t, p) in [(0.0, [0.0, 0.0, 0.0]), (0.5, [2.5, 0.0, 0.0]), (1.0, [5.0, 0.0, 0.0]), (1.5, [5.0 + 5.0 * q, 5.0 - 5.0 * q, 0.0]), (2.0, [10.0, 5.0, 0.0])] { assert!(close(c.point(t), p), "t {t}: {:?}", c.point(t)); }
    // the joint is a break of the curve, so a mesh keeps it
    assert!(c.breaks(0.0, 2.0).unwrap().contains(&1.0));
    // a segment used against its sense runs backwards
    let r = curve(&m, ids[1]).unwrap().unwrap();
    assert!(close(r.point(0.0), [10.0, 5.0, 0.0]) && close(r.point(1.0), [5.0, 0.0, 0.0]));
}

#[test]
fn offset_trimmed_and_degenerate_toroidal_surfaces() {
    let (m, ids) = model_of(|f| {
        let ax = frame(f, [0.0; 3]);
        let (plane, cyl) = (f.add(&format!("PLANE('',#{ax})")), f.add(&format!("CYLINDRICAL_SURFACE('',#{ax},3.)")));
        vec![f.add(&format!("OFFSET_SURFACE('',#{plane},2.,.F.)")), f.add(&format!("OFFSET_SURFACE('',#{cyl},1.,.F.)")),
             f.add(&format!("RECTANGULAR_TRIMMED_SURFACE('',#{plane},0.,1.,0.,1.,.T.,.T.)")), f.add(&format!("RECTANGULAR_TRIMMED_SURFACE('',#{plane},0.,1.,0.,1.,.T.,.F.)")),
             f.add(&format!("DEGENERATE_TOROIDAL_SURFACE('',#{ax},2.,5.,.T.)"))]
    });
    let pts = [[0.0, 0.0, 0.0], [4.0, 4.0, 4.0]];
    let get = |i: usize| surface(&m, ids[i], &pts).unwrap();
    // the plane's normal is +z, the cylinder's is outward: the offsets move along them
    let (plane, _) = get(0).unwrap();
    for (u, v) in [(0.5, 0.5), (-1.0, 2.0)] { assert!((plane.point(u, v)[2] - 2.0).abs() < 1e-9); }
    let (cyl, _) = get(1).unwrap();
    for u in [0.3, 2.0, 5.0] { let p = cyl.point(u, 1.0); assert!(((p[0] * p[0] + p[1] * p[1]).sqrt() - 4.0).abs() < 1e-9); }
    // the trimmed plane is its basis (its loops bound it); trimmed with one direction reversed it is reported, not built
    assert!(get(2).is_some() && get(3).is_none());
    // the spindle: points of both parts lie on it and come back to the same point through the inverse
    let (torus, _) = get(4).unwrap();
    for (u, v) in [(0.4, 0.3), (2.0, 2.8), (4.0, 3.5)] {
        let p = torus.point(u, v);
        assert!(dist(torus.as_ref(), p) < 1e-9);
        let uv = torus.uv_of(p);
        assert!(norm_diff(torus.point(uv[0], uv[1]), p) < 1e-9);
    }
}

/// the area of the mesh of every face of `f` (tessellated at chord 1e-3 of the radius `r`), and its signed outward flux: the sum of
/// centroid . normal over the triangles, which is r times the area where the facets face away from the centre
fn mesh_area_and_flux(f: &File, r: f64) -> (f64, f64, usize) {
    let im = from_bytes_in(&f.bytes(), 1, Units::Model).unwrap();
    let faces: Vec<_> = im.body.faces.iter().map(|(i, _)| i).collect();
    let (mesh, st) = brep::tess::tessellate(&im.body, &faces, &brep::tess::Opts { chord: 1e-3 * r, ..Default::default() }, 1);
    let (mut a, mut flux) = (0.0, 0.0);
    for t in &mesh.tri {
        let p = |k: usize| mesh.pos[t[k] as usize];
        let n = cross(sub(p(1), p(0)), sub(p(2), p(0)));
        a += 0.5 * norm(n);
        flux += dot(mulv(addv(addv(p(0), p(1)), p(2)), 1.0 / 3.0), n) * 0.5;
    }
    (a, flux, st.empty)
}

/// the side of a cylinder between two circles with no seam edge: each loop wraps the period alone, and the two together bound the strip
#[test]
fn a_cylinder_between_two_circles_without_a_seam_meshes_its_whole_side() {
    let mut f = File::new();
    let ctx = mm_file(&mut f);
    let (r, h) = (5.0, 8.0);
    let vertex = |f: &mut File, p: V| { let c = f.point(p); f.add(&format!("VERTEX_POINT('',#{c})")) };
    let ring = |f: &mut File, z: f64, along: bool| {
        let v = vertex(f, [r, 0.0, z]);
        let ax = frame(f, [0.0, 0.0, z]);
        let c = f.add(&format!("CIRCLE('',#{ax},{r:?})"));
        let e = f.add(&format!("EDGE_CURVE('',#{v},#{v},#{c},.T.)"));
        let oe = f.add(&format!("ORIENTED_EDGE('',*,*,#{e},.{}.)", if along { "T" } else { "F" }));
        let lp = f.add(&format!("EDGE_LOOP('',(#{oe}))"));
        f.add(&format!("FACE_OUTER_BOUND('',#{lp},.T.)"))
    };
    // outward side: the bottom circle runs counter-clockwise seen from +z, the top one clockwise
    let (b0, b1) = (ring(&mut f, 0.0, true), ring(&mut f, h, false));
    let ax = frame(&mut f, [0.0; 3]);
    let cyl = f.add(&format!("CYLINDRICAL_SURFACE('',#{ax},{r:?})"));
    let face = f.add(&format!("ADVANCED_FACE('',(#{b0},#{b1}),#{cyl},.T.)"));
    let sh = f.add(&format!("OPEN_SHELL('',(#{face}))"));
    f.rep(&[sh], ctx);
    let (area, flux, empty) = mesh_area_and_flux(&f, r);
    let exact = 2.0 * std::f64::consts::PI * r * h;
    assert_eq!(empty, 0);
    assert!((area - exact).abs() < 0.01 * exact, "area {area} of {exact}");
    // the facets of an outward face lie on the cylinder: flux = (r) * area for the radial part
    assert!(flux > 0.0, "facets face inward: flux {flux}");
}

/// a hemisphere bounded by a circle through both poles (no edge ends at a pole inside it): the loop crosses the pole between two
/// samples, the face lies on its left, and the facets face outward
#[test]
fn a_hemisphere_cut_by_a_circle_through_its_poles_faces_outward() {
    let r = 5.0;
    // each hemisphere alone; its facets face outward whichever side of the circle the loop direction puts it on
    for along in [true, false] {
        let mut f = File::new();
        let ctx = mm_file(&mut f);
        let c = f.point([0.0, 0.0, r]);
        let v = f.add(&format!("VERTEX_POINT('',#{c})"));
        let (o, z, x) = (f.point([0.0; 3]), f.dir([0.0, 1.0, 0.0]), f.dir([1.0, 0.0, 0.0]));
        let ax = f.add(&format!("AXIS2_PLACEMENT_3D('',#{o},#{z},#{x})"));
        let circle = f.add(&format!("CIRCLE('',#{ax},{r:?})"));
        let e = f.add(&format!("EDGE_CURVE('',#{v},#{v},#{circle},.T.)"));
        let oe = f.add(&format!("ORIENTED_EDGE('',*,*,#{e},.{}.)", if along { "T" } else { "F" }));
        let lp = f.add(&format!("EDGE_LOOP('',(#{oe}))"));
        let fb = f.add(&format!("FACE_OUTER_BOUND('',#{lp},.T.)"));
        let ax = frame(&mut f, [0.0; 3]);
        let sph = f.add(&format!("SPHERICAL_SURFACE('',#{ax},{r:?})"));
        let face = f.add(&format!("ADVANCED_FACE('',(#{fb}),#{sph},.T.)"));
        let sh = f.add(&format!("OPEN_SHELL('',(#{face}))"));
        f.rep(&[sh], ctx);
        let (area, flux, empty) = mesh_area_and_flux(&f, r);
        let exact = 2.0 * std::f64::consts::PI * r * r;
        assert_eq!(empty, 0, "along {along}");
        assert!((area - exact).abs() < 0.01 * exact, "along {along}: area {area} of {exact}");
        assert!(flux > 0.0, "along {along}: facets face inward, flux {flux}");
    }
}

/// a closed B-spline circle whose ends differ by a hair (the file's tolerance) and whose edge starts and ends at one vertex: the edge
/// runs the whole range, not a point
#[test]
fn a_closed_spline_edge_with_a_gap_between_its_ends_still_runs_the_whole_range() {
    let mut f = File::new();
    let ctx = mm_file(&mut f);
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let r = 5.0;
    let ring = [[r, 0.0], [r, r], [0.0, r], [-r, r], [-r, 0.0], [-r, -r], [0.0, -r], [r, -r], [r, 0.02]];
    let pts: Vec<String> = ring.iter().map(|q| format!("#{}", f.point([q[0], q[1], 0.0]))).collect();
    let weights: Vec<String> = (0..9).map(|i| format!("{:?}", if i % 2 == 1 { w } else { 1.0 })).collect();
    let circle = f.add(&format!("(BOUNDED_CURVE() B_SPLINE_CURVE(2,({}),.UNSPECIFIED.,.F.,.F.) B_SPLINE_CURVE_WITH_KNOTS((3,2,2,2,3),(0.,1.,2.,3.,4.),.UNSPECIFIED.) CURVE() GEOMETRIC_REPRESENTATION_ITEM() RATIONAL_B_SPLINE_CURVE(({})) REPRESENTATION_ITEM(''))", pts.join(","), weights.join(",")));
    let v0 = { let p = f.point([r, 0.0, 0.0]); f.add(&format!("VERTEX_POINT('',#{p})")) };
    let edge = f.add(&format!("EDGE_CURVE('',#{v0},#{v0},#{circle},.T.)"));
    let oe = f.add(&format!("ORIENTED_EDGE('',*,*,#{edge},.T.)"));
    let lp = f.add(&format!("EDGE_LOOP('',(#{oe}))"));
    let fb = f.add(&format!("FACE_OUTER_BOUND('',#{lp},.T.)"));
    let (o, z, x) = (f.point([0.0; 3]), f.dir([0.0, 0.0, 1.0]), f.dir([1.0, 0.0, 0.0]));
    let ax = f.add(&format!("AXIS2_PLACEMENT_3D('',#{o},#{z},#{x})"));
    let pl = f.add(&format!("PLANE('',#{ax})"));
    let face = f.add(&format!("ADVANCED_FACE('',(#{fb}),#{pl},.T.)"));
    let sh = f.add(&format!("OPEN_SHELL('',(#{face}))"));
    f.rep(&[sh], ctx);
    let im = from_bytes_in(&f.bytes(), 1, Units::Model).unwrap();
    let (_, e) = im.body.edges.iter().next().unwrap();
    assert!((e.t[1] - e.t[0] - 4.0).abs() < 1e-9, "edge range {:?}", e.t);
}

/// a spherical cap bounded by one circle round the pole, no edge at the pole: the pole line closes the loop
#[test]
fn a_sphere_cap_bounded_by_one_circle_meshes_to_the_pole() {
    let mut f = File::new();
    let ctx = mm_file(&mut f);
    let (r, z0): (f64, f64) = (5.0, 3.0);
    let rc = (r * r - z0 * z0).sqrt();
    let c = f.point([rc, 0.0, z0]);
    let v = f.add(&format!("VERTEX_POINT('',#{c})"));
    let ax = frame(&mut f, [0.0, 0.0, z0]);
    let circle = f.add(&format!("CIRCLE('',#{ax},{rc:?})"));
    let e = f.add(&format!("EDGE_CURVE('',#{v},#{v},#{circle},.T.)"));
    let oe = f.add(&format!("ORIENTED_EDGE('',*,*,#{e},.T.)"));
    let lp = f.add(&format!("EDGE_LOOP('',(#{oe}))"));
    let fb = f.add(&format!("FACE_OUTER_BOUND('',#{lp},.T.)"));
    let ax = frame(&mut f, [0.0; 3]);
    let sph = f.add(&format!("SPHERICAL_SURFACE('',#{ax},{r:?})"));
    let face = f.add(&format!("ADVANCED_FACE('',(#{fb}),#{sph},.T.)"));
    let sh = f.add(&format!("OPEN_SHELL('',(#{face}))"));
    f.rep(&[sh], ctx);
    let (area, flux, empty) = mesh_area_and_flux(&f, r);
    let exact = 2.0 * std::f64::consts::PI * r * (r - z0);
    assert_eq!(empty, 0);
    assert!((area - exact).abs() < 0.01 * exact, "area {area} of {exact}");
    assert!(flux > 0.0, "facets face inward: flux {flux}");
}

/// a closed B-spline surface that is not periodic: the side of a cylinder as a rational quadratic circle (u, ends meeting in a
/// seam) swept along z (v, degree 1); `rows` of control points per circle point
fn spline_tube(f: &mut File, r: f64, h: f64) -> u32 {
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let ring = [[r, 0.0], [r, r], [0.0, r], [-r, r], [-r, 0.0], [-r, -r], [0.0, -r], [r, -r], [r, 0.0]];
    let rows: Vec<String> = ring.iter().map(|q| format!("(#{},#{})", f.point([q[0], q[1], 0.0]), f.point([q[0], q[1], h]))).collect();
    let ws: Vec<String> = (0..9).map(|i| { let x = if i % 2 == 1 { w } else { 1.0 }; format!("({x:?},{x:?})") }).collect();
    f.add(&format!("(BOUNDED_SURFACE() B_SPLINE_SURFACE(2,1,({}),.UNSPECIFIED.,.F.,.F.,.F.) B_SPLINE_SURFACE_WITH_KNOTS((3,2,2,2,3),(2,2),(0.,1.,2.,3.,4.),(0.,1.),.UNSPECIFIED.) GEOMETRIC_REPRESENTATION_ITEM() RATIONAL_B_SPLINE_SURFACE(({})) REPRESENTATION_ITEM('') SURFACE())", rows.join(","), ws.join(",")))
}

/// the circle of radius `r` about the z axis at height `z`, as a closed edge from the vertex at angle `a` as one loop
fn circle_bound(f: &mut File, r: f64, z: f64, a: f64, along: bool) -> u32 {
    let v = { let p = f.point([r * a.cos(), r * a.sin(), z]); f.add(&format!("VERTEX_POINT('',#{p})")) };
    let ax = frame(f, [0.0, 0.0, z]);
    let c = f.add(&format!("CIRCLE('',#{ax},{r:?})"));
    let e = f.add(&format!("EDGE_CURVE('',#{v},#{v},#{c},.T.)"));
    let oe = f.add(&format!("ORIENTED_EDGE('',*,*,#{e},.{}.)", if along { "T" } else { "F" }));
    let lp = f.add(&format!("EDGE_LOOP('',(#{oe}))"));
    f.add(&format!("FACE_OUTER_BOUND('',#{lp},.T.)"))
}

/// the side of a spline tube between two circles, closed but not periodic in u: its loops run from seam to seam (or cross the
/// seam half way), and the face is the whole strip between them whichever angle their vertices are at
#[test]
fn a_closed_non_periodic_spline_tube_between_two_circles_meshes_its_whole_side() {
    let (r, h) = (5.0, 8.0);
    for angle in [0.0, std::f64::consts::FRAC_PI_2, 4.0] {
        let mut f = File::new();
        let ctx = mm_file(&mut f);
        let (b0, b1) = (circle_bound(&mut f, r, 0.0, angle, true), circle_bound(&mut f, r, h, angle + 1.0, false));
        let tube = spline_tube(&mut f, r, h);
        let face = f.add(&format!("ADVANCED_FACE('',(#{b0},#{b1}),#{tube},.T.)"));
        let sh = f.add(&format!("OPEN_SHELL('',(#{face}))"));
        f.rep(&[sh], ctx);
        let (area, flux, empty) = mesh_area_and_flux(&f, r);
        let exact = 2.0 * std::f64::consts::PI * r * h;
        assert_eq!(empty, 0, "angle {angle}");
        assert!((area - exact).abs() < 0.01 * exact, "angle {angle}: area {area} of {exact}");
        assert!(flux > 0.0, "angle {angle}: facets face inward, flux {flux}");
    }
}

/// the loop of a cone side between the apex (`apex_z`, on the z axis, its vertex `slack` past it) and the rim circle of radius `r` in
/// the plane z = 0: the rim circle clockwise seen from +z (the face lies below it), then the seam line down and back up
fn apex_loop(f: &mut File, r: f64, apex_z: f64, slack: f64) -> u32 {
    let rim = { let p = f.point([r, 0.0, 0.0]); f.add(&format!("VERTEX_POINT('',#{p})")) };
    let tip = { let p = f.point([0.0, 0.0, apex_z - slack]); f.add(&format!("VERTEX_POINT('',#{p})")) };
    let ax = frame(f, [0.0; 3]);
    let circle = f.add(&format!("CIRCLE('',#{ax},{r:?})"));
    let rim_e = f.add(&format!("EDGE_CURVE('',#{rim},#{rim},#{circle},.T.)"));
    let (a, d) = (f.point([r, 0.0, 0.0]), f.dir([-r, 0.0, apex_z]));
    let vec = f.add(&format!("VECTOR('',#{d},1.)"));
    let line = f.add(&format!("LINE('',#{a},#{vec})"));
    let seam = f.add(&format!("EDGE_CURVE('',#{rim},#{tip},#{line},.T.)"));
    // the way back is its own edge: the apex vertex starts it, so the samples that bound a cone include the apex
    let (a2, d2) = (f.point([0.0, 0.0, apex_z]), f.dir([r, 0.0, -apex_z]));
    let vec2 = f.add(&format!("VECTOR('',#{d2},1.)"));
    let line2 = f.add(&format!("LINE('',#{a2},#{vec2})"));
    let back = f.add(&format!("EDGE_CURVE('',#{tip},#{rim},#{line2},.T.)"));
    let items: Vec<String> = [(rim_e, "F"), (seam, "T"), (back, "T")].iter().map(|&(e, s)| { let o = f.add(&format!("ORIENTED_EDGE('',*,*,#{e},.{s}.)")); format!("#{o}") }).collect();
    let lp = f.add(&format!("EDGE_LOOP('',({}))", items.join(",")));
    f.add(&format!("FACE_OUTER_BOUND('',#{lp},.T.)"))
}

/// a cone side bounded by its rim and a seam line to the apex and back: the apex vertex lies a hair past the apex (the samples reach
/// -1e-12 along the axis), which is the apex all the same: it is a pole of the parametrization and the loop closes through it
#[test]
fn a_cone_whose_apex_vertex_is_a_hair_past_it_meshes_to_the_apex() {
    let (r, apex_z) = (3.0, -3.0);
    let mut f = File::new();
    let ctx = mm_file(&mut f);
    let fb = apex_loop(&mut f, r, apex_z, 1e-12);
    let ax = frame(&mut f, [0.0; 3]);
    let cone = f.add(&format!("CONICAL_SURFACE('',#{ax},{r:?},0.7853981633974483)"));
    let face = f.add(&format!("ADVANCED_FACE('',(#{fb}),#{cone},.T.)"));
    let sh = f.add(&format!("OPEN_SHELL('',(#{face}))"));
    f.rep(&[sh], ctx);
    let (area, flux, empty) = mesh_area_and_flux(&f, r);
    // the lateral area of the cone: the slant length times half the rim circle
    let exact = std::f64::consts::PI * r * (r * r + apex_z * apex_z).sqrt();
    assert_eq!(empty, 0);
    assert!((area - exact).abs() < 0.01 * exact, "area {area} of {exact}");
    assert!(flux > 0.0, "facets face inward: flux {flux}");
}

/// a cone as a B-spline surface closed in v (the circle), its u running from the apex row (nine equal points) to the rim: the
/// apex end is a degenerate edge of the parameter square, a pole the tessellation must close the loop through
#[test]
fn a_spline_cone_closed_round_with_a_collapsed_end_meshes_to_its_apex() {
    let (r, apex_z) = (3.0, -3.0);
    let w = std::f64::consts::FRAC_1_SQRT_2;
    // clockwise seen from +z, so that du x dv points outward
    let ring = [[r, 0.0], [r, -r], [0.0, -r], [-r, -r], [-r, 0.0], [-r, r], [0.0, r], [r, r], [r, 0.0]];
    let mut f = File::new();
    let ctx = mm_file(&mut f);
    let apex = f.point([0.0, 0.0, apex_z]);
    let rows: Vec<String> = [(0, true), (1, false)].iter().map(|&(_, tip)| {
        let pts: Vec<String> = ring.iter().map(|q| if tip { format!("#{apex}") } else { format!("#{}", f.point([q[0], q[1], 0.0])) }).collect();
        format!("({})", pts.join(","))
    }).collect();
    let ws: Vec<String> = (0..2).map(|_| format!("({})", (0..9).map(|i| format!("{:?}", if i % 2 == 1 { w } else { 1.0 })).collect::<Vec<_>>().join(","))).collect();
    let surf = f.add(&format!("(BOUNDED_SURFACE() B_SPLINE_SURFACE(1,2,({}),.UNSPECIFIED.,.F.,.F.,.F.) B_SPLINE_SURFACE_WITH_KNOTS((2,2),(3,2,2,2,3),(0.,1.),(0.,1.,2.,3.,4.),.UNSPECIFIED.) GEOMETRIC_REPRESENTATION_ITEM() RATIONAL_B_SPLINE_SURFACE(({})) REPRESENTATION_ITEM('') SURFACE())", rows.join(","), ws.join(",")));
    let fb = apex_loop(&mut f, r, apex_z, 0.0);
    let face = f.add(&format!("ADVANCED_FACE('',(#{fb}),#{surf},.T.)"));
    let sh = f.add(&format!("OPEN_SHELL('',(#{face}))"));
    f.rep(&[sh], ctx);
    let (area, flux, empty) = mesh_area_and_flux(&f, r);
    let exact = std::f64::consts::PI * r * (r * r + apex_z * apex_z).sqrt();
    assert_eq!(empty, 0);
    assert!((area - exact).abs() < 0.01 * exact, "area {area} of {exact}");
    assert!(flux > 0.0, "facets face inward: flux {flux}");
}

/// a flat ruled strip between two cubic splines whose parametrization is far from uniform (the parameter ranges are tens of times
/// the strip's width, the control polygons double back): the strip folds over itself, and a facet's orientation there is no
/// measure of its error. Its mesh stays within the triangle budget, with no face reported as not meeting the chord.
#[test]
fn a_flat_folded_spline_strip_does_not_exhaust_the_triangle_budget() {
    let row0 = [[21.27, 3.568], [20.40, 3.321], [18.42, 5.557], [13.03, 12.90], [1.470, 10.28], [-4.560, 9.389], [-7.551, 8.245]];
    let row1 = [[21.27, -1.867], [19.36, -2.469], [13.20, -3.483], [15.47, 9.121], [1.470, 5.587], [-4.560, 4.600], [-7.551, 3.329]];
    let (mults, knots) = ("(4,1,1,1,4)", "(-34.5,-28.5,-21.4,-9.75,0.)");
    let mut f = File::new();
    let ctx = mm_file(&mut f);
    let pts = |f: &mut File, row: &[[f64; 2]; 7]| -> Vec<u32> { row.iter().map(|q| f.point([q[0], q[1], 0.0])).collect() };
    let (p0, p1) = (pts(&mut f, &row0), pts(&mut f, &row1));
    let list = |p: &[u32]| p.iter().map(|i| format!("#{i}")).collect::<Vec<_>>().join(",");
    let surf = f.add(&format!("B_SPLINE_SURFACE_WITH_KNOTS('',1,3,(({}),({})),.UNSPECIFIED.,.F.,.F.,.F.,(2,2),{mults},(0.,10.44),{knots},.UNSPECIFIED.)", list(&p0), list(&p1)));
    let curve = |f: &mut File, p: &[u32]| f.add(&format!("B_SPLINE_CURVE_WITH_KNOTS('',3,({}),.UNSPECIFIED.,.F.,.F.,{mults},{knots},.UNSPECIFIED.)", list(p)));
    let (c0, c1) = (curve(&mut f, &p0), curve(&mut f, &p1));
    let vert = |f: &mut File, p: u32| f.add(&format!("VERTEX_POINT('',#{p})"));
    let (v00, v06, v10, v16) = (vert(&mut f, p0[0]), vert(&mut f, p0[6]), vert(&mut f, p1[0]), vert(&mut f, p1[6]));
    let line = |f: &mut File, a: u32, va: u32, vb: u32| {
        let d = f.dir([0.0, 1.0, 0.0]);
        let vec = f.add(&format!("VECTOR('',#{d},1.)"));
        let l = f.add(&format!("LINE('',#{a},#{vec})"));
        f.add(&format!("EDGE_CURVE('',#{va},#{vb},#{l},.T.)"))
    };
    let (e_start, e_end) = (line(&mut f, p0[0], v00, v10), line(&mut f, p1[6], v16, v06));
    let (e0, e1) = (f.add(&format!("EDGE_CURVE('',#{v00},#{v06},#{c0},.T.)")), f.add(&format!("EDGE_CURVE('',#{v10},#{v16},#{c1},.T.)")));
    let items: Vec<String> = [(e_start, "T"), (e1, "T"), (e_end, "T"), (e0, "F")].iter().map(|&(e, s)| { let o = f.add(&format!("ORIENTED_EDGE('',*,*,#{e},.{s}.)")); format!("#{o}") }).collect();
    let lp = f.add(&format!("EDGE_LOOP('',({}))", items.join(",")));
    let fb = f.add(&format!("FACE_OUTER_BOUND('',#{lp},.T.)"));
    let face = f.add(&format!("ADVANCED_FACE('',(#{fb}),#{surf},.T.)"));
    let sh = f.add(&format!("OPEN_SHELL('',(#{face}))"));
    f.rep(&[sh], ctx);
    let im = from_bytes_in(&f.bytes(), 1, Units::Model).unwrap();
    let faces: Vec<_> = im.body.faces.iter().map(|(i, _)| i).collect();
    let (mesh, st) = brep::tess::tessellate(&im.body, &faces, &brep::tess::Opts { chord: 0.03, max_tris: 30_000, ..Default::default() }, 1);
    assert_eq!(st.coarse, 0, "{} triangles", mesh.tri.len());
    assert!(mesh.tri.len() < 30_000);
}
