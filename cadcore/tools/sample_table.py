#!/usr/bin/env python3
"""Table of the test samples by CAD/mesh format and version, from the bytes of each file.

Own code, standard library only.  Run it isolated:

    python3 -I cadcore/tools/sample_table.py [--markdown OUT.md] [DIR ...]

Default directories: `samples/` of the repository (or of the main checkout when run from a
worktree) and, if present, the user's private CATIA folder (`--docs DIR`, or the SAMPLE_DOCS_DIR
environment variable).  `samples/baselines/`, `samples/generated/` (our own generator output;
`--include-generated` counts it) and every `.git` directory are skipped; symbolic links are not
followed.

A file's format is decided from its signature/header, never from its extension.  The extension is
only used to report mismatches and to decide whether a file that matches no known format counts
as "unrecognised" (known CAD/mesh extensions) or is ignored (everything else: images, documents,
archives, git internals).  Files are counted twice: total, and unique by content hash.  Sample
bytes are untrusted: nothing is executed, all reads are bounded, structured parsers are
regular expressions, `json`, `zipfile` and a bounds-checked OLE reader.
"""
import argparse
import collections
import datetime
import gzip
import hashlib
import json
import multiprocessing
import os
import re
import resource
import struct
import sys
import zipfile
import zlib

HEAD = 1 << 16          # bytes read from the start of every file
TAIL = 1 << 14
V5_SCAN = 24 << 20      # CATIA V5 release strings are searched in at most this many bytes
PDF_SCAN = 256 << 20
JSON_MAX = 64 << 20
ZIP_MEMBER_MAX = 1 << 20

# ---------------------------------------------------------------------------------------------
# What we know about each format: family, extensions it is normally stored under, and the decoder
# status (FORMAT_COVERAGE.md and the code under cadcore/ and kernel/).
# ---------------------------------------------------------------------------------------------
F = collections.namedtuple("F", "family exts status")
FORMATS = collections.OrderedDict([
    # name: (family, normal extensions, decoder status)
    ("CATIA V5 CATPart", F("CATIA", "catpart", "Partial")),
    ("CATIA V5 CATProduct", F("CATIA", "catproduct", "Done")),
    ("CATIA V5 CATDrawing", F("CATIA", "catdrawing", "Not started")),
    ("CATIA V5 CATProcess", F("CATIA", "catprocess", "Not started")),
    ("CATIA V5 CATAnalysis", F("CATIA", "catanalysis", "Not started")),
    ("CATIA V5 CATMaterial/CATfct/catalog/other", F("CATIA", "catmaterial catfct catalog catshape catspecs", "Not started")),
    ("CATIA V5 CGR", F("CATIA", "cgr", "Done")),
    ("CATIA 3DXML", F("CATIA", "3dxml", "Done")),
    ("CATIA V4 model/exp", F("CATIA", "model exp session dlv", "Not started")),
    ("STEP (ISO 10303-21)", F("Neutral B-rep", "stp step p21 stpz", "Done (kernel/)")),
    ("IGES", F("Neutral B-rep", "igs iges", "Not started")),
    ("Parasolid", F("Neutral B-rep", "x_t x_b xmt_txt xmt_bin", "Not started")),
    ("ACIS", F("Neutral B-rep", "sat sab", "Not started")),
    ("OCCT BREP", F("Neutral B-rep", "brep", "Not started")),
    ("JT", F("Neutral B-rep", "jt", "Not started")),
    ("3DM (Rhino)", F("Neutral B-rep", "3dm", "Not started")),
    ("FreeCAD FCStd", F("Native CAD", "fcstd", "Not started")),
    ("SolidWorks", F("Native CAD", "sldprt sldasm slddrw", "Not started")),
    ("Siemens NX PRT", F("Native CAD", "prt", "Not started")),
    ("PTC Creo/Pro-E", F("Native CAD", "prt asm drw", "Not started")),
    ("Autodesk Inventor", F("Native CAD", "ipt iam idw ipn", "Not started")),
    ("Solid Edge", F("Native CAD", "par asm psm pwd", "Not started")),
    ("Fusion 360", F("Native CAD", "f3d f3z", "Not started")),
    ("SketchUp SKP", F("Native CAD", "skp", "Not started")),
    ("AutoCAD DWG", F("2D CAD", "dwg", "Not started")),
    ("AutoCAD DXF", F("2D CAD", "dxf dxfb", "Partial")),
    ("STL", F("Mesh / scene", "stl", "Done")),
    ("OBJ", F("Mesh / scene", "obj", "Done")),
    ("PLY", F("Mesh / scene", "ply", "Done")),
    ("OFF", F("Mesh / scene", "off", "Done")),
    ("glTF", F("Mesh / scene", "gltf glb", "Done (2.0)")),
    ("Draco", F("Mesh / scene", "drc", "Done")),
    ("3MF", F("Mesh / scene", "3mf", "Done (geometry)")),
    ("AMF", F("Mesh / scene", "amf", "Not started")),
    ("USD", F("Mesh / scene", "usd usda usdc usdz", "Not started")),
    ("FBX", F("Mesh / scene", "fbx", "Not started")),
    ("Collada DAE", F("Mesh / scene", "dae", "Not started")),
    ("VRML", F("Mesh / scene", "wrl vrml wrz", "Not started")),
    ("X3D", F("Mesh / scene", "x3d x3dv x3db", "Not started")),
    ("3DS", F("Mesh / scene", "3ds", "Not started")),
    ("IFC", F("BIM", "ifc ifcxml ifczip", "Not started")),
    ("PDF 3D", F("Embedded 3D", "pdf u3d prc", "Not started")),
])

