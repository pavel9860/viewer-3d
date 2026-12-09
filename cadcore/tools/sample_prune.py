#!/usr/bin/env python3
"""Reduce the sample corpus to files that differ in structure, version or type of content.

Own code, standard library only.  Run it isolated:

    python3 -I cadcore/tools/sample_prune.py --dry-run            # decide, print the summary, move nothing
    python3 -I cadcore/tools/sample_prune.py --apply              # move the redundant files
    python3 -I cadcore/tools/sample_prune.py --undo               # move every file back

Redundant files are MOVED (never deleted) to `samples/_redundant/<original relative path>`;
`samples/_redundant/MOVES.tsv` lists from, to, sha256, profile and the kept representative, and
`--undo` reads it.

Profile of a file = format + version/variant (from cadcore/tools/sample_table.py, imported, not
copied) + encoding (text/binary/compressed) + content features + size class:
  * formats cadcore decodes: the JSON of `cadcli info` (decoded or not, kind part/assembly/empty,
    instance and node classes, unit, warning classes, triangle decade) plus header-level features
    that `info` does not report (OBJ/PLY/glTF/3MF/DXF: normals, UVs, colours, materials, textures,
    extensions, entity types);
  * CATIA V5 containers: the stream-name set of `cadcli streams` (digits normalised);
  * STEP: schema + entity families (B-rep, tessellated, NURBS, analytic surfaces, assembly,
    colour, PMI, layers); IGES: exact entity-type set; DXF: version + entity-type set;
  * zip containers and OLE files: normalised member / directory names;
  * size class: log10 decades of the bytes (and of the triangles, when decoded).
Exact duplicates (same content) are always redundant.

Never moved: samples/catia (symbolic link, not walked), baselines/, generated/, dl-*/, _redundant/,
local/, private/ and whatever a symbolic link inside samples/ points to; files named in the repository (any text file of the repository and its other
worktrees names the file's relative path or its file name), in samples/local_tests.tsv or
samples/expectations.tsv (a directory there protects its whole tree); one file per content hash
listed in the bench baselines (key = `cadcli hash`); linked parts of CATIA products/drawings/
processes (names inside them, found beside or below their folder); metadata files (MANIFEST,
SOURCES, INVENTORY, REJECTED, README, LICENSE, COPYING, *.tsv, *.md).  Only files whose format is
recognised are ever moved; images, documents, buffers, textures and unknown files stay.

Sample bytes are untrusted: nothing is executed except `cadcli` (our own decoder, 60 s and 8 GB
per file), all reads are bounded.
"""
import argparse
import collections
import hashlib
import json
import multiprocessing
import os
import re
import resource
import shutil
import subprocess
import sys
import zipfile

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))  # -I drops the script folder
import sample_table as st  # noqa: E402  (format/version detection: one implementation)

SKIP_TOP = ("baselines", "generated", "_redundant", "local", "private")
SKIP_PREFIX = ("dl-",)
DECODED = {"CATIA V5 CATPart", "CATIA V5 CATProduct", "CATIA V5 CGR", "CATIA 3DXML", "AutoCAD DXF", "STL", "OBJ",
           "PLY", "OFF", "glTF", "Draco", "3MF"}
V5_LINKING = {"CATIA V5 CATProduct", "CATIA V5 CATDrawing", "CATIA V5 CATProcess", "CATIA V5 CATAnalysis"}
META_NAMES = {"manifest.md", "sources.tsv", "inventory.tsv", "rejected.tsv", "expectations.tsv", "local_tests.tsv"}
META_PREFIX = ("readme", "licen", "copying", "notice", "authors")
TEXT_EXT = {".rs", ".cpp", ".hpp", ".h", ".c", ".cc", ".py", ".sh", ".js", ".mjs", ".md", ".tsv", ".json", ".txt", ".toml",
            ".cmake", ".html", ".yml", ".yaml", ".csv", ".hook", ""}
CAD_TIMEOUT = 60
MEM = 8 << 30
TEXT_CAP = 32 << 20


# --------------------------------------------------------------------------------------------
# Features
# --------------------------------------------------------------------------------------------
def decade(n):
    return "0" if n <= 0 else str(len(str(int(n))) - 1)


def norm_name(s):
    """A container/stream name without its instance-specific parts (counters, GUID fragments)."""
    s = re.sub(r"[0-9a-fA-F]{4,}", "#", s)
    s = re.sub(r"\d+", "#", s)
    return re.sub(r"#(?:[_\-.]?#)+", "#", s)


