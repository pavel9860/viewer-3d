"""Compare a kernel mesh with CATIA's stored tessellation of the same part, by area: in total, per normal direction,
and per connected patch of curved (non-axis-aligned) triangles. Indicators only (CATIA's tessellation is coarser and
not ground truth), but a patch whose kernel area exceeds the stored one while the volumes agree points at facets that
cut across their surface (Schwarz's lantern: how the curved-face bug of 2026-11-27 was found).

    python3 -I tools/mesh_area_compare.py KERNEL.stl STORED.ply [--patches N] [--bins N]

KERNEL.stl: `cgm IR --stl OUT.stl` (binary STL); STORED.ply: `cadcli ply PART OUT.ply` (binary little-endian PLY,
triangles; face colour properties allowed).
"""
import argparse
import collections
import math
import struct


def read_stl(path):
    b = open(path, "rb").read()
    n = struct.unpack_from("<I", b, 80)[0]
    return [tuple(struct.unpack_from("<9f", b, 84 + 50 * i + 12)[k:k + 3] for k in (0, 3, 6)) for i in range(n)]


def read_ply(path):
    b = open(path, "rb").read()
    end = b.index(b"end_header\n") + len(b"end_header\n")
    head = b[:end].decode()
    nv = int(head.split("element vertex ")[1].split()[0])
    nf = int(head.split("element face ")[1].split()[0])
    face_props = head.split("element face")[1]
    extra = 4 if "red" in face_props else 0
    verts = [struct.unpack_from("<3f", b, end + 12 * i) for i in range(nv)]
    o, tris = end + 12 * nv, []
    for _ in range(nf):
        k = b[o]
        idx = struct.unpack_from("<%di" % k, b, o + 1)
        o += 1 + 4 * k + extra
        tris.extend((verts[idx[0]], verts[idx[j]], verts[idx[j + 1]]) for j in range(1, k - 1))
    return tris


def area_normal(t):
    u = [t[1][i] - t[0][i] for i in range(3)]
    v = [t[2][i] - t[0][i] for i in range(3)]
    c = (u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0])
    a = 0.5 * math.sqrt(sum(x * x for x in c))
    return a, tuple(x / (2 * a) for x in c) if a > 0 else (0.0, 0.0, 0.0)


def by_normal(tris, bins):
    g = collections.Counter()
    for t in tris:
        a, n = area_normal(t)
        if a > 0:
            g[tuple(round(x * bins) / bins for x in n)] += a
    return g


def patches(tris, axis_tol=0.999):
    """connected components (shared rounded vertices) of triangles whose normal is not along an axis"""
    curved = [t for t in tris if area_normal(t)[0] > 0 and max(abs(x) for x in area_normal(t)[1]) < axis_tol]
    key = lambda p: tuple(round(c, 4) for c in p)
    parent = {}

    def find(x):
        while parent.setdefault(x, x) != x:
            parent[x] = parent[parent[x]]
            x = parent[x]
        return x

    for t in curved:
        r = find(key(t[0]))
        for p in t[1:]:
            parent[find(key(p))] = r
    groups = collections.defaultdict(list)
    for t in curved:
        groups[find(key(t[0]))].append(t)
    out = []
    for ts in groups.values():
        pts = [p for t in ts for p in t]
        lo = [min(p[i] for p in pts) for i in range(3)]
        hi = [max(p[i] for p in pts) for i in range(3)]
        out.append((sum(area_normal(t)[0] for t in ts), len(ts), lo, hi))
    return sorted(out, reverse=True)


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("kernel")
    ap.add_argument("stored")
    ap.add_argument("--patches", type=int, default=8)
    ap.add_argument("--bins", type=int, default=10)
    a = ap.parse_args()
    k, s = read_stl(a.kernel), read_ply(a.stored)
    ka, sa = sum(area_normal(t)[0] for t in k), sum(area_normal(t)[0] for t in s)
    print(f"triangles kernel {len(k)} stored {len(s)}; area kernel {ka:.6g} stored {sa:.6g} (ratio {ka / sa:.6f})")
    gk, gs = by_normal(k, a.bins), by_normal(s, a.bins)
    print("largest differences by normal direction (normal, kernel, stored):")
    for n in sorted(set(gk) | set(gs), key=lambda n: -abs(gk[n] - gs[n]))[:8]:
        print(f"  {n}  {gk[n]:.6g}  {gs[n]:.6g}")
    for name, tris in (("kernel", k), ("stored", s)):
        ps = patches(tris)
        print(f"{name}: {len(ps)} curved patches; largest (area, triangles, bbox):")
        for p in ps[:a.patches]:
            print("  %.6g %d %s %s" % (p[0], p[1], [round(x, 3) for x in p[2]], [round(x, 3) for x in p[3]]))


if __name__ == "__main__":
    main()