# Rows shown even when no sample exists (popular versions), in display order.
EXPECTED = [
    ("CATIA V5 CATPart", ["V5R17", "V5R21", "V5R26", "V5R28", "V5-6R2014", "V5-6R2018", "V5-6R2021", "V5-6R2024"]),
    ("CATIA V5 CATProduct", ["V5R21", "V5R26", "V5-6R2014", "V5-6R2021"]),
    ("CATIA V5 CATDrawing", ["V5R21", "V5-6R2014"]),
    ("CATIA V5 CATProcess", ["V5R21"]),
    ("CATIA V5 CGR", ["V5R21", "V5-6R2014"]),
    ("CATIA 3DXML", ["schema 4.0 (V5 exporter)", "schema 4.3 (V5 exporter)", "schema 4.3 (3DEXPERIENCE exporter)", "V6/3DEXPERIENCE native (.3dxml, PLM)"]),
    ("CATIA V4 model/exp", ["V4 .model", "V4 .exp"]),
    ("STEP (ISO 10303-21)", ["AP203 ed1", "AP203 ed2", "AP214 ed1", "AP214 ed3", "AP242 ed1", "AP242 ed2", "AP203/214/242 gzip (.stpz)"]),
    ("IGES", ["IGES 4.0 (flag 6)", "IGES 5.0 (flag 8)", "IGES 5.1 (flag 9)", "IGES 5.2 (flag 10)", "IGES 5.3 (flag 11)"]),
    ("Parasolid", ["x_b binary (any version)"]),
    ("ACIS", ["SAB binary (any version)"]),
    ("OCCT BREP", ["Topology V1", "Topology V2", "Topology V3"]),
    ("JT", ["JT 8.x", "JT 9.x", "JT 10.x"]),
    ("3DM (Rhino)", ["archive 50 (Rhino 5)", "archive 60 (Rhino 6)", "archive 70 (Rhino 7)", "archive 80 (Rhino 8)"]),
    ("FreeCAD FCStd", ["FreeCAD 0.19", "FreeCAD 0.21", "FreeCAD 1.0"]),
    ("SolidWorks", ["pre-2015 (OLE)", "2015+ container"]),
    ("Siemens NX PRT", ["NX (SPLMSSTR container v6)", "NX/UG (OLE, UG_PART)"]),
        ("Autodesk Inventor", ["Inventor OLE (RSeStorage)"]),
    ("Solid Edge", ["Solid Edge OLE"]),
    ("Fusion 360", ["F3D (zip)", "F3Z (zip of f3d)"]),
    ("SketchUp SKP", ["SketchUp 2012 (v12)", "SketchUp 2014 (v14)"]),
    ("AutoCAD DWG", ["AC1009 (R11/R12)", "AC1012 (R13)", "AC1014 (R14)", "AC1015 (2000)", "AC1018 (2004)",
                     "AC1021 (2007)", "AC1024 (2010)", "AC1027 (2013)", "AC1032 (2018)"]),
    ("AutoCAD DXF", ["AC1009 (R11/R12) ASCII", "AC1012 (R13) ASCII", "AC1014 (R14) ASCII", "AC1015 (2000) ASCII",
                     "AC1018 (2004) ASCII", "AC1021 (2007) ASCII", "AC1024 (2010) ASCII", "AC1027 (2013) ASCII",
                     "AC1032 (2018) ASCII", "binary"]),
    ("STL", ["binary", "ASCII"]),
    ("OBJ", ["OBJ"]),
    ("PLY", ["ASCII", "binary little-endian", "binary big-endian"]),
    ("OFF", ["OFF", "OFF BINARY"]),
    ("glTF", ["1.0 .gltf", "1.0 .glb", "2.0 .gltf", "2.0 .glb", "2.0 .glb Draco", "2.0 .gltf Draco"]),
    ("Draco", ["bitstream 2.2 mesh", "bitstream 2.2 point cloud"]),
    ("3MF", ["core 2015/02", "core 2015/02 +production", "core 2015/02 +beamlattice", "core 2015/02 +slice"]),
    ("AMF", ["AMF XML"]),
    ("USD", ["usda text", "usdc binary", "usdz"]),
    ("FBX", ["binary 7.x", "ASCII 7.x", "binary 6.x"]),
    ("Collada DAE", ["1.4.1", "1.5.0"]),
    ("VRML", ["VRML 1.0", "VRML 2.0 (VRML97)"]),
    ("X3D", ["X3D XML 3.x", "X3D classic (.x3dv)"]),
    ("3DS", ["3DS v3"]),
    ("IFC", ["IFC2X3", "IFC4", "IFC4X3", "ifcXML", "ifcZIP"]),
    ("PDF 3D", ["PDF with U3D", "PDF with PRC"]),
]

# Extensions that make a file a "candidate" for the unrecognised count (CAD / mesh / scene).
CAD_EXTS = set()
for _f in FORMATS.values():
    CAD_EXTS.update(_f.exts.split())
CAD_EXTS.update("x _x xmt_txt xmt_bin lwo ase md5mesh md5anim 3ds ac3d mdl b3d ms3d lxo cob nff smd vtk "
                "dwf dwfx gcode skm ifcxml wrz stpz igs iges catpart catproduct".split())

DWG_NAMES = {
    "AC1006": "R10", "AC1009": "R11/R12", "AC1012": "R13", "AC1014": "R14", "AC1015": "2000",
    "AC1018": "2004", "AC1021": "2007", "AC1024": "2010", "AC1027": "2013", "AC1032": "2018",
    "AC1003": "R2.6", "AC1002": "R2.5",
}
IGES_FLAGS = {1: "1.0", 2: "ANSI Y14.26M-1981", 3: "2.0", 4: "3.0", 5: "ANSI Y14.26M-1987", 6: "4.0",
              7: "ASME Y14.26M-1989", 8: "5.0", 9: "5.1", 10: "5.2", 11: "5.3"}
NON_CAD_ZIP = ("docx", "xlsx", "pptx", "odt", "ods", "odp", "epub", "jar", "apk")


class Result(object):
    __slots__ = ("fmt", "variant", "note")

    def __init__(self, fmt, variant, note=""):
        self.fmt, self.variant, self.note = fmt, variant, note


def text_of(b):
    """Head bytes as text: BOM aware, latin-1 otherwise (never raises)."""
    if b[:2] == b"\xff\xfe":
        return b[2:].decode("utf-16-le", "replace")
    if b[:2] == b"\xfe\xff":
        return b[2:].decode("utf-16-be", "replace")
    if b[:3] == b"\xef\xbb\xbf":
        b = b[3:]
    return b.decode("latin-1")


