// Layout constants of the CATIA V5 storage container (catia/store.hpp), shared by the reader
// (formats/catia/store.cpp) and the CGR writer (encode/cgr_store.cpp).
//
// A catalog entry is u32be name_bytes, the name (UTF-16BE, 00 00 terminated) and a record. As every
// writer of the corpus does, the reader needs of the record only its length, id, kind, stream size and
// closing segment table; the writer fills the record as all 24 CGRs of the corpus do (106 bytes):
//   +0 u32 record_length  +4 u32 id  +8 u16 kind  +10 u32 kind (again)  +14 u32 size  +18 u32 0
//   +22 3 x FILETIME (u32be low, u32be high)  +46 u32 flags  +50 32 zero bytes
//   +82 u32 segment_count, segment_count x { u32 offset, u32 length, u32 length, u32 logical, u32 ordinal }
// Kind 1 is a storage (its data is the list of its children, encode/cgr_store.hpp), kind 2 a stream.
#pragma once

#include <cstddef>
#include <cstdint>

namespace cadcore::formats::catia::store {

inline constexpr char kMagic[] = "V5_CFV";                   // + version digit + 00
inline constexpr std::size_t kHeaderBytes = 32;              // magic, u32be catalog offset, u32be length, 8 bytes, 8 bytes
inline constexpr char kCatalogBlock[] = "CATIA_V5 CB0001";   // with its 00: the first 16 bytes of a catalog
inline constexpr char kCatalogEnd[] = "CB__END";             // with its 00: the last 8 bytes, after u32be catalog length

inline constexpr std::uint16_t kStorage = 1, kStream = 2;    // record kinds

// Record field offsets.
inline constexpr std::size_t kRecordId = 4, kRecordKind = 8, kRecordSize = 14;
inline constexpr std::size_t kMinRecord = 26;                // up to the stream size and a segment count
inline constexpr std::size_t kSegmentEntry = 20;             // offset, length, length, logical offset, ordinal

}  // namespace cadcore::formats::catia::store
