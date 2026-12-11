// CATMFBRP codec (mfbrp.hpp): each rd_* has its wr_* mirror; build(decode(s)) == s is the proof of both.
#include "encode/catpart/mfbrp.hpp"

#include <cstring>

#include "cadcore/error.hpp"

namespace cadcore::enc::catpart::mfbrp {

namespace {

[[noreturn]] void unsupported(const std::string& what, std::size_t at) {
    fail(ErrorCode::Unsupported, "CATMFBRP: " + what + " (not the V5R28 form)", at);
}

struct Rd {
    const std::uint8_t* b;
    std::size_t n, i = 0, base = 0;
    void need(std::size_t k) const {
        if (i + k > n) fail(ErrorCode::Truncated, "CATMFBRP: truncated", base + i);
    }
    std::uint8_t u8() { need(1); return b[i++]; }
    std::uint16_t u16() { need(2); const auto v = load_le<std::uint16_t>(b + i); i += 2; return v; }
    std::uint32_t u32() { need(4); const auto v = load_le<std::uint32_t>(b + i); i += 4; return v; }
    std::string str(std::size_t k) { need(k); std::string s(reinterpret_cast<const char*>(b + i), k); i += k; return s; }
    void expect8(std::uint8_t v, const char* what) { if (u8() != v) unsupported(what, base + i - 1); }
    void expect16(std::uint16_t v, const char* what) { if (u16() != v) unsupported(what, base + i - 2); }
    void expect32(std::uint32_t v, const char* what) { if (u32() != v) unsupported(what, base + i - 4); }
    std::uint32_t cell() { expect16(1, "cell"); expect16(4, "cell"); return u32(); }
    std::vector<std::uint32_t> list32(std::size_t k) {
        need(4 * k);
        std::vector<std::uint32_t> o(k);
        for (auto& x : o) x = u32();
        return o;
    }
    // record header: u16 kind, u32 entry, u32 length; the body reader
    Rd record(std::uint16_t& kind, std::uint32_t& entry) {
        kind = u16(); entry = u32();
        const std::uint32_t len = u32();
        need(len);
        Rd r{b + i, len, 0, base + i};
        i += len;
        return r;
    }
    void done(const char* what) const {
        if (i != n) unsupported(std::string(what) + " residue", base + i);
    }
};

struct Wr {
    Bytes o;
    void u8(std::uint8_t v) { o.push_back(v); }
    void u16(std::uint16_t v) { u8(std::uint8_t(v)); u8(std::uint8_t(v >> 8)); }
    void u32(std::uint32_t v) { for (int k = 0; k < 4; ++k) u8(std::uint8_t(v >> (8 * k))); }
    void str(const std::string& s) { o.insert(o.end(), s.begin(), s.end()); }
    void cell(std::uint32_t id) { u16(1); u16(4); u32(id); }
    void zeros(std::size_t k) { o.insert(o.end(), k, 0); }
    void record(std::uint16_t kind, std::uint32_t entry, const Bytes& body) {
        u16(kind); u32(entry); u32(std::uint32_t(body.size())); o.insert(o.end(), body.begin(), body.end());
    }
};

Node rd_node(Rd r, std::uint16_t kind, std::uint32_t entry) {
    Node x;
    x.kind = kind; x.entry = entry;
    r.expect8(0, "node");
    r.need(8);
    std::memcpy(x.stamp, r.b + r.i, 8);
    r.i += 8;
    r.expect16(4, "node");
    x.feature = r.u32();
    x.solid = r.u8();
    x.children = r.list32(r.u32());
    r.expect16(0, "node");
    x.cell = r.cell();
    for (int k = 0; k < 6; ++k) r.expect8(0, "node end");
    r.done("node");
    return x;
}
Bytes wr_node(const Node& x) {
    Wr w;
    w.u8(0);
    w.o.insert(w.o.end(), x.stamp, x.stamp + 8);
    w.u16(4); w.u32(x.feature); w.u8(x.solid);
    w.u32(std::uint32_t(x.children.size()));
    for (auto c : x.children) w.u32(c);
    w.u16(0); w.cell(x.cell); w.zeros(6);
    return w.o;
}

Leaf rd_leaf(Rd r, std::uint16_t kind, std::uint32_t entry) {
    Leaf x;
    x.kind = kind; x.entry = entry;
    x.parent = r.u32();
    r.expect8(0, "leaf"); r.expect16(0, "leaf");
    const std::uint16_t L = r.u16();
    if (L) {
        const std::uint32_t n = r.u32();
        if (L != 4 + n) unsupported("leaf label length", r.base + r.i - 4);
        x.label = r.str(n);
    }
    r.expect16(0, "leaf");
    x.solid_face = r.u16();
    x.keys = r.list32(r.u16());
    x.cell = r.cell();
    r.expect8(0, "leaf end");
    r.done("leaf");
    return x;
}
Bytes wr_leaf(const Leaf& x) {
    Wr w;
    w.u32(x.parent); w.u8(0); w.u16(0);
    if (x.label) { w.u16(std::uint16_t(4 + x.label->size())); w.u32(std::uint32_t(x.label->size())); w.str(*x.label); }
    else w.u16(0);
    w.u16(0); w.u16(x.solid_face);
    w.u16(std::uint16_t(x.keys.size()));
    for (auto k : x.keys) w.u32(k);
    w.cell(x.cell); w.u8(0);
    return w.o;
}

}  // namespace

Document decode(ByteView s) {
    Rd r{s.data, s.size};
    r.expect16(0x000f, "header");
    r.expect32(1, "header");
    r.expect8(0, "header");
    Document d;
    const std::uint32_t nn = r.u32();
    for (std::uint32_t k = 0; k < nn; ++k) {
        std::uint16_t kind; std::uint32_t entry;
        Rd b = r.record(kind, entry);
        d.nodes.push_back(rd_node(b, kind, entry));
    }
    const std::uint32_t nl = r.u32();
    for (std::uint32_t k = 0; k < nl; ++k) {
        std::uint16_t kind; std::uint32_t entry;
        Rd b = r.record(kind, entry);
        d.leaves.push_back(rd_leaf(b, kind, entry));
    }
    r.expect32(0, "tail");
    const std::uint32_t nt = r.u32();
    for (std::uint32_t k = 0; k < nt; ++k) {
        TailRecord t;
        Rd b = r.record(t.kind, t.key);
        t.cell = b.cell();
        b.expect32(1, "tail record");
        t.label = b.str(b.u16());
        b.done("tail record");
        d.tail.push_back(std::move(t));
    }
    d.keys = r.list32(r.u16());
    for (int k = 0; k < 8; ++k) r.expect8(0, "end");
    r.done("stream");
    return d;
}

Bytes build(const Document& d) {
    Wr w;
    w.u16(0x000f); w.u32(1); w.u8(0);
    w.u32(std::uint32_t(d.nodes.size()));
    for (const auto& x : d.nodes) w.record(x.kind, x.entry, wr_node(x));
    w.u32(std::uint32_t(d.leaves.size()));
    for (const auto& x : d.leaves) w.record(x.kind, x.entry, wr_leaf(x));
    w.u32(0);
    w.u32(std::uint32_t(d.tail.size()));
    for (const auto& t : d.tail) {
        Wr b;
        b.cell(t.cell); b.u32(1); b.u16(std::uint16_t(t.label.size())); b.str(t.label);
        w.record(t.kind, t.key, b.o);
    }
    w.u16(std::uint16_t(d.keys.size()));
    for (auto k : d.keys) w.u32(k);
    w.zeros(8);
    return w.o;
}

}  // namespace cadcore::enc::catpart::mfbrp
