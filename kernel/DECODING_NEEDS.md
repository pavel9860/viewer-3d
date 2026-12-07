# What the kernel still needs for decoding and encoding (2026-12-04)

The one list of these needs. Remove an item when it is done; delete the file when it is empty.
Done on 2026-12-04 (branch `kernel/next`): the STEP reader items, the STEP and IR writers, tips and poles, surface
kind 13, zero-length coedges, the IR tests.

## CGM (CATIA exact geometry)
- [ ] Surface kind 13: the matrix is read row by row, as `cadcore/research/cgm/KERNEL_SPEC.md` says. The corpus
      matrices are symmetric, so the order is not proved; a part with an asymmetric one would settle it.
- [ ] Edge tolerance (kernel side done): the IR reader takes the optional trailing `TOLS` section (u32 n, n x (u32 edge,
      f64 tolerance), edges increasing; dense lists are fine) and the mesher allows a coedge to lie that far off the shared
      points. Waiting for cadcore to write it: 5 faces of 2 local parts still fail with "boundary off the shared edge points".
- [ ] Torus scales (kernel side done): kind 4 reads 16 values (o X Y Z R r su sv); the IR writer writes 16 only where the scales
      differ from R, r. Waiting for cadcore to write the carriers of offset surfaces that way.
- [ ] Faces still failing on all 1,602 local parts (2026-12-04): 85 kernel messages. 37 faces are the two items above; the
      rest are decoder cases cadcore owns (listed in `cadcore/research/cgm/FINDINGS.md`, Status 2026-12-04).

## Other exact formats (IGES, SAT, Parasolid, OCCT BREP, 3DM)
Blocked until the user decides to build IR v3 (a proposal in `KERNEL_SPEC.md`).
- [ ] Read v3: 3D vertices and 3D edge curves.
- [ ] Faces without p-curves: project the 3D edge curve onto the surface (the IR writer's projection, `cgm_quad.rs`,
      already does this for a Body).

## Not the kernel's work
cadcore owns the CGM decoder and the mesh encoders.
