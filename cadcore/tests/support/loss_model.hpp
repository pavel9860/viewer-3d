// What an encoder's loss report means, as a transformation of the source scene.
//
// A reported loss exempts exactly the content it names and nothing else: the scene a decode of the file must equal is
// the source with each reported loss applied the way the format forces it (STL keeps the first corner's normal of a
// facet, binary STL colours are 5 bits per channel and carry alpha only as the object colour, PLY splits polylines into
// edges, ...). The comparison of that scene with the decoded one has no exemptions. A report is also checked against the
// source: a loss the source does not contain, or a feature this model does not know for the format, is a problem.
#pragma once

#include <string>
#include <vector>

#include "cadcore/scene.hpp"

namespace testsupport::rt {

// `features` are the Loss::feature keys of the encode. `problem` is set (first problem only) when a reported loss is not
// present in `input`, or unknown for `encoder`.
cadcore::Scene apply_losses(const cadcore::Scene& input, const std::string& encoder, const std::string& variant,
                            const std::vector<std::string>& features, std::string& problem);

}  // namespace testsupport::rt
