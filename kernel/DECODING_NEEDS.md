# What the kernel still needs for decoding and encoding (2026-12-04)

The one list of these needs. Remove an item when it is done; delete the file when it is empty.
Done on 2026-12-04 (branch `kernel/next`): the STEP reader items, the STEP and IR writers, tips and poles, surface
kind 13, zero-length coedges, the IR tests.

## CGM (CATIA exact geometry)
- [ ] Surface kind 13: the matrix is read row by row, as `cadcore/research/cgm/KERNEL_SPEC.md` says. The corpus
      matrices are symmetric, so the order is not proved; a part with an asymmetric one would settle it.
- [ ] Edge tolerance: the IR has no tolerance field (5 faces of one part are 0.004843 apart where CATIA stores 0.0048).
      Decide the field with cadcore before either side changes.
- [ ] Faces still failing on the 422-part run (cadcore of `main`): 9 (5 boundary off the shared edge points, 2 outside
      the surface domain, 1 boundary segments lost, 1 empty p-curve range: an edge with t0 == t1 between vertices
      that are apart, a decoder fault). Rerun on all local parts and trace each.

## Other exact formats (IGES, SAT, Parasolid, OCCT BREP, 3DM)
Blocked until the user decides to build IR v3 (a proposal in `KERNEL_SPEC.md`).
- [ ] Read v3: 3D vertices and 3D edge curves.
- [ ] Faces without p-curves: project the 3D edge curve onto the surface (the IR writer's projection, `cgm_quad.rs`,
      already does this for a Body).

## Not the kernel's work
cadcore owns the CGM decoder and the mesh encoders.
