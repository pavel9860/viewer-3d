// Non-validating XML 1.0 parser (W3C XML 1.0, 5th ed.) building a compact read-only DOM.
//
// Handles: prolog / processing instructions, comments, CDATA, DOCTYPE (skipped,
// including an internal subset), elements, attributes (single or double quotes),
// predefined entities and character references (&#n; &#xh;). Text and attribute
// values are decoded in place into the document's own copy, so names and values
// are string_views valid for the lifetime of the Document. UTF-8 input, or UTF-16
// with a BOM (transcoded). Namespace prefixes are kept; local() strips them.
#pragma once

#include <cstring>
#include <deque>
#include <functional>
#include <string>
#include <string_view>
#include <vector>

#include "cadcore/bytes.hpp"
#include "core/buffer.hpp"

namespace cadcore::xml {

struct Attribute {
    std::string_view name, value;
};

struct Element {
    std::string_view name;
    std::vector<Attribute> attributes;
    std::vector<Element*> children;
    std::string_view text;  // concatenation of direct text/CDATA content when it is a single run, else the first run
    // For elements the Document was told to keep raw: their content, undecoded and unparsed
    // (children stays empty); read it with for_each_element. raw_offset: its byte offset.
    std::string_view raw;
    std::size_t raw_offset = 0;
    bool is_raw = false;
    bool raw_flat = false;  // raw content is only self-closing elements, text and whitespace

    // Attribute value by exact or local (prefix-stripped) name; empty view when absent.
    std::string_view attr(std::string_view n) const;
    bool has_attr(std::string_view n) const;
    // First child element with the given local name, or nullptr.
    const Element* child(std::string_view local_name) const;
    std::string_view local() const;
};

std::string_view local_name(std::string_view qualified);

// Fast reading of the common form of flat raw content (Element::raw_flat): self-closing elements named exactly `element`
// (no prefix; an empty `element` takes any name) with unprefixed attributes whose values hold no entity reference, separated by text the grammar ignores. For
// each element in order, fn(value, has) gets the first value of each of the N attribute names (`has[k]` false when absent).
// Returns false at the first construct outside that form; the caller then reads the content with
// Document::for_each_element, which gives the same values for the same content (or the grammar's error).
template <std::size_t N, class F>
bool scan_flat(std::string_view c, std::string_view element, const std::string_view (&names)[N], F&& fn) {
    auto ws = [](char ch) { return ch == ' ' || ch == '\t' || ch == '\r' || ch == '\n'; };
    auto name_char = [](char ch) {  // ':' is a name character too, but a prefix leaves the fast form
        return (ch >= 'a' && ch <= 'z') || (ch >= 'A' && ch <= 'Z') || (ch >= '0' && ch <= '9') || ch == '_' || ch == '-' || ch == '.' ||
               static_cast<unsigned char>(ch) >= 0x80;
    };
    const char* p = c.data();
    const char* const e = p + c.size();
    std::string_view value[N];
    bool has[N];
    while (true) {
        while (p < e && *p != '<') ++p;
        if (p == e) return true;
        ++p;
        if (element.empty()) {  // any element name, prefixed or not
            const char* const n0 = p;
            while (p < e && (name_char(*p) || *p == ':')) ++p;
            if (p == n0 || p == e) return false;
        } else {
            if (std::size_t(e - p) <= element.size() || std::string_view(p, element.size()) != element) return false;
            p += element.size();
            if (name_char(*p) || *p == ':') return false;  // a longer or prefixed name
        }
        for (std::size_t k = 0; k < N; ++k) {
            has[k] = false;
            value[k] = {};
        }
        while (true) {
            while (p < e && ws(*p)) ++p;
            if (p == e) return false;
            if (*p == '/') {
                if (e - p < 2 || p[1] != '>') return false;
                p += 2;
                break;
            }
            const char* const n0 = p;
            while (p < e && name_char(*p)) ++p;
            if (p == n0 || p == e || *p == ':') return false;
            const std::string_view an(n0, std::size_t(p - n0));
            while (p < e && ws(*p)) ++p;
            if (p == e || *p != '=') return false;
            ++p;
            while (p < e && ws(*p)) ++p;
            if (p == e || (*p != '"' && *p != '\'')) return false;
            const char q = *p++;
            const char* const v0 = p;
            p = static_cast<const char*>(std::memchr(p, q, std::size_t(e - p)));
            if (!p) return false;
            const std::string_view av(v0, std::size_t(p - v0));
            if (av.find_first_of("&<") != std::string_view::npos) return false;
            ++p;
            for (std::size_t k = 0; k < N; ++k)
                if (!has[k] && an == names[k]) { has[k] = true; value[k] = av; break; }
        }
        fn(value, has);
    }
}

class Document {
public:
    // Throws DecodeError(Malformed) with the byte offset of the first syntax error. Elements whose
    // local name is in `raw_elements` keep their content raw (Element::raw), for large regular
    // content such as 3MF vertex and triangle lists. The document parses in place, in its own
    // buffer (the moved-in bytes, or a copy).
    explicit Document(ByteView bytes, std::vector<std::string_view> raw_elements = {});
    explicit Document(Buffer&& bytes, std::vector<std::string_view> raw_elements = {});
    const Element& root() const { return *root_; }

    // Parses the raw content of `raw_parent` (an element of this document) with the same grammar
    // and calls fn for each child element in document order (valid only during the call). The
    // content is decoded in place, so each raw element can be read once. Content made only of
    // self-closing children is split into up to `threads` pieces parsed in parallel; fn is then
    // called concurrently, with `piece` = 0.. in content order; `pieces` returns their number.
    void for_each_element(const Element& raw_parent, unsigned threads, std::size_t& pieces,
                          const std::function<void(std::size_t piece, const Element&)>& fn);

    Document(const Document&) = delete;
    Document& operator=(const Document&) = delete;

private:
    Buffer buf_;
    std::deque<Element> nodes_;
    Element* root_ = nullptr;
};

}  // namespace cadcore::xml
