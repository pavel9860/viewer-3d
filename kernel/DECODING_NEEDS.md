# What the kernel still needs for decoding and encoding (2026-12-04)

The one list of these needs. Remove an item when it is done; delete the file when it is empty.
Done on 2026-12-04 (branch `kernel/next`): the STEP reader items, the STEP and IR writers, tips and poles, surface
kind 13, zero-length coedges, the IR tests.

## CGM (CATIA exact geometry)
- [ ] Surface kind 13: the matrix is read row by row, as `cadcore/research/cgm/KERNEL_SPEC.md` says. The corpus
      matrices are symmetric, so the order is not proved; a part with an asymmetric one would settle it.
- [ ] Edge tolerance (P1; kernel side done 2026-12-07): the kernel reads an optional trailing section `"TOLS"`, u32 n,
      n x (u32 edge, f64 tol), edges increasing, after `skipped`; the magic stays v2 (no version 4). The mesher lets a
      coedge lie that far off the shared points. Waiting for cadcore to write it (and its own v2 reader to accept it):
      5 faces of 2 local parts still fail with "boundary off the shared edge points".
- [ ] Torus scales (P2; kernel side done 2026-12-07): kind 4 reads 16 values (o X Y Z R r su sv); the IR writer writes 16
      only where the scales differ from R, r. Waiting for cadcore to write the carriers of offset surfaces that way.
- [ ] New kinds proposed (KERNEL_SPEC.md, Proposed): P3 surface kind 14, a plane bent about its normal (CGM code 60;
      36 faces skipped in 2 parts, none shown); P4 p-curve kind 6, a hyperbola in its own parameter (26 faces of extrusions
      of hyperbolas skipped in 7 parts). Kernel to implement, then cadcore writes them.
- [ ] Faces still failing on all 1,602 local parts (2026-12-07): 80 kernel messages before the fillet extension
      (FINDINGS.md, Status 2026-12-07); the fillet item is done (the 2011Spring and 2019Fall faces mesh).

## Other exact formats (IGES, SAT, Parasolid, OCCT BREP, 3DM)
Blocked until the user decides to build IR v3 (a proposal in `KERNEL_SPEC.md`).
- [ ] Read v3: 3D vertices and 3D edge curves.
- [ ] Faces without p-curves: project the 3D edge curve onto the surface (the IR writer's projection, `cgm_quad.rs`,
      already does this for a Body).

## Not the kernel's work
cadcore owns the CGM decoder and the mesh encoders.
