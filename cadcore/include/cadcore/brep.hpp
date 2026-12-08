// Exact B-rep model. Implemented for CATIA CGM (v2: p-curves only); IR v3 (3D geometry) is a proposal that nothing reads or writes.
//
// Design note
//   * The model is the CGM IR (src/formats/catia/cgm_model.hpp, "CGMIR v2"; cgm::Ir is an alias of Model) plus the
//     additions of IR v3 (research/cgm/KERNEL_SPEC.md): vertex positions, 3D edge curves, optional
//     p-curves. cgm::Ir becomes an alias of brep::Model, so there is one model for every B-rep format
//     (CATIA CGM, STEP, IGES, OCCT BREP, SAT, Parasolid, 3DM ...) and for the encoders (STEP writer).
//   * Scenes carry what can be shown without a kernel (tessellations stored in the file, assembly
//     structure, colours, warnings). Exact geometry is a separate result: decode_brep(). A Scene whose
//     file also has B-rep content names it in Scene::notes ("exact B-rep: N faces in M bodies, see
//     decode_brep") instead of warning about a loss when the B-rep is available.
//   * binary form: encode() / decode_binary() are the CGMIR files the Rust kernel reads. Without 3D
//     geometry encode() writes exactly the v2 layout (version byte 2); with it, v3.
//   * Parametrizations are the file's own (the kernel evaluates them): kinds and parameter layouts are
//     those of KERNEL_SPEC.md and cgm_model.hpp. Decoders convert only what is exact (STEP cone and
//     cylinder parameters, conics to rational B-splines).
//   * Nothing is dropped silently: a face or body that cannot be built is listed in `skipped`; content
//     decoded with a part left undecoded is listed in `warnings`.
#pragma once

#include <cstdint>
#include <string>
#include <string_view>
#include <vector>

#include "cadcore/bytes.hpp"
#include "cadcore/decode.hpp"

namespace cadcore::brep {

inline constexpr std::uint32_t kNone = 0xffffffffu;  // no p-curve / no 3D curve

struct Surface { std::uint32_t kind = 0, id = 0; std::vector<double> p; };            // SurfaceKind layouts
struct PCurve { std::uint32_t kind = 0, surface = 0, id = 0; std::vector<double> p; };  // PCurveKind layouts
struct Curve3 { std::uint32_t kind = 0, id = 0; std::vector<double> p; };             // v3: Curve3Kind layouts
struct Vertex { double x = 0, y = 0, z = 0; };                                         // v3
struct Edge {
    std::uint32_t v0 = 0, v1 = 0, id = 0;
    std::uint32_t curve = kNone;  // v3: index into curves; kNone with v0 == v1: a degenerate (point) edge
    double t0 = 0, t1 = 0;        // v3: curve parameter range, from v0 to v1 when sense > 0
    std::int32_t sense = 1;       // v3: +1 the curve runs from v0 to v1, -1 it is reversed
    double tol = 0;               // stored tolerance (the TOLS section): the most a coedge's image may be off the shared edge; 0: none
};
struct Coedge { std::uint32_t pcurve = kNone, edge = 0; std::int32_t sense = 1; double t0 = 0, t1 = 0; };
struct Loop { std::uint32_t first = 0, count = 0; };
struct Face { std::uint32_t surface = 0; std::int32_t sense = 1; std::uint32_t first_loop = 0, loops = 0, id = 0; };
struct Shell { std::uint32_t id = 0; bool solid = false; std::vector<std::uint32_t> faces; std::vector<std::int32_t> senses; };
struct Body {
    std::uint32_t id = 0, flags = 0;
    std::vector<std::uint32_t> shells;
    std::int32_t node = -1;  // index into the Scene's nodes of the node that places this body (-1: root)
};
struct Skip { std::uint32_t id = 0, type = 0; std::string why; };                     // a face or shell left out
struct Warning { std::string why; std::uint32_t count = 0, first_id = 0; };           // decoded with a part undecoded

struct Model {
    using Surface = brep::Surface; using PCurve = brep::PCurve; using Curve3 = brep::Curve3; using Vertex = brep::Vertex;
    using Edge = brep::Edge; using Coedge = brep::Coedge; using Loop = brep::Loop; using Face = brep::Face;
    using Shell = brep::Shell; using Body = brep::Body; using Skip = brep::Skip; using Warning = brep::Warning;
    std::uint32_t version = 2;  // 2: p-curves only (CGM); 3: vertex positions, 3D edge curves
    std::vector<Surface> surfaces;
    std::vector<PCurve> pcurves;
    std::vector<Curve3> curves;
    std::vector<Vertex> vertices;  // v2: only vertices.size() is meaningful (positions are zero)
    std::vector<Edge> edges;
    std::vector<Coedge> coedges;
    std::vector<Loop> loops;
    std::vector<Face> faces;
    std::vector<Shell> shells;
    std::vector<Body> bodies;
    std::vector<Skip> skipped;
    std::vector<Warning> warnings;
    double unit_to_mm = 1.0;  // lengths in the model's own unit (not stored in the binary form)
};

// The CGMIR binary form, v2 (an optional trailing TOLS section holds the edges' tolerances). Not stored in it: Model::warnings, unit_to_mm, Body::node.
// encode throws EncodeError(Unsupported) for a model that needs v3 (3D geometry, edge curves, coedges without a p-curve)
// and EncodeError(InvalidScene) for an index that points outside its table.
std::vector<std::uint8_t> encode(const Model& model);
// Throws DecodeError: UnknownFormat (magic), Unsupported (v3 and later versions), Malformed / Truncated (the grammar, an index out of range, bytes after the last record).
Model decode_binary(ByteView bytes);

// Exact geometry of a file. Implemented: CATIA CATPart / CATProduct stores (CGMGeom) and .cgmir files. Not implemented: IGES,
// OCCT BREP, SAT, Parasolid, 3DM (DecodeError Unsupported). STEP is not here: the kernel reads it (kernel/brep).
// A CATIA store with no CGMGeom stream returns an empty model with a warning that says why; a file that is not a V5 store, a
// fixed-width stream and other unreadable input throw DecodeError. Faces the CGM decoder leaves out are in Model::skipped.
Model decode_brep(ByteView data, std::string_view filename, const DecodeOptions& options = {});

}  // namespace cadcore::brep
