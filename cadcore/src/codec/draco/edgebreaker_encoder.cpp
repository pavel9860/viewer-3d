// EdgeBreaker encoding (Rossignac's EdgeBreaker as the Draco bitstream specifies its decoding): every connected
// component is traversed face by face from a start face; each face gets one of the symbols C, S, L, R, E by whether
// its tip vertex and its left and right neighbours were already reached. The decoder replays the symbols in reverse,
// so symbols, split events and the order of the processed faces are written for that direction.
#include "codec/draco/edgebreaker_encoder.hpp"

#include <algorithm>
#include <string>

#include "codec/draco/constants.hpp"

namespace cadcore::codec::draco {
namespace {

struct SplitEvent {
    std::int32_t split_symbol_id, source_symbol_id, source_edge;
};

// The corner table of the input: opposite corners across edges used once in each direction, one vertex per fan.
CornerTable build_table(const std::vector<std::uint32_t>& faces, std::uint32_t num_points, std::vector<std::uint32_t>& vertex_point) {
    CornerTable t;
    const std::size_t nc = faces.size();
    t.reset(nc / 3);
    for (std::size_t c = 0; c < nc; ++c) {
        if (faces[c] >= num_points) bad("face index out of range");
        t.vertex[c] = std::int32_t(faces[c]);
    }
    for (std::size_t f = 0; f < nc / 3; ++f)
        if (faces[3 * f] == faces[3 * f + 1] || faces[3 * f + 1] == faces[3 * f + 2] || faces[3 * f] == faces[3 * f + 2])
            bad("EdgeBreaker needs three distinct points per face");
    // Half-edges: corner c faces the edge from Vertex(Next(c)) to Vertex(Previous(c)).
    struct Half {
        std::uint64_t key;  // from << 32 | to
        std::int32_t corner;
    };
    std::vector<Half> halves(nc);
    for (std::size_t c = 0; c < nc; ++c) {
        const std::int32_t ci = std::int32_t(c);
        halves[c] = {std::uint64_t(std::uint32_t(t.vertex[std::size_t(t.Next(ci))])) << 32 | std::uint32_t(t.vertex[std::size_t(t.Previous(ci))]), ci};
    }
    std::sort(halves.begin(), halves.end(), [](const Half& a, const Half& b) { return a.key < b.key || (a.key == b.key && a.corner < b.corner); });
    auto range = [&](std::uint64_t key) {
        return std::equal_range(halves.begin(), halves.end(), Half{key, 0}, [](const Half& a, const Half& b) { return a.key < b.key; });
    };
    for (std::size_t i = 0; i < nc;) {
        std::size_t j = i;
        while (j < nc && halves[j].key == halves[i].key) ++j;
        if (j - i == 1) {
            const std::uint64_t key = halves[i].key, rev = key << 32 | key >> 32;
            const auto [b, e] = range(rev);
            if (e - b == 1) {
                t.opposite[std::size_t(halves[i].corner)] = b->corner;
                t.opposite[std::size_t(b->corner)] = halves[i].corner;
            }
        }
        i = j;
    }
    // Vertices: one per fan of corners around a point.
    std::vector<std::int32_t> vertex(nc, kInvalid);
    vertex_point.clear();
    for (std::int32_t c = 0; c < std::int32_t(nc); ++c) {
        if (vertex[std::size_t(c)] != kInvalid) continue;
        std::int32_t first = c;
        for (std::int32_t l = t.SwingLeft(c); l != kInvalid && l != c; l = t.SwingLeft(l)) first = l;
        if (t.SwingLeft(first) != kInvalid) first = c;  // a closed fan: any corner starts it
        const std::int32_t v = std::int32_t(vertex_point.size());
        vertex_point.push_back(std::uint32_t(t.vertex[std::size_t(c)]));
        t.left_most.push_back(first);
        std::int32_t r = first;
        do {
            vertex[std::size_t(r)] = v;
            r = t.SwingRight(r);
        } while (r != kInvalid && r != first);
    }
    for (std::size_t c = 0; c < nc; ++c) t.vertex[c] = vertex[c];
    return t;
}

class Encoder {
public:
    explicit Encoder(const CornerTable& t) : t_(t) {
        visited_faces_.assign(std::size_t(t.num_faces()), false);
        visited_vertices_.assign(std::size_t(t.num_vertices()), false);
        vertex_hole_.assign(std::size_t(t.num_vertices()), -1);
        split_symbol_of_face_.assign(std::size_t(t.num_faces()), -1);
        find_holes();
    }

