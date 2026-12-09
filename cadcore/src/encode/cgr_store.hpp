// The CATIA V5 store (formats/catia/store_format.hpp) of the two documents the encoders write, in the layout of the corpus
// files of each: the V5_CFV2 store of a CGR (formats/catia/cgr_document.hpp) and the V5_CFV3 store of a binary 3DXML
// representation (formats/catia/uvr_document.hpp). One writer: header, data of the storages and streams in the corpus
// order, and the catalog, which differ between the generations only where the corpus files do.
#pragma once

#include <array>
#include <cstdint>
#include <vector>

namespace cadcore::enc::cgr_file {

struct Document {
    std::vector<std::uint8_t> scene_graph, surfacic_reps;
    std::array<float, 6> box{};  // of every point, for the header record
};

// The CGR. The root storage's 16-byte name (and bytes 8..11 of it in the header record) is a hash of the streams;
// every time stamp is kTimestamp. Throws EncodeError(Unsupported) for a file of 4 GiB or more.
std::vector<std::uint8_t> write_store(const Document& document);

// The binary .3DRep around its Skeleton stream, without SurfacicReps (it holds CATIA's analytic B-rep, which a mesh does
// not determine; the corpus representation without tessellation has none either). Root name: a hash of the stream; time
// stamps kTimestamp. Throws EncodeError(Unsupported) for a file of 4 GiB or more.
std::vector<std::uint8_t> write_rep_store(const std::vector<std::uint8_t>& skeleton);

// 2000-01-01T00:00:00Z as a Windows FILETIME: the writer's fixed time stamp (the bytes must not depend on the clock).
inline constexpr std::uint64_t kTimestamp = 125911584000000000ull;

}  // namespace cadcore::enc::cgr_file