def short(items, tag):
    """A feature set as one token: the names when short, count and hash when long."""
    items = sorted(set(items))
    s = ",".join(items)
    if len(s) <= 120:
        return "%s=%s" % (tag, s)
    return "%s=%d#%s" % (tag, len(items), hashlib.sha1(s.encode("utf-8", "replace")).hexdigest()[:8])


def encoding(head, variant):
    if variant.endswith("gzip") or head[:2] == b"\x1f\x8b" or head[:2] == b"PK":
        return "compressed"
    h = head[:4096]
    if b"\0" in h:
        return "binary"
    bad = sum(1 for c in h if c < 9 or (13 < c < 32))
    return "binary" if h and bad * 10 > len(h) else "text"


def read_text(path, cap=TEXT_CAP):
    with open(path, "rb") as f:
        b = f.read(cap)
    if b[:2] == b"\x1f\x8b":
        import zlib
        try:
            b = zlib.decompressobj(31).decompress(b, cap)
        except Exception:
            pass
    return st.text_of(b)


STEP_FAMILIES = [
    ("brep", lambda n: n in ("MANIFOLD_SOLID_BREP", "BREP_WITH_VOIDS", "ADVANCED_BREP_SHAPE_REPRESENTATION")),
    ("faceted", lambda n: n.startswith("FACETED_BREP")),
    ("shellmodel", lambda n: n in ("SHELL_BASED_SURFACE_MODEL", "GEOMETRIC_CURVE_SET", "OPEN_SHELL", "CLOSED_SHELL",
                                  "GEOMETRICALLY_BOUNDED_SURFACE_SHAPE_REPRESENTATION",
                                  "GEOMETRICALLY_BOUNDED_WIREFRAME_SHAPE_REPRESENTATION")),
    ("tess", lambda n: n.startswith("TESSELLATED") or n.startswith("TRIANGULATED")),
    ("nurbs", lambda n: "B_SPLINE" in n),
    ("analytic", lambda n: n in ("PLANE", "CYLINDRICAL_SURFACE", "CONICAL_SURFACE", "SPHERICAL_SURFACE", "TOROIDAL_SURFACE")),
    ("swept", lambda n: n in ("SURFACE_OF_REVOLUTION", "SURFACE_OF_LINEAR_EXTRUSION", "OFFSET_SURFACE", "SWEPT_SURFACE")),
    ("assembly", lambda n: n.startswith("NEXT_ASSEMBLY_USAGE") or n == "MAPPED_ITEM" or n == "ITEM_DEFINED_TRANSFORMATION"),
    ("colour", lambda n: n in ("COLOUR_RGB", "STYLED_ITEM", "SURFACE_STYLE_USAGE", "OVER_RIDING_STYLED_ITEM")),
    ("pmi", lambda n: n.startswith("GEOMETRIC_TOLERANCE") or n.startswith("DIMENSIONAL_") or n.startswith("ANNOTATION")
     or n in ("DRAUGHTING_CALLOUT", "DATUM", "DATUM_FEATURE", "SHAPE_ASPECT")),
    ("layers", lambda n: n.startswith("PRESENTATION_LAYER")),
    ("material", lambda n: "MATERIAL" in n or n == "PROPERTY_DEFINITION_REPRESENTATION"),
]


def step_features(path, size):
    t = read_text(path)
    m = re.search(r"FILE_SCHEMA\s*\(\s*\(\s*'([^']*)'", t)
    parts = ["schema=" + (m.group(1).split("{")[0].strip() if m else "?")]
    names = set(re.findall(r"(?<![A-Za-z0-9_'])([A-Z][A-Z0-9_]{2,})\s*\(", t))
    fams = [f for f, p in STEP_FAMILIES if any(p(n) for n in names)]
    parts.append("fam=" + ",".join(fams))
    parts.append("products=" + decade(len(re.findall(r"\bPRODUCT\s*\(", t))))
    return parts


IGES_GROUPS = {"curve": (100, 102, 104, 106, 110, 112, 126), "surface": (108, 114, 118, 120, 122, 128, 140, 141, 142, 143, 144),
               "brep": (186, 190, 192, 194, 196, 198, 502, 504, 508, 510, 514)}


def iges_features(path, size):
    t = read_text(path)
    types = set()
    for line in t.splitlines():
        if len(line) >= 73 and line[72] == "D":
            f = line[:8].strip()
            if f.isdigit():
                types.add(int(f))
    return [short([str(x) for x in sorted(types)], "types")]


