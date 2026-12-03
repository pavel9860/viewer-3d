// STL encoder — binary and ASCII. The format rules are the ones src/formats/stl.cpp reads.
//
// Binary: 80-byte header, u32le triangle count, 50 bytes per triangle (facet normal, 3 corners as
//   f32le, u16 attribute). The header holds the first mesh's name.
// Colour (binary): Materialise Magics convention. A header containing "COLOR=" followed by r g b a
//   gives the colour of the whole object; a facet attribute with bit 15 set means "object colour",
//   with bit 15 clear it is the facet's own colour, 5 bits per channel (red in the low bits).
//   A 5-bit channel holds only the values v * 255 / 31 (integer division), which is what a
//   decoder reads back: colours decoded from such a file are written back exactly, any other colour
//   is rounded to the nearest 5-bit value and reported as a loss.
//   With no colour at all (everything the default colour) the header is the plain name and the attributes are 0.
// ASCII: "solid name", per triangle facet normal / outer loop / 3 vertex / endloop / endfacet, "endsolid name";
//   one solid per mesh. Floats are written as the shortest decimal text that reads back as the same float.
// Normals: STL stores one normal per facet. A mesh with normals writes the normal of each triangle's first corner
//   (exact when the three agree, as in every decoded STL); without normals the facet normal is 0 0 0 ("compute it").
// Not storable, returned as losses: tree, transforms (applied), per-vertex normals that differ within a triangle, polylines, point
// clouds, face-group ranges, vertex sharing is expanded (no loss: the corners keep their values),
// ASCII colours, facet alpha, per-vertex colours that differ within a triangle.
#include <algorithm>
#include <cstring>

#include "core/parallel.hpp"
#include "encode/common.hpp"
#include "encode/encoders.hpp"

