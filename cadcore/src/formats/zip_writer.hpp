// Zip archive writer, the counterpart of the reader in zip.hpp (own DEFLATE, codec/deflate.hpp).
#pragma once

#include <cstdint>
#include <string>
#include <vector>

#include "cadcore/bytes.hpp"
#include "cadcore/encode.hpp"
#include "codec/deflate.hpp"

namespace cadcore::formats {

enum class ZipMethod {
    Stored,    // method 0
    Deflate,   // method 8
    Smallest   // method 8, or 0 when the deflated bytes are not fewer than the plain ones
};

struct ZipFile {
    std::string name;   // '/' separated path inside the archive
    ByteView data;      // must stay alive until write_zip returns
    ZipMethod method = ZipMethod::Smallest;
};

struct ZipOptions {
    int level = 6;          // DEFLATE level (codec/deflate.hpp)
    unsigned threads = 1;   // 0 = all cores (at most 6); the bytes never depend on it
};

// The archive: local file headers and data, central directory, end of central directory record (APPNOTE 6.3.x, 4.3), with
// the entries in the given order. The bytes are a function of the files and the level only: the time stamp of every entry
// is the DOS time 1980-01-01 00:00:00 (the earliest the format can hold) and attributes are zero, so a repeated write is
// byte-identical. Names with bytes above 0x7F are marked as UTF-8 (general purpose bit 11).
// Not written: ZIP64. Throws EncodeError(Unsupported) when an entry, the archive or the number of entries needs it
// (4 GiB - 1 for sizes and offsets, 65534 entries) and EncodeError(InvalidScene) for a name that is empty, longer than 65535
// bytes or has a NUL.
Bytes write_zip(const std::vector<ZipFile>& files, const ZipOptions& options = {});

}  // namespace cadcore::formats