def dxf_features(path, size):
    with open(path, "rb") as f:
        head = f.read(32)
    if head.startswith(b"AutoCAD Binary DXF"):
        return ["dxfbin"]
    t = read_text(path)
    ents = set()
    for sec in re.finditer(r"(?m)^\s*0\r?\n\s*SECTION\r?\n\s*2\r?\n\s*(ENTITIES|BLOCKS)\r?\n(.*?)^\s*0\r?\n\s*ENDSEC", t, re.S):
        ents.update(re.findall(r"(?m)^\s*0\r?\n\s*([A-Z][A-Z0-9_]*)\r?$", sec.group(2)))
    ents -= {"BLOCK", "ENDBLK", "SEQEND"}
    return [short(ents, "ents")]


def obj_features(path, size):
    t = read_text(path)
    kinds = set(re.findall(r"(?m)^[ \t]*(v|vt|vn|vp|f|l|p|g|o|s|usemtl|mtllib|cstype|curv|curv2|surf|deg|bmat|trim|hole|scrv|sp|lod|shadow_obj|trace_obj|ctech|stech)\b", t))
    parts = [short(kinds, "stmts")]
    m = re.search(r"(?m)^f[ \t]+(\S+)", t)
    if m:
        parts.append("fstyle=" + re.sub(r"\d+", "i", m.group(1)))
    m = re.search(r"(?m)^v[ \t]+(\S+[ \t]+\S+[ \t]+\S+(?:[ \t]+\S+)*)", t)
    if m:
        parts.append("vfields=%d" % len(m.group(1).split()))
    return parts


def ply_features(path, size):
    with open(path, "rb") as f:
        h = f.read(1 << 16)
    t = h.decode("latin-1")
    end = t.find("end_header")
    t = t[:end] if end >= 0 else t
    els, cur = [], None
    for ln in t.splitlines():
        w = ln.split()
        if not w:
            continue
        if w[0] == "element" and len(w) >= 2:
            cur = w[1]
        elif w[0] == "property" and cur:
            els.append("%s.%s" % (cur, w[-1]))
    return [short(els, "props")]


def gltf_doc(path):
    with open(path, "rb") as f:
        b = f.read(64 << 20)
    if b[:4] == b"glTF":
        import struct
        n = struct.unpack_from("<I", b, 12)[0]
        b = b[20:20 + n]
    return json.loads(b.decode("utf-8", "replace"))


def gltf_features(path, size):
    d = gltf_doc(path)
    if not isinstance(d, dict):
        return []
    parts = []
    parts.append(short([k for k in ("meshes", "materials", "textures", "images", "animations", "skins", "cameras", "samplers",
                                    "scenes", "buffers") if d.get(k)], "has"))
    parts.append(short(d.get("extensionsUsed", []) if isinstance(d.get("extensionsUsed"), list) else [], "ext"))
    attrs, modes, morph, idx, sparse = set(), set(), False, False, False
    for m in d.get("meshes", []) if isinstance(d.get("meshes"), list) else []:
        for p in m.get("primitives", []) if isinstance(m, dict) else []:
            if not isinstance(p, dict):
                continue
            attrs.update(re.sub(r"\d+$", "n", a) for a in (p.get("attributes") or {}))
            modes.add(str(p.get("mode", 4)))
            morph = morph or bool(p.get("targets"))
            idx = idx or "indices" in p
    for a in d.get("accessors", []) if isinstance(d.get("accessors"), list) else []:
        sparse = sparse or (isinstance(a, dict) and "sparse" in a)
    parts += [short(attrs, "attr"), short(modes, "mode"), "morph=%d" % morph, "idx=%d" % idx, "sparse=%d" % sparse]
    bufs = d.get("buffers", []) if isinstance(d.get("buffers"), list) else []
    parts.append("buf=" + ",".join(sorted({("data" if str(b.get("uri", "")).startswith("data:") else "ext" if "uri" in b else "glb")
                                           for b in bufs if isinstance(b, dict)})))
    return parts


def zip_features(path, size, model_tags=False):
    parts = []
    with zipfile.ZipFile(path) as z:
        names = [i.filename for i in z.infolist()]
        parts.append(short({norm_name(n.lower()) for n in names}, "members"))
        if model_tags:
            for n in names:
                if n.lower().endswith(".model") and z.getinfo(n).file_size < (8 << 20):
                    x = z.read(n).decode("utf-8", "replace")
                    parts.append(short(set(re.findall(r"<(?:[\w.-]+:)?([A-Za-z_][\w.-]*)", x)), "tags"))
                    break
    return parts


def ole_features(path, size):
    return [short({norm_name(n) for n in st.Ole(path).names()}, "streams")]


def v5_streams(cadcli, path):
    try:
        out = subprocess.run([cadcli, "streams", path], capture_output=True, text=True, timeout=CAD_TIMEOUT,
                             preexec_fn=limit).stdout
    except subprocess.TimeoutExpired:
        return ["streams=timeout"]
    names = set()
    for ln in out.splitlines()[1:]:
        m = re.match(r"\s+(.*?)\s+id \d+ size", ln)
        if m:
            names.add(norm_name(m.group(1)))
    return [short(names, "streams"), "nstreams=" + decade(len(out.splitlines()) - 1)]