    void run() {
        for (std::int32_t f = 0; f < t_.num_faces(); ++f) {
            if (visited_faces_[std::size_t(f)]) continue;
            std::int32_t start;
            const bool interior = init_face_configuration(f, start);
            start_faces.add(interior);
            if (interior) {
                // The start face is decoded last, from the three boundary edges the rest of the component leaves;
                // the traversal begins on the face across from its Next corner.
                for (std::int32_t c : {start, t_.Next(start), t_.Previous(start)}) visited_vertices_[std::size_t(t_.Vertex(c))] = true;
                visited_faces_[std::size_t(f)] = true;
                init_corners.push_back(t_.Next(start));
                const std::int32_t opp = t_.Opposite(t_.Next(start));
                if (opp != kInvalid && !visited_faces_[std::size_t(opp / 3)]) traverse(opp);
            } else {
                encode_hole(t_.Next(start), true);
                traverse(start);
            }
        }
    }

    std::vector<int> symbols;                 // in encoding order
    std::vector<SplitEvent> events;
    std::vector<std::int32_t> processed;      // corner of each symbol's face, in encoding order
    std::vector<std::int32_t> init_corners;   // interior start faces, in encoding order
    BitEncoder start_faces;
    std::uint32_t num_split_symbols = 0;

private:
    bool right_visited(std::int32_t c) const {
        const std::int32_t r = t_.GetRightCorner(c);
        return r == kInvalid || visited_faces_[std::size_t(r / 3)];
    }
    bool left_visited(std::int32_t c) const {
        const std::int32_t l = t_.GetLeftCorner(c);
        return l == kInvalid || visited_faces_[std::size_t(l / 3)];
    }

    // Open boundaries: every vertex on one gets the id of its boundary loop.
    void find_holes() {
        for (std::int32_t c = 0; c < t_.num_corners(); ++c) {
            if (t_.Opposite(c) != kInvalid) continue;
            std::int32_t v = t_.Vertex(t_.Next(c));
            if (vertex_hole_[std::size_t(v)] != -1) continue;
            const int id = int(holes_visited_.size());
            holes_visited_.push_back(false);
            std::int32_t corner = c;
            while (vertex_hole_[std::size_t(v)] == -1) {
                vertex_hole_[std::size_t(v)] = id;
                corner = t_.Next(corner);
                while (t_.Opposite(corner) != kInvalid) corner = t_.Next(t_.Opposite(corner));
                v = t_.Vertex(t_.Next(corner));
            }
        }
    }

    // Whether face f starts an interior component (no boundary edge or vertex); `out` is the start corner: for a
    // boundary start the corner opposite the first boundary edge.
    bool init_face_configuration(std::int32_t f, std::int32_t& out) const {
        std::int32_t c = 3 * f;
        for (int i = 0; i < 3; ++i) {
            if (t_.Opposite(c) == kInvalid) { out = c; return false; }
            if (vertex_hole_[std::size_t(t_.Vertex(c))] != -1) {
                std::int32_t right = c;
                while (right != kInvalid) {
                    c = right;
                    right = t_.SwingRight(right);
                }
                out = t_.Previous(c);
                return false;
            }
            c = t_.Next(c);
        }
        out = c;
        return true;
    }

    // Marks the vertices of the boundary loop through the vertex of `start` as reached.
    void encode_hole(std::int32_t start, bool first_vertex) {
        std::int32_t c = t_.Previous(start);
        while (t_.Opposite(c) != kInvalid) c = t_.Next(t_.Opposite(c));
        const std::int32_t start_v = t_.Vertex(start);
        if (first_vertex) visited_vertices_[std::size_t(start_v)] = true;
        holes_visited_[std::size_t(vertex_hole_[std::size_t(start_v)])] = true;
        std::int32_t act = t_.Vertex(t_.Previous(c));
        while (act != start_v) {
            visited_vertices_[std::size_t(act)] = true;
            c = t_.Next(c);
            while (t_.Opposite(c) != kInvalid) c = t_.Next(t_.Opposite(c));
            act = t_.Vertex(t_.Previous(c));
        }
    }

    void split_event(std::int32_t neighbour_face, int edge) {
        const std::int32_t split = split_symbol_of_face_[std::size_t(neighbour_face)];
        if (split >= 0) events.push_back({split, last_symbol_, edge});
    }

