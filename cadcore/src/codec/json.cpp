#include "codec/json.hpp"

#include <charconv>
#include <cstring>
#include <cmath>

#include "cadcore/error.hpp"

namespace cadcore::json {

const Value* Value::get(std::string_view key) const {
    if (type != Type::Object) return nullptr;
    for (const auto& [k, v] : object)
        if (k == key) return &v;
    return nullptr;
}

namespace {

class Parser {
public:
    explicit Parser(std::string_view s) : s_(s) {}

    Value document() {
        ws();
        Value v = value(0);
        ws();
        if (p_ != s_.size()) error("unexpected content after the JSON value");
        return v;
    }

private:
    [[noreturn]] void error(const char* what) { fail(ErrorCode::Malformed, std::string("JSON: ") + what, p_); }
    void ws() { while (p_ < s_.size() && (s_[p_] == ' ' || s_[p_] == '\t' || s_[p_] == '\n' || s_[p_] == '\r')) ++p_; }
    bool literal(std::string_view w) {
        if (s_.compare(p_, w.size(), w) == 0) { p_ += w.size(); return true; }
        return false;
    }

    Value value(int depth) {
        if (depth > 512) error("nesting deeper than 512");
        if (p_ >= s_.size()) error("unexpected end of input");
        Value v;
        const char c = s_[p_];
        if (c == '{') {
            v.type = Type::Object;
            ++p_;
            ws();
            if (p_ < s_.size() && s_[p_] == '}') { ++p_; return v; }
            while (true) {
                ws();
                if (p_ >= s_.size() || s_[p_] != '"') error("expected a member name");
                std::string own;
                std::string_view view;
                std::string key = string(own, view) ? std::move(own) : std::string(view);
                ws();
                if (p_ >= s_.size() || s_[p_] != ':') error("expected ':'");
                ++p_;
                ws();
                v.object.emplace_back(std::move(key), value(depth + 1));
                ws();
                if (p_ < s_.size() && s_[p_] == ',') { ++p_; continue; }
                if (p_ < s_.size() && s_[p_] == '}') { ++p_; return v; }
                error("expected ',' or '}'");
            }
        }
        if (c == '[') {
            v.type = Type::Array;
            ++p_;
            ws();
            if (p_ < s_.size() && s_[p_] == ']') { ++p_; return v; }
            while (true) {
                ws();
                v.array.push_back(value(depth + 1));
                ws();
                if (p_ < s_.size() && s_[p_] == ',') { ++p_; continue; }
                if (p_ < s_.size() && s_[p_] == ']') { ++p_; return v; }
                error("expected ',' or ']'");
            }
        }
        if (c == '"') {
            v.type = Type::String;
            std::string own;
            std::string_view view;
            if (string(own, view)) v.set_string(std::move(own));
            else v.set_string(view);
            return v;
        }
        if (literal("true")) { v.type = Type::Bool; v.boolean = true; return v; }
        if (literal("false")) { v.type = Type::Bool; return v; }
        if (literal("null")) return v;
        if (c == '-' || (c >= '0' && c <= '9')) return number();
        error("unexpected character");
    }

    Value number() {
        const std::size_t start = p_;
        if (s_[p_] == '-') ++p_;
        if (p_ >= s_.size()) error("bad number");
        if (s_[p_] == '0') ++p_;
        else if (s_[p_] >= '1' && s_[p_] <= '9') while (p_ < s_.size() && s_[p_] >= '0' && s_[p_] <= '9') ++p_;
        else error("bad number");
        bool integral = true;
        if (p_ < s_.size() && s_[p_] == '.') {
            integral = false;
            ++p_;
            if (p_ >= s_.size() || s_[p_] < '0' || s_[p_] > '9') error("bad number fraction");
            while (p_ < s_.size() && s_[p_] >= '0' && s_[p_] <= '9') ++p_;
        }
        if (p_ < s_.size() && (s_[p_] == 'e' || s_[p_] == 'E')) {
            integral = false;
            ++p_;
            if (p_ < s_.size() && (s_[p_] == '+' || s_[p_] == '-')) ++p_;
            if (p_ >= s_.size() || s_[p_] < '0' || s_[p_] > '9') error("bad number exponent");
            while (p_ < s_.size() && s_[p_] >= '0' && s_[p_] <= '9') ++p_;
        }
        Value v;
        v.type = Type::Number;
        const char* b = s_.data() + start;
        const char* e = s_.data() + p_;
        if (integral && e - b <= 16) {  // at most 15 digits: exact in an int64 and in a double, which from_chars would give too
            std::int64_t i = 0;
            for (const char* q = *b == '-' ? b + 1 : b; q != e; ++q) i = i * 10 + (*q - '0');
            if (*b == '-') i = -i;
            v.is_integer = true;
            v.integer = i;
            v.number = (*b == '-' && i == 0) ? -0.0 : double(i);
            return v;
        }
        auto r = std::from_chars(b, e, v.number);
        if (r.ec == std::errc::result_out_of_range) v.number = (*b == '-') ? -HUGE_VAL : HUGE_VAL;
        else if (r.ec != std::errc() || r.ptr != e) error("bad number");
        if (integral) {
            std::int64_t i = 0;
            auto ri = std::from_chars(b, e, i);
            if (ri.ec == std::errc() && ri.ptr == e) { v.is_integer = true; v.integer = i; }
        }
        return v;
    }

