// The viewer's display file, KINS v2 (kernel/KINS2.md): the writer for what cadcore has to show, one part (every world triangle of
// the scene), one instance at the identity, one detail level, positions quantized in the part's box, the index and face-id streams,
// the instance tree. The Rust writer (kernel/meshio/src/kins2.rs) produces the same bytes for the same input (shared vectors in
// kernel/testdata/kins2); further levels, edges and colours are written by the Rust side only. Normals are optional (KinsPart::nrm): one
// per triangle corner, the vertices split where the corner normals of a vertex differ by NORMAL_SPLIT_DEG, as the Rust writer does.
//
// The quantization is declared here and stored in the file (user decision U3, provisional): QUANT_BITS per axis in the part's box.
#pragma once

#include <cstdint>
#include <string>
#include <vector>

namespace cadcore {

constexpr std::uint32_t kKinsQuantBits = 16;
constexpr std::uint32_t kKinsNormalBits = 12;
constexpr double kKinsNormalSplitDeg = 1.0;

struct KinsPart {
    std::vector<float> pos;            // xyz per vertex
    std::vector<std::uint32_t> tri;    // three vertex indices per triangle
    std::vector<std::uint32_t> face;   // one face id per triangle
    std::vector<float> nrm;            // optional: xyz per triangle corner (nine floats per triangle), or empty for none
};

/// one part at the identity placement; `tree` the instance tree JSON (empty: none); `faces` the number of face ids
std::vector<std::uint8_t> kins2_bytes(const KinsPart& part, const std::string& tree, std::uint32_t faces, float chord = 0.0f);

}  // namespace cadcore
