#include "host.hpp"

#include <algorithm>
#include <cstdio>
#include <cstring>
#include <fstream>
#include <map>
#include <memory>
#include <optional>
#include <mutex>

#include "cadcore/catia.hpp"

#if defined(CADCORE_HAS_RESOURCE) && defined(__unix__)
#include <fcntl.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <unistd.h>
#define CADTOOLS_MAP_FILES 1
#endif

namespace fs = std::filesystem;

namespace cadtools {

std::vector<std::uint8_t> read_file(const fs::path& p) {
    std::ifstream f(p, std::ios::binary | std::ios::ate);
    if (!f) return {};
    std::vector<std::uint8_t> b(std::size_t(f.tellg()));
    f.seekg(0);
    f.read(reinterpret_cast<char*>(b.data()), std::streamsize(b.size()));
    return b;
}

namespace {

#if CADTOOLS_MAP_FILES
using Loaded = cadcore::Resource;

// The file as a read-only private mapping, populated up front: a linked document of hundreds of MB
// is then read from the page cache in place instead of being zero-filled and copied into a vector.
std::optional<cadcore::Resource> load(const fs::path& p) {
    const int fd = ::open(p.c_str(), O_RDONLY | O_CLOEXEC);
    if (fd < 0) return std::nullopt;
    struct stat st {};
    if (::fstat(fd, &st) != 0 || st.st_size <= 0) {
        ::close(fd);
        return read_file(p);
    }
    const std::size_t n = std::size_t(st.st_size);
    void* m = ::mmap(nullptr, n, PROT_READ, MAP_PRIVATE | MAP_POPULATE, fd, 0);
    ::close(fd);
    if (m == MAP_FAILED) return read_file(p);
    std::shared_ptr<const void> holder(m, [n](const void* q) { ::munmap(const_cast<void*>(q), n); });
    return cadcore::Resource(cadcore::ByteView(m, n), std::move(holder));
}
#else
using Loaded = std::vector<std::uint8_t>;
std::optional<Loaded> load(const fs::path& p) { return read_file(p); }
#endif

std::vector<fs::path> g_roots;  // set_document_roots; empty: the decoded file's folder
std::mutex g_index_mutex;       // locate_document may be called from several decode threads

// CATIA document id -> path over `roots` (first 2 MB of each file), rebuilt when the roots change.
std::string locate(const std::vector<fs::path>& roots, const std::string& id) {
    static std::map<std::string, fs::path> index;
    static std::vector<fs::path> built_for;
    static bool built = false;
    std::lock_guard lock(g_index_mutex);
    if (!built || built_for != roots) {
        index.clear();
        built_for = roots;
        built = true;
        std::vector<char> head(2u << 20);
        for (const fs::path& root : roots) {
            std::error_code ec;
            std::vector<fs::path> found;
            for (fs::recursive_directory_iterator it(root, fs::directory_options::skip_permission_denied, ec), end; it != end; it.increment(ec)) {
                if (ec) break;
                if (!it->is_regular_file(ec)) continue;
                std::string e = it->path().extension().string();
                std::transform(e.begin(), e.end(), e.begin(), ::tolower);
                if (e == ".catpart" || e == ".catproduct") found.push_back(it->path());
            }
            std::sort(found.begin(), found.end(), [](const fs::path& a, const fs::path& b) { return a.string() < b.string(); });  // directory order is arbitrary; two files with one id must resolve the same everywhere
            for (const fs::path& path : found) {
                std::ifstream f(path, std::ios::binary);
                f.read(head.data(), std::streamsize(head.size()));
                if (const auto doc = cadcore::catia_document_id(cadcore::ByteView(head.data(), std::size_t(f.gcount()))))
                    index.emplace(*doc, fs::absolute(path, ec).lexically_normal());  // first in path order wins
            }
        }
    }
    const auto it = index.find(id);
    return it == index.end() ? std::string() : it->second.string();
}

}  // namespace

void set_document_roots(std::vector<fs::path> roots) {
    for (auto& r : roots) r = r.lexically_normal();
    g_roots = std::move(roots);
}

cadcore::DecodeOptions options_for(const fs::path& file, unsigned threads) {
    cadcore::DecodeOptions o;
    o.threads = threads;
    const fs::path dir = file.parent_path();
    o.load_resource = [dir](std::string_view rel) -> std::optional<Loaded> {
        std::string r(rel), dec;
        std::replace(r.begin(), r.end(), '\\', '/');
        for (std::size_t i = 0; i < r.size(); ++i) {  // percent-decoding for URIs such as "my%20file.bin"
            if (r[i] == '%' && i + 2 < r.size()) { dec += char(std::stoi(r.substr(i + 1, 2), nullptr, 16)); i += 2; }
            else dec += r[i];
        }
        const fs::path p = fs::path(dec).is_absolute() ? fs::path(dec) : dir / dec;
        std::error_code ec;
        if (!fs::is_regular_file(p, ec)) return std::nullopt;
        return load(p);
    };
    std::vector<fs::path> roots = g_roots;
    if (roots.empty()) roots = {dir.empty() ? fs::path(".") : dir};
    // The files under the roots (CGR shapes of a CATProduct are found by looking through them), in path order.
    o.list_resources = [roots]() {
        std::vector<std::string> out;
        for (const fs::path& root : roots) {
            std::error_code ec;
            for (fs::recursive_directory_iterator it(root, fs::directory_options::skip_permission_denied, ec), end; it != end; it.increment(ec)) {
                if (ec) break;
                if (it->is_regular_file(ec)) out.push_back(fs::absolute(it->path(), ec).lexically_normal().string());
            }
        }
        std::sort(out.begin(), out.end());
        out.erase(std::unique(out.begin(), out.end()), out.end());
        return out;
    };
    o.locate_document = [roots](std::string_view id) -> std::optional<std::string> {
        std::string p = locate(roots, std::string(id));
        if (p.empty()) return std::nullopt;
        return p;  // absolute or root-relative; load_resource accepts both
    };
    return o;
}

// 64-bit content hash (8 bytes per step, multiply-xorshift mixing): baseline lines are keyed by it and
// the size, so a baseline file names no file and survives renames. Not cryptographic.
std::string content_key(const std::vector<std::uint8_t>& b) {
    std::uint64_t h = 0x9E3779B97F4A7C15ull ^ b.size();
    std::size_t i = 0;
    for (; i + 8 <= b.size(); i += 8) {
        std::uint64_t w;
        std::memcpy(&w, b.data() + i, 8);
        h = (h ^ w) * 0xFF51AFD7ED558CCDull;
        h ^= h >> 32;
    }
    std::uint64_t tail = 0;
    if (i < b.size()) std::memcpy(&tail, b.data() + i, b.size() - i);
    h = (h ^ tail) * 0xC4CEB9FE1A85EC53ull;
    h ^= h >> 29;
    char buf[40];
    std::snprintf(buf, sizeof buf, "%016llx\t%zu", static_cast<unsigned long long>(h), b.size());
    return buf;
}

}  // namespace cadtools