def limit():
    resource.setrlimit(resource.RLIMIT_AS, (MEM, MEM))


def warn_class(w):
    w = re.sub(r"0x[0-9a-fA-F]+", "X", w)
    w = re.sub(r"\d+(\.\d+)?", "#", w)
    return w[:48]


def info_features(cadcli, path):
    try:
        p = subprocess.run([cadcli, "info", path], capture_output=True, text=True, timeout=CAD_TIMEOUT, preexec_fn=limit)
    except subprocess.TimeoutExpired:
        return ["info=timeout"], 0
    line = p.stdout.strip().splitlines()[-1] if p.stdout.strip() else ""
    try:
        j = json.loads(line)
    except ValueError:
        return ["info=crash%d" % p.returncode], 0
    if "error" in j:
        return ["info=error:" + warn_class(j["error"])], 0
    tri, inst, nodes, meshes = j.get("triangles", 0), j.get("instances", 0), j.get("nodes", 0), j.get("meshes", 0)
    kind = "empty" if meshes == 0 and tri == 0 else "assembly" if inst > 1 else "part"
    parts = ["kind=" + kind, "tri=" + decade(tri), "meshes=" + decade(meshes), "nodes=" + decade(nodes),
             "inst=" + decade(inst), "unit=%g" % j.get("unit_to_mm", 0), short({warn_class(w) for w in j.get("warnings", [])}, "warn")]
    return parts, tri


def features(args):
    """-> (relpath, encoding, [feature tokens], triangles)"""
    cadcli, rel, path, fmt, variant, size = args
    try:
        with open(path, "rb") as f:
            head = f.read(1 << 16)
    except OSError:
        return rel, "?", ["unreadable"], 0
    parts, tri = [], 0
    try:
        if fmt in DECODED:
            parts, tri = info_features(cadcli, path)
        if fmt.startswith("CATIA V5"):
            parts += v5_streams(cadcli, path)
        elif fmt == "STEP (ISO 10303-21)":
            parts += step_features(path, size)
        elif fmt == "IGES":
            parts += iges_features(path, size)
        elif fmt == "AutoCAD DXF":
            parts += dxf_features(path, size)
        elif fmt == "OBJ":
            parts += obj_features(path, size)
        elif fmt == "PLY":
            parts += ply_features(path, size)
        elif fmt == "glTF":
            parts += gltf_features(path, size)
        elif fmt in ("3MF", "CATIA 3DXML", "FreeCAD FCStd", "Fusion 360"):
            parts += zip_features(path, size, model_tags=(fmt == "3MF"))
        elif fmt in ("SolidWorks", "Siemens NX PRT", "Autodesk Inventor", "Solid Edge"):
            if head.startswith(b"\xd0\xcf\x11\xe0"):
                parts += ole_features(path, size)
    except Exception as e:  # a parser problem must not stop the walk: the class is part of the profile
        parts.append("featerr=" + type(e).__name__)
    parts.append("size=" + decade(size))
    return rel, encoding(head, variant), parts, tri


# --------------------------------------------------------------------------------------------
# Walk, protection
# --------------------------------------------------------------------------------------------
def walk(samples):
    for dp, dn, fn in os.walk(samples, followlinks=False):
        rel = os.path.relpath(dp, samples)
        top = rel.split(os.sep)[0]
        if rel == ".":
            dn[:] = sorted(d for d in dn if d not in SKIP_TOP and not d.startswith(SKIP_PREFIX)
                           and not os.path.islink(os.path.join(dp, d)))
        else:
            dn[:] = sorted(d for d in dn if d != ".git" and not os.path.islink(os.path.join(dp, d)))
        for f in sorted(fn):
            p = os.path.join(dp, f)
            if os.path.islink(p) or not os.path.isfile(p):
                continue
            yield os.path.relpath(p, samples)


def symlink_targets(samples):
    """Relative paths of the files and folders inside samples/ that a symbolic link points to (e.g. private/ -> user-archives/)."""
    out = set()
    real = os.path.realpath(samples)
    for dp, dn, fn in os.walk(samples, followlinks=False):
        for n in list(dn) + list(fn):
            p = os.path.join(dp, n)
            if os.path.islink(p):
                t = os.path.realpath(p)
                if t.startswith(real + os.sep):
                    out.add(os.path.relpath(t, real))
        dn[:] = [d for d in dn if not os.path.islink(os.path.join(dp, d))]
    return out


