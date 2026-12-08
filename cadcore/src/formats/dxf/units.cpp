#include "formats/dxf/units.hpp"

#include <iterator>

namespace cadcore::formats::autocad {
namespace {

// Index = $INSUNITS: unitless, inches, feet, miles, millimetres, centimetres, metres, kilometres, microinches, mils, yards,
// angstroms, nanometres, microns, decimetres, decametres, hectometres, gigametres, astronomical units, light years, parsecs,
// US survey feet.
constexpr double kMm[] = {1, 25.4, 304.8, 1609344.0, 1, 10, 1000, 1e6, 25.4e-6, 0.0254, 914.4, 1e-7, 1e-6, 1e-3, 100, 1e4, 1e5, 1e12,
                          1.495978707e14, 9.4607304725808e18, 3.0856775814913673e19, 1200.0 / 3937.0 * 1000.0};

}  // namespace

double insunits_to_mm(int insunits) { return insunits >= 0 && insunits < int(std::size(kMm)) ? kMm[insunits] : 1.0; }

std::optional<int> mm_to_insunits(double mm) {
    if (mm == 1.0) return 4;
    for (int i = 1; i < int(std::size(kMm)); ++i)
        if (kMm[i] == mm) return i;
    return std::nullopt;
}

}  // namespace cadcore::formats::autocad
