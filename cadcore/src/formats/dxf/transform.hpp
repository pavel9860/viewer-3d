// The placement of a block reference (INSERT) and its matrix.
//
// An INSERT places a block as OCS(210) * T(10) * Rz(50) * T(array cell) * S(41, 42, 43) * T(-block base) (DXF Reference, INSERT):
// a translation, a rotation about the extrusion axis, scale factors along the block's axes and an arbitrary-axis coordinate
// system. It cannot hold a general matrix: shears and non-orthogonal axes have no INSERT.
#pragma once

#include "cadcore/scene.hpp"
#include "formats/dxf/geometry.hpp"

namespace cadcore::formats::autocad {

struct InsertPlacement {
    Vec3 point;                   // 10, 20, 30 (in the OCS)
    double sx = 1, sy = 1, sz = 1;  // 41, 42, 43
    double rotation = 0;          // 50, degrees
    Vec3 extrusion{0, 0, 1};      // 210, 220, 230
};

// The matrix that maps block coordinates to the parent's; `cell` is the MINSERT offset (x, y in the rotated frame).
Matrix4 insert_matrix(const InsertPlacement& p, const Vec3& block_base, double col_off = 0, double row_off = 0);

// The placement whose matrix is `m` (block base at the origin), when there is one to within kInsertTolerance in every entry:
// a finite affine matrix whose columns are orthogonal and not all zero. Axis-aligned scales and translations come back exactly.
bool decompose_insert(const Matrix4& m, InsertPlacement& out);

// Float32 data (glTF quaternions, for one) gives rotation matrices whose columns are orthogonal to about 1e-7, so a matrix is taken for
// an INSERT's when it is within this of it in every entry (and read back as the INSERT's: the tolerance of the round trip).
constexpr double kInsertTolerance = 1e-6;

}  // namespace cadcore::formats::autocad
