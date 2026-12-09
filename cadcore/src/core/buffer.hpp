// Large arrays that decoders write once and drop: HugeAllocator backs blocks of 4 MB and more with
// 2 MB pages where the system allows (Linux: madvise), and Buffer is a byte vector whose resize
// leaves new bytes uninitialised, for outputs that are written in full right after sizing
// (decompression), so no time goes into zero-filling and the pages are first touched by the threads
// that write them.
#pragma once

#include <cstdint>
#include <cstdlib>
#include <limits>
#include <memory>
#include <new>
#include <type_traits>
#include <utility>
#include <vector>

#if defined(__linux__)
#include <sys/mman.h>
#endif

namespace cadcore {

// A fresh block is paid for page by page when first written (the kernel zeroes each 4 KB page on its
// fault: about 4 us per page on the measuring machine, as much as decoding the groups of a DXF file
// into them); with huge pages that is one fault per 2 MB and 5 to 6 times less time. Blocks below the
// threshold, and systems without the advice, use operator new.
template <class T> struct HugeAllocator {
    using value_type = T;
    HugeAllocator() = default;
    template <class U> HugeAllocator(const HugeAllocator<U>&) noexcept {}
    template <class U> bool operator==(const HugeAllocator<U>&) const noexcept { return true; }

    T* allocate(std::size_t n) {
        if (n > std::numeric_limits<std::size_t>::max() / sizeof(T)) throw std::bad_array_new_length();
#if defined(__linux__)
        if (n * sizeof(T) >= kMinBytes) {
            const std::size_t bytes = (n * sizeof(T) + kPage - 1) & ~(kPage - 1);
            void* p = std::aligned_alloc(kPage, bytes);
            if (!p) throw std::bad_alloc();
            madvise(p, bytes, MADV_HUGEPAGE);  // advice only: a failure leaves ordinary pages
            return static_cast<T*>(p);
        }
#endif
        return static_cast<T*>(::operator new(n * sizeof(T)));
    }
    void deallocate(T* p, std::size_t n) noexcept {
#if defined(__linux__)
        if (n * sizeof(T) >= kMinBytes) return std::free(p);
#endif
        ::operator delete(p);
    }

private:
    static constexpr std::size_t kPage = 2u << 20, kMinBytes = 4u << 20;
};

template <class T> struct NoInitAllocator : HugeAllocator<T> {
    using HugeAllocator<T>::HugeAllocator;
    template <class U> struct rebind { using other = NoInitAllocator<U>; };
    template <class U> void construct(U* p) noexcept { ::new (static_cast<void*>(p)) U; }  // default-init: no zeroing
    template <class U, class... A> void construct(U* p, A&&... a) { ::new (static_cast<void*>(p)) U(std::forward<A>(a)...); }
};

// For arrays of trivially copyable records that are assigned whole right after sizing: resize leaves the new elements
// unconstructed (not even their default member initialisers run), so a record array written in parallel is not zeroed
// by the thread that sizes it. Reading an element before it is assigned is a bug.
template <class T> struct UnconstructedAllocator : HugeAllocator<T> {
    static_assert(std::is_trivially_copyable_v<T> && std::is_trivially_destructible_v<T>);
    using HugeAllocator<T>::HugeAllocator;
    template <class U> struct rebind { using other = UnconstructedAllocator<U>; };
    template <class U> void construct(U*) noexcept {}
    template <class U, class... A> void construct(U* p, A&&... a) { ::new (static_cast<void*>(p)) U(std::forward<A>(a)...); }
};

using Buffer = std::vector<std::uint8_t, NoInitAllocator<std::uint8_t>>;

}  // namespace cadcore
