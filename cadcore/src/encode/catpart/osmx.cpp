// OSMX document codec (osmx.hpp). Each rd_* has its wr_* mirror; build(decode(s)) == s is the proof of both.
#include "encode/catpart/osmx.hpp"

#include <cstring>
#include <map>
#include <set>
#include <unordered_map>

#include "cadcore/error.hpp"

namespace cadcore::enc::catpart::osmx {

namespace {

constexpr std::uint8_t kFe = 0xfe;

[[noreturn]] void bad(const std::string& what, std::size_t at) { fail(ErrorCode::Malformed, "OSMX: " + what, at); }

bool is_real(std::uint8_t kind) { return kind == 0x07 || kind == 0x15; }
bool is_ref(std::uint8_t kind) { return kind == 0x12 || kind == 0x1d; }

// ---------------- reader
struct Rd {
    const std::uint8_t* b;
    std::size_t n, i = 0, base;
    const std::vector<std::string>* names;
    bool end() const { return i >= n; }
    void need(std::size_t k) const {
        if (i + k > n) fail(ErrorCode::Truncated, "OSMX: truncated", base + i);
    }
    std::uint8_t peek() const { need(1); return b[i]; }
    std::uint8_t u8() { need(1); return b[i++]; }
    Bytes raw(std::size_t k) {
        need(k);
        Bytes o(b + i, b + i + k);
        i += k;
        return o;
    }
    std::uint32_t u32() { need(4); const auto v = load_le<std::uint32_t>(b + i); i += 4; return v; }
    std::uint64_t c() {
        const std::uint8_t x = peek();
        if (x == 0x80) { ++i; return u32(); }
        if (x >= 0x81 && x <= 0xd0) { ++i; return x - 0x81u; }
        if (x >= 0xd1 && x <= 0xe4) { need(2); i += 2; return std::uint64_t(x - 0xd1) << 8 | b[i - 1]; }
        bad("compact expected", base + i);
    }
    std::int64_t sc() {
        const std::uint64_t v = c();
        return v >= (1ull << 31) ? std::int64_t(v) - (1ll << 32) : std::int64_t(v);
    }
    std::string r() {
        const std::uint8_t x = peek();
        std::uint64_t v;
        if (x == 0x32) { ++i; v = std::uint64_t(u32()) - 1; }
        else if (x >= 0x34 && x <= 0xfd) { ++i; v = x - 0x34u; }
        else bad("name reference expected", base + i);
        if (v >= names->size()) bad("name reference past the table", base + i);
        return (*names)[v];
    }
    Bytes link() {
        if (u8() != 0xe5) bad("link expected", base + i - 1);
        return raw(u32());
    }
    Bytes guid() {
        if (u8() != 0xf6) bad("GUID expected", base + i - 1);
        return raw(16);
    }
    bool fe() {
        if (peek() == kFe) { ++i; return true; }
        return false;
    }
    Rd sub(ByteView v, std::size_t at) const { return Rd{v.data, v.size, 0, at, names}; }
    // frame `7c tag len body` at i: the body; i moves past it
    Rd frame(std::uint8_t tag) {
        need(6);
        if (b[i] != 0x7c || b[i + 1] != tag) bad("frame 7c " + std::to_string(tag) + " expected", base + i);
        const std::uint32_t len = load_le<std::uint32_t>(b + i + 2);
        if (len < 6 || i + len > n) bad("frame length", base + i);
        Rd o{b + i + 6, len - 6u, 0, base + i + 6, names};
        i += len;
        return o;
    }
};

// ---------------- writer
struct Pool {
    std::unordered_map<std::string, std::uint32_t> ix;
    std::vector<std::string> names;
    std::uint32_t ref(const std::string& s) {
        auto [it, fresh] = ix.emplace(s, std::uint32_t(names.size()));
        if (fresh) names.push_back(s);
        return it->second;
    }
};

struct Wr {
    Pool* p;
    Bytes o;
    void u8(std::uint8_t v) { o.push_back(v); }
    void raw(const Bytes& v) { o.insert(o.end(), v.begin(), v.end()); }
    void u32(std::uint32_t v) { for (int k = 0; k < 4; ++k) o.push_back(std::uint8_t(v >> (8 * k))); }
    void c(std::uint64_t v) {
        if (v < 0x50) u8(std::uint8_t(0x81 + v));
        else if (v < 0x1400) { u8(std::uint8_t(0xd1 + (v >> 8))); u8(std::uint8_t(v & 255)); }
        else { u8(0x80); u32(std::uint32_t(v)); }
    }
    void sc(std::int64_t v) { c(std::uint64_t(v) & 0xffffffffu); }
    void r(const std::string& s) {
        const std::uint32_t i = p->ref(s);
        if (i <= 0xfd - 0x34) u8(std::uint8_t(0x34 + i));
        else { u8(0x32); u32(i + 1); }
    }
    void link(const Bytes& v) { u8(0xe5); u32(std::uint32_t(v.size())); raw(v); }
    void guid(const Bytes& g) { u8(0xf6); raw(g); }
    void frame(std::uint8_t tag, const Bytes& body) {
        u8(0x7c); u8(tag); u32(std::uint32_t(body.size() + 6)); raw(body);
    }
};

// ---------------- values
Value rd_real(Rd& R) {
    Value v;
    const std::uint8_t x = R.peek();
    if (x == 0xe6) {
        R.u8(); R.need(8);
        v.k = Value::K::F64; v.d = load_le<double>(R.b + R.i); R.i += 8;
    } else if (x >= 0xe7 && x <= 0xe9) { v.k = Value::K::Const; v.n = R.u8(); }
    else { v.k = Value::K::Int; v.n = R.c(); }
    return v;
}
void wr_real(Wr& W, const Value& v) {
    if (v.k == Value::K::F64) {
        W.u8(0xe6);
        std::uint64_t u; std::memcpy(&u, &v.d, 8);
        for (int k = 0; k < 8; ++k) W.u8(std::uint8_t(u >> (8 * k)));
    } else if (v.k == Value::K::Const) W.u8(std::uint8_t(v.n));
    else W.c(v.n);
}

Value rd_value(Rd& R, std::uint8_t kind, bool inlist) {
    if (R.fe()) return {};
    if (is_real(kind)) return rd_real(R);
    Value v;
    if (is_ref(kind)) { v.k = Value::K::Name; v.s = R.r(); return v; }
    if (kind == 0x18) {
        v.k = Value::K::Obj; v.n = R.c();
        const std::uint8_t y = R.peek();
        v.tag = y;
        if (y == 0xe5) v.b = R.link();
        else if (y == 0xec) { R.u8(); v.b = R.raw(R.u8()); }
        else if (y == 0xe8) { R.u8(); v.b = R.raw(2); }
        else bad("object reference target", R.base + R.i);
        if (inlist) { v.has_m = true; v.m = R.c(); }
        return v;
    }
    if (kind == 0x0a) {
        const std::uint64_t cnt = R.c();
        v.k = Value::K::Raw; v.n = R.c(); v.b = R.raw(cnt);
        return v;
    }
    v.k = Value::K::Int; v.n = R.c();
    return v;
}
void wr_value(Wr& W, std::uint8_t kind, const Value& v) {
    if (v.k == Value::K::Null) { W.u8(kFe); return; }
    if (is_real(kind)) { wr_real(W, v); return; }
    switch (v.k) {
    case Value::K::Name: W.r(v.s); return;
    case Value::K::Obj:
        W.c(v.n);
        if (v.tag == 0xe5) W.link(v.b);
        else if (v.tag == 0xec) { W.u8(0xec); W.u8(std::uint8_t(v.b.size())); W.raw(v.b); }
        else { W.u8(0xe8); W.raw(v.b); }
        if (v.has_m) W.c(v.m);
        return;
    case Value::K::Raw: W.c(v.b.size()); W.c(v.n); W.raw(v.b); return;
    default: W.c(v.n); return;
    }
}

// ---------------- object header (layout A)
Header rd_header(Rd R) {
    Header h;
    h.f0 = R.u8(); h.f1 = R.u8();
    h.cls = R.r(); h.name = R.r();
    if (R.u8() != 0xea) bad("object id expected", R.base + R.i - 1);
    h.id = R.u32();
    if (R.peek() == kFe) { R.u8(); h.guid = R.guid(); }
    else { h.stamp = R.c(); h.stamp_b = R.u8(); }
    if (h.f1 & 8) h.x8 = R.c();
    for (auto& t : h.t) t = R.c();
    h.mode = R.u8();
    if (h.f0 & 8) {
        const std::uint64_t n = R.c();
        for (std::uint64_t k = 0; k < n; ++k) h.refs.push_back(R.r());
    }
    if (R.peek() == 0xe5) { h.link = Header::Link::Blob; h.link_blob = R.link(); }
    else if (R.peek() == 0xfd) { R.u8(); h.link = Header::Link::Fd; }
    h.end = R.c();
    if (!R.end()) bad("object header residue", R.base + R.i);
    return h;
}
void wr_header(Wr& W, const Header& h) {
    W.u8(h.f0); W.u8(h.f1); W.r(h.cls); W.r(h.name); W.u8(0xea); W.u32(h.id);
    if (h.guid) { W.u8(kFe); W.guid(*h.guid); }
    else { W.c(h.stamp); W.u8(h.stamp_b); }
    if (h.f1 & 8) W.c(h.x8);
    for (auto t : h.t) W.c(t);
    W.u8(h.mode);
    if (h.f0 & 8) { W.c(h.refs.size()); for (auto& s : h.refs) W.r(s); }
    if (h.link == Header::Link::Fd) W.u8(0xfd);
    else if (h.link == Header::Link::Blob) W.link(h.link_blob);
    W.c(h.end);
}

// ---------------- attributes
std::vector<Value> rd_reals(Rd& R) {
    std::vector<Value> o;
    const std::uint64_t n = R.c();
    for (std::uint64_t k = 0; k < n; ++k) o.push_back(rd_value(R, 7, false));
    return o;
}
void wr_reals(Wr& W, const std::vector<Value>& v) {
    W.c(v.size());
    for (auto& x : v) wr_value(W, 7, x);
}
std::vector<std::string> rd_neg_refs(Rd& R, std::int64_t k) {
    std::vector<std::string> o;
    for (std::int64_t j = 0; j < -k; ++j) o.push_back(R.r());
    return o;
}

std::vector<Attribute> rd_attrs(Rd& R, bool& closed) {
    std::vector<Attribute> out;
    while (!R.end() && R.peek() != kFe) {
        Attribute a;
        a.name = R.r(); a.key = R.c();
        const std::uint8_t t = R.peek();
        if (t != 0xe8 && t != 0xe9) bad("attribute type expected", R.base + R.i);
        a.type = R.raw(t == 0xe8 ? 3 : 4);
        a.type_name = R.r();
        if (a.is_list()) {
            if (!R.fe()) {
                a.list.present = true;
                const std::uint64_t n = R.c();
                if (!n) a.list.empty = true;
                else {
                    a.list.z = R.c();
                    if (a.kind() == 0x0a) a.list.raw = R.raw(n);
                    else for (std::uint64_t k = 0; k < n; ++k) a.list.items.push_back(rd_value(R, a.kind(), true));
                }
            }
        } else a.one = rd_value(R, a.kind(), false);
        if (a.type.size() == 4 && (a.type[3] & 1)) {
            if (R.u8() != 0x88) bad("attribute block expected", R.base + R.i - 1);
            Block b;
            b.r1 = rd_reals(R);
            for (auto& z : b.z) z = R.c();
            b.k1 = R.sc(); b.refs1 = rd_neg_refs(R, b.k1);
            b.r2 = rd_reals(R);
            b.k2 = R.sc(); b.refs2 = rd_neg_refs(R, b.k2);
            a.block = std::move(b);
        }
        if (R.u8() != kFe) bad("attribute end expected", R.base + R.i - 1);
        out.push_back(std::move(a));
    }
    closed = !R.end();
    if (closed) R.u8();
    if (!R.end()) bad("attribute frame residue", R.base + R.i);
    return out;
}
void wr_attrs(Wr& W, const std::vector<Attribute>& attrs, bool closed) {
    for (const auto& a : attrs) {
        W.r(a.name); W.c(a.key); W.raw(a.type); W.r(a.type_name);
        if (a.is_list()) {
            if (!a.list.present) W.u8(kFe);
            else if (a.list.empty) W.c(0);
            else if (a.kind() == 0x0a) { W.c(a.list.raw.size()); W.c(a.list.z); W.raw(a.list.raw); }
            else {
                W.c(a.list.items.size()); W.c(a.list.z);
                for (auto& v : a.list.items) wr_value(W, a.kind(), v);
            }
        } else wr_value(W, a.kind(), a.one);
        if (a.block) {
            const Block& b = *a.block;
            W.u8(0x88);
            wr_reals(W, b.r1);
            for (auto z : b.z) W.c(z);
            W.sc(b.k1); for (auto& s : b.refs1) W.r(s);
            wr_reals(W, b.r2);
            W.sc(b.k2); for (auto& s : b.refs2) W.r(s);
        }
        W.u8(kFe);
    }
    if (closed) W.u8(kFe);
}

// ---------------- trailer
Trailer rd_trailer(Rd R, std::uint8_t kind) {
    Trailer t;
    if (R.end()) return t;
    if (kind == 2) {
        Param p;
        p.a = R.c(); p.kind = R.c(); p.b = R.c(); p.unit = R.r();
        p.value = rd_value(R, std::uint8_t(p.kind), false);
        t.param = std::move(p);
    }
    if (R.end()) return t;
    if (R.peek() == kFe) { R.u8(); t.guid = R.guid(); }
    else { t.has_stamp = true; t.stamp = R.c(); t.stamp_b = R.u8(); }
    if (!R.end()) bad("object trailer residue", R.base + R.i);
    return t;
}
void wr_trailer(Wr& W, const Trailer& t) {
    if (t.param) {
        const Param& p = *t.param;
        W.c(p.a); W.c(p.kind); W.c(p.b); W.r(p.unit); wr_value(W, std::uint8_t(p.kind), p.value);
    }
    if (t.guid) { W.u8(kFe); W.guid(*t.guid); }
    else if (t.has_stamp) { W.c(t.stamp); W.u8(t.stamp_b); }
}

// ---------------- relations
Value rd_head_value(Rd& R) {
    Value v;
    const std::uint8_t x = R.peek();
    if (x == 0xe5) { v.k = Value::K::Link; v.b = R.link(); }
    else if (x == 0xf6) { v.k = Value::K::Guid; v.b = R.guid(); }
    else { v.k = Value::K::Int; v.n = R.c(); }
    return v;
}
void wr_head_value(Wr& W, const Value& v) {
    if (v.k == Value::K::Link) W.link(v.b);
    else if (v.k == Value::K::Guid) W.guid(v.b);
    else W.c(v.n);
}
Value rd_rel_value(Rd& R) {
    Value v;
    const std::uint8_t x = R.peek();
    if (x == 0xfd) {  // another object's attribute: the object by index, or by link into another document
        R.u8();
        if (R.peek() == 0xe5) { v.k = Value::K::FdLink; v.b = R.link(); }
        else v.k = Value::K::Fd;
        v.n = R.c(); v.s = R.r();
    } else if (x == 0x05) { R.u8(); v.k = Value::K::Index; v.n = R.c(); }
    else if (x == 0xe5) { v.k = Value::K::Link; v.b = R.link(); v.has_m = true; v.m = R.c(); }
    else { v.k = Value::K::Int; v.n = R.c(); }
    return v;
}
void wr_rel_value(Wr& W, const Value& v) {
    switch (v.k) {
    case Value::K::Fd: W.u8(0xfd); W.c(v.n); W.r(v.s); return;
    case Value::K::FdLink: W.u8(0xfd); W.link(v.b); W.c(v.n); W.r(v.s); return;
    case Value::K::Index: W.u8(0x05); W.c(v.n); return;
    case Value::K::Link: W.link(v.b); W.c(v.m); return;
    default: W.c(v.n); return;
    }
}

Relation rd_relation(Rd R, const std::map<std::string, const Bytes*>& types) {
    Relation h;
    h.f = R.u8();
    if (h.f & 1) h.ref = R.r();
    if (h.f & 2) h.idx = R.c();
    if (h.f & 4) {
        if (!(h.f & 1)) h.b4 = R.u8();
        h.v4 = rd_head_value(R);
    }
    if (h.f & 8) h.c8 = R.c();
    if (h.f & 0x10) h.v10 = rd_head_value(R);
    if (h.f & 0x40) h.v40 = rd_head_value(R);
    Rd B = R.frame(0x0a);
    if (!R.end()) bad("relation residue", R.base + R.i);
    while (!B.end() && B.peek() != kFe) {
        RelValue rv;
        const std::size_t at = B.base + B.i;
        rv.name = B.r();
        const auto t = types.find(rv.name);
        if (t == types.end()) bad("relation names no attribute of its object", at);
        const bool list = t->second->size() > 1 && ((*t->second)[1] & 0x20);
        if (list && B.peek() != 0xfd) {
            rv.is_list = true;
            const std::uint64_t k = B.c();
            if (!k) rv.empty = true;
            else {
                rv.z = B.c();
                for (std::uint64_t j = 0; j < k; ++j) {
                    if (B.fe()) { rv.items.emplace_back(); continue; }
                    rv.items.push_back(rd_rel_value(B));
                    rv.item_c.push_back(B.c());
                }
            }
        } else rv.one = rd_rel_value(B);
        h.values.push_back(std::move(rv));
    }
    h.closed = !B.end();
    if (h.closed) B.u8();
    if (!B.end()) bad("relation body residue", B.base + B.i);
    return h;
}
void wr_relation(Wr& W, const Relation& h) {
    W.u8(h.f);
    if (h.f & 1) W.r(h.ref);
    if (h.f & 2) W.c(h.idx);
    if (h.f & 4) {
        if (!(h.f & 1)) W.u8(h.b4);
        wr_head_value(W, h.v4);
    }
    if (h.f & 8) W.c(h.c8);
    if (h.f & 0x10) wr_head_value(W, h.v10);
    if (h.f & 0x40) wr_head_value(W, h.v40);
    Wr B{W.p, {}};
    for (const auto& rv : h.values) {
        B.r(rv.name);
        if (!rv.is_list) { wr_rel_value(B, rv.one); continue; }
        if (rv.empty) { B.c(0); continue; }
        B.c(rv.items.size()); B.c(rv.z);
        std::size_t ci = 0;
        for (const auto& it : rv.items) {
            if (it.k == Value::K::Null) { B.u8(kFe); continue; }
            wr_rel_value(B, it);
            B.c(rv.item_c.at(ci++));
        }
    }
    if (h.closed) B.u8(kFe);
    W.frame(0x0a, B.o);
}

// ---------------- extension records
std::vector<ExtEntry> rd_ext(Rd& R) {
    std::vector<ExtEntry> out;
    const std::uint64_t n = R.c();
    for (std::uint64_t k = 0; k < n; ++k) {
        ExtEntry e;
        e.name = R.r(); e.code = R.c();
        const std::size_t at = R.base + R.i;
        if (e.code == 0) {}
        else if (e.code == 11 || e.code == 14) { e.value.k = Value::K::Name; e.value.s = R.r(); }
        else if (e.code == 13) {
            const std::uint8_t x = R.u8();
            if (x < 0xe8 || x > 0xef) bad("packed extension value expected", at);
            e.value.k = Value::K::Packed; e.value.n = x; e.value.b = R.raw(x - 0xe6u);
        } else if (e.code == 6) e.value = rd_real(R);
        else if (e.code >= 2 && e.code <= 5) { e.value.k = Value::K::Int; e.value.n = R.c(); }
        else fail(ErrorCode::Unsupported, "OSMX: extension code " + std::to_string(e.code), at);
        out.push_back(std::move(e));
    }
    return out;
}
void wr_ext(Wr& W, const std::vector<ExtEntry>& rec) {
    W.c(rec.size());
    for (const auto& e : rec) {
        W.r(e.name); W.c(e.code);
        if (e.code == 0) continue;
        if (e.value.k == Value::K::Name) W.r(e.value.s);
        else if (e.value.k == Value::K::Packed) { W.u8(std::uint8_t(e.value.n)); W.raw(e.value.b); }
        else if (e.code == 6) wr_real(W, e.value);
        else W.c(e.value.n);
    }
}

// ---------------- name table
std::vector<std::string> rd_names(Rd R) {
    std::vector<std::string> out;
    const std::uint64_t n = R.c();
    for (std::uint64_t k = 0; k < n; ++k) {
        std::uint64_t l = R.u8();
        if (l == 0) l = std::uint64_t(R.u32()) + 1;
        const Bytes s = R.raw(l - 1);
        out.emplace_back(s.begin(), s.end());
    }
    if (!R.end()) bad("name table residue", R.base + R.i);
    return out;
}

struct Parts { Bytes objects, relations, ext; };
Parts encode_parts(const Document& d, Pool& pool) {
    Parts p;
    Wr O{&pool, {}};
    for (const auto& o : d.objects) {
        Wr H{&pool, {}}, A{&pool, {}}, T{&pool, {}}, F{&pool, {}};
        wr_header(H, o.header);
        wr_attrs(A, o.attrs, o.closed);
        wr_trailer(T, o.trailer);
        F.u8(o.kind); F.frame(6, H.o); F.frame(7, A.o); F.raw(T.o);
        O.frame(5, F.o);
    }
    O.u8(0xde);
    p.objects = std::move(O.o);
    Wr R{&pool, {}};
    auto rel = [&](const Relation& h) { Wr X{&pool, {}}; wr_relation(X, h); R.frame(9, X.o); };
    for (const auto& o : d.objects) if (o.relation) rel(*o.relation);
    for (const auto& h : d.more_relations) rel(h);
    p.relations = std::move(R.o);
    Wr E{&pool, {}};
    for (const auto& o : d.objects) if (o.ext) wr_ext(E, *o.ext);
    for (const auto& x : d.more_ext) wr_ext(E, x);
    p.ext = std::move(E.o);
    return p;
}

}  // namespace

Document decode(ByteView s) {
    Document d;
    const std::vector<std::string> none;
    Rd R{s.data, s.size, 0, 0, &none};
    const Bytes magic = R.raw(4);
    if (std::memcmp(magic.data(), "OSMX", 4) != 0) bad("not an OSMX stream", 0);
    d.version = R.u8();
    if (d.version < 0xa0) fail(ErrorCode::Unsupported, "OSMX: format before 0xa0 (header layout B)", 4);
    if (R.u8() != 0x82 || R.u8() != 0) bad("82 00 expected", 5);
    d.options = R.raw(R.u32());
    d.release = R.raw(std::size_t(R.u8()) - 1);
    if (d.version >= 0x9f) {
        if (R.u8() != 0xe7) bad("e7 expected", R.i - 1);
        d.ls = R.u8();
        if (d.version >= 0xa6) {
            const Bytes ls = R.raw(4);
            if (std::memcmp(ls.data(), "LS=0", 4) != 0) bad("LS=0 expected", R.i - 4);
        }
    }
    const std::uint32_t names_at = R.u32();
    if (names_at >= s.size) bad("name table offset", R.i - 4);
    // the name table first: every other part refers to it
    Rd NT{s.data, s.size, names_at, 0, &none};
    const std::vector<std::string> names = rd_names(NT.frame(0x02));
    if (!NT.end()) bad("bytes after the name table", NT.i);
    R.names = &names;
    R.need(2);
    d.links_tag = R.b[R.i + 1] == 0x03 ? 0x03 : 0x0c;
    Rd L = R.frame(d.links_tag);
    if (d.links_tag == 0x03) d.links_raw = L.raw(L.n);
    else {
        d.links_count = L.c();
        while (!L.end()) {
            LinkEntry e;
            e.c = L.c();
            while (!L.end() && L.peek() == 0xe5) e.links.push_back(L.link());
            if (!L.end() && L.peek() == 0xe6) { L.u8(); e.e6 = L.c(); }
            d.links.push_back(std::move(e));
        }
    }
    d.count = R.c();
    Rd O = R.frame(0x04);
    while (O.n - O.i >= 2 && O.b[O.i] == 0x7c && O.b[O.i + 1] == 0x05) {
        Rd B = O.frame(0x05);
        Object o;
        o.kind = B.u8();
        if (o.kind != 0 && o.kind != 2 && o.kind != 7)
            fail(ErrorCode::Unsupported, "OSMX: object kind " + std::to_string(o.kind), B.base);
        o.header = rd_header(B.frame(0x06));
        Rd A = B.frame(0x07);
        o.attrs = rd_attrs(A, o.closed);
        o.trailer = rd_trailer(B.sub(ByteView(B.b + B.i, B.n - B.i), B.base + B.i), o.kind);
        d.objects.push_back(std::move(o));
    }
    if (O.n - O.i != 1 || O.b[O.i] != 0xde) bad("objects frame end", O.base + O.i);
    Rd REL = R.frame(0x08);
    std::size_t k = 0;
    while (!REL.end()) {
        std::map<std::string, const Bytes*> types;
        if (k < d.objects.size())
            for (const auto& a : d.objects[k].attrs) types.emplace(a.name, &a.type);
        Relation h = rd_relation(REL.frame(0x09), types);
        if (k < d.objects.size()) d.objects[k].relation = std::move(h);
        else d.more_relations.push_back(std::move(h));
        ++k;
    }
    Rd X = R.frame(0x0b);
    k = 0;
    while (!X.end()) {
        auto rec = rd_ext(X);
        if (k < d.objects.size()) d.objects[k].ext = std::move(rec);
        else d.more_ext.push_back(std::move(rec));
        ++k;
    }
    if (R.u8() != kFe) bad("fe expected after the extension records", R.i - 1);
    if (R.i != names_at) bad("name table offset differs", R.i);
    // names no record uses, in table order
    Pool used;
    encode_parts(d, used);
    std::set<std::string> seen(used.names.begin(), used.names.end());
    for (const auto& n : names)
        if (seen.insert(n).second) d.extra_names.push_back(n);
    return d;
}

void rename(Document& d, const std::map<std::string, std::string>& to) {
    auto n = [&](std::string& s) {
        const auto it = to.find(s);
        if (it != to.end()) s = it->second;
    };
    auto v = [&](Value& x) { n(x.s); };
    auto rel = [&](Relation& h) {
        n(h.ref); v(h.v4); v(h.v10); v(h.v40);
        for (auto& r : h.values) { n(r.name); v(r.one); for (auto& i : r.items) v(i); }
    };
    auto ext = [&](std::vector<ExtEntry>& rec) { for (auto& e : rec) { n(e.name); v(e.value); } };
    for (auto& o : d.objects) {
        n(o.header.cls); n(o.header.name);
        for (auto& s : o.header.refs) n(s);
        for (auto& a : o.attrs) {
            n(a.name); n(a.type_name); v(a.one);
            for (auto& i : a.list.items) v(i);
            if (a.block) { for (auto& s : a.block->refs1) n(s); for (auto& s : a.block->refs2) n(s); }
        }
        if (o.trailer.param) { n(o.trailer.param->unit); v(o.trailer.param->value); }
        if (o.relation) rel(*o.relation);
        if (o.ext) ext(*o.ext);
    }
    for (auto& h : d.more_relations) rel(h);
    for (auto& r : d.more_ext) ext(r);
    for (auto& s : d.extra_names) n(s);
}

Bytes build(const Document& d) {
    Pool pool;
    const Parts p = encode_parts(d, pool);
    for (const auto& n : d.extra_names) pool.ref(n);
    Wr W{&pool, {}};
    W.raw(Bytes{'O', 'S', 'M', 'X', d.version, 0x82, 0x00});
    W.u32(std::uint32_t(d.options.size())); W.raw(d.options);
    W.u8(std::uint8_t(d.release.size() + 1)); W.raw(d.release);
    if (d.ls) { W.u8(0xe7); W.u8(*d.ls); }
    if (d.version >= 0xa6) W.raw(Bytes{'L', 'S', '=', '0'});
    Wr body{&pool, {}};
    if (d.links_tag == 0x03) body.frame(0x03, d.links_raw);
    else {
        Wr L{&pool, {}};
        L.c(d.links_count);
        for (const auto& e : d.links) {
            L.c(e.c);
            for (const auto& l : e.links) L.link(l);
            if (e.e6) { L.u8(0xe6); L.c(*e.e6); }
        }
        body.frame(0x0c, L.o);
    }
    body.c(d.count);
    body.frame(0x04, p.objects);
    body.frame(0x08, p.relations);
    body.frame(0x0b, p.ext);
    body.u8(kFe);
    W.u32(std::uint32_t(W.o.size() + 4 + body.o.size()));
    W.raw(body.o);
    Wr N{&pool, {}};
    N.c(pool.names.size());
    for (const auto& n : pool.names) {
        if (n.size() < 49) N.u8(std::uint8_t(n.size() + 1));
        else { N.u8(0); N.u32(std::uint32_t(n.size())); }
        N.raw(Bytes(n.begin(), n.end()));
    }
    W.frame(0x02, N.o);
    return W.o;
}

}  // namespace cadcore::enc::catpart::osmx
