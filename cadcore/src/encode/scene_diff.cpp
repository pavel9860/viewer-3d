#include "encode/scene_diff.hpp"

#include <cmath>
#include <cstdint>
#include <cstring>

namespace cadcore {
namespace {

class Report {
public:
    explicit Report(std::size_t limit) : limit_(limit) {}
    void add(const std::string& line) {
        if (lines_.size() < limit_) lines_.push_back(line);
        else more_ = true;
    }
    std::vector<std::string> take() {
        if (more_) lines_.push_back("... more differences");
        return std::move(lines_);
    }

private:
    std::size_t limit_;
    bool more_ = false;
    std::vector<std::string> lines_;
};

struct Cmp {
    Report& r;
    const SceneDiffOptions& o;

    bool same(double a, double b) const {
        if (o.tolerance == 0) {
            std::uint64_t x, y;
            std::memcpy(&x, &a, 8);
            std::memcpy(&y, &b, 8);
            return x == y;
        }
        return std::fabs(a - b) <= o.tolerance || (std::isnan(a) && std::isnan(b));
    }
    bool same(float a, float b) const {
        if (o.tolerance == 0) {
            std::uint32_t x, y;
            std::memcpy(&x, &a, 4);
            std::memcpy(&y, &b, 4);
            return x == y;
        }
        return std::fabs(double(a) - double(b)) <= o.tolerance || (std::isnan(a) && std::isnan(b));
    }

    template <class T>
    void floats(const std::string& what, const std::vector<T>& a, const std::vector<T>& b) {
        if (a.size() != b.size()) { r.add(what + ": size " + std::to_string(a.size()) + " vs " + std::to_string(b.size())); return; }
        for (std::size_t i = 0; i < a.size(); ++i)
            if (!same(a[i], b[i])) { r.add(what + ": first difference at entry " + std::to_string(i) + " (" + std::to_string(a[i]) + " vs " + std::to_string(b[i]) + ")"); return; }
    }
    template <class T>
    void exact(const std::string& what, const std::vector<T>& a, const std::vector<T>& b) {
        if (a.size() != b.size()) { r.add(what + ": size " + std::to_string(a.size()) + " vs " + std::to_string(b.size())); return; }
        for (std::size_t i = 0; i < a.size(); ++i)
            if (a[i] != b[i]) { r.add(what + ": first difference at entry " + std::to_string(i)); return; }
    }
    void color(const std::string& what, Color a, Color b) {
        if (!(a == b))
            r.add(what + ": (" + std::to_string(a.r) + "," + std::to_string(a.g) + "," + std::to_string(a.b) + "," + std::to_string(a.a) + ") vs (" + std::to_string(b.r) +
                  "," + std::to_string(b.g) + "," + std::to_string(b.b) + "," + std::to_string(b.a) + ")");
    }

    void expanded(const std::string& at, const Mesh& a, const Mesh& b) {
        if (a.normals.empty() != b.normals.empty() && o.normals) r.add(at + ": normals present in one mesh only");
        if (a.colors.empty() != b.colors.empty()) r.add(at + ": vertex colors present in one mesh only");
        if (a.indices.size() != b.indices.size()) { r.add(at + ": " + std::to_string(a.triangle_count()) + " vs " + std::to_string(b.triangle_count()) + " triangles"); return; }
        const bool normals = o.normals && !a.normals.empty() && !b.normals.empty();
        const bool colors = !a.colors.empty() && !b.colors.empty();
        for (std::size_t i = 0; i < a.indices.size(); ++i) {
            const std::size_t va = a.indices[i], vb = b.indices[i];
            bool ok = true;
            for (std::size_t k = 0; k < 3; ++k) ok &= same(a.positions[va * 3 + k], b.positions[vb * 3 + k]);
            if (normals)
                for (std::size_t k = 0; k < 3; ++k) ok &= same(a.normals[va * 3 + k], b.normals[vb * 3 + k]);
            if (colors) ok &= std::memcmp(&a.colors[va * 4], &b.colors[vb * 4], 4) == 0;
            if (!ok) { r.add(at + ": triangle " + std::to_string(i / 3) + " corner " + std::to_string(i % 3) + " differs (position, normal or colour)"); return; }
        }
    }

