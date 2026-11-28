// Public entry point for writing: encode a Scene into the files of one format.
//
// The mirror image of decode.hpp. An Encoder never drops data silently: whatever the target format
// cannot hold is returned in EncodeResult::losses. A format that can hold the content writes it
// exactly (same float bits, same colours); formats that quantise by design state the tolerance in
// their header comment.
#pragma once

#include <cstdint>
#include <stdexcept>
#include <string>
#include <string_view>
#include <vector>

#include "cadcore/scene.hpp"

namespace cadcore {

enum class EncodeErrorCode {
    UnknownFormat,   // no encoder has this id or file extension
    UnknownVariant,  // the encoder has no such variant
    InvalidScene,    // the scene violates its own invariants (index out of range, array sizes)
    Unsupported      // valid scene the format cannot express at all (e.g. more triangles than a count field holds)
};

const char* to_string(EncodeErrorCode code) noexcept;

class EncodeError : public std::runtime_error {
public:
    EncodeError(EncodeErrorCode code, const std::string& message);
    EncodeErrorCode code() const noexcept { return code_; }
    // The message without the code prefix of what().
    const std::string& message() const noexcept { return message_; }

private:
    EncodeErrorCode code_;
    std::string message_;
};

struct EncoderInfo {
    std::string_view id;           // "stl", "obj", ... (the same id as the decoder of the format)
    std::string_view description;
    std::vector<std::string_view> extensions;  // lower case, without dot; the first is the main file's
    std::vector<std::string_view> variants;    // e.g. "binary", "ascii"; the first is the default; empty = one form
};

struct EncodeOptions {
    std::string variant;                 // "" = the encoder's default variant
    std::string base_name = "model";     // file stem: the main file is <base_name>.<extension>, side files <base_name>.<ext>
    unsigned threads = 0;                // threads an encode may use (0 = all cores, at most 6); the bytes never depend on it
};

struct OutputFile {
    std::string path;                    // relative, '/' separated, exactly as the main file references it
    std::vector<std::uint8_t> bytes;
};

// Something the scene carries and the target format cannot store (or stores only approximately).
struct Loss {
    std::string feature;                 // short stable key: "colors", "node-tree", "mesh-names", ...
    std::string detail;                  // what exactly was lost or changed, with counts
};

struct EncodeResult {
    std::vector<OutputFile> files;       // the main file first, then side files (.mtl, .bin, textures)
    std::vector<Loss> losses;            // empty = everything in the scene is in the files
};

class Encoder {
public:
    virtual ~Encoder() = default;
    virtual const EncoderInfo& info() const = 0;
    // Throws EncodeError. options.variant must be empty or one of info().variants.
    virtual EncodeResult encode(const Scene& scene, const EncodeOptions& options) const = 0;
};

// All encoders compiled into this build.
const std::vector<const Encoder*>& encoders();

// By id ("stl"); nullptr when unknown.
const Encoder* find_encoder(std::string_view id);

// By file extension, lower case, without dot ("stl"); nullptr when unknown.
const Encoder* find_encoder_for_extension(std::string_view extension);

// `target` is an encoder id ("ply") or a file name ("part.ply", "out/part.stl"). A file name selects the
// encoder by extension and, unless options.base_name was changed from its default, sets base_name to the
// name's stem. Throws EncodeError.
EncodeResult encode(const Scene& scene, std::string_view target, EncodeOptions options = {});

}  // namespace cadcore
