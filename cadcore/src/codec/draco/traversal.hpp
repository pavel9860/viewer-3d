// Attribute traversal ("MeshTraversalSequencer"): the order in which the vertices of a corner table receive their
// attribute values, by depth-first or prediction-degree traversal of the faces. Shared by the attribute decoder and
// encoder, which must visit the vertices of isomorphic tables in the same order.
#pragma once

#include <algorithm>
#include <cstdint>
#include <vector>

#include "codec/draco/constants.hpp"
#include "codec/draco/corner_table.hpp"

namespace cadcore::codec::draco {

template <class T>
struct Traverser {
    const T& t;
    std::vector<bool> face_vis, vert_vis;
    std::vector<int> degree;
    IVec& data_to_corner;  // entry -> corner of its first visit
    IVec& vertex_to_data;  // vertex -> entry

    bool face_visited(std::int32_t c) const { return c == kInvalid || face_vis[std::size_t(c / 3)]; }
    void visit(std::int32_t v, std::int32_t c) {
        if (v < 0) bad("traversal reached an unmapped corner");
        vert_vis[std::size_t(v)] = true;
        data_to_corner.push_back(c);
        vertex_to_data[std::size_t(v)] = std::int32_t(data_to_corner.size()) - 1;
    }

    void depth_first(std::int32_t corner) {
        if (face_visited(corner)) return;
        std::vector<std::int32_t> stack{corner};
        const std::int32_t nv = t.Vertex(t.Next(corner)), pv = t.Vertex(t.Previous(corner));
        if (nv < 0 || pv < 0) bad("traversal reached an unmapped corner");
        if (!vert_vis[std::size_t(nv)]) visit(nv, t.Next(corner));
        if (!vert_vis[std::size_t(pv)]) visit(pv, t.Previous(corner));
        while (!stack.empty()) {
            corner = stack.back();
            if (corner == kInvalid || face_vis[std::size_t(corner / 3)]) { stack.pop_back(); continue; }
            while (true) {
                face_vis[std::size_t(corner / 3)] = true;
                const std::int32_t v = t.Vertex(corner);
                if (v < 0) bad("traversal reached an unmapped corner");
                if (!vert_vis[std::size_t(v)]) {
                    const bool on_boundary = t.IsOnBoundary(v);
                    visit(v, corner);
                    if (!on_boundary) {
                        corner = t.GetRightCorner(corner);
                        if (corner == kInvalid) bad("interior vertex without a right face");
                        continue;
                    }
                }
                const std::int32_t rc = t.GetRightCorner(corner), lc = t.GetLeftCorner(corner);
                const bool rv = face_visited(rc), lv = face_visited(lc);
                if (rv) {
                    if (lv) { stack.pop_back(); break; }
                    corner = lc;
                } else if (lv) {
                    corner = rc;
                } else {
                    stack.back() = lc;
                    stack.push_back(rc);
                    break;
                }
            }
        }
    }

    void prediction_degree(std::int32_t corner) {
        constexpr int kMaxPriority = 3;
        std::vector<std::int32_t> stacks[kMaxPriority];
        int best = 0;
        auto priority = [&](std::int32_t c) {
            const std::int32_t tip = t.Vertex(c);
            int p = 0;
            if (!vert_vis[std::size_t(tip)]) p = ++degree[std::size_t(tip)] > 1 ? 1 : 2;
            return std::min(p, kMaxPriority - 1);
        };
        auto pop = [&]() -> std::int32_t {
            for (int i = best; i < kMaxPriority; ++i)
                if (!stacks[i].empty()) {
                    const std::int32_t r = stacks[i].back();
                    stacks[i].pop_back();
                    best = i;
                    return r;
                }
            return kInvalid;
        };
        auto push = [&](std::int32_t c, int p) {
            stacks[p].push_back(c);
            if (p < best) best = p;
        };
        stacks[0].push_back(corner);
        const std::int32_t nv = t.Vertex(t.Next(corner)), pv = t.Vertex(t.Previous(corner)), tip = t.Vertex(corner);
        if (nv < 0 || pv < 0 || tip < 0) bad("traversal reached an unmapped corner");
        if (!vert_vis[std::size_t(nv)]) visit(nv, t.Next(corner));
        if (!vert_vis[std::size_t(pv)]) visit(pv, t.Previous(corner));
        if (!vert_vis[std::size_t(tip)]) visit(tip, corner);
        while ((corner = pop()) != kInvalid) {
            if (face_vis[std::size_t(corner / 3)]) continue;
            while (true) {
                face_vis[std::size_t(corner / 3)] = true;
                const std::int32_t v = t.Vertex(corner);
                if (v < 0) bad("traversal reached an unmapped corner");
                if (!vert_vis[std::size_t(v)]) visit(v, corner);
                const std::int32_t rc = t.GetRightCorner(corner), lc = t.GetLeftCorner(corner);
                const bool rv = face_visited(rc), lv = face_visited(lc);
                if (!lv) {
                    const int p = priority(lc);
                    if (rv && p <= best) { corner = lc; continue; }
                    push(lc, p);
                }
                if (!rv) {
                    const int p = priority(rc);
                    if (p <= best) { corner = rc; continue; }
                    push(rc, p);
                }
                break;
            }
        }
    }
};

// Traverses every face of `t` in order of its first corner (3 f); fills data_to_corner (one entry per vertex, in
// visiting order) and vertex_to_data (map_size >= t.num_vertices() entries, -1 where not visited).
template <class T>
void traverse_vertices(const T& t, int method, std::size_t map_size, IVec& data_to_corner, IVec& vertex_to_data) {
    const std::size_t nverts = std::size_t(t.num_vertices());
    data_to_corner.clear();
    vertex_to_data.assign(map_size, -1);
    Traverser<T> tr{t, std::vector<bool>(std::size_t(t.num_faces()), false), std::vector<bool>(nverts, false), {}, data_to_corner, vertex_to_data};
    if (method == TRAVERSAL_DEPTH_FIRST) {
        for (std::int32_t f = 0; f < t.num_faces(); ++f) tr.depth_first(3 * f);
    } else {
        tr.degree.assign(nverts, 0);
        for (std::int32_t f = 0; f < t.num_faces(); ++f) tr.prediction_degree(3 * f);
    }
}

}  // namespace cadcore::codec::draco
