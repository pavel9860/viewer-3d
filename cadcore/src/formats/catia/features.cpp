#include "formats/catia/features.hpp"

#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <map>

#include "cadcore/error.hpp"
#include "encode/catpart/osmx.hpp"
#include "formats/catia/data.hpp"
#include "formats/catia/store.hpp"

namespace cadcore::formats::catia {
namespace {

namespace ox = enc::catpart::osmx;
using K = ox::Value::K;

std::string real_text(double d) {
    char b[40];
    for (int p = 1; p <= 17; ++p) {
        std::snprintf(b, sizeof b, "%.*g", p, d);
        if (std::strtod(b, nullptr) == d) break;
    }
    return b;
}

std::string hex(const ox::Bytes& v, std::size_t limit = 24) {
    std::string h;
    for (std::size_t i = 0; i < v.size() && i < limit; ++i) {
        char t[4];
        std::snprintf(t, sizeof t, "%02x", v[i]);
        h += t;
    }
    if (v.size() > limit) h += "...";
    return h;
}

// A value as text. `real`: the attribute's value kind is a real (0x07, 0x15), where e7/e8/e9 are 1, 0, -1.
std::string value_text(const ox::Value& v, bool real) {
    switch (v.k) {
        case K::Null: return "";
        case K::F64: return real_text(v.d);
        case K::Const:
            if (real && v.n == 0xe7) return "1";
            if (real && v.n == 0xe8) return "0";
            if (real && v.n == 0xe9) return "-1";
            { char b[16]; std::snprintf(b, sizeof b, "const %02x", unsigned(v.n)); return b; }
        case K::Int: return std::to_string(v.n);
        case K::Name: return v.s;
        case K::Obj: {  // object reference: n, then a link, a short string or two bytes
            std::string t = "ref " + std::to_string(v.n);
            if (v.tag == 0xec) t += " \"" + std::string(v.b.begin(), v.b.end()) + "\"";
            else if (!v.b.empty()) t += (v.tag == 0xe5 ? " link " : " ") + hex(v.b, 8);
            return t;
        }
        case K::Raw: return "bytes " + std::to_string(v.b.size());
        case K::Fd: return "fd " + std::to_string(v.n) + " " + v.s;
        case K::FdLink: return "fd link " + hex(v.b, 8) + " " + std::to_string(v.n) + " " + v.s;
        case K::Index: return "index " + std::to_string(v.n);
        case K::Link: return "link " + hex(v.b, 8) + (v.has_m ? " " + std::to_string(v.m) : "");
        case K::Guid: return "guid " + hex(v.b, 16);
        case K::Packed: return "packed " + hex(v.b);
    }
    return "";
}

void attribute_params(const ox::Attribute& a, std::vector<FeatureParam>& out) {
    const bool real = a.kind() == 0x07 || a.kind() == 0x15;
    std::string text;
    if (a.is_list()) {
        if (!a.list.present || a.list.empty) return;
        if (a.kind() == 0x0a) text = "bytes " + std::to_string(a.list.raw.size());
        else {
            for (const auto& it : a.list.items) text += (text.empty() ? "" : " ") + (it.k == K::Null ? std::string("-") : value_text(it, real));
            text = "[" + text + "]";
        }
    } else {
        text = value_text(a.one, real);
    }
    if (text.empty()) return;  // no value stored here: the relation holds it (see links)
    out.push_back({a.name, a.type_name, std::move(text), ""});
}

std::string ext_text(const ox::Value& v, std::uint64_t code) {
    return value_text(v, code == 6);
}

PartFeatures from_document(const ox::Document& d) {
    PartFeatures pf;
    pf.container = "CATPrtCont";
    pf.release.assign(d.release.begin(), d.release.end());
    std::map<std::uint32_t, std::int32_t> by_id;
    for (const ox::Object& o : d.objects) {
        Feature f;
        f.id = o.header.id;
        f.kind = o.kind;
        f.type = o.header.cls;
        f.name = o.header.name;
        by_id.emplace(f.id, std::int32_t(pf.features.size()));
        for (const auto& a : o.attrs) attribute_params(a, f.params);
        if (o.trailer.param) {
            const auto& p = *o.trailer.param;
            f.params.push_back({"value", "", value_text(p.value, p.kind == 0x07 || p.kind == 0x15), p.unit});
        }
        if (o.ext)
            for (const auto& e : *o.ext) {
                std::string t = ext_text(e.value, e.code);
                f.params.push_back({e.name, "extension " + std::to_string(e.code), std::move(t), ""});
            }
        pf.features.push_back(std::move(f));
    }
    const std::int32_t n = std::int32_t(pf.features.size());
    for (std::int32_t i = 0; i < n; ++i) {
        const ox::Object& o = d.objects[std::size_t(i)];
        if (!o.relation) continue;
        for (const ox::RelValue& rv : o.relation->values) {
            FeatureLink link;
            link.attr = rv.name;
            auto target = [&](const ox::Value& v) {
                if (v.k == K::Int) {
                    const auto it = by_id.find(std::uint32_t(v.n));
                    if (it != by_id.end()) { link.to.push_back(it->second); return; }
                } else if (v.k == K::Index && v.n < std::uint64_t(n)) {
                    link.to.push_back(std::int32_t(v.n));
                    return;
                }
                link.other += (link.other.empty() ? "" : "; ") + (v.k == K::Int ? "#" + std::to_string(v.n) : value_text(v, false));
            };
            if (rv.is_list) for (const auto& v : rv.items) { if (v.k != K::Null) target(v); }
            else target(rv.one);
            if (rv.name == "_FtrList" && link.other.empty()) {
                Feature& f = pf.features[std::size_t(i)];
                for (const std::int32_t c : link.to) {
                    f.children.push_back(c);
                    if (pf.features[std::size_t(c)].parent < 0 && c != i) pf.features[std::size_t(c)].parent = i;
                }
                continue;
            }
            if (link.to.empty() && link.other.empty()) continue;
            pf.features[std::size_t(i)].links.push_back(std::move(link));
        }
    }
    return pf;
}

// ---- outline of a stream the semantic decode refuses
struct Cur {
    const std::uint8_t* b;
    std::size_t n, i = 0;
    void need(std::size_t k) const { if (i + k > n) fail(ErrorCode::Truncated, "OSMX outline: truncated", i); }
    std::uint8_t u8() { need(1); return b[i++]; }
    std::uint8_t peek() const { if (i >= n) fail(ErrorCode::Truncated, "OSMX outline: truncated", i); return b[i]; }
    std::uint32_t u32() { need(4); const auto v = load_le<std::uint32_t>(b + i); i += 4; return v; }
    std::uint64_t compact() {
        const std::uint8_t x = u8();
        if (x == 0x80) return u32();
        if (x >= 0x81 && x <= 0xd0) return x - 0x81u;
        if (x >= 0xd1 && x <= 0xef) return std::uint64_t(x - 0xd1) * 256 + u8();
        fail(ErrorCode::Malformed, "OSMX outline: compact expected", i - 1);
    }
    std::uint32_t name_ref() {
        const std::uint8_t x = u8();
        if (x == 0x32) { const std::uint32_t v = u32(); if (!v) fail(ErrorCode::Malformed, "OSMX outline: zero name", i); return v - 1; }
        if (x >= 0x34 && x <= 0xfd) return x - 0x34u;
        fail(ErrorCode::Malformed, "OSMX outline: name reference expected", i - 1);
    }
    // 7c <tag> <u32 length from the 7c>: the body
    Cur frame(std::uint8_t tag) {
        need(6);
        if (b[i] != 0x7c || b[i + 1] != tag) fail(ErrorCode::Malformed, "OSMX outline: frame expected", i);
        const std::uint32_t len = load_le<std::uint32_t>(b + i + 2);
        if (len < 6 || len > n - i) fail(ErrorCode::Malformed, "OSMX outline: frame length", i);
        Cur c{b + i + 6, len - 6, 0};
        i += len;
        return c;
    }
};

PartFeatures outline(ByteView s) {
    Cur r{s.data, s.size, 0};
    if (s.size < 12 || std::memcmp(s.data, "OSMX", 4) != 0) fail(ErrorCode::Malformed, "not an OSMX stream", 0);
    r.i = 4;
    const std::uint8_t version = r.u8();
    if (r.u8() != 0x82 || r.u8() != 0) fail(ErrorCode::Malformed, "OSMX outline: 82 00 expected", 5);
    const std::uint32_t nopt = r.u32();
    r.need(nopt);
    r.i += nopt;
    const std::uint8_t rl = r.u8();
    if (rl == 0) fail(ErrorCode::Malformed, "OSMX outline: release", r.i);
    r.need(rl - 1u);
    PartFeatures pf;
    pf.container = "CATPrtCont";
    pf.complete = false;
    pf.release.assign(reinterpret_cast<const char*>(r.b + r.i), rl - 1u);
    r.i += rl - 1u;
    if (version >= 0x9f) {
        r.i += 2;
        if (version >= 0xa6) r.i += 4;
    }
    const std::uint32_t names_at = r.u32();
    if (names_at >= s.size) fail(ErrorCode::Malformed, "OSMX outline: name table offset", names_at);
    Cur nt{s.data, s.size, names_at};
    Cur nb = nt.frame(0x02);
    std::vector<std::string> names;
    for (std::uint64_t k = nb.compact(); k > 0; --k) {
        std::size_t len = nb.u8();
        if (len == 0) len = nb.u32(); else --len;
        nb.need(len);
        names.emplace_back(reinterpret_cast<const char*>(nb.b + nb.i), len);
        nb.i += len;
    }
    r.need(2);
    r.frame(s.data[r.i + 1]);  // link table
    r.compact();
    Cur objs = r.frame(0x04);
    auto name = [&](std::uint32_t v) -> const std::string& {
        if (v >= names.size()) fail(ErrorCode::Malformed, "OSMX outline: name past the table", 0);
        return names[v];
    };
    while (objs.i + 2 <= objs.n && objs.b[objs.i] == 0x7c && objs.b[objs.i + 1] == 0x05) {
        Cur o = objs.frame(0x05);
        Feature f;
        f.kind = o.u8();
        bool ok = false;
        if (f.kind == 0 || f.kind == 2 || f.kind == 7) {
            try {
                Cur h = o.frame(0x06);
                if (h.peek() == 0x32 || h.peek() >= 0x34) {  // layout B (releases before R20): class first, no name
                    f.type = name(h.name_ref());
                    for (int k = 0; k < 3; ++k) h.compact();
                    const std::uint8_t form = h.u8();
                    if (form == 0xfe) { h.need(17); h.i += 17; }
                    else if (form == 0x80) { h.need(5); h.i += 5; }
                    else fail(ErrorCode::Malformed, "OSMX outline: identifier form", h.i);
                    const std::uint8_t k0 = h.u8();
                    h.u8();
                    if (k0 & 1) h.compact();
                } else {
                    h.u8(); h.u8();
                    f.type = name(h.name_ref());
                    f.name = name(h.name_ref());
                }
                if (h.u8() != 0xea) fail(ErrorCode::Malformed, "OSMX outline: object id marker", h.i);
                f.id = h.u32();
                ok = true;
            } catch (const DecodeError&) { f.type.clear(); f.name.clear(); f.id = 0; }
        }
        if (!ok) f.type = "unknown " + std::to_string(f.kind);
        pf.features.push_back(std::move(f));
    }
    return pf;
}

std::string hex_name(const std::uint8_t* g) {
    std::string n = "Cont";
    char buf[16];
    for (int i = 0; i < 4; ++i) {
        std::snprintf(buf, sizeof buf, "_%x", load_u32(g + 4 * i, true));
        n += buf;
    }
    return n;
}

}  // namespace

PartFeatures features_of_stream(ByteView stream) {
    try {
        return from_document(ox::decode(stream));
    } catch (const DecodeError&) {
        return outline(stream);
    }
}

std::optional<std::vector<std::uint8_t>> container_stream(ByteView file, std::string_view cls) {
    if (file.size < 8 || std::memcmp(file.data, "V5_CFV", 6) != 0) return std::nullopt;
    const auto data = read_data_stream(file);
    if (!data) return std::nullopt;
    for (const DataSection& sec : data->sections) {
        if (sec.cls != cls) continue;
        for (const DataItem& it : sec.items) {
            if (it.tag != 3 || it.body.size < 16) continue;
            const Store store = read_store(file);
            if (const StreamInfo* st = store.find(hex_name(it.body.data))) return read_stream(file, store, *st);
        }
    }
    return std::nullopt;
}

std::optional<PartFeatures> read_part_features(ByteView file) {
    try {
        const auto stream = container_stream(file, "CATPrtCont");
        if (!stream || stream->size() < 4 || std::memcmp(stream->data(), "OSMX", 4) != 0) return std::nullopt;
        return features_of_stream(ByteView(stream->data(), stream->size()));
    } catch (const DecodeError&) {
        return std::nullopt;
    }
}

}  // namespace cadcore::formats::catia
