// The CGM IR contract (formats/catia/cgm_model.hpp "Binary IR"): a structural validator of the
// serialized bytes, and a small synthetic IR for the kernel side to read.
#pragma once

#include <cstdint>
#include <string>
#include <vector>

#include "formats/catia/cgm_model.hpp"

namespace testsupport {

// Reads `bytes` by the documented layout and returns the first violation, empty when valid:
// magic; the ten header counts equal those of `ir`; every record fits in the remaining bytes and
// equals the decoded record; kinds are in the known ranges; every index (vertex, surface, p-curve,
// edge, coedge range, loop range, face, shell) is inside its table; senses are +-1; the reserved
// field is 0; parameters are finite; the bytes end exactly after the last record.
std::string validate_serialized_ir(const std::vector<std::uint8_t>& bytes, const cadcore::formats::catia::cgm::Ir& ir);

// A closed unit cube as an IR: 6 planes, 8 vertices, 12 edges, 24 coedges on line p-curves in the
// planes' (u, v), 6 loops, 6 faces, one solid shell, one body. Deterministic. The geometry is exact
// (every p-curve maps a coedge onto its edge); the sense conventions are the IR's, as documented.
cadcore::formats::catia::cgm::Ir synthetic_cube_ir();

}  // namespace testsupport
