# What the kernel still needs for decoding and encoding (2026-12-04)

The one list of these needs. Remove an item when it is done; delete the file when it is empty.
Done on 2026-12-04 (branch `kernel/next`): the STEP reader items, the STEP and IR writers, tips and poles, surface
kind 13, zero-length coedges, the IR tests.

## CGM (CATIA exact geometry)
- [ ] Surface kind 13: the matrix is read row by row, as `cadcore/research/cgm/KERNEL_SPEC.md` says. The corpus
      matrices are symmetric, so the order is not proved; a part with an asymmetric one would settle it.
- [ ] Edge tolerance: the IR has no tolerance field. CATIA stores one f64 per edge-curve map; faces fail where a tolerant
      edge's 3D curve is that far from the p-curve's image. Evidence (2026-12-04, 1,602 parts): one 2015Fall part, 30 faces
      (57 messages): interior deviation equals the stored tolerance (0.040-0.057; two faces 3.9e-4), and some plane strips
      are 0.038 wide, narrower than the tolerance; CATIA's stored tessellation agrees with the decoded strips. One more part,
      5 faces: stored 0.0048, also 5.7e-4 and 5.9e-4. Decide the field with cadcore before either side changes: proposal P1 in
      `cadcore/research/cgm/KERNEL_SPEC.md` (Proposed, 2026-12-06).
- [ ] Torus parameter scales: CATIA's torus stores su sv (u / su, v / sv are the angles). They equal R r on every torus
      but the carriers of offset surfaces (56 in the corpus), whose scales are the base's. The IR torus (kind 4) has none, so
      cadcore writes those faces as the offset of the base (the same surface, checked point for point). Two IR fields would
      let it write the carrier: proposal P2 (KERNEL_SPEC.md, Proposed).
- [ ] Fillet (216) evaluated past its v domain: 2 faces of one 2019Fall part have p-curves reaching v = -1.23 on [0, 5];
      their ends and interior agree with the partner coedges within 1e-5, so the decode is consistent. Since 2026-12-07
      the IR's v0 v1 of varint and 2011 fillets are their v scale (0, rho) and the face may reach past it: 2 more faces (one
      2011Spring part) reach v = 2 rho. The kernel reports "boundary outside the surface domain"; it should evaluate the
      fillet's extension (the same formula; KERNEL_SPEC.md kind 10).
- [ ] New kinds proposed (KERNEL_SPEC.md, Proposed): P3 surface kind 14, a plane bent about its normal (CGM code 60;
      36 faces skipped in 2 parts, none shown); P4 p-curve kind 6, a hyperbola in its own parameter (26 faces of extrusions
      of hyperbolas skipped in 7 parts).
- [ ] Faces still failing on all 1,602 local parts (2026-12-07): 80 kernel messages (FINDINGS.md, Status 2026-12-07).

## Other exact formats (IGES, SAT, Parasolid, OCCT BREP, 3DM)
Blocked until the user decides to build IR v3 (a proposal in `KERNEL_SPEC.md`).
- [ ] Read v3: 3D vertices and 3D edge curves.
- [ ] Faces without p-curves: project the 3D edge curve onto the surface (the IR writer's projection, `cgm_quad.rs`,
      already does this for a Body).

## Not the kernel's work
cadcore owns the CGM decoder and the mesh encoders.
