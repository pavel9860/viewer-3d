// Internal control flow of a speculative parse: thrown where a record does not have the shape its
// reader expects, caught by the same reader a few frames up, which then reports the loss in its own
// words. It never leaves a decoder (errors that reach the caller are DecodeError, see error.hpp).
#pragma once

namespace cadcore {

struct ParseAbort {};

}  // namespace cadcore
