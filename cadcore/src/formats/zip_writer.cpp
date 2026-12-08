// Zip writer written from PKWARE APPNOTE 6.3.x.
//
// Layout, in this order: for every entry a local file header (signature 0x04034b50: version needed, flags, method,
// DOS time and date, CRC-32, compressed and uncompressed size, name length, extra length 0, the name) followed by its data;
// then one central directory header per entry (0x02014b50: the same fields plus version made by, comment length, disk
// number, internal and external attributes, offset of the local header); then the end of central directory record
// (0x06054b50: entry counts, size and offset of the central directory, comment length 0). Sizes and CRCs are known before a
// local header is written (the data is in memory), so no data descriptors are used.
#include "formats/zip_writer.hpp"

#include <cstring>

#include "cadcore/encode.hpp"
#include "codec/inflate.hpp"

namespace cadcore::formats {
namespace {

constexpr std::uint32_t kLocalSignature = 0x04034b50, kCentralSignature = 0x02014b50, kEndSignature = 0x06054b50;
constexpr std::uint16_t kDosDate1980 = (0 << 9) | (1 << 5) | 1;   // year 1980, month 1, day 1
constexpr std::uint16_t kUtf8Flag = 1 << 11;
constexpr std::uint64_t kLimit = 0xFFFFFFFFull;   // the all-ones value marks ZIP64 in a 32-bit field

void put16(std::vector<std::uint8_t>& out, std::uint32_t v) {
    out.push_back(std::uint8_t(v));
    out.push_back(std::uint8_t(v >> 8));
}
void put32(std::vector<std::uint8_t>& out, std::uint32_t v) {
    put16(out, v & 0xFFFF);
    put16(out, v >> 16);
}

struct Packed {
    std::vector<std::uint8_t> bytes;   // empty with `stored` set: the plain data
    bool stored = true;
    std::uint32_t crc = 0;
};

}  // namespace

std::vector<std::uint8_t> write_zip(const std::vector<ZipFile>& files, const ZipOptions& options) {
    if (files.size() >= 0xFFFF) throw EncodeError(EncodeErrorCode::Unsupported, "a zip archive of 65535 or more entries needs ZIP64, which is not written");
    std::vector<std::uint8_t> out, central;
    for (const ZipFile& f : files) {
        if (f.name.empty() || f.name.size() > 0xFFFF || f.name.find('\0') != std::string::npos)
            throw EncodeError(EncodeErrorCode::InvalidScene, "zip entry name is empty, longer than 65535 bytes or contains NUL");
        if (f.data.size >= kLimit) throw EncodeError(EncodeErrorCode::Unsupported, "zip entry '" + f.name + "' is 4 GiB or larger, which needs ZIP64 (not written)");
        Packed p;
        p.crc = codec::crc32_parallel(f.data.data, f.data.size, options.threads);
        if (f.method != ZipMethod::Stored) {
            codec::DeflateOptions d;
            d.level = options.level;
            d.threads = options.threads;
            std::vector<std::uint8_t> bytes = codec::deflate(f.data.data, f.data.size, d);
            if (f.method == ZipMethod::Deflate || bytes.size() < f.data.size) {
                p.bytes = std::move(bytes);
                p.stored = false;
            }
        }
        const std::uint8_t* payload = p.stored ? f.data.data : p.bytes.data();
        const std::size_t payload_size = p.stored ? f.data.size : p.bytes.size();
        if (payload_size >= kLimit || out.size() >= kLimit) throw EncodeError(EncodeErrorCode::Unsupported, "zip archive of 4 GiB or more needs ZIP64, which is not written");

        const std::uint16_t method = p.stored ? 0 : 8, version = p.stored ? 10 : 20;
        bool utf8 = false;
        for (unsigned char c : f.name) utf8 |= c >= 0x80;
        const std::uint16_t flags = utf8 ? kUtf8Flag : 0;
        const std::uint32_t offset = std::uint32_t(out.size());

        put32(out, kLocalSignature);
        put16(out, version);
        put16(out, flags);
        put16(out, method);
        put16(out, 0);   // time
        put16(out, kDosDate1980);
        put32(out, p.crc);
        put32(out, std::uint32_t(payload_size));
        put32(out, std::uint32_t(f.data.size));
        put16(out, std::uint32_t(f.name.size()));
        put16(out, 0);   // extra field length
        out.insert(out.end(), f.name.begin(), f.name.end());
        out.insert(out.end(), payload, payload + payload_size);

        put32(central, kCentralSignature);
        put16(central, version);   // version made by: host 0 (MS-DOS), specification version
        put16(central, version);
        put16(central, flags);
        put16(central, method);
        put16(central, 0);
        put16(central, kDosDate1980);
        put32(central, p.crc);
        put32(central, std::uint32_t(payload_size));
        put32(central, std::uint32_t(f.data.size));
        put16(central, std::uint32_t(f.name.size()));
        put16(central, 0);   // extra field length
        put16(central, 0);   // comment length
        put16(central, 0);   // disk number start
        put16(central, 0);   // internal attributes
        put32(central, 0);   // external attributes
        put32(central, offset);
        central.insert(central.end(), f.name.begin(), f.name.end());
    }
    if (out.size() + central.size() >= kLimit) throw EncodeError(EncodeErrorCode::Unsupported, "zip archive of 4 GiB or more needs ZIP64, which is not written");
    const std::uint32_t central_offset = std::uint32_t(out.size());
    out.insert(out.end(), central.begin(), central.end());
    put32(out, kEndSignature);
    put16(out, 0);   // this disk
    put16(out, 0);   // disk with the central directory
    put16(out, std::uint32_t(files.size()));
    put16(out, std::uint32_t(files.size()));
    put32(out, std::uint32_t(central.size()));
    put32(out, central_offset);
    put16(out, 0);   // comment length
    return out;
}

}  // namespace cadcore::formats
