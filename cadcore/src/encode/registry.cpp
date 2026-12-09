// The encoder registry and the public encode() entry point.
#include <algorithm>
#include <cctype>

#include "encode/common.hpp"
#include "encode/encoders.hpp"

namespace cadcore {

const std::vector<const Encoder*>& encoders() {
    static const std::vector<const Encoder*> all = {&enc::stl(), &enc::obj(), &enc::ply(), &enc::off(), &enc::gltf(), &enc::threemf(), &enc::dxf(), &enc::drc(), &enc::cgr(), &enc::threedxml()};
    return all;
}

const Encoder* find_encoder(std::string_view id) {
    for (const Encoder* e : encoders())
        if (e->info().id == id) return e;
    return nullptr;
}

const Encoder* find_encoder_for_extension(std::string_view extension) {
    std::string ext(extension);
    std::transform(ext.begin(), ext.end(), ext.begin(), [](unsigned char c) { return char(std::tolower(c)); });
    for (const Encoder* e : encoders())
        for (std::string_view x : e->info().extensions)
            if (x == ext) return e;
    return nullptr;
}

EncodeResult encode(const Scene& scene, std::string_view target, EncodeOptions options) {
    if (const Encoder* e = find_encoder(target)) return e->encode(scene, options);
    const auto slash = target.find_last_of("/\\");
    const std::string_view file = slash == std::string_view::npos ? target : target.substr(slash + 1);
    const auto dot = file.rfind('.');
    if (dot == std::string_view::npos || dot == 0) enc::fail(EncodeErrorCode::UnknownFormat, "'" + std::string(target) + "' is neither an encoder id nor a file name with an extension");
    const Encoder* e = find_encoder_for_extension(file.substr(dot + 1));
    if (!e) enc::fail(EncodeErrorCode::UnknownFormat, "no encoder for extension '" + std::string(file.substr(dot + 1)) + "'");
    if (options.base_name == EncodeOptions{}.base_name) options.base_name = std::string(file.substr(0, dot));
    return e->encode(scene, options);
}

}  // namespace cadcore