    void mesh(std::size_t i, const Mesh& a, const Mesh& b) {
        const std::string at = "mesh " + std::to_string(i);
        if (o.names && a.name != b.name) r.add(at + ": name '" + a.name + "' vs '" + b.name + "'");
        if (a.kind != b.kind) r.add(at + ": kind differs");
        if (a.topology != b.topology) r.add(at + ": topology differs");
        color(at + ": color", a.color, b.color);
        if (o.expand_vertices && a.topology == Topology::Triangles && b.topology == Topology::Triangles && a.indices.size() % 3 == 0 && b.indices.size() % 3 == 0) {
            expanded(at, a, b);
        } else {
            floats(at + ": positions", a.positions, b.positions);
            if (o.normals) floats(at + ": normals", a.normals, b.normals);
            exact(at + ": colors", a.colors, b.colors);
            exact(at + ": indices", a.indices, b.indices);
        }
        if (o.groups) {
            if (a.groups.size() != b.groups.size()) r.add(at + ": " + std::to_string(a.groups.size()) + " vs " + std::to_string(b.groups.size()) + " groups");
            else
                for (std::size_t g = 0; g < a.groups.size(); ++g) {
                    if (a.groups[g].first != b.groups[g].first || a.groups[g].count != b.groups[g].count) r.add(at + ": group " + std::to_string(g) + " range differs");
                    color(at + ": group " + std::to_string(g) + " color", a.groups[g].color, b.groups[g].color);
                }
        }
    }

    void node(std::size_t i, const Node& a, const Node& b) {
        const std::string at = "node " + std::to_string(i);
        if (o.names && a.name != b.name) r.add(at + ": name '" + a.name + "' vs '" + b.name + "'");
        for (std::size_t k = 0; k < 16; ++k)
            if (!same(a.transform[k], b.transform[k])) { r.add(at + ": transform entry " + std::to_string(k) + " differs"); break; }
        exact(at + ": meshes", a.meshes, b.meshes);
        exact(at + ": polylines", a.polylines, b.polylines);
        exact(at + ": children", a.children, b.children);
        if (a.properties != b.properties) r.add(at + ": properties differ");
    }
};

}  // namespace

std::vector<std::string> diff_scenes(const Scene& a, const Scene& b, const SceneDiffOptions& options, std::size_t limit) {
    Report report(limit);
    Cmp c{report, options};
    if (a.unit_to_mm != b.unit_to_mm) report.add("unit_to_mm: " + std::to_string(a.unit_to_mm) + " vs " + std::to_string(b.unit_to_mm));
    if (a.meshes.size() != b.meshes.size()) report.add("meshes: " + std::to_string(a.meshes.size()) + " vs " + std::to_string(b.meshes.size()));
    else
        for (std::size_t i = 0; i < a.meshes.size(); ++i) c.mesh(i, a.meshes[i], b.meshes[i]);
    if (a.polylines.size() != b.polylines.size()) report.add("polylines: " + std::to_string(a.polylines.size()) + " vs " + std::to_string(b.polylines.size()));
    else
        for (std::size_t i = 0; i < a.polylines.size(); ++i) {
            c.floats("polyline " + std::to_string(i) + ": points", a.polylines[i].points, b.polylines[i].points);
            c.color("polyline " + std::to_string(i) + ": color", a.polylines[i].color, b.polylines[i].color);
        }
    if (options.nodes) {
        if (a.nodes.size() != b.nodes.size()) report.add("nodes: " + std::to_string(a.nodes.size()) + " vs " + std::to_string(b.nodes.size()));
        else
            for (std::size_t i = 0; i < a.nodes.size(); ++i) c.node(i, a.nodes[i], b.nodes[i]);
    }
    if (options.messages) {
        if (a.warnings != b.warnings) report.add("warnings differ");
        if (a.notes != b.notes) report.add("notes differ");
    }
    return report.take();
}

}  // namespace cadcore