def classify_one(item):
    rel, path = item
    r = st.classify((path, "samples"))
    return rel, r[2], r[3], r[5], r[6], r[7]


LICENCE_RANK = [("nist", 0), ("cadmpeg-corpus", 0), ("draco-testdata", 1), ("assimp", 1), ("online3dviewer", 1), ("3mf-samples", 1),
                ("ezdxf", 1), ("openskp", 1), ("glTF-Sample-Assets".lower(), 2), ("occt", 2), ("examples", 2), ("libredwg", 3),
                ("caa", 4), ("user-archives", 4)]


def licence_rank(rel, github_lic):
    parts = rel.split(os.sep)
    top = parts[0].lower()
    if top == "github" and len(parts) > 2:
        lic = github_lic.get((parts[1], parts[2]), "none").lower()
        if any(k in lic for k in ("cc0", "unlicense", "public")):
            return 0
        if any(k in lic for k in ("mit", "bsd", "apache", "isc", "zlib")):
            return 1
        if any(k in lic for k in ("cc-by", "lgpl", "mpl", "cc by")):
            return 2
        if "gpl" in lic:
            return 3
        return 4
    for k, r in LICENCE_RANK:
        if top == k:
            return r
    return 4


def github_licences(samples):
    """{(format folder, repo folder): licence} from github/SOURCES.tsv"""
    out = {}
    try:
        with open(os.path.join(samples, "github", "SOURCES.tsv"), encoding="utf-8", errors="replace") as f:
            for ln in f:
                if ln.startswith("#"):
                    continue
                c = ln.rstrip("\n").split("\t")
                if len(c) >= 4:
                    out[(c[0], c[1].replace("/", "__"))] = c[3]
    except OSError:
        pass
    return out


TOKEN = re.compile(r"[A-Za-z0-9_.\-+@#%&~]+")
PATHTOK = re.compile(r"[A-Za-z0-9_.\-+@#%&~/]*/[A-Za-z0-9_.\-+@#%&~/]+")


def repo_roots(root):
    roots = {os.path.realpath(root)}
    try:
        out = subprocess.run(["git", "-C", root, "worktree", "list", "--porcelain"], capture_output=True, text=True, timeout=30).stdout
        roots.update(os.path.realpath(ln[9:]) for ln in out.splitlines() if ln.startswith("worktree "))
    except Exception:
        pass
    return sorted(roots)


def repo_texts(root, samples, ignore=()):
    """Text of the repository files (all worktrees), samples/local_tests.tsv, expectations.tsv, local/*."""
    texts = []
    for r in repo_roots(root):
        try:
            out = subprocess.run(["git", "-C", r, "ls-files", "-z", "--cached", "--others", "--exclude-standard"],
                                 capture_output=True, timeout=120).stdout.decode("utf-8", "replace")
        except Exception:
            continue
        for rel in out.split("\0"):
            if not rel or rel.startswith(("samples/", "build", ".claude/")) or "/target/" in rel or "/node_modules/" in rel:
                continue
            if os.path.splitext(rel)[1].lower() not in TEXT_EXT:
                continue
            p = os.path.join(r, rel)
            try:
                if os.path.islink(p) or os.path.getsize(p) > (8 << 20):
                    continue
                with open(p, "rb") as f:
                    b = f.read()
                if b"\0" in b[:4096]:
                    continue
                texts.append((rel, b.decode("utf-8", "replace")))
            except OSError:
                pass
    for rel in ("local_tests.tsv", "expectations.tsv"):
        try:
            with open(os.path.join(samples, rel), encoding="utf-8", errors="replace") as f:
                texts.append(("samples/" + rel, f.read()))
        except OSError:
            pass
    d = os.path.join(samples, "local")
    if os.path.isdir(d):
        for fn in sorted(os.listdir(d)):
            try:
                with open(os.path.join(d, fn), encoding="utf-8", errors="replace") as f:
                    texts.append(("samples/local/" + fn, f.read()))
            except OSError:
                pass
    return texts


def tsv_paths(samples):
    """Relative paths named in local_tests.tsv (2nd column) and expectations.tsv (1st column)."""
    out = set()
    for rel, col in (("local_tests.tsv", 1), ("expectations.tsv", 0)):
        try:
            with open(os.path.join(samples, rel), encoding="utf-8", errors="replace") as f:
                for ln in f:
                    if ln.startswith("#") or not ln.strip():
                        continue
                    c = ln.rstrip("\n").split("\t")
                    if len(c) > col:
                        out.add(c[col])
        except OSError:
            pass
    return out


