// $INSUNITS: the drawing units of a DXF file (DXF Reference, "Header variables").
#pragma once

#include <optional>

namespace cadcore::formats::autocad {

// Millimetres per drawing unit of an $INSUNITS value (0 = unitless and unknown codes: 1).
double insunits_to_mm(int insunits);

// The $INSUNITS value whose unit is exactly `mm` millimetres (millimetres themselves are 4, not the unitless 0).
std::optional<int> mm_to_insunits(double mm);

}  // namespace cadcore::formats::autocad
