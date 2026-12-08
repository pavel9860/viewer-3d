#include "formats/dxf/transform.hpp"

#include <cmath>

namespace cadcore::formats::autocad {

Matrix4 insert_matrix(const InsertPlacement& p, const Vec3& base, double col_off, double row_off) {
    const Ocs o(p.extrusion);
    const double r = p.rotation * kDeg, cr = std::cos(r), sr = std::sin(r);
    // local = Rz * (cell + S * (x - base)); world = OCS * (point + local)
    auto lin = [&](const Vec3& v) {  // Rz * S * v
        const double x = v.x * p.sx, y = v.y * p.sy;
        return Vec3{cr * x - sr * y, sr * x + cr * y, v.z * p.sz};
    };
    const Vec3 cell{cr * col_off - sr * row_off, sr * col_off + cr * row_off, 0};
    const Vec3 t = p.point + cell - lin(base);
    Matrix4 m{};
    const Vec3 cols[3] = {lin({1, 0, 0}), lin({0, 1, 0}), lin({0, 0, 1})};
    for (int c = 0; c < 3; ++c) {
        const Vec3 w = o.to_wcs(cols[c]);
        m[std::size_t(c * 4)] = w.x; m[std::size_t(c * 4 + 1)] = w.y; m[std::size_t(c * 4 + 2)] = w.z;
    }
    const Vec3 wt = o.to_wcs(t);
    m[12] = wt.x; m[13] = wt.y; m[14] = wt.z; m[15] = 1;
    return m;
}

bool decompose_insert(const Matrix4& m, InsertPlacement& out) {
    for (double v : m)
        if (!std::isfinite(v)) return false;
    if (m[3] != 0 || m[7] != 0 || m[11] != 0 || m[15] != 1) return false;
    const Vec3 c0{m[0], m[1], m[2]}, c1{m[4], m[5], m[6]}, c2{m[8], m[9], m[10]}, t{m[12], m[13], m[14]};
    InsertPlacement p;
    if (c2.x == 0 && c2.y == 0) {  // the extrusion is the z axis, a mirror in z is a negative scale
        if (c2.z == 0) return false;
        p.sz = c2.z;
    } else {
        p.sz = length(c2);
        p.extrusion = c2 * (1.0 / p.sz);
    }
    const Ocs o(p.extrusion);
    const double ux = dot(o.ax, c0), uy = dot(o.ay, c0), vx = dot(o.ax, c1), vy = dot(o.ay, c1);
    const double lu = std::hypot(ux, uy), lv = std::hypot(vx, vy);
    double th = 0;
    if (lu > 0) {  // first column = sx (cos, sin); a negative x scale keeps the angle within a quarter turn
        p.sx = lu;
        th = std::atan2(uy, ux);
        if (ux < 0) { p.sx = -lu; th = std::atan2(-uy, -ux); }
        p.sy = -vx * std::sin(th) + vy * std::cos(th);   // second column = sy (-sin, cos)
    } else if (lv > 0) {
        p.sx = 0;
        p.sy = lv;
        th = std::atan2(-vx, vy);
        if (vy < 0) { p.sy = -lv; th = std::atan2(vx, -vy); }
    }
    p.rotation = th == 0 ? 0.0 : th / kDeg;
    p.point = {dot(o.ax, t), dot(o.ay, t), dot(o.az, t)};
    const Matrix4 back = insert_matrix(p, {});
    for (std::size_t i = 0; i < 16; ++i)
        if (!(std::fabs(back[i] - m[i]) <= kInsertTolerance)) return false;
    out = p;
    return true;
}

}  // namespace cadcore::formats::autocad
