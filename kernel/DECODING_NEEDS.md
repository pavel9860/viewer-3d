# What the kernel still needs for decoding and encoding (2026-12-02)

The one list of these needs. Remove an item when it is done; delete the file when it is empty.
"Not in the code" below means a search of `kernel/cgm-step` found no such entity name. File counts are
from the 557 STEP files in the local samples (a text search: an indicator, not a parse).

## 1. Reading CATIA exact geometry (CGM)
- [ ] Test and merge `kernel/cgm-step` and `cadcore/cgm-faces`. Both merge cleanly with `main` and each other.
- [ ] Draw coedges of zero length as points. The sampled ones are real zero-length edges, not bad data.
- [ ] Faces still failing (788 in the last corpus run): the open work and user decisions are in `HANDOFF.md`.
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
cadcore must implement `decode_brep` (only declared today), and owns the CGM decoder and the mesh encoders.
