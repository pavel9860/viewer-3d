#include "cadcore/traverse.hpp"
#include <algorithm>
#include <cmath>
#include <cctype>
#include <cstring>

#include "cadcore/bytes.hpp"
#include "cadcore/decode.hpp"
#include "cadcore/error.hpp"
#include "cadcore/scene.hpp"
#include "formats/registry.hpp"

namespace cadcore {

const char* to_string(ErrorCode code) noexcept {
    switch (code) {
        case ErrorCode::UnknownFormat: return "unknown-format";
        case ErrorCode::Truncated: return "truncated";
        case ErrorCode::Malformed: return "malformed";
        case ErrorCode::Unsupported: return "unsupported";
        case ErrorCode::MissingResource: return "missing-resource";
    }
    return "?";
}

DecodeError::DecodeError(ErrorCode code, const std::string& message, std::size_t offset)
    : std::runtime_error(std::string(to_string(code)) + ": " + message +
                         (offset == npos ? std::string() : " (at byte " + std::to_string(offset) + ")")),
      code_(code),
      offset_(offset),
      message_(message) {}

void fail(ErrorCode code, const std::string& message, std::size_t offset) { throw DecodeError(code, message, offset); }

ByteView ByteView::sub(std::size_t pos, std::size_t len) const {
    if (pos > size || len > size - pos) fail(ErrorCode::Truncated, "sub-range outside the buffer", pos);
    return {data + pos, len};
}

std::size_t ByteView::find(std::string_view needle, std::size_t from, std::size_t to) const {
    if (to > size) to = size;
    if (needle.empty() || from >= to || needle.size() > to - from) return npos;
    const std::size_t at = find_bytes(data + from, to - from, reinterpret_cast<const std::uint8_t*>(needle.data()), needle.size());
    return at == to - from ? npos : from + at;
}

std::size_t find_bytes(const std::uint8_t* hay, std::size_t n, const std::uint8_t* needle, std::size_t m) {
    if (m == 0) return 0;
    if (m > n) return n;
    auto rarity = [](std::uint8_t b) { return b == 0 || b == 0xff ? 0 : b < 8 ? 1 : 2; };
    std::size_t k = 0;
    for (std::size_t i = 1; i < m; ++i)
        if (rarity(needle[i]) > rarity(needle[k])) k = i;
    const std::uint8_t* p = hay + k;
    const std::uint8_t* const last = hay + (n - m) + k;  // last position the anchor byte may take
    while (p <= last) {
        p = static_cast<const std::uint8_t*>(std::memchr(p, needle[k], std::size_t(last - p) + 1));
        if (!p) return n;
        if (std::memcmp(p - k, needle, m) == 0) return std::size_t(p - k - hay);
        ++p;
    }
    return n;
}

std::size_t Scene::triangle_count() const {
    std::size_t n = 0;
    for (const auto& m : meshes) n += m.triangle_count();
    return n;
}

std::size_t Scene::vertex_count() const {
    std::size_t n = 0;
    for (const auto& m : meshes) n += m.vertex_count();
    return n;
}

void Scene::make_flat_root(const std::string& name) {
    Node root;
    root.name = name;
    for (std::uint32_t i = 0; i < meshes.size(); ++i) root.meshes.push_back(i);
    for (std::uint32_t i = 0; i < polylines.size(); ++i) root.polylines.push_back(i);
    nodes.clear();
    nodes.push_back(std::move(root));
}

void Scene::attach_brep_mesh(std::size_t i, std::vector<float> positions, std::vector<std::uint32_t> indices, const std::vector<std::uint32_t>& face_triangles) {
    BrepPart& b = brep_parts.at(i);
    if (indices.empty()) {   // meshed to nothing: the loss stays, said exactly
        const auto w = std::find(warnings.begin(), warnings.end(), brep_parts.at(i).warning);
        if (w != warnings.end()) *w += " (the exact B-rep gave no triangles)";
        return;
    }
    Mesh m;
    m.name = "exact B-rep";
    m.positions = std::move(positions);
    m.indices = std::move(indices);
    m.kind = BodyKind::Solid;
    std::uint32_t first = 0;
    for (std::uint32_t n : face_triangles) { m.groups.push_back({first, n, m.color}); first += n; }
    if (nodes.empty()) make_flat_root();
    const std::uint32_t mi = std::uint32_t(meshes.size());
    meshes.push_back(std::move(m));
    nodes.at(b.node == kNoNode ? 0 : b.node).meshes.push_back(mi);
    const auto w = std::find(warnings.begin(), warnings.end(), b.warning);
    if (w != warnings.end()) warnings.erase(w);
    b.ir.clear();
    b.ir.shrink_to_fit();
}

const std::vector<const Decoder*>& decoders() {
    static const std::vector<const Decoder*> all = formats::all_decoders();
    return all;
}

static std::string extension_of(std::string_view filename) {
    auto dot = filename.rfind('.');
    auto slash = filename.find_last_of("/\\");
    if (dot == std::string_view::npos || (slash != std::string_view::npos && dot < slash)) return {};
    std::string ext(filename.substr(dot + 1));
    std::transform(ext.begin(), ext.end(), ext.begin(), [](unsigned char c) { return std::tolower(c); });
    return ext;
}

const Decoder* detect(ByteView data, std::string_view filename) {
    const std::string ext = extension_of(filename);
    const Decoder* best = nullptr;
    int best_score = 0;
    for (const Decoder* d : decoders()) {
        int s = d->sniff(data, ext);
        if (s > best_score) {
            best = d;
            best_score = s;
        }
    }
    return best;
}

Scene decode(ByteView data, std::string_view filename, const DecodeOptions& options) {
    if (data.size == 0) fail(ErrorCode::Malformed, "empty file (0 bytes)");
    const Decoder* d = detect(data, filename);
    if (!d) fail(ErrorCode::UnknownFormat, "no decoder recognises '" + std::string(filename) + "'");
    Scene s = d->decode(data, options);
    if (s.nodes.empty()) s.make_flat_root();
    return s;
}

Matrix4 multiply(const Matrix4& a, const Matrix4& b) {
    Matrix4 r{};
    for (int c = 0; c < 4; ++c)
        for (int row = 0; row < 4; ++row) {
            double s = 0;
            for (int k = 0; k < 4; ++k) s += a[k * 4 + row] * b[c * 4 + k];
            r[c * 4 + row] = s;
        }
    return r;
}

bool mirrors(const Matrix4& t) {
    const double det = t[0] * (t[5] * t[10] - t[9] * t[6]) - t[4] * (t[1] * t[10] - t[9] * t[2]) + t[8] * (t[1] * t[6] - t[5] * t[2]);
    return det < 0;
}

std::array<double, 3> apply(const Matrix4& t, const float* p) {
    std::array<double, 3> r{};
    for (std::size_t k = 0; k < 3; ++k) r[k] = t[k] * p[0] + t[4 + k] * p[1] + t[8 + k] * p[2] + t[12 + k];
    return r;
}

NormalMap::NormalMap(const Matrix4& t) {
    double a[3][3];
    for (int r = 0; r < 3; ++r)
        for (int c = 0; c < 3; ++c) a[r][c] = t[std::size_t(c * 4 + r)];
    for (int r = 0; r < 3; ++r)
        for (int c = 0; c < 3; ++c) {
            const int r1 = (r + 1) % 3, r2 = (r + 2) % 3, c1 = (c + 1) % 3, c2 = (c + 2) % 3;
            cof_[r][c] = a[r1][c1] * a[r2][c2] - a[r1][c2] * a[r2][c1];
        }
    const double det = a[0][0] * cof_[0][0] + a[0][1] * cof_[0][1] + a[0][2] * cof_[0][2];
    sign_ = det < 0 ? -1.0 : 1.0;
}

std::array<float, 3> NormalMap::operator()(const float* n) const {
    double v[3];
    for (int r = 0; r < 3; ++r) v[r] = sign_ * (cof_[r][0] * n[0] + cof_[r][1] * n[1] + cof_[r][2] * n[2]);
    const double len = std::sqrt(v[0] * v[0] + v[1] * v[1] + v[2] * v[2]);
    return {float(len > 0 ? v[0] / len : v[0]), float(len > 0 ? v[1] / len : v[1]), float(len > 0 ? v[2] / len : v[2])};
}

void for_each_node(const Scene& scene, const std::function<void(const Node&, const Matrix4&)>& visit) {
    if (scene.nodes.empty()) {
        Node root;
        for (std::uint32_t i = 0; i < scene.meshes.size(); ++i) root.meshes.push_back(i);
        for (std::uint32_t i = 0; i < scene.polylines.size(); ++i) root.polylines.push_back(i);
        visit(root, kIdentity);
        return;
    }
    struct Item { std::uint32_t node; Matrix4 world; int depth; };
    std::vector<Item> stack{{0, scene.nodes[0].transform, 0}};
    while (!stack.empty()) {
        const Item it = stack.back();
        stack.pop_back();
        if (it.depth > 512) fail(ErrorCode::Malformed, "node tree deeper than 512 (cycle?)");
        const Node& n = scene.nodes.at(it.node);
        visit(n, it.world);
        for (std::size_t i = n.children.size(); i-- > 0;)  // pushed in reverse: children are visited in order, depth first
            stack.push_back({n.children[i], multiply(it.world, scene.nodes.at(n.children[i]).transform), it.depth + 1});
    }
}

}  // namespace cadcore
