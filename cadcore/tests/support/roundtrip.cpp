#include "support/roundtrip.hpp"

#include "cadcore/decode.hpp"
#include "cadcore/traverse.hpp"
#include "harness.hpp"
#include "support/fixtures.hpp"

namespace testsupport::rt {

using namespace cadcore;

std::string Outcome::describe() const {
    if (ok()) return "ok";
    std::string s = stage;
    if (!error.empty()) s += ": " + error;
    if (!diffs.empty()) s += ": " + to_string(diffs.front()) + (diffs.size() > 1 ? " (+" + std::to_string(diffs.size() - 1) + " more)" : "");
    return s;
}

namespace {

CompareOptions exact_options() {
    CompareOptions o;  // everything on, tolerance 0
    o.notes = MessageRule::Equal;
    return o;
}

bool same_bytes(const testgen::Files& a, const testgen::Files& b) { return a == b; }

}  // namespace

Outcome run_pair(const Pair& pair, const Scene& input, unsigned threads) {
    Outcome out;
    auto fail = [&](const char* stage, std::string error = {}, std::vector<Difference> diffs = {}) {
        out.stage = stage;
        out.error = std::move(error);
        out.diffs = std::move(diffs);
        return out;
    };
    Encoded enc;
    try {
        enc = pair.encode(input, threads);
    } catch (const std::exception& e) {
        return fail("encode", e.what());
    }
    out.losses = enc.losses;
    for (const std::string& loss : enc.losses) {
        bool allowed = false;
        for (const std::string& a : pair.allowed_losses) allowed |= loss.find(a) != std::string::npos;
        if (!allowed) return fail("losses", "undeclared loss reported: " + loss);
    }
    if (enc.files.empty()) return fail("encode", "no files written");
    Scene first;
    try {
        first = decode_files(enc.files, threads);
    } catch (const std::exception& e) {
        return fail("decode", e.what());
    }
    {
        auto d = pair.project ? differences(pair.project(input), pair.project(first), pair.expect) : differences(input, first, pair.expect);
        if (!d.empty()) return fail("preserved", {}, std::move(d));
    }
    if (pair.check_repeat) {
        Encoded again;
        try {
            again = pair.encode(input, threads);
        } catch (const std::exception& e) {
            return fail("repeat", e.what());
        }
        if (!same_bytes(enc.files, again.files)) return fail("repeat", "a second encode of the same scene gave different bytes");
    }
    if (pair.check_threads) {
        try {
            if (!same_bytes(pair.encode(input, 1).files, pair.encode(input, 6).files)) return fail("threads", "1 thread and 6 threads gave different bytes");
        } catch (const std::exception& e) {
            return fail("threads", e.what());
        }
    }
    if (pair.check_stable) {
        Scene second;
        try {
            second = decode_files(pair.encode(first, threads).files, threads);
        } catch (const std::exception& e) {
            return fail("stable", std::string("second cycle: ") + e.what());
        }
        if (auto d = differences(first, second, exact_options()); !d.empty()) return fail("stable", {}, std::move(d));
    }
    return out;
}

Scene scene_from_model(const testgen::Model& model) {
    Scene s;
    s.format = "model";
    for (const testgen::Body& b : model.bodies) {
        Mesh m;
        m.name = b.name;
        m.kind = b.solid ? BodyKind::Solid : BodyKind::Surface;
        for (const auto& p : b.points) m.positions.insert(m.positions.end(), p.begin(), p.end());
        for (const testgen::Face& f : b.faces) {
            const auto tris = testgen::triangulate(f);
            m.groups.push_back({std::uint32_t(m.indices.size() / 3), std::uint32_t(tris.size()), f.color});
            for (const auto& t : tris) m.indices.insert(m.indices.end(), t.begin(), t.end());
        }
        s.meshes.push_back(std::move(m));
    }
    s.nodes.emplace_back();
    s.nodes[0].name = model.name;
    std::vector<testgen::Instance> instances = model.instances;
    if (instances.empty())
        for (std::uint32_t i = 0; i < model.bodies.size(); ++i) instances.push_back({i, kIdentity});
    for (const testgen::Instance& in : instances) {
        Node n;
        n.transform = in.transform;
        n.meshes = {in.body};
        s.nodes[0].children.push_back(std::uint32_t(s.nodes.size()));
        s.nodes.push_back(std::move(n));
    }
    return s;
}

Scene flatten(const Scene& scene) {
    Scene out;
    out.format = "flat";
    out.unit_to_mm = scene.unit_to_mm;
    out.warnings = scene.warnings;
    out.notes = scene.notes;
    Mesh tris, pts;
    pts.topology = Topology::Points;
    for_each_node(scene, [&](const Node& n, const Matrix4& world) {
        for (std::uint32_t mi : n.meshes) {
            const Mesh& m = scene.meshes.at(mi);
            Mesh& dst = m.topology == Topology::Points ? pts : tris;
            const std::uint32_t base = std::uint32_t(dst.positions.size() / 3);
            for (std::size_t v = 0; v + 2 < m.positions.size(); v += 3) {
                const auto p = apply(world, &m.positions[v]);
                for (double c : p) dst.positions.push_back(float(c));
            }
            if (m.topology == Topology::Points) continue;
            for (std::size_t t = 0; t < m.triangle_count(); ++t) {
                const Color c = triangle_color(m, t);
                if (dst.groups.empty() || !(dst.groups.back().color == c))
                    dst.groups.push_back({std::uint32_t(dst.indices.size() / 3), 0, c});
                ++dst.groups.back().count;
                for (int k = 0; k < 3; ++k) dst.indices.push_back(base + m.indices[3 * t + std::size_t(k)]);
            }
        }
    });
    if (!tris.indices.empty()) out.meshes.push_back(std::move(tris));
    if (!pts.positions.empty()) out.meshes.push_back(std::move(pts));
    out.make_flat_root();
    return out;
}

void check_pair(const Pair& pair, const std::vector<Input>& inputs) {
    for (const Input& in : inputs) {
        CAPTURE(pair.name);
        CAPTURE(in.name);
        const Outcome o = run_pair(pair, in.scene);
        const std::string what = o.describe();
        CAPTURE(what);
        CHECK(o.ok());
    }
}

}  // namespace testsupport::rt
