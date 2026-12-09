// B-rep IR (cadcore/brep.hpp, v2: p-curves) -> CGM records of the varint dialect (encode/catpart/cgm_writer.hpp).
//
// Objects written (classes and payloads as cgm_model.hpp reads them; research/cgm/ENCODER_PLAN.md says which fields
// are derived and which are copied from V5R19 corpus streams):
//   surfaces  1 plane -> 200, 2 cylinder -> 201, 3 sphere -> 203, 4 torus -> 204, 5 NURBS -> 231, 6 cone -> 202,
//             7 extrusion -> 210 (profile p-curve), 8 offset -> 214 (no carrier), 9 revolution -> 211, 10 fillet -> 216,
//             11 ruled -> 243, 12 extrusion of a 3D curve -> 210 (profile 100 line / 130 B-spline)
//   p-curves  1 line -> 150, 2 circle -> 151, 3 Hermite -> 160, 4 B-spline -> 170, 5 expression -> 155, 6 hyperbola -> 154
//   topology  body 500 -> (solid: 525 -> 513) -> shell 520 -> face 512 -> loop 521 -> edge 511 -> edge curve 192,
//             vertex 510 -> 13 -> points 14 (one per edge end: the parameter on the edge curve's first p-curve)
// Edge curves: the first coedge's p-curve is the reference curve; every other coedge's p-curve is mapped affinely
// (map 2) between the two coedges' end parameters, which is exact at the vertices.
// Solid shells: one 525 lump -> 513 volume per body, and one per solid shell no body lists.
// Other kinds (13 affine copy and 14 bent plane: no varint-dialect class; fillets whose v range does not start at 0;
// v3 models: 3D curves, coedges without p-curves) throw EncodeError(Unsupported) naming the kind.
#pragma once

#include <vector>

#include "cadcore/brep.hpp"
#include "encode/catpart/cgm_writer.hpp"

namespace cadcore::enc::catpart {

struct CgmModel {
    std::vector<Record> records;
    std::vector<std::uint32_t> bodies;  // record ids of the bodies (500), in model order
};

CgmModel cgm_records(const brep::Model& model);

}  // namespace cadcore::enc::catpart