# --------------------------------------------------------------------------------------------
# OLE (compound file) reader, bounds checked: directory names, CLSIDs, small streams.
# --------------------------------------------------------------------------------------------
class Ole(object):
    def __init__(self, path):
        self.f = open(path, "rb")
        self.f.seek(0, 2)
        self.size = self.f.tell()
        h = self.read(0, 512)
        if len(h) < 512 or h[:8] != b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1":
            raise ValueError("not OLE")
        sh, mh = struct.unpack_from("<HH", h, 30)
        if not (7 <= sh <= 16 and 3 <= mh <= 12):
            raise ValueError("bad sector shift")
        self.ssz, self.msz = 1 << sh, 1 << mh
        nfat, dirstart, _, cutoff, mfstart, nmf, difstart, ndif = struct.unpack_from("<IIIIIIII", h, 44)
        self.cutoff = cutoff
        self.nsec = max(0, (self.size - 512) // self.ssz)
        fatsecs = [s for s in struct.unpack_from("<109I", h, 76) if s < 0xFFFFFFFA]
        s, n = difstart, 0
        while s < 0xFFFFFFFA and n < min(ndif, 4096):
            sec = self.sector(s)
            if len(sec) < self.ssz:
                break
            vals = struct.unpack("<%dI" % (self.ssz // 4), sec)
            fatsecs += [v for v in vals[:-1] if v < 0xFFFFFFFA]
            s, n = vals[-1], n + 1
        self.fat = []
        for s in fatsecs[:max(nfat, 0) or None][:65536]:
            sec = self.sector(s)
            if len(sec) == self.ssz:
                self.fat += struct.unpack("<%dI" % (self.ssz // 4), sec)
        self.entries = []
        d = self.chain_bytes(dirstart, 1 << 24)
        for i in range(0, len(d) - 127, 128):
            e = d[i:i + 128]
            ln = struct.unpack_from("<H", e, 64)[0]
            typ = e[66]
            if typ == 0 or ln < 2 or ln > 64:
                continue
            name = e[:ln - 2].decode("utf-16-le", "replace")
            start, size = struct.unpack_from("<IQ", e, 116)
            self.entries.append((name, typ, e[80:96].hex(), start, size & 0xFFFFFFFF))
        self.mini = None
        self.mfstart = mfstart

    def read(self, off, n):
        self.f.seek(off)
        return self.f.read(n)

    def sector(self, s):
        if s >= self.nsec:
            return b""
        return self.read(512 + s * self.ssz, self.ssz)

    def chain_bytes(self, start, cap):
        out, s, n = [], start, 0
        while s < 0xFFFFFFFA and n <= self.nsec and sum(map(len, out)) < cap:
            out.append(self.sector(s))
            s = self.fat[s] if s < len(self.fat) else 0xFFFFFFFE
            n += 1
        return b"".join(out)

    def stream(self, name, cap=1 << 20):
        for nm, typ, _, start, size in self.entries:
            if nm == name and typ == 2:
                size = min(size, cap)
                if size >= self.cutoff:
                    return self.chain_bytes(start, size)[:size]
                if self.mini is None:
                    root = self.entries[0]
                    self.mini = self.chain_bytes(root[3], 1 << 24)
                    mf = self.chain_bytes(self.mfstart, 1 << 22)
                    self.minifat = struct.unpack("<%dI" % (len(mf) // 4), mf[:len(mf) // 4 * 4])
                out, s, n = [], start, 0
                while s < 0xFFFFFFFA and n < 100000 and sum(map(len, out)) < size:
                    out.append(self.mini[s * self.msz:(s + 1) * self.msz])
                    s = self.minifat[s] if s < len(self.minifat) else 0xFFFFFFFE
                    n += 1
                return b"".join(out)[:size]
        return None

    def names(self):
        return [e[0] for e in self.entries]

    def root_clsid(self):
        return self.entries[0][2] if self.entries else ""

    def appname(self):
        """PIDSI_APPNAME of the SummaryInformation property set, if present."""
        for nm in ("\x05SummaryInformation",):
            d = self.stream(nm)
            if not d or len(d) < 48:
                continue
            try:
                nsets = struct.unpack_from("<I", d, 24)[0]
                off = struct.unpack_from("<I", d, 44)[0]
                if nsets < 1 or off + 8 > len(d):
                    continue
                nprops = struct.unpack_from("<I", d, off + 4)[0]
                for i in range(min(nprops, 64)):
                    pid, poff = struct.unpack_from("<II", d, off + 8 + 8 * i)
                    if pid == 18 and off + poff + 8 <= len(d):
                        typ, ln = struct.unpack_from("<II", d, off + poff)
                        if typ == 0x1E and 0 < ln < 256:
                            return d[off + poff + 8:off + poff + 8 + ln].split(b"\0")[0].decode("latin-1")
            except struct.error:
                continue
        return None


def ole_result(path):
    try:
        o = Ole(path)
    except Exception as e:  # damaged or unreadable container
        return Result("OLE (damaged)", "unreadable: %s" % type(e).__name__)
    names = set(o.names())
    app = o.appname()
    app_s = (" [%s]" % app) if app else ""
    if "UG_PART" in names:
        return Result("Siemens NX PRT", "NX/UG (OLE, UG_PART)")
    if "RSeStorage" in names or "RSeDb" in names:
        return Result("Autodesk Inventor", "Inventor OLE (RSeStorage)", app or "")
    if names & {"swXmlContents", "swXmlContents2"} or ("Contents" in names and "Config-0" in names):
        return Result("SolidWorks", "pre-2015 (OLE)", app or "")
    if any("Solid Edge" in n or n in ("SolidEdgeDocument", "PartDocument") for n in names):
        return Result("Solid Edge", "Solid Edge OLE", app or "")
    if names & {"WordDocument", "Workbook", "Book", "PowerPoint Document", "VisioDocument"}:
        return Result("(non-CAD)", "Office OLE")
    if app and "Solid Edge" in app:
        return Result("Solid Edge", "Solid Edge OLE", app)
    return Result("(other)", "OLE container, unknown application" + app_s)


# --------------------------------------------------------------------------------------------
# Per-format identification
# --------------------------------------------------------------------------------------------
def v5_release(path, size):
    """Highest V5 release string stored in the file: V5R<n> or V5-6R<year>."""
    try:
        with open(path, "rb") as f:
            d = f.read(V5_SCAN)
    except OSError:
        return None
    best = None
    for m in re.finditer(rb"CXR(\d{1,2})(?:GA|SP\d)?", d):  # pre-R7 writers: CGM generation tag CXRn
        key = (0, int(m.group(1))), "V5R%d (CXR%d tag)" % (int(m.group(1)), int(m.group(1)))
        if best is None or key[0] > best[0]:
            best = key
    for m in re.finditer(rb"V5(?:-|_)?6R(\d{4})|V5R(\d{1,2})(?![0-9])", d):
        if m.group(1):
            key = (2, int(m.group(1))), "V5-6R%s" % m.group(1).decode()
        else:
            key = (1, int(m.group(2))), "V5R%d" % int(m.group(2))
        if best is None or key[0] > best[0]:
            best = key
    return best[1] if best else None


def v5_type(path, head):
    """Document type of a V5_CFVn store from its container/stream names."""
    try:
        with open(path, "rb") as f:
            d = f.read(V5_SCAN)
    except OSError:
        d = head
    has = lambda s: s in d
    co, cl = struct.unpack_from(">II", head, 8)
    cat = d[co:co + cl] if co + cl <= len(d) else b""
    if "SceneGraph".encode("utf-16-be") in cat:
        return "CATIA V5 CGR"
    if has(b"CATAppliDrwCont") and not has(b"CATPrtCont"):
        return "CATIA V5 CATDrawing"
    if has(b"CATSPPCont"):
        return "CATIA V5 CATProcess"
    if has(b"CATPrtCont"):
        return "CATIA V5 CATPart"
    if has(b"CATProdCont") or has(b"CATMechProdCont"):
        return "CATIA V5 CATProduct"
    if has(b"CATAnalysisCont") or has(b"CATAnalysisExplicit"):
        return "CATIA V5 CATAnalysis"
    return "CATIA V5 CATMaterial/CATfct/catalog/other"


def v5_result(path, size, head):
    if len(head) < 8 or not (head[6:7].isdigit() and head[7:8] == b"\0"):
        return Result("(damaged)", "bad V5 store header")
    cfv = head[6:7].decode()
    if size < 32 or struct.unpack_from(">II", head, 8)[0] + struct.unpack_from(">II", head, 8)[1] > size:
        return Result("(damaged)", "V5 catalog outside file")
    fmt = v5_type(path, head)
    if fmt == "CATIA V5 CGR":
        rel = v5_release(path, size)
        return Result(fmt, rel or "release not stored (store V5_CFV%s)" % cfv)
    rel = v5_release(path, size)
    return Result(fmt, rel or "release not readable (store V5_CFV%s)" % cfv)


def zip_result(path, size):
    try:
        z = zipfile.ZipFile(path)
        names = z.namelist()
    except Exception:
        return None  # not a zip after all
    low = [n.lower() for n in names]
    lowset = set(low)

    def member(name, cap=1 << 16):
        try:
            info = z.getinfo(name)
            if info.file_size > ZIP_MEMBER_MAX * 64:
                return b""
            with z.open(info) as f:
                return f.read(cap)
        except Exception:
            return b""

    if "manifest.xml" in lowset and any(n.endswith(".3dxml") for n in low):
        man = member("Manifest.xml")
        m = re.search(rb"<Root>([^<]{1,200})</Root>", man)
        schema, gen = None, None
        if m:
            root = m.group(1).decode("latin-1")
            d = member(root, 1 << 16)
            s = re.search(rb"<SchemaVersion>([^<]{1,16})</SchemaVersion>", d)
            g = re.search(rb"<Generator>([^<]{1,64})</Generator>", d)
            schema = s.group(1).decode("latin-1") if s else None
            gen = g.group(1).decode("latin-1") if g else None
            if b"PLM_ExternalID" not in d and b"Reference3D" not in d and not schema:
                schema = None
        if schema is None:
            return Result("CATIA 3DXML", "root document unreadable")
        if gen and re.search(r"3DEXPERIENCE|V6|ENOVIA", gen, re.I):
            return Result("CATIA 3DXML", "schema %s (3DEXPERIENCE exporter)" % schema)
        if gen and "CATIA V5" in gen:
            return Result("CATIA 3DXML", "schema %s (V5 exporter)" % schema)
        return Result("CATIA 3DXML", "schema %s (other generator)" % schema, gen or "")
    if "[content_types].xml" in lowset and "3d/3dmodel.model" in lowset or \
            ("[content_types].xml" in lowset and any(n.endswith(".model") for n in low)):
        model = next(n for n in names if n.lower().endswith(".model"))
        d = member(model, 1 << 16)
        t = d.decode("utf-8", "replace")
        core = re.search(r"3dmanufacturing/core/(\d{4}/\d{2})", t)
        ext = []
        for key, tag in (("production", "production"), ("beamlattice", "beamlattice"), ("slice", "slice"),
                         ("materials", "materials"), ("securecontent", "securecontent"),
                         ("volumetric", "volumetric")):
            if re.search(r"3dmanufacturing/%s/" % key, t):
                ext.append("+" + tag)
        return Result("3MF", ("core %s %s" % (core.group(1) if core else "?", " ".join(ext))).strip())
    if "document.xml" in lowset and any(n.endswith(".brp") for n in low):
        d = member("Document.xml", 1 << 14).decode("utf-8", "replace")
        m = re.search(r'ProgramVersion="(\d+)\.(\d+)', d)
        return Result("FreeCAD FCStd", "FreeCAD %s.%s" % m.groups() if m else "FreeCAD (version not stored)")
    if "document.xml" in lowset and "gui" in "".join(low[:8]) or "document.xml" in lowset:
        d = member("Document.xml", 1 << 14).decode("utf-8", "replace")
        if "<Document" in d and "SchemaVersion" in d:
            m = re.search(r'ProgramVersion="(\d+)\.(\d+)', d)
            return Result("FreeCAD FCStd", "FreeCAD %s.%s" % m.groups() if m else "FreeCAD (version not stored)")
    if any(n.startswith("fusionassetname") for n in low) or ("manifest.dat" in lowset and "properties.dat" in lowset):
        d = member("Manifest.dat", 64)
        m = re.match(rb"..\x00\x00(\d+-\d+-\d+-\d+)", d, re.S)
        return Result("Fusion 360", "F3D (zip)", "manifest %s" % m.group(1).decode() if m else "")
    if any(n.endswith(".f3d") for n in low):
        return Result("Fusion 360", "F3Z (zip of f3d)")
    if any(n.endswith((".usd", ".usda", ".usdc")) for n in low):
        return Result("USD", "usdz")
    if any(n.endswith(".ifc") for n in low):
        return Result("IFC", "ifcZIP")
    if any(n.endswith(".amf") for n in low):
        return Result("AMF", "AMF XML (zip)")
    if "skp" and ("meta/meta.dat" in lowset or any(n.startswith("materials/") for n in low) and "document.xml" not in lowset):
        return Result("SketchUp SKP", "SketchUp 2021+ (zip)")  # normally reached through the SKP header
    if any(n.endswith(".gltf") or n.endswith(".glb") for n in low):
        return Result("(non-CAD)", "zip with glTF")
    if "mimetype" in lowset or "[content_types].xml" in lowset or "meta-inf/manifest.xml" in lowset:
        return Result("(non-CAD)", "Office/ODF/OPC zip")
    return Result("(non-CAD)", "zip archive (other)")


def sketchup_result(path, head):
    """SketchUp: UTF-16 'SketchUp Model' then '{major.minor.build}' blocks."""
    strs, i = [], 0
    while i + 4 <= len(head) and len(strs) < 4:
        if head[i:i + 3] == b"\xff\xfe\xff":
            n = head[i + 3]
            s = head[i + 4:i + 4 + 2 * n].decode("utf-16-le", "replace")
            strs.append(s)
            i += 4 + 2 * n
        else:
            break
    if not strs or strs[0] != "SketchUp Model":
        return None
    m = re.match(r"\{(\d+)\.(\d+)\.(\d+)\}", strs[1]) if len(strs) > 1 else None
    if not m:
        return Result("SketchUp SKP", "SketchUp (version string unreadable)")
    maj = int(m.group(1))
    name = ("SketchUp %d (v%d)" % (2000 + maj, maj)) if maj >= 13 else "SketchUp v%d" % maj
    return Result("SketchUp SKP", name)


def step_result(text):
    m = re.search(r"FILE_SCHEMA\s*\(\s*\(\s*'([^']*)'", text)
    if not m:
        return Result("STEP (ISO 10303-21)", "no FILE_SCHEMA in header")
    sch = m.group(1)
    name = sch.split("{")[0].strip().upper()
    oid = [int(x) for x in re.findall(r"\d+", sch.split("{", 1)[1])] if "{" in sch else []
    if name.startswith("IFC"):
        return Result("IFC", name)
    ed = oid[4] if len(oid) >= 5 else None
    if "CONFIG_CONTROL_DESIGN" in name and "ED2" not in name or name == "CONFIG_CONTROL_DESIGN":
        return Result("STEP (ISO 10303-21)", "AP203 ed1")
    if "CONFIGURATION_CONTROL_3D_DESIGN_ED2" in name or name.startswith("AP203_CONFIGURATION"):
        return Result("STEP (ISO 10303-21)", "AP203 ed2")
    if "AUTOMOTIVE_DESIGN" in name or name.startswith("AP214"):
        cc2 = " CC2" if "CC2" in name else ""
        if ed in (1, None):
            return Result("STEP (ISO 10303-21)", "AP214 ed1" + cc2)
        return Result("STEP (ISO 10303-21)", "AP214 ed3" if ed == 3 else "AP214 oid-ed%d" % ed)
    if "AP242" in name or "MANAGED_MODEL_BASED_3D_ENGINEERING" in name:
        e = {1: "ed1", 3: "ed2"}.get(ed, ("oid-ed%d" % ed) if ed else "ed?")
        return Result("STEP (ISO 10303-21)", "AP242 " + e)
    short = {"INTEGRATED_CNC_SCHEMA": "AP238", "AP209_MULTIDISCIPLINARY_ANALYSIS_AND_DESIGN": "AP209",
             "STRUCTURAL_FRAME_SCHEMA": "CIS/2"}
    return Result("STEP (ISO 10303-21)", "other schema: %s" % short.get(name, name[:40]))


def iges_params(g):
    """Global-section parameters (Hollerith aware)."""
    delim, rec, i, out = ",", ";", 0, []
    n = len(g)
    while i <= n and len(out) < 30:
        m = re.compile(r"\s*(\d+)H").match(g, i)
        if m:
            ln = int(m.group(1))
            val = g[m.end():m.end() + ln]
            i = m.end() + ln
        else:
            j = i
            while j < n and g[j] not in (delim, rec):
                j += 1
            val = g[i:j].strip()
            i = j
        out.append(val)
        if len(out) == 1:
            delim = val or ","
        elif len(out) == 2:
            rec = val or ";"
        while i < n and g[i] == " ":
            i += 1
        if i >= n or g[i] == rec:
            break
        i += 1  # the delimiter
    return out


def iges_result(head):
    lines = []
    t = head.decode("latin-1")
    if "\n" in t[:100]:
        lines = [l.rstrip("\r") for l in t.split("\n")]
    else:
        lines = [t[i:i + 80] for i in range(0, len(t), 80)]
    g = "".join(l[:72] for l in lines if len(l) > 72 and l[72] == "G")
    if not g:
        return Result("IGES", "no global section in head")
    p = iges_params(g)
    flag = None
    if len(p) >= 23:
        try:
            flag = int(p[22])
        except ValueError:
            pass
    if flag is None:
        return Result("IGES", "version flag unreadable")
    return Result("IGES", "IGES %s (flag %d)" % (IGES_FLAGS.get(flag, "?"), flag) if flag in IGES_FLAGS
                  else "unknown flag %d" % flag)


def parasolid_result(head, binary):
    t = head[:20000]
    m = re.search(rb"SCH_(\d+)_(\d+)", t)
    mv = re.search(rb"modeller version (\d+)", t)
    kind = "x_b binary" if binary else "x_t text"
    if m:
        s = m.group(1).decode()
        return Result("Parasolid", "%s, v%d" % (kind, int(s[:-5])))
    if mv:
        return Result("Parasolid", "%s, modeller %s" % (kind, mv.group(1).decode()))
    return Result("Parasolid", "%s, version not in head" % kind)


def sat_result(head):
    t = head[:4096].decode("latin-1")
    m = re.match(r"(\d{1,5}) (\d+) (\d+) (\d+)[ ]*\r?\n", t)
    if not m:
        return None
    ver = int(m.group(1))
    if not (100 <= ver <= 40000):
        return None
    if not (re.search(r"(?m)^(?:-\d+ )?(body|lump|asmheader|shell|face|transform|vertex|point)\b", t)
            or "ACIS" in t or "End-of-ACIS-data" in t):
        return None
    return Result("ACIS", "SAT text, version %d" % ver)


def occt_result(t):
    m = re.search(r"CASCADE Topology V(\d)", t[:400])
    return Result("OCCT BREP", "Topology V%s" % m.group(1)) if m else None


def stl_result(path, size, head):
    if size >= 84:
        n = struct.unpack_from("<I", head, 80)[0] if len(head) >= 84 else -1
        if 84 + 50 * n == size:
            return Result("STL", "binary")
    if head[:2] in (b"\xff\xfe", b"\xfe\xff"):
        t = text_of(head[:4096]).lstrip()
    else:
        t = head[:4096].decode("latin-1").lstrip()
    t = re.sub(r"\A(?:\s*#[^\n]*\n)+", "", t).lstrip()
    if t[:5].lower() == "solid" and re.search(r"facet\s+normal|endsolid|\bvertex\b", t + text_of(head[-2000:]), re.I) \
            and not re.search(r"[\x00-\x08\x0e-\x1f]", t[:512]):
        return Result("STL", "ASCII")
    return None


def off_result(t):
    m = re.match(r"\s*(?:#[^\n]*\n\s*)*((?:ST)?C?N?4?n?)OFF(\s+BINARY)?(?=[\s]|$)", t)
    if not m:
        return None
    if m.group(2):
        return Result("OFF", "OFF BINARY")
    rest = t[m.end():m.end() + 200]
    if not re.match(r"\s*(?:#[^\n]*\n\s*)*\d+\s+\d+(\s+\d+)?", rest):
        return None
    return Result("OFF", "OFF" if not m.group(1) else "OFF with attributes (%sOFF)" % m.group(1))


OBJ_CMDS = set("v vt vn vp f l p o g s usemtl mtllib mg cstype deg curv curv2 surf parm trim hole scrv sp end "
               "bevel c_interp d_interp lod shadow_obj trace_obj maplib usemap con step bmat".split())


def obj_result(t):
    nv = nf = n = 0
    for line in t.splitlines()[:600]:
        s = line.strip()
        if not s or s[0] == "#":
            continue
        w = s.split(None, 1)[0]
        if w not in OBJ_CMDS:
            return None
        n += 1
        if w == "v":
            nv += 1
        elif w in ("f", "l", "p"):
            nf += 1
    if nv >= 1 and n >= 2:
        return Result("OBJ", "OBJ")
    return None


def mtl_like(t):
    return bool(re.search(r"(?m)^\s*newmtl\s", t[:4096]))


def ply_result(head):
    m = re.match(rb"ply(?:\r\n|\n|\r)(?:(?:comment|obj_info)[^\n\r]*(?:\r\n|\n|\r))*format (ascii|binary_little_endian|binary_big_endian) (\d\.\d)", head)
    if not m:
        return None
    v = {b"ascii": "ASCII", b"binary_little_endian": "binary little-endian",
         b"binary_big_endian": "binary big-endian"}[m.group(1)]
    return Result("PLY", v)


def gltf_info(doc):
    asset = doc.get("asset") if isinstance(doc, dict) else None
    if not isinstance(doc, dict):
        return None
    ver = (asset or {}).get("version") if isinstance(asset, dict) else None
    ext = set(doc.get("extensionsUsed") or []) if isinstance(doc.get("extensionsUsed", []), list) else set()
    if ver is None and ("scenes" in doc or "meshes" in doc or "nodes" in doc):
        ver = "1.0" if isinstance(doc.get("buffers"), dict) else "2.0"
    return ver, ext


def gltf_variant(ver, ext, kind):
    v = {"1.0": "1.0", "2.0": "2.0"}.get(str(ver), str(ver))
    extras = []
    if "KHR_draco_mesh_compression" in ext:
        extras.append("Draco")
    if "EXT_meshopt_compression" in ext or "KHR_meshopt_compression" in ext:
        extras.append("meshopt")
    return "%s %s%s" % (v, kind, (" " + "+".join(extras)) if extras else "")


def glb_result(path, size, head):
    ver, ln, typ = struct.unpack_from("<III", head, 4) if len(head) >= 12 else (0, 0, 0)
    if ver == 1:  # glTF 1.0 binary: u32 length, u32 content length, u32 content format (0 = JSON)
        return Result("glTF", "1.0 .glb")
    if len(head) < 20:
        return Result("glTF", "damaged .glb")
    clen, ctype = struct.unpack_from("<II", head, 12)
    if ctype != 0x4E4F534A or clen > JSON_MAX:
        return Result("glTF", "damaged .glb")
    try:
        with open(path, "rb") as f:
            f.seek(20)
            doc = json.loads(f.read(clen).decode("utf-8", "replace"))
    except Exception:
        return Result("glTF", "damaged .glb")
    gi = gltf_info(doc)
    if not gi:
        return Result("glTF", "damaged .glb")
    return Result("glTF", gltf_variant(gi[0] or "?", gi[1], ".glb"))


def gltf_text_result(path, size, t0):
    if size > JSON_MAX:
        return None
    try:
        with open(path, "rb") as f:
            doc = json.loads(text_of(f.read()))
    except Exception:
        return None
    gi = gltf_info(doc)
    if not gi or gi[0] is None:
        return None
    return Result("glTF", gltf_variant(gi[0], gi[1], ".gltf"))


def drc_result(head):
    if len(head) < 11 or head[:5] != b"DRACO":
        return None
    return Result("Draco", "bitstream %d.%d %s" % (head[5], head[6], {0: "point cloud", 1: "mesh"}.get(head[7], "type %d" % head[7])))


def pdf_result(path, size):
    if size > PDF_SCAN:
        return Result("(non-CAD)", "PDF")
    try:
        with open(path, "rb") as f:
            d = f.read(PDF_SCAN)
    except OSError:
        return Result("(non-CAD)", "PDF")
    u = re.search(rb"/Subtype\s*/U3D", d)
    p = re.search(rb"/Subtype\s*/PRC", d)
    if u or p:
        return Result("PDF 3D", "PDF with U3D" if u else "PDF with PRC")
    return Result("(non-CAD)", "PDF")


def dxf_result(head):
    if head.startswith(b"AutoCAD Binary DXF\r\n\x1a\x00"):
        m = re.search(rb"\$ACADVER\x00.{1,2}?(AC[0-9.]{4,6})\x00", head[:8192], re.S)
        v = m.group(1).decode() if m else None
        return Result("AutoCAD DXF", "%s binary" % dxf_name(v) if v else "binary")
    t = text_of(head[:65536])
    if not re.match(r"(?:\s*999\r?\n[^\n]*\r?\n)*\s*0\r?\n\s*SECTION\r?\n\s*2\r?\n\s*(?:HEADER|ENTITIES|TABLES|BLOCKS|CLASSES)\r?\n", t):
        return None
    m = re.search(r"\$ACADVER\s*\r?\n\s*1\s*\r?\n\s*(AC[0-9.]+)", t)
    if not m:
        return Result("AutoCAD DXF", "no $ACADVER ASCII")
    return Result("AutoCAD DXF", "%s ASCII" % dxf_name(m.group(1)))


def dxf_name(v):
    return "%s (%s)" % (v, DWG_NAMES.get(v, "?")) if v in DWG_NAMES else v


def identify(path, size, head, tail):
    """The format of one file (Result), from content only."""
    if size == 0:
        return Result("(empty)", "0 bytes")
    h = head
    if h.startswith(b"CGMIR"):
        return Result("(damaged)", "starts with CGMIR")
    if h.startswith(b"V5_CFV"):
        return v5_result(path, size, h)
    if h.startswith(b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1"):
        return ole_result(path)
    if h.startswith(b"SPLMSSTR"):
        return Result("Siemens NX PRT", "NX (SPLMSSTR container v%d)" % h[8])
    if h.startswith(b"\xff\xfe\xff\x0eS\x00k\x00e\x00t\x00c\x00h"):
        r = sketchup_result(path, h)
        if r:
            return r
    if h.startswith(b"PK\x03\x04") or h.startswith(b"PK\x05\x06") or tail[-1024:].find(b"PK\x05\x06") >= 0:
        r = zip_result(path, size)
        if r:
            return r
    if h.startswith(b"\x1f\x8b"):
        try:
            inner = zlib.decompressobj(31).decompress(h, 1 << 16)
        except Exception:
            inner = b""
        if inner:
            r = identify_stream(path, size, inner, b"")
            if r and not r.fmt.startswith("("):
                return Result(r.fmt, r.variant + " gzip", r.note)
        return Result("(non-CAD)", "gzip (other)")
    r = identify_stream(path, size, h, tail)
    if r:
        return r
    # fall through: a SolidWorks 2015+ container has the marker 00 00 00 04 at +4
    return None


def identify_stream(path, size, h, tail):
    if h.startswith(b"glTF"):
        return glb_result(path, size, h)
    if h.startswith(b"DRACO"):
        return drc_result(h)
    if h.startswith(b"Kaydara FBX Binary"):
        v = struct.unpack_from("<I", h, 23)[0] if len(h) >= 27 else 0
        return Result("FBX", "binary %d.%d" % (v // 1000, (v % 1000) // 100) if v else "binary")
    if h.startswith(b"3D Geometry File Format "):
        m = re.match(rb"3D Geometry File Format\s+(\d+)", h)
        v = int(m.group(1)) if m else 0
        return Result("3DM (Rhino)", "archive %d (Rhino %d)" % (v, v // 10) if v >= 50 else "archive %d (Rhino <5)" % v)
    if h.startswith(b"%PDF-"):
        return pdf_result_cached(h)
    if h.startswith(b"ACIS BinaryFile"):
        return Result("ACIS", "SAB binary")
    if h.startswith(b"PS\x00\x00\x00") and b"TRANSMIT FILE" in h[:300]:
        return parasolid_result(h, True)
    if h[:4] == b"U3D\x00":
        return Result("PDF 3D", "U3D file")
    if h[:3] == b"PRC" and len(h) > 8:
        return Result("PDF 3D", "PRC file")
    if h[:2] == b"MM" and h[6:8] == b"\x02\x00" and len(h) >= 16:
        return Result("3DS", "3DS v%d" % struct.unpack_from("<I", h, 12)[0])
    if h[:8] == b"PXR-USDC":
        return Result("USD", "usdc binary %d.%d.%d" % (h[8], h[9], h[10]))
    if h[:4] == b"AC10" and h[6:7] == b"\0" and h[:6].decode("latin-1") in DWG_NAMES:
        v = h[:6].decode("latin-1")
        return Result("AutoCAD DWG", dxf_name(v))
    if re.match(rb"AC[12]\.\d\d\0", h):
        v = h[:6].decode()
        return Result("AutoCAD DWG", "%s (%s)" % (v, {"AC1.40": "R1.4", "AC1.50": "R2.0", "AC2.10": "R2.10", "AC2.21": "R2.21", "AC2.22": "R2.22"}.get(v, "R2.x")))
    if h[:2] == b"AC" and re.match(rb"AC10\d\d\0", h):
        return Result("AutoCAD DWG", "%s (unknown)" % h[:6].decode())
    if h.startswith(b"#UGC:"):
        m = re.match(rb"#UGC:(\d+) (\w+) (?:\d+ ){6}(\d+) ", h)
        return Result("PTC Creo/Pro-E", "#UGC:%s %s, format code %s" % (m.group(1).decode(), m.group(2).decode(), m.group(3).decode()) if m
                      else "Creo/Pro-E (#UGC header)")
    if h.startswith(b"Version ") and b" JT" in h[:20]:
        m = re.match(rb"Version (\d+)\.(\d+) JT", h)
        return Result("JT", "JT %s.x" % m.group(1).decode() if m else "JT")
    if h[:4] == b"\x04\x00\x00\x00" and False:
        return None
    # --- binary STL before the text sniffers (a binary header may start with "solid")
    r = stl_result(path, size, h)
    if r:
        return r
    # --- DXF (text), IGES, STEP, text formats
    if re.match(rb"\s*ISO-10303-21;", h[:200]) or re.match(rb"\xef\xbb\xbf\s*ISO-10303-21;", h[:200]):
        return step_result(h[:65536].decode("latin-1"))
    if len(h) >= 81 and re.match(rb".{72}S\s{0,6}0*1\s*(?:\r?\n|\r|[ -~]{72}[SG])", h[:160], re.S):
        return iges_result(h)
    if h.startswith(b"**ABCDEFGHIJKLMNOPQRSTUVWXYZ") or h.startswith(b"T51 : TRANSMIT FILE"):
        return parasolid_result(h, False)
    if h.startswith(b"ply") and ply_result(h):
        return ply_result(h)
    t = text_of(h)
    ts = t.lstrip()
    r = off_result(t)
    if r:
        return r
    if ts.startswith("DBRep_DrawableShape") or ts.startswith("CASCADE Topology"):
        r = occt_result(ts)
        if r:
            return r
    if ts.startswith("#usda"):
        return Result("USD", "usda text")
    if ts.startswith("#VRML"):
        m = re.match(r"#VRML V(\d\.\d)", ts)
        return Result("VRML", {"1.0": "VRML 1.0", "2.0": "VRML 2.0 (VRML97)"}.get(m.group(1) if m else "", "VRML (other)"))
    if ts.startswith("#X3D"):
        return Result("X3D", "X3D classic (.x3dv)")
    if ts.startswith("; FBX"):
        m = re.match(r"; FBX (\d+)\.(\d+)", ts)
        return Result("FBX", "ASCII %s.x" % m.group(1) if m else "ASCII")
    if h.startswith(b"\x89PNG") or h.startswith(b"\xff\xd8\xff") or h.startswith(b"GIF8") or h.startswith(b"RIFF") \
            or h.startswith(b"MZ") or h.startswith(b"\x7fELF") or h.startswith(b"Rar!") or h.startswith(b"7z\xbc\xaf") \
            or h[:2] == b"BM" or h.startswith(b"II*\x00") or h.startswith(b"MM\x00*"):
        if h.startswith(b"Rar!") or h.startswith(b"7z\xbc\xaf"):
            return Result("(non-CAD)", "archive (rar/7z), contents not expanded")
        return Result("(non-CAD)", "image/binary/archive")
    if ts.startswith("<"):
        low = ts[:8192]
        if re.search(r"<COLLADA\b", low):
            m = re.search(r'<COLLADA[^>]*\sversion="([\d.]+)"', low)
            return Result("Collada DAE", m.group(1) if m else "version missing")
        if re.search(r"<X3D\b", low):
            return Result("X3D", "X3D XML 3.x")
        if re.search(r"<amf\b", low):
            return Result("AMF", "AMF XML")
        if re.search(r"<(?:ifc:)?ifcXML\b|<ifcXML", low):
            return Result("IFC", "ifcXML")
        return Result("(non-CAD)", "XML/HTML")
    r = dxf_result(h)
    if r:
        return r
    r = sat_result(h)
    if r:
        return r
    if ts[:1] == "{" or ts[:1] == "[":
        r = gltf_text_result(path, size, ts)
        if r:
            return r
        return Result("(non-CAD)", "JSON (other)")
    r = obj_result(t)
    if r:
        return r
    if mtl_like(t):
        return Result("(non-CAD)", "MTL material library")
    return None


_pdf_path = [None, 0]


def pdf_result_cached(h):
    return Result("PDF", "PDF")  # replaced by pdf_result() in classify() (needs the path)


def classify(args):
    path, root_tag = args
    try:
        st = os.stat(path)
        size = st.st_size
        with open(path, "rb") as f:
            head = f.read(HEAD)
            if size > HEAD + TAIL:
                f.seek(size - TAIL)
                tail = f.read(TAIL)
            else:
                tail = head[-TAIL:]
        hh = hashlib.blake2b(digest_size=16)
        with open(path, "rb") as f:
            while True:
                b = f.read(1 << 22)
                if not b:
                    break
                hh.update(b)
        digest = hh.hexdigest()
    except OSError as e:
        return (path, root_tag, "(unreadable)", type(e).__name__, "", None, 0, "", "")
    ext = os.path.splitext(path)[1].lower().lstrip(".")
    res = None
    try:
        res = identify(path, size, head, tail)
        if res is not None and res.fmt == "PDF":
            res = pdf_result(path, size)
        # SolidWorks 2015+ container: marker 00 00 00 04 at +4, three SolidWorks extensions
        if res is None and len(head) >= 8 and head[4:8] == b"\x00\x00\x00\x04" and ext in ("sldprt", "sldasm", "slddrw") \
                and size > 4096:
            res = Result("SolidWorks", "2015+ container")
    except Exception as e:  # a parser bug must not stop the walk; report as unrecognised
        res = Result("(parser error)", type(e).__name__)
    if res is None:
        if ext in CAD_EXTS:
            return (path, root_tag, "(unrecognised)", ext, "", digest, size, ext, "")
        return (path, root_tag, "(ignored)", "", "", digest, size, ext, "")
    return (path, root_tag, res.fmt, res.variant, res.note, digest, size, ext, "")


def sub_classify(item):
    r = classify(item)
    return r[1:]  # path is not kept


def walk(roots, include_generated):
    for root, tag in roots:
        base = os.path.abspath(root)
        for dp, dn, fn in os.walk(base, followlinks=False):
            dn[:] = sorted(d for d in dn if d != ".git" and not os.path.islink(os.path.join(dp, d)))
            rel = os.path.relpath(dp, base)
            if tag == "samples" and (rel in ("baselines", "_redundant") or rel.startswith(("baselines" + os.sep, "_redundant" + os.sep))):
                dn[:] = []
                continue
            if tag == "samples" and not include_generated and (rel == "generated" or rel.startswith("generated" + os.sep)):
                dn[:] = []
                continue
            for f in sorted(fn):
                p = os.path.join(dp, f)
                if os.path.islink(p) or not os.path.isfile(p):
                    continue
                if f == ".git":
                    continue
                yield (p, tag)


def repo_root():
    here = os.path.dirname(os.path.abspath(__file__))
    d = os.path.abspath(os.path.join(here, "..", ".."))
    return d


def find_samples(root):
    if os.path.isdir(os.path.join(root, "samples")):
        return os.path.join(root, "samples")
    # a git worktree: samples/ is untracked and lives in the main checkout
    g = os.path.join(root, ".git")
    try:
        if os.path.isfile(g):
            gd = open(g).read().split(":", 1)[1].strip()
            main = os.path.abspath(os.path.join(gd, "..", "..", ".."))
            if os.path.isdir(os.path.join(main, "samples")):
                return os.path.join(main, "samples")
    except Exception:
        pass
    return None


# --------------------------------------------------------------------------------------------
# Table
# --------------------------------------------------------------------------------------------
def build_rows(records):
    """records: list of (tag, fmt, variant, note, digest, size, ext)."""
    tot = collections.defaultdict(lambda: collections.Counter())
    uniq = collections.defaultdict(lambda: collections.defaultdict(set))
    exts = collections.defaultdict(collections.Counter)
    for tag, fmt, var, note, digest, size, ext in records:
        key = (fmt, var)
        tot[key][tag] += 1
        uniq[key][tag].add(digest)
        exts[key][ext or "(none)"] += 1
    return tot, uniq, exts


def fmt_count(tot, uniq, key, tag):
    t = tot[key][tag] if key in tot else 0
    if not t:
        return "0"
    return "%d / %d" % (len(uniq[key][tag]), t)


def render(records, tags, generated_note, args_cmd, date):
    live = [r for r in records if not r[1].startswith("(")]
    tot, uniq, exts = build_rows(live)
    out = []
    out.append("# Test samples by format and version\n")
    out.append("Date: %s. Regenerate with `%s`.\n" % (date, args_cmd))
    out.append("Format and version are read from the bytes of each file (signature and header), never from the "
               "extension. Cells are `unique / total`: files counted by content hash, and in total. "
               "Decoder status is from `FORMAT_COVERAGE.md` (decoders in `cadcore/`, STEP import in `kernel/`).\n")
    out.append("| Family | Format | Version / variant | Files (samples/) | Files (user DOCS) | Decoder status |")
    out.append("|---|---|---|---|---|---|")
    fam_gaps = []
    for fmt, finfo in FORMATS.items():
        exp = dict((f, v) for f, v in EXPECTED).get(fmt, [])
        seen = sorted((k[1] for k in tot if k[0] == fmt), key=natural)
        variants = sorted(set(exp) | set(seen), key=natural)
        for v in variants:
            key = (fmt, v)
            a = fmt_count(tot, uniq, key, "samples")
            b = fmt_count(tot, uniq, key, "docs")
            if a == "0" and b == "0":
                fam_gaps.append((fmt, v))
            out.append("| %s | %s | %s | %s | %s | %s |" % (finfo.family, fmt, v, a, b, finfo.status))
    return out, fam_gaps, tot, uniq, exts


NOTES = [
    "- CATIA V5: the document type comes from the container names inside the store (`CATPrtCont` part, `CATProdCont` product "
    "only, `CATAppliDrwCont` drawing, `CATSPPCont` process, `SceneGraph` stream in the catalog for CGR); documents that "
    "carry only `CATFeatCont`/`CATMaterialCont` (CATMaterial, CATfct, catalog, shape) are grouped as \"other\". The release is the "
    "highest `V5R<n>` / `V5-6R<year>` string found in the first 24 MB; a file edited by a newer release and carrying older "
    "strings may be reported as older, and one that carries compatibility strings of a newer release as newer (not verified "
    "against the writer). Files written before R7 carry only the CGM tag `CXR<n>`, shown as `V5R<n> (CXRn tag)` (mapping assumed). "
    "Files with neither string show `release not readable`.",
    "- CATIA V4 (.model/.exp), V6/3DEXPERIENCE native 3DXML, JT 8/9, USD, FBX, AMF, X3D, VRML, glTF 1.0: no sample exists, so no "
    "detector for them could be checked on real data; the rows exist to show the gap. The V4 detector is not implemented.",
    "- STEP: edition from the FILE_SCHEMA name and object identifier (`{1 0 10303 <part> <edition> ...}`); AP242 edition 2 is "
    "identified by identifier edition 3 (my reading of the standard, not verified on a sample). `AP214 ed1` includes files with "
    "no identifier; `CC2` marks the `AUTOMOTIVE_DESIGN_CC2` schema.",
    "- IGES: global parameter 23 (version flag); the flag-to-release table is from the IGES 5.3 specification as remembered "
    "(1 = 1.0 ... 11 = 5.3); flag values are shown beside the release.",
    "- Parasolid: the schema number `SCH_<n>_...` gives the major version (n without its last five digits); the older "
    "`T51 : TRANSMIT FILE` form is handled the same way.",
    "- SolidWorks 2015+, Inventor, NX and Creo: the container is identified (SolidWorks 2015+: marker `00 00 00 04` at offset 4 "
    "together with a SolidWorks extension, the only extension-assisted rule; Inventor and pre-2015 SolidWorks: OLE streams; "
    "NX: `SPLMSSTR` header or the OLE `UG_PART` stream; Creo: `#UGC:` header). The product release is not read: no reliable "
    "field was found (Inventor files carry other releases' compatibility strings, NX files carry several `NX n.n` strings). "
    "For Creo the number shown is the header's format code, not a release.",
    "- SketchUp: the `{major.minor.build}` string of the header; year = 2000 + major for 13 and later (the 2021+ format is a zip "
    "behind the same header).",
    "- Dedup: `unique / total` counts content hashes (BLAKE2b-128) within each source; a file present in both sources is counted "
    "in both columns.",
    "- A mismatch table lists files whose content format differs from their extension (e.g. `.catpart` files that are "
    "graphical representations, an OBJ without extension, Draco streams named `.bin`).",
]


def skipped_counts(roots, include_generated):
    gen = links = 0
    for root, tag in roots:
        if tag != "samples":
            continue
        base = os.path.abspath(root)
        for dp, dn, fn in os.walk(base, followlinks=False):
            dn[:] = [d for d in dn if d != ".git"]
            for n in fn:
                if os.path.islink(os.path.join(dp, n)):
                    links += 1
            for d in dn:
                if os.path.islink(os.path.join(dp, d)):
                    links += 1
            rel = os.path.relpath(dp, base)
            if rel == "baselines" or rel.startswith("baselines" + os.sep):
                dn[:] = []
            elif rel == "generated" or rel.startswith("generated" + os.sep):
                if not include_generated:
                    gen += len(fn)
    return gen, links


def natural(s):
    k = [(0, int(x), "") if x.isdigit() else (1, 0, x) for x in re.split(r"(\d+)", s)]
    # "V5R<n>" sorts before "V5-6R<year>"; unreadable-release rows last
    if s.startswith("V5-6R"):
        k = [(0, 1, "")] + k
    elif s.startswith("V5R"):
        k = [(0, 0, "")] + k
    elif s.startswith("release"):
        k = [(0, 2, "")] + k
    return k


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("dirs", nargs="*", help="directories (default: samples/ and --docs)")
    ap.add_argument("--docs", default=os.environ.get("SAMPLE_DOCS_DIR"),
                    help="private user folder counted as 'user DOCS'")
    ap.add_argument("--markdown", help="write the markdown to this file instead of stdout")
    ap.add_argument("--include-generated", action="store_true", help="count samples/generated (own generator output)")
    ap.add_argument("-j", "--jobs", type=int, default=4)
    ap.add_argument("--json", help="also write the raw per-file records (no paths) here")
    args = ap.parse_args()
    try:
        resource.setrlimit(resource.RLIMIT_AS, (8 << 30, 8 << 30))
    except (ValueError, OSError):
        pass
    roots = []
    if args.dirs:
        for d in args.dirs:
            roots.append((d, "samples"))
    else:
        s = find_samples(repo_root())
        if s:
            roots.append((s, "samples"))
        if args.docs and os.path.isdir(args.docs):
            roots.append((args.docs, "docs"))
    if not roots:
        sys.exit("no sample directories found")
    jobs = max(1, min(args.jobs, 4))
    files = list(walk(roots, args.include_generated))
    with multiprocessing.Pool(jobs) as pool:
        recs = pool.map(sub_classify, files, chunksize=16)
    # rec = (tag, fmt, variant, note, digest, size, ext, "")
    records = [(r[0], r[1], r[2], r[3], r[4], r[5], r[6]) for r in recs]
    date = datetime.date.today().isoformat()
    cmd = "SAMPLE_DOCS_DIR=<private folder> python3 -I cadcore/tools/sample_table.py --markdown SAMPLES.md"
    out, gaps, tot, uniq, exts = render(records, ("samples", "docs"), "", cmd, date)

    def count(pred, tag):
        sel = [r for r in records if r[0] == tag and pred(r)]
        return len(sel), len(set(r[4] for r in sel))

    out.append("")
    out.append("## Not counted in the table\n")
    out.append("| Class | samples/ | user DOCS |")
    out.append("|---|---|---|")
    def row(label, pred):
        a = count(pred, "samples"); b = count(pred, "docs")
        out.append("| %s | %d / %d | %d / %d |" % (label, a[1], a[0], b[1], b[0]))
    row("All files walked", lambda r: True)
    row("Damaged (start with `CGMIR`, or a CATIA store with a broken header)", lambda r: r[1] == "(damaged)")
    row("Empty (0 bytes)", lambda r: r[1] == "(empty)")
    row("Unrecognised: a CAD/mesh extension, but no known format matches", lambda r: r[1] == "(unrecognised)")
    row("Ignored: other content (images, documents, text, archives, source, git data)", lambda r: r[1] == "(ignored)")
    row("Non-CAD files recognised by signature (PDF, Office, plain zip, XML, JSON, MTL...)", lambda r: r[1] == "(non-CAD)")
    row("  of which RAR/7z archives (contents are not expanded or counted)", lambda r: r[2].startswith("archive (rar/7z)"))
    row("Containers identified but not one of the table's formats", lambda r: r[1] in ("(other)", "OLE (damaged)", "(parser error)", "(unreadable)"))
    out.append("")
    unrec = collections.Counter()
    for r in records:
        if r[1] == "(unrecognised)":
            unrec[(r[0], r[2])] += 1
    out.append("### Unrecognised by extension (signature-checked, matched no known format)\n")
    if unrec:
        out.append("| Extension | samples/ | user DOCS |")
        out.append("|---|---|---|")
        for e in sorted(set(k[1] for k in unrec)):
            out.append("| .%s | %d | %d |" % (e, unrec[("samples", e)], unrec[("docs", e)]))
    else:
        out.append("None.")
    out.append("")
    mism = collections.Counter()
    for tag, fmt, var, note, digest, size, ext in records:
        if fmt.startswith("("):
            continue
        info = FORMATS.get(fmt)
        norm = set(info.exts.split()) if info else set()
        if ext in norm or (fmt == "PTC Creo/Pro-E" and ext.isdigit()):
            continue
        mism[(tag, fmt, ext or "(none)")] += 1
    out.append("### Extension mismatches (format found by content differs from the extension)\n")
    if mism:
        out.append("| Format (by content) | Extension | samples/ | user DOCS |")
        out.append("|---|---|---|---|")
        keys = sorted(set((k[1], k[2]) for k in mism))
        for fmt, e in keys:
            out.append("| %s | .%s | %d | %d |" % (fmt, e, mism[("samples", fmt, e)], mism[("docs", fmt, e)]))
    else:
        out.append("None.")
    out.append("")
    out.append("### Gaps: table rows with no sample\n")
    gapd = collections.OrderedDict()
    for fmt, v in gaps:
        gapd.setdefault(fmt, []).append(v)
    for fmt, vs in gapd.items():
        out.append("- %s: %s" % (fmt, "; ".join(vs)))
    out.append("")
    out.append("## How versions are read, and what is not certain\n")
    out.extend(NOTES)
    out.append("")
    skipped = skipped_counts(roots, args.include_generated)
    out.append("Skipped on purpose: %d files under `samples/generated` (our own generator output; `--include-generated` "
               "counts them), %d symbolic links (never followed); `samples/baselines/` and every `.git` directory are not walked.\n"
               % (skipped[0], skipped[1]))
    text = "\n".join(out) + "\n"
    if args.markdown:
        with open(args.markdown, "w") as f:
            f.write(text)
    else:
        sys.stdout.write(text)
    if args.json:
        with open(args.json, "w") as f:
            json.dump(records, f)


if __name__ == "__main__":
    main()