def reference_sets(root, samples, ignore=()):
    texts = [t for t in repo_texts(root, samples) if t[0] not in ignore]
    tokens, paths = set(), set()
    for _, t in texts:
        tokens.update(TOKEN.findall(t))
        for p in PATHTOK.findall(t):
            paths.add(p)
            for pre in ("samples/", "./", "../samples/"):
                if p.startswith(pre):
                    paths.add(p[len(pre):])
    blob = "\n".join(t for rel, t in texts if os.path.basename(rel) != "sample_prune.py")
    return tokens, paths, blob


def v5_links(path):
    """Lower-case file names of CATIA files named inside a product/drawing/process (ASCII and UTF-16LE)."""
    try:
        with open(path, "rb") as f:
            b = f.read(16 << 20)
    except OSError:
        return set()
    ext = r"(?:catpart|catproduct|cgr|catdrawing|catprocess|catmaterial|catanalysis|3dxml)"
    out = set()
    for m in re.finditer(rb"([\w .\-()+]{1,200}\." + ext.encode() + rb")(?![\w])", b, re.I):
        out.add(os.path.basename(m.group(1).decode("latin-1").replace("\\", "/")).lower().strip())
    u = b.decode("utf-16-le", "ignore") if len(b) else ""
    for m in re.finditer(r"([\w .\-()+]{1,200}\." + ext + r")(?![\w])", u, re.I):
        out.add(os.path.basename(m.group(1).replace("\\", "/")).lower().strip())
    return out


def bench_hashes(root, samples):
    out = set()
    for p in (os.path.join(root, "cadcore", "tests", "fixtures", "bench_baseline.tsv"), os.path.join(samples, "local", "bench_baseline.tsv")):
        try:
            with open(p, encoding="utf-8", errors="replace") as f:
                for ln in f:
                    if ln.startswith("#") or not ln.strip():
                        continue
                    c = ln.split("\t")
                    if len(c) >= 2 and c[1].strip().isdigit():
                        out.add((c[0].strip(), int(c[1])))
        except OSError:
            pass
    return out


def content_keys(cadcli, items):
    """{rel: key} by `cadcli hash`, in batches."""
    out = {}
    for i in range(0, len(items), 100):
        chunk = items[i:i + 100]
        try:
            r = subprocess.run([cadcli, "hash"] + [p for _, p in chunk], capture_output=True, text=True, timeout=600, preexec_fn=limit)
        except subprocess.TimeoutExpired:
            continue
        paths = {p: rel for rel, p in chunk}
        for ln in r.stdout.splitlines():
            k, _, p = ln.partition("\t")
            if p in paths:
                out[paths[p]] = k
    return out


def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        while True:
            b = f.read(1 << 22)
            if not b:
                return h.hexdigest()
            h.update(b)


