#include "support/roundtrip.hpp"

#include <chrono>

#include "cadcore/decode.hpp"
#include "harness.hpp"
#include "support/fixtures.hpp"

namespace testsupport::rt {

using namespace cadcore;
using namespace cadcore::compare;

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

double since(std::chrono::steady_clock::time_point& t) {
    const auto now = std::chrono::steady_clock::now();
    const double ms = std::chrono::duration<double, std::milli>(now - t).count();
    t = now;
    return ms;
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
    auto clock = std::chrono::steady_clock::now();
    try {
        enc = pair.encode(input, threads);
    } catch (const std::exception& e) {
        return fail("encode", e.what());
    }
    out.encode_ms = since(clock);
    out.losses = enc.losses;
    for (const std::string& loss : enc.losses) {
        bool allowed = false;
        for (const std::string& a : pair.allowed_losses) allowed |= loss.compare(0, loss.find(':'), a) == 0;  // the feature key, not the detail text
        if (!allowed) return fail("losses", "undeclared loss reported: " + loss);
    }
    if (enc.files.empty()) return fail("encode", "no files written");
    std::vector<std::string> features;
    for (const std::string& loss : enc.losses) features.push_back(loss.substr(0, loss.find(':')));
    Scene modelled;
    if (pair.expected) {
        std::string problem;
        modelled = pair.expected(input, features, problem);
        if (!problem.empty()) return fail("losses", problem);
    }
    const Scene& want = pair.expected ? modelled : input;
    Scene first;
    try {
        first = decode_files(enc.files, threads);
    } catch (const std::exception& e) {
        return fail("decode", e.what());
    }
    out.decode_ms = since(clock);
    {
        auto d = pair.project ? differences(pair.project(want, features), pair.project(first, features), pair.expect) : differences(want, first, pair.expect);
        out.compare_ms = since(clock);
        if (!d.empty()) return fail("preserved", {}, std::move(d));
    }
    modelled = Scene{};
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
            // the repeat above has already compared two encodes with this thread count
            if (threads != 1 && !same_bytes(enc.files, pair.encode(input, 1).files)) return fail("threads", "1 thread and the default gave different bytes");
            if (!same_bytes(enc.files, pair.encode(input, 6).files)) return fail("threads", "1 thread and 6 threads gave different bytes");
        } catch (const std::exception& e) {
            return fail("threads", e.what());
        }
    }
    enc.files.clear();
    if (pair.check_stable) {
        Scene second;
        try {
            second = decode_files(pair.encode(first, threads).files, threads);
        } catch (const std::exception& e) {
            return fail("stable", std::string("second cycle: ") + e.what());
        }
        CompareOptions same = exact_options();
        same.transform = pair.expect.transform;   // a format that stores a transform as angle and scales states the tolerance of rebuilding it
        same.mesh_names = pair.expect.mesh_names;  // a reader that names meshes after where it found them names them anew
        if (!pair.expect.mesh_names) {  // ... and its messages name those places (3DXML uvr: an empty representation's file)
            same.warnings = MessageRule::Ignore;
            if (first.warnings.size() != second.warnings.size())
                return fail("stable", std::to_string(first.warnings.size()) + " warnings vs " + std::to_string(second.warnings.size()));
        }
        if (!pair.expect.face_order) {   // a format that orders triangles itself (and shares vertices its way) reorders them again
            same.face_order = false;
            same.expand_vertices = true;
        }
        if (auto d = differences(first, second, same); !d.empty()) return fail("stable", {}, std::move(d));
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
