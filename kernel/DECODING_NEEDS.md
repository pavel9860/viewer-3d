# What the kernel still needs for decoding and encoding (2026-12-09)

The one list of these needs. Remove an item when it is done; delete the file when it is empty.
Done on 2026-12-04 (branch `kernel/next`): the STEP reader items, the STEP and IR writers, tips and poles, surface
kind 13, zero-length coedges, the IR tests.

## CGM (CATIA exact geometry)
- [ ] Surface kind 13: the matrix is read row by row, as `cadcore/research/cgm/KERNEL_SPEC.md` says. The corpus
      matrices are scalings (168 in one part, off-diagonals at most 1e-16), so the order is not proved; a kind-13 surface
      whose 3x3 has a non-zero antisymmetric part (a rotated or sheared copy) would settle it (FINDINGS.md, Status 2026-12-10).
- [ ] Circle p-curve frame on a NURBS surface (knot start - box start in cadcore; the box middle is the other reading): the
      6 corpus surfaces have box width = knot width, so both give one shift; a circle or ellipse p-curve on a NURBS surface
      whose box width differs from its knot width would settle it (FINDINGS.md, Status 2026-12-10).

## Other exact formats (IGES, SAT, Parasolid, OCCT BREP, 3DM)
Blocked until the user decides to build IR v3 (a proposal in `KERNEL_SPEC.md`).
- [ ] Read v3: 3D vertices and 3D edge curves.
- [ ] Faces without p-curves: project the 3D edge curve onto the surface (the IR writer's projection, `cgm_quad.rs`,
      already does this for a Body).

## Not the kernel's work
cadcore owns the CGM decoder and the mesh encoders.
