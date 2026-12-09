// Internal: one accessor per format module; all_encoders() lists them in registration order.
#pragma once

#include <vector>

#include "cadcore/encode.hpp"

namespace cadcore::enc {

const Encoder& stl();
const Encoder& obj();
const Encoder& ply();
const Encoder& off();
const Encoder& gltf();
const Encoder& threemf();
const Encoder& dxf();
const Encoder& drc();
const Encoder& cgr();
const Encoder& threedxml();

}  // namespace cadcore::enc
