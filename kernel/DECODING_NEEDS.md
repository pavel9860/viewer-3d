# What the kernel still needs for decoding and encoding (2026-12-03)

The one list of these needs. Remove an item when it is done; delete the file when it is empty.
"Not in the code" below means a search of `kernel/cgm-step` found no such entity name. File counts are
from the 557 STEP files in the local samples (a text search: an indicator, not a parse).

## 1. Reading CATIA exact geometry (CGM)
- [ ] Test and merge `kernel/cgm-step` and `cadcore/cgm-faces`. Both merge cleanly with `main` and each other.
- [ ] Draw coedges of zero length as points. The sampled ones are real zero-length edges, not bad data.
- [ ] Faces still failing: 381 of 545,204 over all 1,602 local parts (cadcore branch `cadcore/cgm-interval`, meshed
      with the kernel of that branch; closure and counts are indicators). By what they need:
  - [ ] **Tips and poles (211 faces reported "the loops wind around the surface").** Of the 191 on cones and spheres,
        186 have an edge end on the tip or pole (the other 5 are spheres without one; the 20 others are not traced: 14 wind
        along v, mostly revolutions of an ellipse).
        Traced example: half a cone, one loop of three edges: meridian u = 0 from base to tip, meridian u = 314.159
        (half the period 628.319) from tip to base, base circle u 0..314.159. The IR ends are right.
        Likely cause, read from the code and not tested: `face_rings` moves each coedge by whole periods to start
        near the last point (`((e[a] - pts[0][a]) / per[a]).round()`). At a tip the jump in u is free. Here it is
        exactly half a period, and rounding moves the second meridian a full period away; the loop then closes with
        winding -1. A face covering more than half the turn would be moved too.
        Suggested: do not unwrap across a jump between two parameter points of a singular vertex (the `pole` test);
        keep the stored u there. Test: half, quarter and three-quarter cones and spheres.
  - [ ] **Surface kind 13, affine copy (51 faces, one part).** `p = base M[9] d[3]`: point = M base(u, v) + d, M row by
        row, the parameters are the base's. cadcore writes it now; the kernel answers "surface kind 13" per face. Open:
        row or column major (the off-diagonal matrices of the corpus are symmetric). Copies of ruled surfaces come as
        kind 11 and need nothing. Format: `cadcore/research/cgm/KERNEL_SPEC.md`.
  - [ ] **Edge tolerance (5 faces, one part).** Their gap is 0.004843; CATIA stores the tolerance 0.0048 for that edge.
        The IR does not carry tolerances: cadcore would have to add a field and the kernel to accept gaps up to it.
        Decide the field together before either side changes.
  - [ ] **Not traced (114 faces): decoder or kernel is not known.** 57 in one very large part (planes and cylinders:
        "triangulation covered", "boundary segments lost"); 36 in about 15 parts; 21 in two old-layout parts.
- [ ] New in the IR, please keep covered by tests: an ellipse p-curve (class 152) is kind 5 (expression); a circle or
      ellipse in space is a p-curve on a plane of its own; v of kind 11 is 0 at curve A and 1 at curve B.
- [ ] A test that reads a real IR file through `Model::read`. cadcore's tests write one:
      `build/tests/out/synthetic_cube.cgmir`, with the expected counts next to it.

## 2. Reading STEP (the kernel owns it; user decision, 2026-12-02)
- [ ] Merge the assembly placement code (on the branches above, not on `main`).
- [ ] Units: no `SI_UNIT` or `CONVERSION_BASED_UNIT` in the reader (71 files use the second). Angle units too.
- [ ] Colours: `STYLED_ITEM`, `COLOUR_RGB` (281 and 298 files). Not in the code.
- [ ] Solids with cavities: `BREP_WITH_VOIDS` (7 files). Not in the code; check which faces are lost.
- [ ] `TRIMMED_CURVE` (34 files), `POLYLINE` (2). Not in the code; check whether solids use them.
- [ ] AP242 stored triangles: `COMPLEX_TRIANGULATED_...` (4 files). Not in the code.
- [ ] A list of every entity type the reader skips, per file. Nothing may be lost silently.

## 3. Writing exact geometry
- [ ] STEP writer: `Body` to AP214/AP242, then read it back and compare. None exists.
- [ ] The way back to cadcore: `Body` to IR, so cadcore can write CATIA files. None exists.

## 4. Other exact formats (IGES, SAT, Parasolid, OCCT BREP, 3DM)
Blocked until someone decides to build IR v3. It is a proposal in `cadcore/research/cgm/KERNEL_SPEC.md`;
nothing writes or reads it.
- [ ] Read v3: 3D vertices and 3D edge curves.
- [ ] Faces without p-curves: project the 3D edge curve onto the surface, including seams and poles.

## Not the kernel's work
cadcore owns the CGM decoder and the mesh encoders. `decode_brep` is implemented on `cadcore/cgm-interval`.
71 faces are still skipped by the decoder (records it cannot read yet).