namespace cadcore::enc {
namespace {

struct Tri {
    const float* p[3];
    const float* normal;  // the stored normal of the first corner, or null
};

// The stored normal of the triangle's first corner; 0 0 0 without normals, which readers take as "compute it" (and
// which the decoder reads back as "no normals", so scenes without normals round-trip exactly).
void facet_normal(const Tri& t, float out[3]) {
    if (t.normal) std::memcpy(out, t.normal, 12);
    else out[0] = out[1] = out[2] = 0.0f;
}

// The 5-bit value whose decoded channel (v * 255 / 31) is nearest to c; `exact` when it equals c.
std::uint16_t channel5(std::uint8_t c, bool& exact) {
    const auto v = std::uint16_t((c * 31 + 127) / 255);
    exact = std::uint8_t(v * 255 / 31) == c;
    return v;
}

std::string clean_name(std::string name, Losses& losses) {
    if (const auto nul = name.find('\0'); nul != std::string::npos) { name.resize(nul); losses.add("mesh-names", "a name contained a NUL byte and was cut there"); }
    return name;
}

struct Collected {
    Parts parts;
    std::vector<std::size_t> tri_meshes;  // indices into parts.meshes of the meshes that hold triangles
    std::vector<std::size_t> first;       // first[k]: global index of the first triangle of tri_meshes[k]
    std::size_t triangles = 0;
    // Meshes with normals, and those of them whose facet normals (the first corner's) are all zero: readers take a facet
    // normal of 0 0 0 as "not set", and the decoder then gives the mesh no normals.
    std::size_t with_normals = 0, zero_normals = 0;
};

Collected gather(const Scene& scene, Losses& losses) {
    Collected c;
    c.parts = collect(scene, losses);
    std::size_t points = 0, normals = 0, inexact = 0, boundaries = 0;
    for (std::size_t i = 0; i < c.parts.meshes.size(); ++i) {
        const Mesh& m = *c.parts.meshes[i].mesh;
        if (!m.normals.empty() && m.topology == Topology::Triangles) {
            for (std::size_t t = 0; t < m.triangle_count() && !normals; ++t)
                for (std::size_t k = 1; k < 3; ++k)
                    if (std::memcmp(&c.parts.meshes[i].normals()[std::size_t(c.parts.meshes[i].index(t, 0)) * 3], &c.parts.meshes[i].normals()[std::size_t(c.parts.meshes[i].index(t, k)) * 3], 12) != 0) normals = 1;
        }
        const GroupLoss gl = group_loss(m);
        inexact += gl.inexact;
        boundaries += gl.boundaries;
        if (m.topology == Topology::Points) { ++points; continue; }
        if (!m.normals.empty()) {
            ++c.with_normals;
            const Part& p = c.parts.meshes[i];
            bool zero = true;
            for (std::size_t t = 0; t < m.triangle_count() && zero; ++t) {
                const float* n = &p.normals()[std::size_t(p.index(t, 0)) * 3];
                zero = n[0] == 0.0f && n[1] == 0.0f && n[2] == 0.0f;
            }
            c.zero_normals += zero;
        }
        c.tri_meshes.push_back(i);
        c.first.push_back(c.triangles);
        c.triangles += m.triangle_count();
    }
    if (points) losses.add("point-clouds", std::to_string(points) + " point clouds not stored (STL holds triangles only)");
    if (!c.parts.lines.empty()) losses.add("polylines", std::to_string(c.parts.lines.size()) + " polylines not stored");
    if (normals) losses.add("normals", "per-vertex normals that differ within a triangle: the first corner's normal is written for the facet");
    if (inexact) losses.add("groups", "overlapping or unordered face groups resolved to one colour per triangle");
    if (boundaries) losses.add("group-boundaries", "adjacent face groups of equal colour are stored as one run of facets");
    return c;
}

Tri tri_of(const Part& p, std::size_t t) {
    const Mesh& m = *p.mesh;
    const float* pos = p.positions().data();
    return {{pos + std::size_t(p.index(t, 0)) * 3, pos + std::size_t(p.index(t, 1)) * 3, pos + std::size_t(p.index(t, 2)) * 3},
            m.normals.empty() ? nullptr : p.normals().data() + std::size_t(p.index(t, 0)) * 3};
}

// Calls fn(part, local triangle, global triangle) for the global triangles [begin, end), in order.
template <class F>
void for_each_triangle(const Collected& c, std::size_t begin, std::size_t end, F&& fn) {
    std::size_t k = std::size_t(std::upper_bound(c.first.begin(), c.first.end(), begin) - c.first.begin());
    if (k) --k;
    for (std::size_t g = begin; g < end; ++k) {
        const Part& p = c.parts.meshes[c.tri_meshes[k]];
        const std::size_t stop = std::min(end, c.first[k] + p.mesh->triangle_count());
        for (; g < stop; ++g) fn(p, g - c.first[k], g);
    }
}

EncodeResult encode_binary(const Scene& scene, const EncodeOptions& options) {
    Losses losses;
    Collected c = gather(scene, losses);
    if (c.triangles > 0xFFFFFFFFull) fail(EncodeErrorCode::Unsupported, "more than 2^32 - 1 triangles");

    // Colours: the object colour is the first triangle mesh's; every facet that differs gets its own.
    const Color object = c.tri_meshes.empty() ? kDefaultColor : c.parts.meshes[c.tri_meshes[0]].mesh->color;
    std::vector<Color> colors;
    colors.reserve(c.triangles);
    bool varying = false;
    for (std::size_t mi : c.tri_meshes) {
        bool v;
        const auto tc = triangle_colors(*c.parts.meshes[mi].mesh, v);
        varying |= v;
        colors.insert(colors.end(), tc.begin(), tc.end());
    }
    std::size_t vertex_colored = 0;
    for (std::size_t mi : c.tri_meshes) vertex_colored += has_vertex_colors(*c.parts.meshes[mi].mesh);
    if (vertex_colored) losses.add("vertex-colors", "STL has facet colours only: " + std::string(varying ? "triangles whose corners have different colours get the first corner's colour; " : "") + "vertex colours are read back as facet colours");
    if (c.with_normals && c.zero_normals == c.with_normals) losses.add("normals", "all facet normals are zero, which readers take as unset: the mesh is read back without normals");
    bool colored = !(object == kDefaultColor);
    for (const Color& col : colors) colored |= !(col == object);
    std::size_t alpha = 0, rounded = 0;
    std::vector<std::uint16_t> attr(colors.size(), 0);
    if (colored) {
        for (std::size_t i = 0; i < colors.size(); ++i) {
            if (colors[i] == object) { attr[i] = 0x8000; continue; }
            bool er, eg, eb;
            const std::uint16_t r = channel5(colors[i].r, er), g = channel5(colors[i].g, eg), b = channel5(colors[i].b, eb);
            attr[i] = std::uint16_t(r | g << 5 | b << 10);
            alpha += colors[i].a != 255;
            rounded += !(er && eg && eb);
        }
        if (alpha) losses.add("alpha", std::to_string(alpha) + " facets have an alpha below 255; binary STL facets carry no alpha");
        if (rounded) losses.add("color-precision", std::to_string(rounded) + " facet colours rounded to 5 bits per channel");
    }

    // Header: the first mesh's name; with colours, the name then "COLOR=rgba" (reusing the bytes of a name that already ends in "COLOR=").
    std::string name = c.tri_meshes.empty() ? std::string() : clean_name(c.parts.meshes[c.tri_meshes[0]].mesh->name, losses);
    std::size_t other_names = 0;
    for (std::size_t k = 1; k < c.tri_meshes.size(); ++k) other_names += !c.parts.meshes[c.tri_meshes[k]].mesh->name.empty();
    if (other_names) losses.add("mesh-names", std::to_string(other_names) + " mesh names not stored (the header holds one name)");
    if (c.tri_meshes.size() > 1) losses.add("mesh-boundaries", std::to_string(c.tri_meshes.size()) + " meshes merged into one solid");
    const auto starts_solid = [&] {
        std::size_t i = 0;
        while (i < name.size() && (name[i] == ' ' || name[i] == '\t')) ++i;
        if (name.size() < i + 5) return false;
        for (int k = 0; k < 5; ++k)
            if (std::tolower(static_cast<unsigned char>(name[i + std::size_t(k)])) != "solid"[k]) return false;
        return true;
    };
    if (starts_solid()) {  // a binary header starting with "solid" is taken for ASCII by many readers
        name.insert(name.begin(), ' ');
        losses.add("mesh-names", "a name starting with \"solid\" got a leading space (binary headers must not start with it)");
    }
    std::string header;
    const char rgba[4] = {char(object.r), char(object.g), char(object.b), char(object.a)};
    if (!colored) {
        header = name.substr(0, 80);
        if (name.size() > 80) losses.add("mesh-names", "name longer than the 80-byte header was cut");
    } else {
        const auto at = name.find("COLOR=");
        if (at != std::string::npos) {
            const std::size_t seen = std::min<std::size_t>(name.size() - (at + 6), 4);
            if (at + 10 <= 80 && std::memcmp(name.data() + at + 6, rgba, seen) == 0) {
                header = name.substr(0, at + 6 + seen);  // the name's own tail is the colour's start
                header.append(rgba + seen, 4 - seen);
                header += name.substr(at + 6 + seen);    // anything after the colour
                if (header.size() > 80) header.resize(80);
            } else {
                name.resize(at);  // a reader finds the first "COLOR=": it must be ours
                losses.add("mesh-names", "the name contained \"COLOR=\" and was cut there");
            }
        }
        if (header.empty()) {
            if (name.size() > 69) { name.resize(69); losses.add("mesh-names", "name cut to leave room for the colour in the 80-byte header"); }
            header = name;
            header.push_back('\0');
            header += "COLOR=";
            header.append(rgba, 4);
        }
    }
    header.resize(80, '\0');

    // Records are 50 bytes at known offsets: written in place, ranges of triangles in parallel.
    std::vector<std::uint8_t> out(84 + 50 * c.triangles);
    std::memcpy(out.data(), header.data(), 80);
    LE::u32(out.data() + 80, std::uint32_t(c.triangles));
    parallel_for(c.triangles, kGrain, options.threads, [&](std::size_t b, std::size_t e) {
        std::uint8_t* rec = out.data() + 84 + 50 * b;
        for_each_triangle(c, b, e, [&](const Part& p, std::size_t t, std::size_t global) {
            const Tri tri = tri_of(p, t);
            float n[3];
            facet_normal(tri, n);
            std::uint8_t* q = rec;
            for (float v : n) q = LE::f32(q, v);
            for (const float* corner : tri.p)
                for (int k = 0; k < 3; ++k) q = LE::f32(q, corner[k]);
            std::memcpy(q, &attr[global], 2);
            rec += 50;
        });
    });
    return {{{options.base_name + ".stl", std::move(out)}}, losses.take()};
}

EncodeResult encode_ascii(const Scene& scene, const EncodeOptions& options) {
    Losses losses;
    Collected c = gather(scene, losses);
    std::size_t colored = 0;
    for (std::size_t mi : c.tri_meshes) {
        const Mesh& m = *c.parts.meshes[mi].mesh;
        colored += has_vertex_colors(m) || !(m.color == kDefaultColor);
        for (const FaceGroup& g : m.groups) colored += !(g.color == kDefaultColor);
    }
    if (colored) losses.add("colors", "ASCII STL has no colours; use the binary variant");
    if (c.zero_normals) losses.add("normals", "all facet normals of " + std::to_string(c.zero_normals) + " meshes are zero, which readers take as unset: they are read back without normals");
    Pieces file;
    auto emit = [&](const std::string& name, const Part* p) {
        std::string clean = clean_name(name, losses);
        for (char& ch : clean)
            if (ch == '\n' || ch == '\r') { ch = ' '; losses.add("mesh-names", "line breaks in a name replaced by spaces"); }
        const auto first = clean.find_first_not_of(" \t"), last = clean.find_last_not_of(" \t");
        const std::string trimmed = first == std::string::npos ? std::string() : clean.substr(first, last - first + 1);
        if (trimmed != clean) {
            losses.add("mesh-names", "leading and trailing blanks of an ASCII solid name are not significant and were dropped");
            clean = trimmed;
        }
        file.add(clean.empty() ? "solid\n" : "solid " + clean + "\n");
        if (p)
            file.add(format_ranges(p->mesh->triangle_count(), 256, options.threads, [&](std::size_t b, std::size_t e, TextBuf& out) {
                for (std::size_t t = b; t < e; ++t) {
                    const Tri tri = tri_of(*p, t);
                    float n[3];
                    facet_normal(tri, n);
                    char* d = out.reserve(512);
                    d = put_text(d, "  facet normal");
                    for (float v : n) d = put_float(put_char(d, ' '), v);
                    d = put_text(d, "\n    outer loop\n");
                    for (const float* corner : tri.p) {
                        d = put_text(d, "      vertex");
                        for (int k = 0; k < 3; ++k) d = put_float(put_char(d, ' '), corner[k]);
                        d = put_char(d, '\n');
                    }
                    d = put_text(d, "    endloop\n  endfacet\n");
                    out.commit(d);
                }
            }));
        file.add(clean.empty() ? "endsolid\n" : "endsolid " + clean + "\n");
    };
    if (c.tri_meshes.empty()) emit("", nullptr);  // a decoder needs one solid
    for (std::size_t mi : c.tri_meshes) emit(c.parts.meshes[mi].mesh->name, &c.parts.meshes[mi]);
    return {{{options.base_name + ".stl", file.finish(options.threads)}}, losses.take()};
}

class StlEncoder final : public Encoder {
public:
    const EncoderInfo& info() const override {
        static const EncoderInfo i{"stl", "Stereolithography (binary and ASCII)", {"stl"}, {"binary", "ascii"}};
        return i;
    }
    EncodeResult encode(const Scene& scene, const EncodeOptions& options) const override {
        if (options.variant.empty() || options.variant == "binary") return encode_binary(scene, options);
        if (options.variant == "ascii") return encode_ascii(scene, options);
        fail(EncodeErrorCode::UnknownVariant, "stl has no variant '" + options.variant + "'");
    }
};

}  // namespace

const Encoder& stl() {
    static const StlEncoder e;
    return e;
}

}  // namespace cadcore::enc
