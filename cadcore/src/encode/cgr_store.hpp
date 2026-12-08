// The V5_CFV2 store of a CGR (formats/catia/cgr_document.hpp, formats/catia/store_format.hpp) around its tessellation:
// header, data of the storages and streams in the order the corpus files place them, and the catalog.
#pragma once

#include <array>
#include <cstdint>
#include <vector>

namespace cadcore::enc::cgr_file {

struct Document {
    std::vector<std::uint8_t> scene_graph, surfacic_reps;
    std::array<float, 6> box{};  // of every point, for the header record
};

// The file. The root storage's 16-byte name (and bytes 8..11 of it in the header record) is a hash of the streams;
// every time stamp is kTimestamp. Throws EncodeError(Unsupported) for a file of 4 GiB or more.
std::vector<std::uint8_t> write_store(const Document& document);

// 2000-01-01T00:00:00Z as a Windows FILETIME: the writer's fixed time stamp (the bytes must not depend on the clock).
inline constexpr std::uint64_t kTimestamp = 125911584000000000ull;

}  // namespace cadcore::enc::cgr_file