# --------------------------------------------------------------------------------------------
def undo(samples):
    mv = os.path.join(samples, "_redundant", "MOVES.tsv")
    if not os.path.isfile(mv):
        sys.exit("no %s" % mv)
    n = 0
    with open(mv, encoding="utf-8") as f:
        for ln in f:
            row = ln.rstrip("\n").split("\t")
            if not ln.strip() or ln.startswith("#"):
                continue
            src, dst = os.path.join(samples, row[1]), os.path.join(samples, row[0])
            if not os.path.exists(src):
                print("missing:", row[1])
                continue
            if os.path.exists(dst):
                print("exists, not overwritten:", row[0])
                continue
            os.makedirs(os.path.dirname(dst), exist_ok=True)
            shutil.move(src, dst)
            n += 1
    os.rename(mv, os.path.join(samples, "_redundant", "MOVES.undone.tsv"))
    for dp, dn, fn in os.walk(os.path.join(samples, "_redundant"), topdown=False):
        if not os.listdir(dp) and dp != os.path.join(samples, "_redundant"):
            os.rmdir(dp)
    print("moved back %d files; the list is now _redundant/MOVES.undone.tsv" % n)


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    g = ap.add_mutually_exclusive_group(required=True)
    g.add_argument("--dry-run", action="store_true", help="decide and print the summary, move nothing")
    g.add_argument("--apply", action="store_true", help="move the redundant files to samples/_redundant")
    g.add_argument("--undo", action="store_true", help="move every moved file back (reads _redundant/MOVES.tsv)")
    ap.add_argument("--samples", help="samples folder (default: samples/ of the repository or its main checkout)")
    ap.add_argument("--cadcli", help="path of cadcli (default: build/cadcli of the repository)")
    ap.add_argument("--cache", help="JSON file caching the per-file classification and features between runs")
    ap.add_argument("--ignore-ref", action="append", default=[], metavar="REL",
                    help="a text file (path relative to samples/) whose mentions do NOT protect files")
    ap.add_argument("--report", help="write one line per file (path, profile, decision) here")
    ap.add_argument("-j", "--jobs", type=int, default=4)
    a = ap.parse_args()
    root = st.repo_root()
    samples = os.path.abspath(a.samples or st.find_samples(root) or "")
    if not os.path.isdir(samples):
        sys.exit("no samples folder")
    if a.undo:
        return undo(samples)
    cadcli = a.cadcli or os.path.join(root, "build", "cadcli")
    if not os.access(cadcli, os.X_OK):
        sys.exit("cadcli not built: %s (cmake -S cadcore -B build -DCMAKE_BUILD_TYPE=Release && cmake --build build -j4)" % cadcli)
    resource.setrlimit(resource.RLIMIT_AS, (MEM, MEM))
    jobs = max(1, min(a.jobs, 4))

    rels = list(walk(samples))
    cache = {}
    if a.cache and os.path.isfile(a.cache):
        with open(a.cache) as f:
            cache = json.load(f)
    stat = {r: os.stat(os.path.join(samples, r)) for r in rels}
    sig = lambda r: [stat[r].st_size, int(stat[r].st_mtime)]
    todo = [r for r in rels if r not in cache or cache[r]["sig"] != sig(r)]
    print("%d files walked, %d to classify" % (len(rels), len(todo)), file=sys.stderr)
    with multiprocessing.Pool(jobs) as pool:
        for rel, fmt, var, dig, size, ext in pool.imap_unordered(classify_one, [(r, os.path.join(samples, r)) for r in todo], 16):
            cache[rel] = {"sig": sig(rel), "fmt": fmt, "var": var, "dig": dig, "size": size, "ext": ext}
        ftodo = [r for r in todo if not cache[r]["fmt"].startswith("(")]
        args = [(cadcli, r, os.path.join(samples, r), cache[r]["fmt"], cache[r]["var"], cache[r]["size"]) for r in ftodo]
        for rel, enc, parts, tri in pool.imap_unordered(features, args, 4):
            cache[rel].update(enc=enc, parts=parts, tri=tri)
    if a.cache:
        with open(a.cache, "w") as f:
            json.dump(cache, f)

    # --- protection -------------------------------------------------------------------------
    prot = {}  # rel -> reason
    recog = [r for r in rels if not cache[r]["fmt"].startswith("(")]
    gh = github_licences(samples)
    tokens, paths, blob = reference_sets(root, samples, tuple("samples/" + x for x in a.ignore_ref))
    named = tsv_paths(samples)
    for r in rels:
        base = os.path.basename(r)
        low = base.lower()
        if low in META_NAMES or low.startswith(META_PREFIX):
            prot[r] = "metadata"
    tree_refs = [p for p in named if os.path.isdir(os.path.join(samples, p))]
    links = symlink_targets(samples)
    for r in recog:
        if r in prot:
            continue
        base = os.path.basename(r)
        if r in named or r in paths:
            prot[r] = "path referenced"
        elif any(r.startswith(d.rstrip("/") + "/") for d in tree_refs):
            prot[r] = "folder referenced"
        elif r in links or any(r.startswith(d + "/") for d in links):
            prot[r] = "symlink target"
        elif (base in tokens) if TOKEN.fullmatch(base) else (base in blob):
            prot[r] = "name referenced"
    # linked parts of products / drawings / processes
    link_dirs = collections.defaultdict(set)
    for r in recog:
        if cache[r]["fmt"] in V5_LINKING:
            d = os.path.dirname(os.path.dirname(r)) or "."
            link_dirs[d] |= v5_links(os.path.join(samples, r))
    by_dir_names = collections.defaultdict(list)
    for r in recog:
        by_dir_names[os.path.basename(r).lower()].append(r)
    for d, names in link_dirs.items():
        for n in names:
            for r in by_dir_names.get(n, ()):
                if r not in prot and (d == "." or r.startswith(d + "/")):
                    prot[r] = "linked by a CATIA product"
    # bench baseline: one file per listed content key
    bench = bench_hashes(root, samples)
    bsizes = {s for _, s in bench}
    cand = [(r, os.path.join(samples, r)) for r in recog if cache[r]["size"] in bsizes]
    keys = content_keys(cadcli, cand)
    bench_groups = collections.defaultdict(list)
    for r, k in keys.items():
        if (k, cache[r]["size"]) in bench:
            bench_groups[k].append(r)

    # --- profiles ---------------------------------------------------------------------------
    def profile(r):
        c = cache[r]
        return " | ".join([c["fmt"], c["var"], c.get("enc", "?")] + c.get("parts", []))

    prof = {r: profile(r) for r in recog}
    rank = lambda r: (licence_rank(r, gh), r)

    def pick(rs):
        return sorted(rs, key=lambda r: (cache[r]["size"], licence_rank(r, gh), r))[0]

    for k, rs in bench_groups.items():
        if not any(r in prot for r in rs):
            prot[pick(rs)] = "bench baseline content"
    groups = collections.defaultdict(list)
    for r in recog:
        groups[prof[r]].append(r)
    keep, move, rep = set(), {}, {}
    for p, rs in groups.items():
        kept = [r for r in rs if r in prot] or [pick(rs)]
        keep.update(kept)
        for r in rs:
            if r not in keep:
                rep[r] = kept[0]
    # exact duplicates: one copy per content stays, whichever profile it is in
    dig = collections.defaultdict(list)
    for r in recog:
        dig[cache[r]["dig"]].append(r)
    for d, rs in dig.items():
        kept = [r for r in rs if r in keep]
        if len(rs) > 1 and len(kept) > 1:
            pk = [r for r in kept if r in prot]
            head = pk[0] if pk else pick(kept)
            for r in kept:
                if r not in prot and r != head and sum(1 for q in groups[prof[r]] if q in keep) > 1:
                    keep.discard(r)
                    rep[r] = head
    move = {r: rep[r] for r in recog if r not in keep}
    for r in keep:
        assert r in recog

    # --- sanity -----------------------------------------------------------------------------
    fv_before = collections.Counter((cache[r]["fmt"], cache[r]["var"]) for r in recog)
    fv_after = collections.Counter((cache[r]["fmt"], cache[r]["var"]) for r in recog if r not in move)
    assert all(fv_after[k] >= 1 for k in fv_before), "a format/version lost its last file"
    assert all(any(r in keep for r in rs) for rs in groups.values()), "a profile lost its last file"
    assert not any(r in prot for r in move), "a protected file would move"

    # --- summary ----------------------------------------------------------------------------
    fm = collections.defaultdict(lambda: [0, 0, 0, 0, set(), set()])
    for r in recog:
        c = cache[r]
        e = fm[c["fmt"]]
        e[0] += 1
        e[1] += c["size"]
        e[4].add(prof[r])
        if r in move:
            e[2] += 1
            e[3] += c["size"]
        else:
            e[5].add(prof[r])
    print("\n%-44s %7s %9s %7s %9s %8s %8s" % ("format", "before", "MB", "after", "MB", "profiles", "protectd"))
    tb = tm = 0
    for fmt in sorted(fm, key=lambda f: -fm[f][0]):
        n, b, mn, mb, ps, _ = fm[fmt]
        np_ = sum(1 for r in recog if cache[r]["fmt"] == fmt and r in prot)
        print("%-44s %7d %9.1f %7d %9.1f %8d %8d" % (fmt, n, b / 1e6, n - mn, (b - mb) / 1e6, len(ps), np_))
        tb += b
        tm += mb
    nm = len(move)
    print("%-44s %7d %9.1f %7d %9.1f" % ("TOTAL (recognised formats)", len(recog), tb / 1e6, len(recog) - nm, (tb - tm) / 1e6))
    print("\nmoved: %d files, %.1f MB; kept %d of %d recognised files (%d other files untouched)" % (nm, tm / 1e6, len(recog) - nm,
                                                                                                    len(recog), len(rels) - len(recog)))
    print("protected by reason:", dict(collections.Counter(prot[r] for r in recog if r in prot)))
    print("exact duplicates among moved:", sum(1 for r in move if sum(1 for q in dig[cache[r]["dig"]]) > 1))
    if a.report:
        with open(a.report, "w") as f:
            for r in recog:
                f.write("%s\t%s\t%s\t%s\n" % (r, "MOVE" if r in move else "keep", prot.get(r, ""), prof[r]))
    if not a.apply:
        return
    # --- apply ------------------------------------------------------------------------------
    red = os.path.join(samples, "_redundant")
    os.makedirs(red, exist_ok=True)
    mvf = os.path.join(red, "MOVES.tsv")
    new = not os.path.exists(mvf)
    with open(mvf, "a", encoding="utf-8") as f:
        if new:
            f.write("# from\tto\tsha256\tprofile\tkept_representative (paths relative to samples/; undo: python3 -I cadcore/tools/sample_prune.py --undo)\n")
        for r in sorted(move):
            dst = os.path.join("_redundant", r)
            f.write("\t".join([r, dst, sha256(os.path.join(samples, r)), prof[r], move[r]]) + "\n")
            f.flush()
            os.makedirs(os.path.dirname(os.path.join(samples, dst)), exist_ok=True)
            shutil.move(os.path.join(samples, r), os.path.join(samples, dst))
    print("applied: %d files moved to %s" % (nm, red))


if __name__ == "__main__":
    main()
