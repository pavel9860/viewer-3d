// DEFLATE (RFC 1951) encoder: stored, fixed-Huffman and dynamic-Huffman blocks, LZ77 with hash chains, canonical
// Huffman codes limited to 15 bits (package-merge, so the lengths are optimal for the limit). The inverse of inflate.hpp.
//
// The output is a function of the input and the options only: it never depends on the thread count. The input is cut into
// segments of kDeflateSegment bytes (a constant, not derived from the thread count); a segment is compressed on its own
// (its matches may reach back into the 32 KiB of input before it, which every thread can read) and every segment but the
// last ends with an empty stored block (the 4 bytes 00 00 FF FF after its header bits), so that segments start on byte
// boundaries and the stream is their concatenation. Segments are compressed on up to `threads` threads.
#pragma once

#include <cstddef>
#include <cstdint>
#include <vector>

namespace cadcore::codec {

inline constexpr std::size_t kDeflateSegment = std::size_t(1) << 20;

// Which block type every block gets; Auto picks, per block, the shortest of the three.
enum class BlockKind { Auto, Stored, Fixed, Dynamic };

struct DeflateOptions {
    // 0 = stored blocks only; 1..9 = the effort of the match search (1 greedy with short chains ... 9 lazy with chains of 4096),
    // the same trade-off as the levels of zlib; 6 is the default.
    int level = 6;
    BlockKind blocks = BlockKind::Auto;   // Fixed and Dynamic are for tests of decoders; Stored is level 0
    unsigned threads = 1;                 // 0 = all cores (at most 6)
};

// A raw DEFLATE stream (no zlib or gzip wrapper) that inflate() decodes to the input.
std::vector<std::uint8_t> deflate(const std::uint8_t* data, std::size_t size, const DeflateOptions& options = {});

// The code lengths the encoder gives a block: optimal prefix code lengths not above `limit` bits for the n symbols with frequency
// `freq` (0 = unused, length 0), by package-merge. Ties go to the lower symbol, so the result is a function of `freq`. A single used
// symbol gets length 1. Needs 2^limit >= the number of used symbols. Public so that the code can be tested on its own.
void huffman_code_lengths(const std::uint32_t* freq, int n, int limit, std::uint8_t* lengths);

}  // namespace cadcore::codec
