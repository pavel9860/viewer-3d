"""Manifold reference runner (mesh kernel: polygonal primitives, booleans only).

Parallel switch: Manifold has no API for it; its TBB pool follows the process CPU affinity, so `set_threads(n)`
pins the process to n CPUs.  Primitives use a fixed segment count per circle chosen so the chord sagitta
r*(1-cos(pi/n)) <= 0.01 mm (sphere facets are larger than that sagitta at their centres; see vol_rel_err).
"""
import math, os
import manifold3d as mf
from harness import main, Unsupported

CHORD = 0.01
ROT = {"x": (0, 90, 0), "y": (-90, 0, 0), "z": (0, 0, 0)}


def segments(r):
    return max(8, math.ceil(math.pi / math.acos(1 - CHORD / r)))


class Manifold:
    PARALLEL_KINDS = {"prim", "bool", "plate", "tess_sphere"}

    def set_threads(self, n):
        cpus = sorted(os.sched_getaffinity(0))
        os.sched_setaffinity(0, set(cpus[:n]))

    def make(self, s):
        t = s[0]
        if t == "box":
            lo, hi = s[1], s[2]
            return mf.Manifold.cube(tuple(h - l for l, h in zip(lo, hi))).translate(lo)
        if t == "cyl":
            _, r, h, axis, at = s
            return mf.Manifold.cylinder(h, r, r, segments(r), True).rotate(ROT[axis]).translate(at)
        if t == "sphere":
            return mf.Manifold.sphere(s[1], segments(s[1]))
        if t == "cone":
            return mf.Manifold.cylinder(s[3], s[1], s[2], segments(max(s[1], s[2])))
        if t == "torus":
            R, r = s[1], s[2]
            return mf.CrossSection.circle(r, segments(r)).translate((R, 0)).revolve(segments(R + r))
        raise Unsupported(t)

    def boolean(self, op, a, b):
        return {"cut": a - b, "fuse": a + b, "common": a ^ b}[op]

    def cut_many(self, a, tools):
        return mf.Manifold.batch_boolean([a] + tools, mf.OpType.Subtract)

    def blend(self, *args):
        raise Unsupported("no fillet/chamfer (mesh kernel)")

    def import_step(self, path):
        raise Unsupported("no STEP import")

    def tessellate(self, *args):
        raise Unsupported("no analytic surfaces to tessellate")

    clean_mesh = mesh = tessellate

    def measure(self, m):
        return dict(volume=m.volume(), area=m.surface_area(), tris=m.num_tri(), valid=m.status() == mf.Error.NoError,
                    note="segments: chord<=0.01")

    def force(self, r):
        for m in (r if isinstance(r, list) else [r]):
            m.num_tri()


if __name__ == "__main__":
    main(Manifold, "manifold")
