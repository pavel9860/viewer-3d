// Structural comparison of two B-rep models (cadcore/brep.hpp) for the CATPart encoder's round trips: faces in shell
// order, their surfaces, senses, loops and coedges (p-curve values, senses, parameter ranges), edges and vertices matched
// one to one, edge tolerances, bodies' shells. Doubles agree within 1e-13 relative (the reader recomputes a few values,
// e.g. a cylinder's u scale r / (r / su), which may differ in the last bit); coedge parameters, which come back through
// an edge curve's affine map, within 1e-13 of the larger of their magnitudes. Ids and body flags are not compared.
#pragma once

#include <string>

#include "cadcore/brep.hpp"

namespace cadcore::enc::catpart {

// "" when equal, else where the first difference is.
std::string compare(const brep::Model& a, const brep::Model& b);

}  // namespace cadcore::enc::catpart
