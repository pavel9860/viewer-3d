// Walking a decoded scene in world space.
#pragma once

#include <array>
#include <functional>

#include "cadcore/scene.hpp"

namespace cadcore {

Matrix4 multiply(const Matrix4& a, const Matrix4& b);

// True when the linear part of `m` has a negative determinant (a mirror): the triangles of a mesh under such a
// transform keep their outward side only when their winding is reversed, as glTF specifies.
bool mirrors(const Matrix4& m);

// The point xyz under `m`.
std::array<double, 3> apply(const Matrix4& m, const float* xyz);

// A normal under `m`: the inverse transpose of the linear part (the cofactor matrix over the determinant's sign),
// normalised; a zero-length result stays as computed. One matrix serves a whole mesh.
class NormalMap {
public:
    explicit NormalMap(const Matrix4& m);
    std::array<float, 3> operator()(const float* n) const;

private:
    double cof_[3][3];
    double sign_;
};

// Calls `visit(node, world)` for every node reached from the root, instances expanded
// (a node shared by several parents is visited once per path), parents before their children, children in order. A scene without nodes is
// treated as one root holding every mesh and polyline. Throws DecodeError(Malformed) when
// the tree is deeper than 512 (a cycle).
void for_each_node(const Scene& scene, const std::function<void(const Node&, const Matrix4&)>& visit);

}  // namespace cadcore
