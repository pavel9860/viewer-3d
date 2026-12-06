// Host side of the command line tools: files, resource resolution and linked CATIA documents.
// Public API only (decode.hpp, catia.hpp), so tools/benchsuite.cpp also builds against older
// cadcore versions (tools/bench_old_new.py).
#pragma once

#include <cstdint>
#include <filesystem>
#include <string>
#include <vector>

#include "cadcore/decode.hpp"

namespace cadtools {

std::vector<std::uint8_t> read_file(const std::filesystem::path& p);

// Folders whose CATIA documents may be linked from the file being decoded. Empty: the folder of
// the decoded file. The index (document id -> path) is built on the first lookup.
void set_document_roots(std::vector<std::filesystem::path> roots);

// Options for decoding `file`: load_resource relative to its folder (percent-decoded),
// locate_document over the document roots.
cadcore::DecodeOptions options_for(const std::filesystem::path& file, unsigned threads = 0);

// Baseline key of a file's content: "<64-bit content hash as 16 hex digits>\t<size>".
std::string content_key(const std::vector<std::uint8_t>& bytes);

}  // namespace cadtools
