// Round-trip harness: encode a Scene, decode the files, compare. Independent of the encoder API:
// a Pair holds an EncodeFn (Scene -> files + reported losses), so the same runner drives the
// testgen writers (through their Model), the real encoders (encode_adapter.hpp) and the corpus.
//
// Properties checked per (pair, input), each reported with the stage that failed:
//   encode     the encoder throws nothing
//   losses     every loss the encoder reports matches one of the pair's declared losses
//   decode     decoding the written files throws nothing
//   preserved  decode(encode(x)) equals x under Pair::expect (attributes switched off there are the
//              declared losses of the format; everything else must survive)
//   stable     decode(encode(decode(encode(x)))) equals decode(encode(x)) exactly (no drift)
//   repeat     encoding the same scene twice gives identical bytes (no hidden state / timestamps)
//   threads    encoding with 1 thread and with 6 gives identical bytes
#pragma once

#include <functional>
#include <string>
#include <vector>

#include "cadcore/scene.hpp"
#include "support/scene_compare.hpp"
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
    CompareOptions expect;                    // decode(encode(x)) vs x
    // Applied to both scenes before the `preserved` comparison (e.g. flatten: compare in world space
    // when the format may restructure the tree); empty = compare as decoded.
    std::function<cadcore::Scene(const cadcore::Scene&)> project;
    std::vector<std::string> allowed_losses;  // substrings; empty = the encoder must report none
    bool check_stable = true;
    bool check_repeat = true;
    bool check_threads = true;
};

struct Outcome {
    std::string stage;                  // empty when ok, else the stage that failed
    std::string error;                  // exception text for encode/decode
    std::vector<Difference> diffs;      // for preserved/stable
    std::vector<std::string> losses;    // as reported by the encoder (also when ok)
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

// The scene's triangles in world space as a single mesh (colour kept as groups), instances
// expanded: the form in which scenes with different trees are compared.
cadcore::Scene flatten(const cadcore::Scene& scene);

// CHECKs one pair on every input (CAPTURE d with names, a failing stage reports its first difference).
void check_pair(const Pair& pair, const std::vector<Input>& inputs);

}  // namespace testsupport::rt
