// Round-trip harness: encode a Scene, decode the files, compare. Independent of the encoder API:
// a Pair holds an EncodeFn (Scene -> files + reported losses), so the same runner drives the
// testgen writers (through their Model), the real encoders (encode_adapter.hpp) and the corpus.
//
// Properties checked per (pair, input), each reported with the stage that failed:
//   encode     the encoder throws nothing
//   losses     every loss the encoder reports matches one of the pair's declared losses
//   decode     decoding the written files throws nothing
//   preserved  decode(encode(x)) equals x with the reported losses applied (Pair::expected) under Pair::expect: what
//              the encoder reported as lost is exactly what may differ
//   stable     decode(encode(decode(encode(x)))) equals decode(encode(x)) exactly (no drift)
//   repeat     encoding the same scene twice gives identical bytes (no hidden state / timestamps)
//   threads    encoding with 1 thread and with 6 gives identical bytes
#pragma once

#include <functional>
#include <string>
#include <vector>

#include "cadcore/scene.hpp"
#include "core/scene_compare.hpp"
#include "testgen/testgen.hpp"

namespace testsupport::rt {

struct Encoded {
    cadcore::testgen::Files files;      // name -> bytes; the first is the main file
    std::vector<std::string> losses;    // what the encoder says it could not write
};
// threads: the worker count the encoder may use (0 = all cores); the output must not depend on it.
using EncodeFn = std::function<Encoded(const cadcore::Scene&, unsigned threads)>;

struct Pair {
    std::string name;                         // "ply-le", "gltf/embedded", ...
    EncodeFn encode;
    cadcore::compare::CompareOptions expect;                    // decode(encode(x)) vs x
    // The scene the decode must equal: the input with the losses the encoder reported (their Loss::feature keys) applied the
    // way the format forces them (loss_model.hpp); `problem` is set when a reported loss is not in the input or not known.
    // Empty = the input itself. `expect` then has no exemptions.
    std::function<cadcore::Scene(const cadcore::Scene& input, const std::vector<std::string>& features, std::string& problem)> expected;
    // Applied to both scenes before the `preserved` comparison (given the Loss::feature keys the encoder reported) (e.g. flatten: compare in world space
    // when the format may restructure the tree); empty = compare as decoded.
    std::function<cadcore::Scene(const cadcore::Scene&, const std::vector<std::string>& reported)> project;
    std::vector<std::string> allowed_losses;  // Loss::feature keys; empty = the encoder must report none
    bool check_stable = true;
    bool check_repeat = true;
    bool check_threads = true;
};

struct Outcome {
    std::string stage;                  // empty when ok, else the stage that failed
    std::string error;                  // exception text for encode/decode
    std::vector<cadcore::compare::Difference> diffs;      // for preserved/stable
    std::vector<std::string> losses;    // as reported by the encoder (also when ok)
    double encode_ms = 0, decode_ms = 0, compare_ms = 0;  // of the first cycle (profiling)
    bool ok() const { return stage.empty(); }
    std::string describe() const;       // one line: stage, error or first difference
};

Outcome run_pair(const Pair& pair, const cadcore::Scene& input, unsigned threads = 0);

// A named scene to cycle.
struct Input {
    std::string name;
    cadcore::Scene scene;
};

// The analytic scene of a testgen model: one mesh per body (groups = faces with their colours,
// kind from `solid`), one node per instance under the root.
cadcore::Scene scene_from_model(const cadcore::testgen::Model& model);

// CHECKs one pair on every input (CAPTURE d with names, a failing stage reports its first difference).
void check_pair(const Pair& pair, const std::vector<Input>& inputs);

}  // namespace testsupport::rt
