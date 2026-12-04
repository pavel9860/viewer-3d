// Storage for streams of millions of records: a flat hash table keyed by record id, and an arena for their variable parts.
#pragma once

#include <cstddef>
#include <cstdint>
#include <cstring>
#include <memory>
#include <utility>
#include <vector>

namespace cadcore::formats::catia::cgm {

// Open addressing; entries are kept in insertion order in one array (no erase; an insertion invalidates iterators).
template <class V>
class FlatMap {
public:
    using Entry = std::pair<std::uint32_t, V>;
    using iterator = Entry*;
    using const_iterator = const Entry*;

    iterator end() { return entries_.data() + entries_.size(); }
    const_iterator end() const { return entries_.data() + entries_.size(); }
    iterator find(std::uint32_t key) { return entries_.data() + position(key); }
    const_iterator find(std::uint32_t key) const { return entries_.data() + position(key); }
    std::size_t count(std::uint32_t key) const { return position(key) != entries_.size(); }
    std::size_t size() const { return entries_.size(); }
    const V& at(std::uint32_t key) const { return find(key)->second; }  // the key must be present
    V& operator[](std::uint32_t key) { return emplace(key, V{}).first->second; }
    void reserve(std::size_t n) {
        entries_.reserve(n);
        std::size_t cap = 16;
        while (cap * 3 < n * 4) cap *= 2;
        if (cap > slots_.size()) rehash(cap);
    }
    std::pair<iterator, bool> emplace(std::uint32_t key, V value) {
        if ((entries_.size() + 1) * 4 > slots_.size() * 3) rehash(slots_.empty() ? 16 : slots_.size() * 2);
        const std::size_t s = slot(key);
        if (slots_[s]) return {entries_.data() + (slots_[s] - 1), false};
        entries_.emplace_back(key, std::move(value));
        slots_[s] = std::uint32_t(entries_.size());
        return {entries_.data() + entries_.size() - 1, true};
    }

private:
    std::vector<Entry> entries_;
    std::vector<std::uint32_t> slots_;  // entry number + 1; 0: free

    std::size_t slot(std::uint32_t key) const {
        const std::size_t mask = slots_.size() - 1;
        std::uint64_t h = key * 0x9e3779b97f4a7c15ull;
        std::size_t s = std::size_t(h >> 32) & mask;
        while (slots_[s] && entries_[slots_[s] - 1].first != key) s = (s + 1) & mask;
        return s;
    }
    std::size_t position(std::uint32_t key) const {
        if (slots_.empty()) return entries_.size();
        const std::size_t s = slot(key);
        return slots_[s] ? slots_[s] - 1 : entries_.size();
    }
    void rehash(std::size_t cap) {
        slots_.assign(cap, 0);
        for (std::size_t i = 0; i < entries_.size(); ++i) slots_[slot(entries_[i].first)] = std::uint32_t(i + 1);
    }
};

// Copies of byte or integer runs at stable addresses.
template <class T>
class Arena {
public:
    const T* copy(const T* p, std::size_t n) {
        if (n == 0) return nullptr;
        if (n > left_) {
            const std::size_t size = n > kBlock ? n : kBlock;
            blocks_.emplace_back(new T[size]);
            next_ = blocks_.back().get();
            left_ = size;
        }
        T* at = next_;
        std::memcpy(at, p, n * sizeof(T));
        next_ += n;
        left_ -= n;
        return at;
    }

private:
    static constexpr std::size_t kBlock = std::size_t(1) << 16;
    std::vector<std::unique_ptr<T[]>> blocks_;
    T* next_ = nullptr;
    std::size_t left_ = 0;
};

// A record's references.
struct Refs {
    const std::uint32_t* p = nullptr;
    std::uint32_t n = 0;
    const std::uint32_t* begin() const { return p; }
    const std::uint32_t* end() const { return p + n; }
    std::size_t size() const { return n; }
    bool empty() const { return n == 0; }
    std::uint32_t operator[](std::size_t i) const { return p[i]; }
};

}  // namespace cadcore::formats::catia::cgm