    void traverse(std::int32_t corner) {
        std::vector<std::int32_t> stack{corner};
        while (!stack.empty()) {
            corner = stack.back();
            if (corner == kInvalid || visited_faces_[std::size_t(corner / 3)]) { stack.pop_back(); continue; }
            while (true) {
                ++last_symbol_;
                const std::int32_t face = corner / 3;
                visited_faces_[std::size_t(face)] = true;
                processed.push_back(corner);
                const std::int32_t v = t_.Vertex(corner);
                const bool on_boundary = vertex_hole_[std::size_t(v)] != -1;
                if (!visited_vertices_[std::size_t(v)]) {
                    visited_vertices_[std::size_t(v)] = true;
                    if (!on_boundary) {
                        symbols.push_back(TOPOLOGY_C);
                        corner = t_.GetRightCorner(corner);
                        continue;
                    }
                }
                const std::int32_t rc = t_.GetRightCorner(corner), lc = t_.GetLeftCorner(corner);
                if (right_visited(corner)) {
                    if (rc != kInvalid) split_event(rc / 3, RIGHT_FACE_EDGE);
                    if (left_visited(corner)) {
                        if (lc != kInvalid) split_event(lc / 3, LEFT_FACE_EDGE);
                        symbols.push_back(TOPOLOGY_E);
                        stack.pop_back();
                        break;
                    }
                    symbols.push_back(TOPOLOGY_R);
                    corner = lc;
                } else if (left_visited(corner)) {
                    if (lc != kInvalid) split_event(lc / 3, LEFT_FACE_EDGE);
                    symbols.push_back(TOPOLOGY_L);
                    corner = rc;
                } else {
                    symbols.push_back(TOPOLOGY_S);
                    ++num_split_symbols;
                    if (on_boundary && !holes_visited_[std::size_t(vertex_hole_[std::size_t(v)])]) encode_hole(corner, false);
                    split_symbol_of_face_[std::size_t(face)] = last_symbol_;
                    stack.back() = lc;
                    stack.push_back(rc);
                    break;
                }
            }
        }
    }

    const CornerTable& t_;
    std::vector<bool> visited_faces_, visited_vertices_, holes_visited_;
    std::vector<int> vertex_hole_;
    std::vector<std::int32_t> split_symbol_of_face_;
    std::int32_t last_symbol_ = -1;
};

}  // namespace

EdgebreakerEncoding encode_edgebreaker_connectivity(Writer& w, const std::vector<std::uint32_t>& faces, std::uint32_t num_points) {
    if (faces.size() % 3 != 0) bad("face list is not a multiple of three");
    if (faces.size() / 3 > std::size_t(INT32_MAX / 3)) unsupported("too many faces for EdgeBreaker");
    EdgebreakerEncoding out;
    const CornerTable t = build_table(faces, num_points, out.vertex_point);
    Encoder enc(t);
    enc.run();

    // Faces in decoding order: the symbols' faces reversed, then the interior start faces.
    std::vector<std::int32_t> order(enc.processed.rbegin(), enc.processed.rend());
    order.insert(order.end(), enc.init_corners.begin(), enc.init_corners.end());
    if (order.size() != std::size_t(t.num_faces())) bad("EdgeBreaker traversal missed faces");
    std::vector<std::int32_t> to_decoded(std::size_t(t.num_corners()), kInvalid);
    for (std::size_t f = 0; f < order.size(); ++f) {
        const std::size_t face = std::size_t(order[f] / 3), rot = std::size_t(order[f] % 3);
        for (std::size_t k = 0; k < 3; ++k) to_decoded[3 * face + (rot + k) % 3] = std::int32_t(3 * f + k);
        out.face_source.push_back(std::uint32_t(face));
        out.face_rotation.push_back(std::uint8_t(rot));
    }
    CornerTable& r = out.table;
    r.reset(order.size());
    for (std::int32_t c = 0; c < t.num_corners(); ++c) {
        if (to_decoded[std::size_t(c)] < 0) bad("EdgeBreaker traversal missed a corner");
        const std::size_t d = std::size_t(to_decoded[std::size_t(c)]);
        r.vertex[d] = t.Vertex(c);
        r.opposite[d] = t.Opposite(c) == kInvalid ? kInvalid : to_decoded[std::size_t(t.Opposite(c))];
    }
    r.left_most.resize(std::size_t(t.num_vertices()));
    for (std::int32_t v = 0; v < t.num_vertices(); ++v) r.left_most[std::size_t(v)] = to_decoded[std::size_t(t.LeftMostCorner(v))];

    // Header (traversal type, counts), split events, symbols (decoding order), start-face configurations.
    w.u8(EDGEBREAKER_STANDARD);
    w.varint(std::uint32_t(t.num_vertices()));
    w.varint(std::uint32_t(t.num_faces()));
    w.u8(0);  // attribute data (seams): none, every point is its own vertex
    w.varint(enc.symbols.size());
    w.varint(enc.num_split_symbols);
    w.varint(enc.events.size());
    if (!enc.events.empty()) {
        std::int32_t last = 0;
        BitWriter edges;
        for (const SplitEvent& e : enc.events) {
            w.varint(std::uint32_t(e.source_symbol_id - last));
            w.varint(std::uint32_t(e.source_symbol_id - e.split_symbol_id));
            last = e.source_symbol_id;
            edges.bits(std::uint32_t(e.source_edge), 1);
        }
        w.bytes(edges.bytes());
    }
    BitWriter sym;
    for (std::size_t i = enc.symbols.size(); i-- > 0;) {
        const int s = enc.symbols[i];
        if (s == TOPOLOGY_C) sym.bits(0, 1);
        else {
            sym.bits(1, 1);
            sym.bits(std::uint32_t(s >> 1), 2);
        }
    }
    w.varint(sym.bytes().size());
    w.bytes(sym.bytes());
    enc.start_faces.finish(w);
    return out;
}

}  // namespace cadcore::codec::draco
