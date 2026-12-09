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

// Writes little-endian fields and byte runs into a buffer already sized for them.
struct Cursor {
    std::uint8_t* p;
    void u16(std::uint32_t v) { *p++ = std::uint8_t(v); *p++ = std::uint8_t(v >> 8); }
    void u32(std::uint32_t v) { u16(v & 0xFFFF); u16(v >> 16); }
    void run(const std::uint8_t* d, std::size_t n) { if (n) std::memcpy(p, d, n); p += n; }
    void text(const std::string& t) { run(reinterpret_cast<const std::uint8_t*>(t.data()), t.size()); }
};

struct Packed {
    std::vector<std::uint8_t> bytes;   // empty with `stored` set: the plain data
    bool stored = true;
    std::uint32_t crc = 0;
};

}  // namespace

Bytes write_zip(const std::vector<ZipFile>& files, const ZipOptions& options) {
    if (files.size() >= 0xFFFF) throw EncodeError(EncodeErrorCode::Unsupported, "a zip archive of 65535 or more entries needs ZIP64, which is not written");
    std::vector<Packed> packed(files.size());
    std::uint64_t total = 22;   // the end of central directory record
    for (std::size_t i = 0; i < files.size(); ++i) {
        const ZipFile& f = files[i];
        if (f.name.empty() || f.name.size() > 0xFFFF || f.name.find('\0') != std::string::npos)
            throw EncodeError(EncodeErrorCode::InvalidScene, "zip entry name is empty, longer than 65535 bytes or contains NUL");
        if (f.data.size >= kLimit) throw EncodeError(EncodeErrorCode::Unsupported, "zip entry '" + f.name + "' is 4 GiB or larger, which needs ZIP64 (not written)");
        Packed& p = packed[i];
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
        const std::uint64_t payload = p.stored ? f.data.size : p.bytes.size();
        total += 30 + 46 + 2 * std::uint64_t(f.name.size()) + payload;
        if (payload >= kLimit || total >= kLimit) throw EncodeError(EncodeErrorCode::Unsupported, "zip archive of 4 GiB or more needs ZIP64, which is not written");
    }

    Bytes out(static_cast<std::size_t>(total));
    std::uint64_t locals = 0;
    for (std::size_t i = 0; i < files.size(); ++i) locals += 30 + files[i].name.size() + (packed[i].stored ? files[i].data.size : packed[i].bytes.size());
    Cursor local{out.data()}, central{out.data() + locals};
    for (std::size_t i = 0; i < files.size(); ++i) {
        const ZipFile& f = files[i];
        const Packed& p = packed[i];
        const std::uint8_t* payload = p.stored ? f.data.data : p.bytes.data();
        const std::size_t payload_size = p.stored ? f.data.size : p.bytes.size();
        const std::uint16_t method = p.stored ? 0 : 8, version = p.stored ? 10 : 20;
        bool utf8 = false;
        for (unsigned char c : f.name) utf8 |= c >= 0x80;
        const std::uint16_t flags = utf8 ? kUtf8Flag : 0;
        const std::uint32_t offset = std::uint32_t(local.p - out.data());

        local.u32(kLocalSignature);
        local.u16(version);
        local.u16(flags);
        local.u16(method);
        local.u16(0);   // time
        local.u16(kDosDate1980);
        local.u32(p.crc);
        local.u32(std::uint32_t(payload_size));
        local.u32(std::uint32_t(f.data.size));
        local.u16(std::uint32_t(f.name.size()));
        local.u16(0);   // extra field length
        local.text(f.name);
        local.run(payload, payload_size);

        central.u32(kCentralSignature);
        central.u16(version);   // version made by: host 0 (MS-DOS), specification version
        central.u16(version);
        central.u16(flags);
        central.u16(method);
        central.u16(0);
        central.u16(kDosDate1980);
        central.u32(p.crc);
        central.u32(std::uint32_t(payload_size));
        central.u32(std::uint32_t(f.data.size));
        central.u16(std::uint32_t(f.name.size()));
        central.u16(0);   // extra field length
        central.u16(0);   // comment length
        central.u16(0);   // disk number start
        central.u16(0);   // internal attributes
        central.u32(0);   // external attributes
        central.u32(offset);
        central.text(f.name);
    }
    const std::uint32_t central_offset = std::uint32_t(locals);
    const std::uint32_t central_size = std::uint32_t(central.p - (out.data() + locals));
    central.u32(kEndSignature);
    central.u16(0);   // this disk
    central.u16(0);   // disk with the central directory
    central.u16(std::uint32_t(files.size()));
    central.u16(std::uint32_t(files.size()));
    central.u32(central_size);
    central.u32(central_offset);
    central.u16(0);   // comment length
    return out;
}

}  // namespace cadcore::formats