    unsigned hex4() {
        if (p_ + 4 > s_.size()) error("truncated \\u escape");
        unsigned v = 0;
        for (int i = 0; i < 4; ++i) {
            const char c = s_[p_++];
            const int d = c >= '0' && c <= '9' ? c - '0' : c >= 'a' && c <= 'f' ? c - 'a' + 10 : c >= 'A' && c <= 'F' ? c - 'A' + 10 : -1;
            if (d < 0) error("bad \\u escape");
            v = v * 16 + unsigned(d);
        }
        return v;
    }

    // First index >= i holding '"', '\\' or a control character (< 0x20), or the end: eight bytes per step.
    std::size_t plain_run(std::size_t i) const {
        constexpr std::uint64_t ones = 0x0101010101010101ull, high = ones << 7;
        while (i + 8 <= s_.size()) {
            std::uint64_t w;
            std::memcpy(&w, s_.data() + i, 8);
            const std::uint64_t q = w ^ (ones * '"'), b = w ^ (ones * '\\');
            if ((((q - ones) & ~q) | ((b - ones) & ~b) | ((w - ones * 0x20) & ~w)) & high) break;
            i += 8;
        }
        while (i < s_.size() && s_[i] != '"' && s_[i] != '\\' && static_cast<unsigned char>(s_[i]) >= 0x20) ++i;
        return i;
    }

    // A string value at the opening quote. Without escapes it is a view of the text (returns false,
    // `view` set); with escapes the unescaped bytes are built in `out` (returns true).
    bool string(std::string& out, std::string_view& view) {
        ++p_;  // opening quote
        const std::size_t start = p_;
        p_ = plain_run(p_);
        if (p_ >= s_.size()) error("unterminated string");
        if (s_[p_] == '"') { view = s_.substr(start, p_ - start); ++p_; return false; }
        out.assign(s_.data() + start, p_ - start);
        while (true) {
            const std::size_t run = p_;
            p_ = plain_run(p_);
            out.append(s_.data() + run, p_ - run);
            if (p_ >= s_.size()) error("unterminated string");
            const char c = s_[p_++];
            if (c == '"') return true;
            if (static_cast<unsigned char>(c) < 0x20) error("control character in string");
            if (p_ >= s_.size()) error("unterminated escape");
            const char e = s_[p_++];
            switch (e) {
                case '"': out += '"'; break;
                case '\\': out += '\\'; break;
                case '/': out += '/'; break;
                case 'b': out += '\b'; break;
                case 'f': out += '\f'; break;
                case 'n': out += '\n'; break;
                case 'r': out += '\r'; break;
                case 't': out += '\t'; break;
                case 'u': {
                    unsigned cp = hex4();
                    if (cp >= 0xD800 && cp < 0xDC00) {
                        if (p_ + 6 > s_.size() || s_[p_] != '\\' || s_[p_ + 1] != 'u') error("unpaired surrogate");
                        p_ += 2;
                        const unsigned lo = hex4();
                        if (lo < 0xDC00 || lo >= 0xE000) error("bad surrogate pair");
                        cp = 0x10000 + ((cp - 0xD800) << 10) + (lo - 0xDC00);
                    } else if (cp >= 0xDC00 && cp < 0xE000) {
                        error("unpaired surrogate");
                    }
                    if (cp < 0x80) out += char(cp);
                    else if (cp < 0x800) { out += char(0xC0 | cp >> 6); out += char(0x80 | (cp & 63)); }
                    else if (cp < 0x10000) { out += char(0xE0 | cp >> 12); out += char(0x80 | (cp >> 6 & 63)); out += char(0x80 | (cp & 63)); }
                    else { out += char(0xF0 | cp >> 18); out += char(0x80 | (cp >> 12 & 63)); out += char(0x80 | (cp >> 6 & 63)); out += char(0x80 | (cp & 63)); }
                    break;
                }
                default: error("bad escape");
            }
        }
    }

    std::string_view s_;
    std::size_t p_ = 0;
};

}  // namespace

Value parse(std::string_view text) { return Parser(text).document(); }

}  // namespace cadcore::json
