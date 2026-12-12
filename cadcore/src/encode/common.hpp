// Internal helpers shared by the encoders: byte/text writing, scene validation and flattening,
// colour runs, and the merge of all meshes into one vertex/face list for single-object formats.
#pragma once

#include <array>
#include <charconv>
#include <cstdint>
#include <algorithm>
#include <cstring>
#include <deque>
#include <functional>
#include <memory>
#include <span>
#include <string>
#include <string_view>
#include <vector>

#include "cadcore/encode.hpp"

namespace cadcore::enc {

inline constexpr Color kDefaultColor{200, 200, 200, 255};   // Mesh::color of a mesh nobody coloured
inline constexpr Color kDefaultLineColor{0, 0, 0, 255};      // Polyline::color

[[noreturn]] void fail(EncodeErrorCode code, const std::string& message);

// What a format cannot hold, one entry per feature (the first detail given for a feature is kept).
class Losses {
public:
    void add(std::string feature, std::string detail);
    std::vector<Loss> take() { return std::move(list_); }

private:
    std::vector<Loss> list_;
};

// The losses of the meshes and polylines no node reaches (counts of them): "unreferenced-meshes" and "unreferenced-polylines".
void report_unreferenced(Losses& losses, std::size_t meshes, std::size_t polylines);

// Length (1..4) of the well-formed UTF-8 sequence at s[i], or 0 when the bytes there are not one (overlong forms, surrogates, values
// above U+10FFFF and truncated sequences included). `cp` receives the code point.
std::size_t utf8_sequence(const std::string& s, std::size_t i, unsigned& cp);

// XML 1.0 text (production Char: #x9 | #xA | #xD | [#x20-#xD7FF] | [#xE000-#xFFFD] | [#x10000-#x10FFFF]): `s` with every byte
// that is not part of a well-formed UTF-8 sequence of such a character replaced by U+FFFD; `bad` is set when one was.
std::string xml_chars(const std::string& s, bool& bad);
// Appends an attribute value or element text: xml_chars(s) with & < > " escaped and tab, line feed and carriage return as
// character references (a parser turns literal ones in attributes into spaces). Returns whether a byte was replaced.
bool put_xml_attr(std::string& out, const std::string& s);

// --- output ---------------------------------------------------------------------------------------
//
// Text is formatted straight into preallocated buffers through raw pointers (no streams, no per-value
// size checks): a record's writer calls reserve(bound) once, writes with put_* and commits. Independent
// ranges of records are formatted on several threads into their own buffers and concatenated in order,
// so the bytes never depend on the thread count. Binary sections have fixed record sizes and are
// written in place, in parallel, into the final file.

// Growable uninitialised byte buffer (move-only).
class TextBuf {
public:
    explicit TextBuf(std::size_t capacity = 0) { grow(capacity); }
    char* reserve(std::size_t room) {
        if (cap_ - n_ < room) grow(std::max(cap_ * 2, n_ + room));
        return buf_.get() + n_;
    }
    void commit(const char* end) { n_ = std::size_t(end - buf_.get()); }
    void append(std::string_view s) {
        char* d = reserve(s.size());
        std::memcpy(d, s.data(), s.size());
        commit(d + s.size());
    }
    const char* data() const { return buf_.get(); }
    std::size_t size() const { return n_; }
    void release() { buf_.reset(); n_ = cap_ = 0; }

private:
    void grow(std::size_t cap) {
        if (cap == 0) return;
        std::unique_ptr<char[]> b(new char[cap]);
        if (n_) std::memcpy(b.get(), buf_.get(), n_);
        buf_ = std::move(b);
        cap_ = cap;
    }
    std::unique_ptr<char[]> buf_;
    std::size_t n_ = 0, cap_ = 0;
};

// Bytes put_float may write from its start (its text is at most 15: sign, 9 digits, point, "e-38"; it stores fixed-size
// blocks past the text): every caller reserves this much for each float.
inline constexpr std::size_t kFloatMax = 24;
inline constexpr std::size_t kUintMax = 20;

// Shortest decimal text that reads back as the same float: the text of std::to_chars(d, d + kFloatMax, v), faster
// (float_text.cpp: Schubfach digits, their text formed without a loop, and the texts of recent floats kept per thread).
char* put_float(char* d, float v);

// Decimal digits of v (1 for 0).
inline unsigned decimal_digits(std::uint64_t v) {
    unsigned n = 1;
    for (;;) {
        if (v < 10) return n;
        if (v < 100) return n + 1;
        if (v < 1000) return n + 2;
        if (v < 10000) return n + 3;
        v /= 10000;
        n += 4;
    }
}

// v in decimal, written from its last digit back (two digits per step), inline: the indices of a mesh are most of the
// calls of the text encoders.
inline char* put_uint(char* d, std::uint64_t v) {
    static constexpr char pairs[] =
        "00010203040506070809101112131415161718192021222324252627282930313233343536373839"
        "40414243444546474849505152535455565758596061626364656667686970717273747576777879"
        "8081828384858687888990919293949596979899";
    char* const end = d + decimal_digits(v);
    char* q = end;
    while (v >= 100) {
        const unsigned r = unsigned(v % 100) * 2;
        v /= 100;
        *--q = pairs[r + 1];
        *--q = pairs[r];
    }
    if (v >= 10) {
        *--q = pairs[v * 2 + 1];
        *--q = pairs[v * 2];
    } else {
        *--q = char('0' + v);
    }
    return end;
}
inline char* put_char(char* d, char c) { *d = c; return d + 1; }
inline char* put_text(char* d, std::string_view s) { std::memcpy(d, s.data(), s.size()); return d + s.size(); }

// Colour channel as a 0..1 float; the decoders read it back as c (v * 255 + 0.5, truncated).
inline float unit_of(std::uint8_t c) { return float(c) / 255.0f; }

// Records per piece below which a range is formatted on one thread.
inline constexpr std::size_t kGrain = 1 << 14;

// Formats [0, n) as contiguous ranges on up to `threads` threads: fn(begin, end, TextBuf&) appends the text of
// items begin..end-1. `bytes_per_item` sizes the buffers. Returns the pieces in range order.
std::vector<TextBuf> format_ranges(std::size_t n, std::size_t bytes_per_item, unsigned threads,
                                   const std::function<void(std::size_t, std::size_t, TextBuf&)>& fn);

// A file as consecutive pieces; finish() allocates it once and copies the pieces in parallel, freeing each piece after its copy (peak: the file plus the pieces not yet copied).
class Pieces {
public:
    void add(std::string_view s) { TextBuf t(s.size()); t.append(s); list_.push_back(std::move(t)); }
    void add(TextBuf&& t) { list_.push_back(std::move(t)); }
    void add(std::vector<TextBuf>&& ts) { for (TextBuf& t : ts) list_.push_back(std::move(t)); }
    Bytes finish(unsigned threads);

private:
    std::vector<TextBuf> list_;
};

// Binary stores in a byte order (the hosts are little-endian, as the decoders assume).
struct LE {
    static std::uint8_t* u32(std::uint8_t* p, std::uint32_t v) { std::memcpy(p, &v, 4); return p + 4; }
    static std::uint8_t* f32(std::uint8_t* p, float v) { std::memcpy(p, &v, 4); return p + 4; }
};
struct BE {
    static std::uint8_t* u32(std::uint8_t* p, std::uint32_t v) { v = __builtin_bswap32(v); std::memcpy(p, &v, 4); return p + 4; }
    static std::uint8_t* f32(std::uint8_t* p, float v) {
        std::uint32_t u;
        std::memcpy(&u, &v, 4);
        return u32(p, u);
    }
};
inline std::uint8_t* put_bytes(std::uint8_t* p, std::string_view s) { std::memcpy(p, s.data(), s.size()); return p + s.size(); }

// --- scene ----------------------------------------------------------------------------------------

// Throws EncodeError(InvalidScene) when an array has the wrong size or an index/group leaves its range.
void validate(const Scene& scene);

// The scene as an encoder that stores normals per vertex sees it: a mesh with per-triangle normals (Mesh::triangle_normals,
// STL) is split so that every corner keeps its normal (a vertex whose triangles disagree gets a copy per distinct normal,
// appended after the mesh's vertices; unused vertices get 0 0 0) and holds Mesh::normals instead. The source itself when
// no mesh has per-triangle normals, so the common case copies nothing. Must not outlive the source.
class VertexNormalScene {
public:
    explicit VertexNormalScene(const Scene& source);
    const Scene& get() const { return own_ ? *own_ : *source_; }

private:
    const Scene* source_;
    std::unique_ptr<Scene> own_;
};

// One mesh as it is written: positions (and normals) in world space.
struct Part {
    const Mesh* mesh = nullptr;
    bool identity = true;                  // world transform is the identity: the mesh's own arrays are used
    std::vector<float> baked_positions;    // when !identity
    std::vector<float> baked_normals;
    std::vector<float> baked_triangle_normals;
    bool flip = false;                     // mirrored transform: the winding is reversed (corners 1 and 2 swap)
    std::uint32_t index(std::size_t triangle, std::size_t corner) const {
        return mesh->indices[triangle * 3 + (flip && corner ? 3 - corner : corner)];
    }
    const std::vector<float>& positions() const { return identity ? mesh->positions : baked_positions; }
    const std::vector<float>& normals() const { return identity ? mesh->normals : baked_normals; }
    const std::vector<float>& triangle_normals() const { return identity ? mesh->triangle_normals : baked_triangle_normals; }
    // x, y, z of the normal of corner c of triangle t as written (Mesh::corner_normal in world space); needs normals.
    const float* corner_normal(std::size_t t, std::size_t c) const {
        return mesh->triangle_normals.empty() ? &normals()[std::size_t(index(t, c)) * 3] : &triangle_normals()[t * 3];
    }
};
struct Line {
    std::vector<float> points;
    Color color;
};
struct Parts {
    std::vector<Part> meshes;   // tree order; a mesh used by several nodes appears once per instance
    std::vector<Line> lines;
};

// Validates the scene, walks the node tree (children in order, parents first) and applies the
// world transforms to coordinates. Records the losses every flat format shares: tree, transforms,
// node properties, unreferenced meshes, units, body kinds (unless `kinds_stored`: the format reports what it loses of
// them itself). A transform with a negative determinant (a mirror) reverses the winding, as glTF specifies and
// cadcore/compare.hpp does; read corners with Part::index.
Parts collect(const Scene& scene, Losses& losses, bool kinds_stored = false);

// Triangle ranges tiling [0, triangles) in order, each with one colour: groups as stored (their boundaries
// are kept, even between equal colours) and gaps between them in Mesh::color. `exact` is false when the
// groups are out of order or overlap; the runs then follow the triangles (later groups win) and merge
// equal neighbours.
struct Run {
    std::uint32_t first, count;
    Color color;
};
std::vector<Run> colour_runs(const Mesh& mesh, bool& exact);

// What a format with one colour per triangle loses of a mesh's groups: `inexact` when they overlap or are out of order
// (later groups win), `boundaries` when two adjacent groups have one colour (their boundary cannot be read back).
struct GroupLoss {
    bool inexact = false, boundaries = false;
};
GroupLoss group_loss(const Mesh& mesh);

// Colour of every triangle from the vertex colours when the mesh has them (first corner; `varying` is
// set when the corners of a triangle differ), otherwise from colour_runs.
std::vector<Color> triangle_colors(const Mesh& mesh, bool& varying);

bool has_vertex_colors(const Mesh& mesh);

// `v` itself, or a copy kept in `keep` with every non-finite value set to 0 (counted in `count`): the coordinates of
// formats whose readers refuse NaN and infinities (CATIA CGR and binary 3DXML representations).
std::span<const float> finite(const std::vector<float>& v, std::deque<std::vector<float>>& keep, std::size_t& count);

// --- one object from many -------------------------------------------------------------------------

// A vector whose resize leaves new elements uninitialised: for arrays that are sized once and then filled in parallel.
template <class T> using RawVector = std::vector<T, UninitAllocator<T>>;

// An array that is either a view of memory somebody else owns (a part's own array, when merging one part needs no copy)
// or owned. Reading never copies; edit() makes it owned (copying a view) and returns the vector to change.
template <class T> class Array {
public:
    std::size_t size() const { return view_ ? n_ : own_.size(); }
    bool empty() const { return size() == 0; }
    const T* data() const { return view_ ? ptr_ : own_.data(); }
    const T& operator[](std::size_t i) const { return data()[i]; }
    const T* begin() const { return data(); }
    const T* end() const { return data() + size(); }
    void view(const T* p, std::size_t n) {
        own_ = RawVector<T>();
        ptr_ = p;
        n_ = n;
        view_ = true;
    }
    RawVector<T>& edit() {
        if (view_) {
            own_.assign(ptr_, ptr_ + n_);
            view_ = false;
        }
        return own_;
    }

private:
    RawVector<T> own_;
    const T* ptr_ = nullptr;
    std::size_t n_ = 0;
    bool view_ = false;
};

// All meshes as one indexed triangle list (PLY and OFF hold exactly one). A merge of one mesh whose arrays are used as
// they are refers to them instead of copying: Merged must not outlive the Parts (and scene) it was merged from.
struct Merged {
    Array<float> xyz;
    Array<float> normals;                  // per vertex: empty when no part has normals; else 0 0 0 for vertices without
    Array<std::uint8_t> rgba;              // empty when no part has vertex colours; else the mesh colour for parts without
    Array<std::uint32_t> indices;
    std::vector<Color> face_colors;        // one per triangle; empty when every face has the default colour
    std::vector<Line> lines;
    bool points_only = false;              // no triangle in any part, only point-cloud vertices
};
Merged merge(const Parts& parts, Losses& losses, unsigned threads);

}  // namespace cadcore::enc
