# What the kernel still needs for decoding and encoding (2026-12-04)

The one list of these needs. Remove an item when it is done; delete the file when it is empty.
Done on 2026-12-04 (branch `kernel/next`): the STEP reader items, the STEP and IR writers, tips and poles, surface
kind 13, zero-length coedges, the IR tests.

## CGM (CATIA exact geometry)
- [ ] Surface kind 13: the matrix is read row by row, as `cadcore/research/cgm/KERNEL_SPEC.md` says. The corpus
      matrices are symmetric, so the order is not proved; a part with an asymmetric one would settle it.
- [ ] Faces still failing on all 1,602 local parts (2026-12-07): 80 kernel messages before the fillet extension
      (FINDINGS.md, Status 2026-12-07); the fillet item is done (the 2011Spring and 2019Fall faces mesh).

## Other exact formats (IGES, SAT, Parasolid, OCCT BREP, 3DM)
Blocked until the user decides to build IR v3 (a proposal in `KERNEL_SPEC.md`).
- [ ] Read v3: 3D vertices and 3D edge curves.
- [ ] Faces without p-curves: project the 3D edge curve onto the surface (the IR writer's projection, `cgm_quad.rs`,
      already does this for a Body).

## Not the kernel's work
cadcore owns the CGM decoder and the mesh encoders.
