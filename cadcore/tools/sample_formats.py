#!/usr/bin/env python3
"""Format/version detectors of the sample tools, one small function per family.

Own code, standard library only; imported by sample_table.py (which owns the table, the walk and the
older CATIA/STEP/IGES/mesh detectors).  Every detector gets bytes (or a path for bounded reads) and
returns a `Result(format, variant, note)` or None; none of them raises on damaged input (the caller
also guards).  Sample bytes are untrusted: nothing is executed, all reads are bounded, structured
parsing is regular expressions, `json`, `zipfile`, `zlib` and the bounds-checked OLE reader.

Layout of this file: data tables (new formats, popular versions), then detectors grouped by the
way they are reached: binary magic, text, XML, JSON, zip members, OLE streams, extension-assisted.
"""
import collections
import json
import re
import struct
import zlib

from sample_io import Ole, Result, text_of

F = collections.namedtuple("F", "family exts status")

# --------------------------------------------------------------------------------------------
# Tables: formats added to sample_table.FORMATS and the popular versions shown even with 0 files
# --------------------------------------------------------------------------------------------
NEW_FORMATS = collections.OrderedDict([
    ("Autodesk Revit", F("BIM", "rvt rfa rft rte", "Not started")),
    ("Navisworks", F("BIM", "nwd nwc nwf", "Not started")),
    ("Cinema 4D", F("Mesh / scene", "c4d", "Not started")),
    ("ArchiCAD", F("BIM", "pln pla tpl", "Not started")),
    ("Vectorworks", F("BIM", "vwx", "Not started")),
    ("BCF", F("BIM", "bcf bcfzip", "Not started")),
    ("gbXML", F("BIM", "gbxml xml", "Not started")),
    ("CityGML", F("GIS / city", "gml xml citygml", "Not started")),
    ("CityJSON", F("GIS / city", "json cityjson", "Not started")),
    ("MicroStation DGN", F("2D CAD", "dgn", "Not started")),
    ("DWF/DWFx", F("2D CAD", "dwf dwfx", "Not started")),
    ("CGM", F("2D CAD", "cgm", "Not started")),
    ("HPGL/PLT", F("2D CAD", "hpgl plt hgl hpg", "Not started")),
    ("eDrawings", F("Native CAD", "eprt easm edrw", "Not started")),
    ("Autodesk ShapeManager", F("Neutral B-rep", "sab sat asm", "Not started")),
    ("Creo View", F("Native CAD", "pvz pvs pvi ol", "Not started")),
    ("STEP-XML (ISO 10303-28)", F("Neutral B-rep", "stpx stpxz", "Not started")),
    ("BRL-CAD", F("Native CAD", "g", "Not started")),
    ("OpenSCAD", F("Native CAD", "scad", "Not started")),
    ("Abaqus INP", F("CAE / FEM", "inp", "Not started")),
    ("3D Tiles", F("GIS / city", "b3dm i3dm pnts cmpt", "Not started")),
    ("I3S SLPK", F("GIS / city", "slpk", "Not started")),
    ("LAS/LAZ", F("Point cloud", "las laz", "Not started")),
    ("E57", F("Point cloud", "e57", "Not started")),
    ("PCD", F("Point cloud", "pcd", "Not started")),
    ("PTS/PTX/XYZ text", F("Point cloud", "pts ptx xyz", "Not started")),
    ("Alembic", F("Mesh / scene", "abc", "Not started")),
    ("Blender", F("Mesh / scene", "blend", "Not started")),
    ("Maya", F("Mesh / scene", "ma mb", "Not started")),
    ("3ds Max", F("Mesh / scene", "max", "Not started")),
    ("LightWave", F("Mesh / scene", "lwo lws lxo", "Not started")),
    ("DirectX .x", F("Mesh / scene", "x", "Not started")),
    ("IQM", F("Mesh / scene", "iqm", "Not started")),
    ("PMX/PMD", F("Mesh / scene", "pmx pmd", "Not started")),
    ("SMD", F("Mesh / scene", "smd", "Not started")),
    ("Ogre XML", F("Mesh / scene", "xml", "Not started")),
    ("MD2", F("Mesh / scene", "md2", "Not started")),
    ("MD3", F("Mesh / scene", "md3", "Not started")),
    ("MD5", F("Mesh / scene", "md5mesh md5anim", "Not started")),
    ("MDL", F("Mesh / scene", "mdl", "Not started")),
    ("LDraw", F("Mesh / scene", "ldr mpd dat", "Not started")),
    ("VOX", F("Mesh / scene", "vox", "Not started")),
    ("NRRD", F("Mesh / scene", "nrrd nhdr", "Not started")),
    ("glTF extension", F("Mesh / scene", "gltf glb", "Not started")),
])

# format -> popular versions that get a row even when no sample exists
NEW_EXPECTED = [
    ("Autodesk Revit", ["2019 project", "2022 project", "2024 project", "2026 project",
                        "2020 family/template", "2024 family/template"]),
    ("Navisworks", ["NWD lichunk-007", "NWD lichunk-008", "NWC lichunk-008", "NWF lichunk-008"]),
    ("Cinema 4D", ["R%d" % r for r in range(12, 22)] + ["S22", "R23", "S24", "R25", "S26"] + [str(y) for y in range(2023, 2028)]),
    ("ArchiCAD", ["ROF FDB container (release not in header)"]),
    ("Vectorworks", ["Vectorworks 2016 (VW21.0.1)", "Vectorworks 2020 (VW25.0.0)", "Vectorworks 2024 (VW29.0.0)"]),
    ("BCF", ["BCF 2.0 zip", "BCF 2.1 zip", "BCF 3.0 zip"]),
    ("gbXML", ["gbXML 0.37", "gbXML 6.01", "gbXML 7.03"]),
    ("CityGML", ["CityGML 1.0", "CityGML 2.0", "CityGML 3.0"]),
    ("CityJSON", ["CityJSON 1.0", "CityJSON 1.1", "CityJSON 2.0"]),
    ("MicroStation DGN", ["V7 2D", "V7 3D", "V8 (OLE2)"]),
    ("DWF/DWFx", ["DWF V06.00 (zip with prefix)", "DWF V00.34 ASCII", "DWFx (XPS package)"]),
    ("CGM", ["binary, version 1", "binary, version 3", "clear text"]),
    ("HPGL/PLT", ["HP-GL", "HP-GL/2"]),
    ("eDrawings", ["HSF V19.10, zip"]),
    ("Autodesk ShapeManager", ["SAB binary, v22300"]),
    ("Creo View", ["PVZ zip (ol/pvi/pvs)"]),
    ("STEP-XML (ISO 10303-28)", ["STEP-XML (Uos)"]),
    ("BRL-CAD", ["db v4", "db v5"]),
    ("OpenSCAD", ["OpenSCAD source"]),
    ("Abaqus INP", ["Abaqus/CAE 2021", "Abaqus/CAE 6.14-2", "keyword file, writer not stated"]),
    ("3D Tiles", ["b3dm v1", "i3dm v1", "pnts v1", "cmpt v1"]),
    ("I3S SLPK", ["SLPK I3S 1.6", "SLPK I3S 1.7"]),
    ("LAS/LAZ", ["LAS 1.2", "LAS 1.4", "LAZ 1.2", "LAZ 1.4", "LAZ 1.4 COPC"]),
    ("E57", ["E57 1.0"]),
    ("PCD", ["v0.7 ascii", "v0.7 binary", "v0.7 binary_compressed"]),
    ("PTS/PTX/XYZ text", ["PTS", "PTX", "XYZ"]),
    ("Alembic", ["Ogawa v1", "HDF5 (legacy)"]),
    ("Blender", ["2.49", "2.79", "2.83", "3.6", "4.2"]),
    ("Maya", ["ASCII 2015"] + ["binary %d (FOR4)" % y for y in range(2008, 2014)] + ["binary %d (FOR8)" % y for y in range(2014, 2027)]),
    ("3ds Max", ["OLE (ClassDirectory3)"]),
    ("LightWave", ["LWO2", "LWOB", "LWS v5"]),
    ("DirectX .x", ["xof 0303 txt float32", "xof 0303 bin float32", "xof 0302 bin float32"]),
    ("IQM", ["IQM v2"]),
    ("PMX/PMD", ["PMX 2.0", "PMX 2.1", "PMD 1.0"]),
    ("SMD", ["SMD v1 reference", "SMD v1 animation"]),
    ("Ogre XML", ["mesh.xml", "skeleton.xml"]),
    ("MD2", ["MD2 v8"]),
    ("MD3", ["MD3 v15"]),
    ("MD5", ["md5mesh v10", "md5anim v10"]),
    ("MDL", ["Quake 1 (IDPO v6)", "GameStudio MDL5", "GameStudio MDL7", "Half-Life (IDST v10)"]),
    ("LDraw", ["MPD multi-part", "LDR/DAT file"]),
    ("VOX", ["VOX 150"]),
    ("NRRD", ["NRRD0004", "NRRD0005"]),
    ("glTF extension", ["KHR_draco_mesh_compression", "KHR_lights_punctual", "KHR_materials_clearcoat",
                        "KHR_materials_emissive_strength", "KHR_materials_ior", "KHR_materials_sheen",
                        "KHR_materials_specular", "KHR_materials_transmission", "KHR_materials_unlit",
                        "KHR_materials_variants", "KHR_materials_volume", "KHR_mesh_quantization",
                        "KHR_texture_basisu", "KHR_texture_transform", "EXT_meshopt_compression",
                        "EXT_mesh_gpu_instancing", "EXT_texture_webp", "KHR_materials_pbrSpecularGlossiness",
                        "KHR_binary_glTF (1.0)", "KHR_materials_common (1.0)"]),
]
# rows added to formats that already exist in sample_table.EXPECTED
EXTRA_EXPECTED = [
    ("SolidWorks", ["pre-2015 (OLE), SW%d" % y for y in (2012, 2013, 2014)] + ["2015+ container, SW%d" % y for y in range(2015, 2027)]),
    ("ACIS", ["SAT text, version 700", "SAT text, version 2000", "SAT text, version 3100",
              "SAB binary, version 700", "SAB binary, version 21800"]),
    ("STEP (ISO 10303-21)", ["AP209 ed1", "AP209 ed2", "AP238 ed1"]),
    ("FBX", ["binary 7.4", "binary 7.5", "ASCII 7.3", "ASCII 6.1"]),
    ("Collada DAE", ["1.4.0", "zae (zip) 1.4.1"]),
    ("USD", ["usda 1.0", "usdc binary 0.8.0", "usdc binary 0.10.0"]),
    ("X3D", ["X3D XML 3.3", "X3D XML 4.0", "X3D classic V3.3", "X3D binary (Fast Infoset/EXI)"]),
    ("IFC", ["ifcXML IFC4", "ifcXML IFC2x3", "ifcZIP IFC4", "ifcZIP IFC2x3"]),
    ("JT", ["JT 9.5"]),
    ("Solid Edge", ["Solid Edge V104 (ST4)", "Solid Edge V220 (2020)"]),
    ("Autodesk Inventor", ["RSe stamp 0x4018"]),
    ("PDF 3D", ["U3D file"]),
]

# --------------------------------------------------------------------------------------------
# Small helpers
# --------------------------------------------------------------------------------------------
def u32(b, o):
    return struct.unpack_from("<I", b, o)[0] if len(b) >= o + 4 else None


def u16(b, o):
    return struct.unpack_from("<H", b, o)[0] if len(b) >= o + 2 else None


def utf16(s):
    """A regular-expression-safe UTF-16LE form of a literal."""
    return re.escape(s.encode("utf-16-le"))


# --------------------------------------------------------------------------------------------
# Binary magic (head bytes only)
# --------------------------------------------------------------------------------------------
def navisworks_result(h):
    """Navisworks: `#LcUStream-V1.1 binary double release C lichunk-NNN\\n`, then (offset 52) a zlib stream.

    The three kinds share this header.  Byte evidence used: a first zlib stream holding `LcOpNwcPlugin` (federation
    operation) = NWF; one holding an exporter plugin `nwexport*` = NWC; no zlib stream at offset 52 (a fixed 44-byte block, or a
    second `lizlib` header) = NWD.  Everything else is left as `NWC|NWF` and settled from the extension by `ext_refine`
    (the loader plugin strings `LcNwcLoaderPlugin` occur in both).
    """
    m = re.match(rb"#LcUStream-V(\d+\.\d+) binary \w+ release \w+ lichunk-(\d+)\n", h)
    if not m:
        return None
    body = h[m.end():]
    z = b""
    if len(body) > 2 and body[0] == 0x78 and (body[0] * 256 + body[1]) % 31 == 0:
        try:
            z = zlib.decompressobj().decompress(body, 1 << 20)
        except zlib.error:
            z = b""
    nw = re.search(rb"navisworks:(\d+)", h[m.end():m.end() + 256]) or re.search(rb"navisworks:(\d+)", z[:4096])
    plugins = sorted(set(p.decode() for p in re.findall(rb"LcOpNwcPlugin|LcNwcLoaderPlugin|nwexport[a-z0-9]+", z[:1 << 16])))
    if b"LcOpNwcPlugin" in z:
        kind, how = "NWF", "LcOpNwcPlugin in first stream"
    elif re.search(rb"nwexport[a-z]+", z):
        kind, how = "NWC", "exporter plugin in first stream"
    elif not z:
        kind, how = "NWD", "no zlib stream at offset 52"
    else:
        kind, how = "NWC|NWF", "kind not in bytes"
    note = "kind: %s" % how
    if nw:
        note += "; navisworks:%s" % nw.group(1).decode()
    if plugins:
        note += "; plugins: %s" % ", ".join(plugins)
    return Result("Navisworks", "%s lichunk-%s" % (kind, m.group(2).decode()), note)


def catia_v4_result(h):
    """CATIA V4 .model/.exp/.session/.dlv: 80-byte EBCDIC (cp037) name padded with 0x40, then ASCII `CATIA   ` at 80..87.

    The release is the ASCII `CATIA SOLUTIONS V4 ... RELEASE a.b FR 4.a.b` banner (first 64 KB); some files carry no banner.
    The four extensions share one header: `ext_refine` separates .session/.dlv by extension.
    """
    if len(h) < 96 or h[80:88] != b"CATIA   ":
        return None
    m = re.search(rb"CATIA SOLUTIONS V4\s+RELEASE (\d+)\.(\d+) FR (4\.\d+\.\d+)", h[:1 << 16])
    if not m:
        return Result("CATIA V4 model/exp", "V4, release banner absent")
    return Result("CATIA V4 model/exp", "V4 %s" % m.group(3).decode(), "RELEASE %s.%s" % (m.group(1).decode(), m.group(2).decode()))


C4D_MAGICS = {b"QC4DC4D6": "QC4D", b"6C4DC4D6": "6C4D", b"XC4DC4D6": "XC4D"}


def c4d_release(build):
    """Cinema 4D release name from the build id (inferred: id / 1000 = R number, id >= 2,000,000 = year; S = 22, 24, 26)."""
    if build >= 2000000:
        return "%d" % (build // 1000)
    n = build // 1000
    return ("S%d" if n in (22, 24, 26) else "R%d") % n


def c4d_result(h):
    """Cinema 4D: 8-byte magic, then tagged chunks; chunk `01 0001adc8 <u32 len>` starts with `0f <u32 big-endian build id>`."""
    kind = C4D_MAGICS.get(h[:8])
    if not kind:
        return None
    i = h.find(b"\x01\x00\x01\xad\xc8", 8, 64)
    j = i + 9 if i > 0 else -1
    if j < 0 or len(h) < j + 5 or h[j] != 0x0F:
        return Result("Cinema 4D", "release not read", "magic %s" % kind)
    build = struct.unpack_from(">I", h, j + 1)[0]
    return Result("Cinema 4D", c4d_release(build), "build %d, magic %s" % (build, kind))


# PTC `#UGC` header field 9 (format code) -> release.  Names are taken from the product line `#Pro/ENGINEER ...` / `#Creo ...`
# that sample files of that code carry; codes without a sample are not named.  Pre-2000 codes are code / 100 (Release 12 ... 20).
CREO_CODES = {1200: "Pro/E 12", 1300: "Pro/E 13", 1400: "Pro/E 14", 1500: "Pro/E 15", 1600: "Pro/E 16", 1700: "Pro/E 17",
              1800: "Pro/E 18", 1900: "Pro/E 19", 2000: "Pro/E 20", 2100: "Pro/E 2000i", 2200: "Pro/E 2000i2",
              2300: "Pro/E 2001", 2600: "Wildfire 3.0", 2900: "Wildfire 4.0", 3100: "Wildfire 5.0",
              3300: "Creo 2.0", 3400: "Creo 3.0", 3500: "Creo 4.0", 3600: "Creo 5.0", 3700: "Creo 6.0", 3800: "Creo 7.0",
              3900: "Creo 8.0", 4000: "Creo 9.0", 4100: "Creo 10.0", 4200: "Creo 11.0", 4300: "Creo 12.0", 4400: "Creo 13.0"}


def creo_result(h):
    """PTC Pro/ENGINEER - Creo: `#UGC:2 <TYPE> <n> <n> <n> <n> <n> 15 <code> ...`, `#UGC:1 <TYPE> ...`, bare `#UGC <TYPE> ...`."""
    m = re.match(rb"#UGC(?::(\d))? ([A-Z_]+)(?:/([A-Z_]+))?((?: \S+){0,12})", h)
    if not m:
        return None
    gen = int(m.group(1)) if m.group(1) else 0
    typ = m.group(2).decode().lower()
    sub = m.group(3).decode() if m.group(3) else ""
    toks = m.group(4).split()
    line = re.search(rb"#(?:Pro/ENGINEER|Creo)[ -~]{0,60}", h[:4096])
    prod = re.sub(r"\s+", " ", line.group(0).decode()).strip() if line else ""
    notes = ["subtype %s" % sub] if sub else []
    if gen == 2 and len(toks) >= 7 and toks[6].isdigit():
        code = int(toks[6])
        name = CREO_CODES.get(code, "release not mapped")
        if prod:
            notes.append(prod[:50])
        return Result("PTC Creo/Pro-E", "code %d = %s, %s" % (code, name, typ), "; ".join(notes))
    label = "#UGC:%d" % gen if gen else "#UGC (no generation)"
    if prod:
        notes.append(prod[:50])
    return Result("PTC Creo/Pro-E", "%s, %s" % (label, typ), "; ".join(notes))


def ext_refine(res, ext):
    """Settle what the bytes leave open, from the extension (documented in SAMPLES.md): Navisworks nwc/nwf, CATIA V4 session/dlv."""
    if res.fmt == "Navisworks" and res.variant.startswith("NWC|NWF") and ext in ("nwc", "nwf", "nwd"):
        return Result(res.fmt, res.variant.replace("NWC|NWF", ext.upper(), 1), res.note.replace("kind not in bytes", "kind from extension"))
    if res.fmt == "CATIA V4 model/exp" and ext in ("session", "dlv"):
        return Result(res.fmt, "V4 .%s" % ext, "%s; release %s" % (res.note, res.variant[3:]) if res.note else "release %s" % res.variant[3:])
    return res


def archicad_result(h):
    if h[:8] == b"ROF FDB ":
        return Result("ArchiCAD", "ROF FDB container (release not in header)", "header %s" % h[8:16].hex())
    return None


def vectorworks_result(h):
    m = re.search(rb" VW(\d+)\.(\d+)\.(\d+) VW(\d+)\.(\d+)\.(\d+)\x00", h[:64])
    if not m or b"VectorWorks" not in h[:128]:
        return None
    maj = int(m.group(4))
    return Result("Vectorworks", "Vectorworks %d (VW%d.%s.%s)" % (1995 + maj, maj, m.group(5).decode(), m.group(6).decode()),
                  "header VW%s.%s.%s VW%d.%s.%s" % (m.group(1).decode(), m.group(2).decode(), m.group(3).decode(),
                                                    maj, m.group(5).decode(), m.group(6).decode()))


def dgn_v7_result(path, h):
    """MicroStation V7: first element is the type-9 TCB at level 8 (08 09 FE 02); bit 0x40 of byte 1214 = 3D."""
    if h[0] & 0x3F != 8 or h[1:4] != b"\x09\xfe\x02":  # level 8 (the top bits are flags), type 9, words to follow 0x02FE
        return None
    try:
        with open(path, "rb") as f:
            f.seek(1214)
            b = f.read(1)
    except OSError:
        b = b""
    return Result("MicroStation DGN", "V7 3D" if b and b[0] & 0x40 else "V7 2D")


def _cgm_element(b, o):
    """(class, id, params offset, params length, next offset) of a binary CGM element at o, or None."""
    if o + 2 > len(b):
        return None
    w = struct.unpack_from(">H", b, o)[0]
    cls, eid, ln = w >> 12, (w >> 5) & 0x7F, w & 0x1F
    o += 2
    if ln == 31:  # long form: next word holds the length (bit 15 = partition flag)
        if o + 2 > len(b):
            return None
        ln = struct.unpack_from(">H", b, o)[0] & 0x7FFF
        o += 2
    return cls, eid, o, ln, o + ln + (ln & 1)


def cgm_binary_result(h):
    """Binary CGM: BEGMF (class 0 id 1) then METAFILE VERSION (class 1 id 1)."""
    e = _cgm_element(h, 0)
    if not e or (e[0], e[1]) != (0, 1) or e[3] < 1:
        return None
    nm = h[e[2]:e[2] + e[3]]
    if nm[0] > e[3] - 1 or not all(32 <= c < 127 for c in nm[1:1 + nm[0]]):
        return None
    v = _cgm_element(h, e[4])
    if not v or (v[0], v[1]) != (1, 1) or v[3] != 2:
        return None
    ver = struct.unpack_from(">H", h, v[2])[0]
    return Result("CGM", "binary, version %d" % ver) if 1 <= ver <= 4 else None


def las_result(h):
    """LAS/LAZ: version at 24/25, point format at 104 (bit 7 = compressed), COPC info VLR first."""
    if h[:4] != b"LASF" or len(h) < 108:
        return None
    maj, mn = h[24], h[25]
    hs = u16(h, 94)
    fmt = h[104]
    laz = bool(fmt & 0x80) or b"laszip encoded" in h[hs:hs + 600] if hs else bool(fmt & 0x80)
    copc = bool(hs) and h[hs + 2:hs + 6] == b"copc" and u16(h, hs + 18) == 1
    return Result("LAS/LAZ", "%s %d.%d%s" % ("LAZ" if laz else "LAS", maj, mn, " COPC" if copc else ""),
                  "point format %d" % (fmt & 0x3F))


def e57_result(h):
    if h[:8] != b"ASTM-E57":
        return None
    return Result("E57", "E57 %d.%d" % (u32(h, 8), u32(h, 12)))


def tiles_result(h):
    """3D Tiles legacy tile: magic + version + byteLength; cmpt is a composite of tiles."""
    if h[:4] in (b"b3dm", b"i3dm", b"pnts", b"cmpt") and u32(h, 4) is not None and len(h) >= 12:
        return Result("3D Tiles", "%s v%d" % (h[:4].decode(), u32(h, 4)))
    return None


def alembic_ogawa_result(h):
    if h[:5] == b"Ogawa" and len(h) >= 8:
        return Result("Alembic", "Ogawa v%d" % struct.unpack_from(">H", h, 6)[0], "frozen" if h[5] == 0xFF else "not frozen")
    return None


def blender_result(h):
    m = re.match(rb"BLENDER([-_])([vV])(\d)(\d\d)", h)  # BLENDER-v282 / BLENDER_v241
    n = re.match(rb"BLENDER(\d\d)-(\d\d)([vV])(\d\d)(\d\d)", h)  # 4.x: BLENDER17-01v0402
    if m:
        ver = "%s.%s" % (m.group(3).decode(), m.group(4).decode().lstrip("0") or "0")
        note = "%d-bit %s-endian" % (64 if m.group(1) == b"-" else 32, "little" if m.group(2) == b"v" else "big")
    elif n:
        ver = "%d.%d" % (int(n.group(4)), int(n.group(5)))
        note = "header %s-%s" % (n.group(1).decode(), n.group(2).decode())
    else:
        return None
    return Result("Blender", ver, note)


def maya_binary_result(h):
    """Maya .mb: IFF `FOR4` (32-bit chunk sizes, up to 2013) or `FOR8` (64-bit, 2014+) holding `Maya`, then a `VERS` chunk."""
    if h[:4] == b"FOR4" and h[8:12] == b"Maya":
        size_len, hdr = 4, 12
    elif h[:4] == b"FOR8" and h[16:20] == b"Maya":
        size_len, hdr = 8, 20
    else:
        return None
    kind = h[:4].decode()
    i = h.find(b"VERS", hdr, hdr + 256)
    ver = None
    if i > 0:  # FOR4: tag, u32 size, data; FOR8: tag, 4 padding bytes, u64 size, data (big-endian sizes)
        off = i + 4 + (0 if size_len == 4 else 4)
        n = int.from_bytes(h[off:off + size_len], "big")
        d = h[off + size_len:off + size_len + n] if 0 < n <= 32 else b""
        if re.match(rb"\d{4}", d):
            ver = d.decode("latin-1")
    if not ver:
        return Result("Maya", "binary (%s), release not read" % kind)
    return Result("Maya", "binary %s (%s)" % (ver[:4], kind), "VERS %s" % ver if len(ver) > 4 else "")


def lightwave_object_result(h):
    if h[:4] == b"FORM" and h[8:12] in (b"LWO2", b"LWOB", b"LWO3", b"LWLO"):
        return Result("LightWave", h[8:12].decode())
    return None


def directx_result(h):
    m = re.match(rb"xof (\d\d)(\d\d)(txt |bin |tzip|bzip)\s?(\d{4})", h)
    if not m:
        return None
    return Result("DirectX .x", "xof %s%s %s float%s" % (m.group(1).decode(), m.group(2).decode(),
                                                         m.group(3).decode().strip(), m.group(4).decode().lstrip("0")))


def iqm_result(h):
    if h[:16] == b"INTERQUAKEMODEL\0":
        return Result("IQM", "IQM v%d" % u32(h, 16))
    return None


def pmx_result(h):
    if h[:4] == b"PMX " and len(h) >= 8:
        return Result("PMX/PMD", "PMX %.1f" % struct.unpack_from("<f", h, 4)[0])
    if h[:3] == b"Pmd" and len(h) >= 7:
        return Result("PMX/PMD", "PMD %.1f" % struct.unpack_from("<f", h, 3)[0])
    return None


def quake_model_result(h):
    """MD2, MD3, Quake 1 MDL, Half-Life MDL, GameStudio MDL3/5/7."""
    k, v = h[:4], u32(h, 4)
    if k == b"IDP2" and v is not None:
        return Result("MD2", "MD2 v%d" % v)
    if k == b"IDP3" and v is not None:
        return Result("MD3", "MD3 v%d" % v)
    if k == b"IDPO" and v is not None:
        return Result("MDL", "Quake 1 (IDPO v%d)" % v)
    if k == b"IDST" and v is not None:
        return Result("MDL", "Half-Life (IDST v%d)" % v)
    if re.match(rb"MDL[357]$", k):
        return Result("MDL", "GameStudio " + k.decode())
    return None


def vox_result(h):
    if h[:4] == b"VOX " and u32(h, 4) is not None:
        return Result("VOX", "VOX %d" % u32(h, 4))
    return None


def jt_result(h):
    """JT: 80-byte ASCII `Version M.m` field space padded, then the byte-order byte (0 little, 1 big)."""
    m = re.match(rb"Version (\d+)\.(\d+)\s", h)
    if m and len(h) > 80 and h[80] in (0, 1) and b"\0" not in h[:80]:
        return Result("JT", "JT %s.x" % m.group(1).decode(), "JT %s.%s" % (m.group(1).decode(), m.group(2).decode()))
    return None


def u3d_result(h):
    """U3D file header block: `U3D\\0`, sizes, then version (two int16), profile, ..."""
    if h[:4] == b"U3D\0" and len(h) >= 20:
        major, minor = struct.unpack_from("<hh", h, 12)
        return Result("PDF 3D", "U3D file", "header version %d.%d, profile %d" % (major, minor, u32(h, 16)))
    return None


def acis_binary_result(h):
    """ACIS SAB (`ACIS BinaryFile`) and Autodesk ShapeManager (`ASM BinaryFile4`): int32 version right after the 15-byte magic."""
    if len(h) < 19:
        return None
    if h[:15] == b"ACIS BinaryFile":
        return Result("ACIS", "SAB binary, version %d" % u32(h, 15))
    if h[:15] == b"ASM BinaryFile4":
        return Result("Autodesk ShapeManager", "SAB binary, v%d" % u32(h, 15))
    return None


def brlcad_result(h):
    if h[:1] == b"I" and h[2:4] == b"v4":
        return Result("BRL-CAD", "db v4")
    if len(h) >= 8 and h[0] == 0x76 and h[2:6] == b"\0\0\0\0" and h[7] == 0x35:  # DB5 header: magic1 'v', magic2 '5'
        return Result("BRL-CAD", "db v5")
    return None


def fbx_binary_result(h):
    if not h.startswith(b"Kaydara FBX Binary"):
        return None
    v = u32(h, 23) or 0
    if not 1000 <= v <= 99999:
        return Result("FBX", "binary (version field 0x%08x invalid)" % v)
    return Result("FBX", "binary %d.%d" % (v // 1000, (v % 1000) // 100))


def hdf5_alembic_result(h, ext):
    """Legacy Alembic is an HDF5 container: only recognised with the .abc extension."""
    if h[:8] == b"\x89HDF\r\n\x1a\n" and ext == "abc":
        return Result("Alembic", "HDF5 (legacy)")
    return None


BINARY_SNIFFERS = (catia_v4_result, c4d_result, creo_result, navisworks_result, archicad_result, vectorworks_result, cgm_binary_result, las_result, e57_result,
                   tiles_result, alembic_ogawa_result, blender_result, maya_binary_result, lightwave_object_result,
                   iqm_result, pmx_result, quake_model_result, vox_result, jt_result, u3d_result, acis_binary_result,
                   brlcad_result, directx_result, fbx_binary_result)


def sniff_binary(h):
    """First match of the head-byte detectors (the path-needing ones are called by the caller)."""
    for fn in BINARY_SNIFFERS:
        r = fn(h)
        if r:
            return r
    return None


# --------------------------------------------------------------------------------------------
# Siemens NX / Unigraphics .prt (OLE `UG_PART` and `SPLMSSTR` containers)
# --------------------------------------------------------------------------------------------
NX_SCAN = 16 << 20


def nx_version(path):
    """Highest `NX a.b[.c.d]` string of the file (else the highest `Unigraphics V<n>`), as (label, note).

    Classic releases are `NX 2.0` ... `NX 12.0` (a.b), continuous releases `NX 1847` ... (a >= 1000, label = a); strings of
    older releases that a part was derived from are ignored by taking the numerically highest.
    """
    try:
        with open(path, "rb") as f:
            b = f.read(NX_SCAN)
    except OSError:
        return None, ""
    nx = [(int(a), int(c)) for a, c in re.findall(rb"(?<![A-Za-z])NX (\d{1,4})\.(\d+)", b)]
    ug = [int(a) for a in re.findall(rb"Unigraphics V(\d{1,2})\.\d", b)]
    full = re.findall(rb"(?<![A-Za-z])NX (\d{1,4}\.\d+(?:\.\d+)*)", b)
    notes = []
    if nx:
        hi = max(nx)
        label = "NX %d" % hi[0] if hi[0] >= 1000 else "NX %d.%d" % hi
        top = max(full, key=lambda x: tuple(int(p) for p in x.split(b".")))
        notes.append("string NX %s" % top.decode())
    elif ug:
        label = "UG V%d" % max(ug)
    else:
        return None, ""
    if ug and nx:
        notes.append("also Unigraphics V%d" % max(ug))
    return label, "; ".join(notes)


def nx_result(path, container, note=""):
    label, vnote = nx_version(path)
    n = "; ".join(x for x in (note, vnote) if x)
    return Result("Siemens NX PRT", "%s (%s)" % (label or "version not readable", container), n)


# --------------------------------------------------------------------------------------------
# CATIA 3DXML (V5 export, V6/3DEXPERIENCE native, other writers)
# --------------------------------------------------------------------------------------------
def threedxml_zip_result(names, low, member):
    """3DXML zip: root document named by Manifest.xml; V6/3DEXPERIENCE = generator `Dassault Systemes V6` / 3DEXPERIENCE in
    any .3dxml member, or `PLMBriefcase` members (PLM database export); V5 = `CATIA V5`; SolidWorks / TraceParts / others by name."""
    lowset = set(low)
    if "manifest.xml" not in lowset:
        return None
    briefcase = any("plmbriefcase" in n or n == "briefcaselist.xml" for n in low)
    members = [n for n in names if n.lower().endswith(".3dxml")]
    if not members and not briefcase:
        return None
    man = member("Manifest.xml")
    m = re.search(rb"<Root>([^<]{1,200})</Root>", man)
    docs = ([m.group(1).decode("latin-1")] if m else []) + [n for n in members if not m or n != m.group(1).decode("latin-1")]
    schema = gen = None
    for d in docs[:4]:
        data = member(d, 1 << 16)
        s = re.search(rb"<SchemaVersion>([^<]{1,16})</SchemaVersion>", data)
        g = re.search(rb"<Generator>([^<]{1,64})</Generator>", data)
        if s and not schema:
            schema = s.group(1).decode("latin-1")
        if g and not gen:
            gen = g.group(1).decode("latin-1")
        if schema and gen:
            break
    v6 = bool(gen and re.search(r"3DEXPERIENCE|Dassault Systemes V6|ENOVIA", gen, re.I))
    if v6 or briefcase:
        note = "; ".join(x for x in ("PLMBriefcase" if briefcase else "", "generator %s" % gen if gen else "",
                                     "schema %s" % schema if schema else "") if x)
        return Result("CATIA 3DXML", "V6/3DEXPERIENCE native (.3dxml, PLM)", note)
    if schema is None:
        return Result("CATIA 3DXML", "root document unreadable")
    if gen and "CATIA V5" in gen:
        return Result("CATIA 3DXML", "schema %s (V5 exporter)" % schema)
    if gen and "SOLIDWORKS" in gen.upper():
        return Result("CATIA 3DXML", "schema %s (SOLIDWORKS exporter)" % schema, gen)
    return Result("CATIA 3DXML", "schema %s (other generator)" % schema, gen or "")


# --------------------------------------------------------------------------------------------
# Text
# --------------------------------------------------------------------------------------------
def fbx_ascii_result(ts):
    m = re.match(r"; FBX (\d+)\.(\d+)\.(\d+)", ts)
    return Result("FBX", "ASCII %s.%s" % (m.group(1), m.group(2)), "FBX %s.%s.%s" % m.groups()) if m else None


def usda_result(ts):
    m = re.match(r"#usda (\d+\.\d+)", ts)
    return Result("USD", "usda %s" % m.group(1)) if m else None


def x3d_classic_result(ts):
    m = re.match(r"#X3D V(\d\.\d)", ts)
    return Result("X3D", "X3D classic V%s" % m.group(1)) if m else None


def pcd_result(ts):
    if not ts.startswith(("# .PCD", "VERSION", "# PCD")):
        return None
    v = re.search(r"(?m)^VERSION\s+(\S+)", ts[:4096])
    d = re.search(r"(?m)^DATA\s+(\S+)", ts[:4096])
    if not v or not d:
        return None
    ver = v.group(1)
    ver = "0" + ver if ver.startswith(".") else ver
    return Result("PCD", "v%s %s" % (ver, d.group(1)))


def lws_result(ts):
    m = re.match(r"LWSC\s*\n(\d+)", ts)
    return Result("LightWave", "LWS v%s" % m.group(1)) if m else None


def smd_result(ts):
    if not re.match(r"version 1\s*\n\s*nodes\b", ts):
        return None
    return Result("SMD", "SMD v1 reference" if re.search(r"(?m)^triangles\s*$", ts) else "SMD v1 animation")


def md5_result(ts):
    m = re.match(r"MD5Version (\d+)", ts)
    if not m:
        return None
    kind = "md5mesh" if "numMeshes" in ts[:4096] else "md5anim" if "numFrames" in ts[:4096] else None
    return Result("MD5", "%s v%s" % (kind, m.group(1))) if kind else None


def maya_ascii_result(ts):
    m = re.match(r"//Maya ASCII (\S+) scene", ts)
    return Result("Maya", "ASCII %s" % m.group(1)) if m else None


def ldraw_result(t):
    lines = [l.strip() for l in t[:65536].splitlines()[:300]]
    mpd = any(l.startswith("0 FILE ") for l in lines)
    strong = any(re.match(r"0 (?:!LDRAW_ORG|Name:|Author:|!LICENSE)", l) for l in lines)
    parts = sum(1 for l in lines if re.match(r"1 \d+ (?:-?[\d.]+ ){12}\S+$", l))
    if not (lines and lines[0].startswith("0") and (mpd or strong or parts >= 2)):
        return None
    return Result("LDraw", "MPD multi-part" if mpd else "LDR/DAT file")


def cgm_clear_result(ts):
    return Result("CGM", "clear text") if re.match(r"\s*BEGMF\s*['\"]", ts, re.I) else None


def dwf_ascii_result(ts):
    m = re.match(r"\(DWF V(\d+\.\d+)\)", ts)
    return Result("DWF/DWFx", "DWF V%s ASCII" % m.group(1)) if m else None


def nrrd_result(ts):
    m = re.match(r"NRRD(\d{4})\n", ts)
    return Result("NRRD", "NRRD%s" % m.group(1)) if m else None


HPGL_CMD = re.compile(r"(?:IN|PU|PD|PA|PR|SP|LT|PW|SC|IP|BP|PS|PC|OP|DF|CI|AA|AR|LB|VS|NP|CO)\s*[-\d;,.]")
HPGL2_CMD = re.compile(r"(?:BP|PS|PC|NP|FT|EA|ER|RA|RR|WU|PE|SS|TR|TD|UL|LA|RF|MC)\s*[-\d;,.]")


def hpgl_result(t):
    """HP-GL / HP-GL/2 plot stream: PCL/PJL escapes stripped, then at least six plotter commands in the first 4 KB."""
    s = re.sub(r"\x1b[%&*()][-\w.#+]*", "", t[:4096])
    s = re.sub(r"\x1b[A-Za-z@]", "", s)
    if not re.match(r"[\s;]*(?:@PJL[^\n]*\n)*[\s;]*(?:BPIN|(?:IN|PU|PD|PA|SP|OP|DF|BP|PS|PC|LT|CO|IP|SC|NP)\b)", s):
        return None
    cmds = HPGL_CMD.findall(s)
    if len(cmds) < 6:
        return None
    two = bool(HPGL2_CMD.search(s)) or bool(re.search(r"\x1b%-?\d+B", t[:64]))
    return Result("HPGL/PLT", "HP-GL/2" if two else "HP-GL")


ABAQUS_KW = {"HEADING", "NODE", "ELEMENT", "PART", "ASSEMBLY", "MATERIAL", "STEP", "NSET", "ELSET", "SOLID SECTION",
             "BOUNDARY", "INSTANCE", "END PART", "SHELL SECTION", "ELASTIC", "STATIC"}


def abaqus_result(t):
    lines = t[:65536].splitlines()[:400]
    kws = set()
    for l in lines:
        m = re.match(r"\*([A-Za-z][A-Za-z ]*?)\s*(?:,|$)", l.strip())
        if m:
            kws.add(m.group(1).upper())
    if len(kws & ABAQUS_KW) < 2 or not (lines and lines[0].lstrip().startswith("*")):
        return None
    m = re.search(r"(?m)^\*\*\s*Generated by:\s*Abaqus/CAE\s+(\S+)", t[:65536])
    return Result("Abaqus INP", "Abaqus/CAE %s" % m.group(1) if m else "keyword file, writer not stated")


SCAD_CALL = re.compile(r"\b(cube|sphere|cylinder|polyhedron|polygon|circle|square|linear_extrude|rotate_extrude|difference|"
                       r"union|intersection|translate|rotate|scale|mirror|hull|minkowski|offset|text|import|surface)\s*\(")


def openscad_result(t):
    s = t[:65536]
    if re.match(r"\s*(?:#include|#!|<\?|<!)", s):
        return None
    calls = {m.group(1) for m in SCAD_CALL.finditer(s)}
    marks = re.search(r"\$f[nas]\s*=|\bmodule\s+\w+\s*\(|\becho\s*\(|^\s*(?:include|use)\s*<[^>\n]+\.scad>", s, re.M)
    if (marks and calls) or len(calls) >= 4:
        return Result("OpenSCAD", "OpenSCAD source")
    return None


def _numbers(line):
    return re.fullmatch(r"\s*[-+]?\d*\.?\d+(?:[eE][-+]?\d+)?(?:[\s,;]+[-+]?\d*\.?\d+(?:[eE][-+]?\d+)?)*\s*", line) is not None


def point_text_result(t, ext):
    """PTS/PTX/XYZ plain-number point files.  PTX has a distinctive 10-line header; PTS and XYZ are only
    recognised with their extension (a table of numbers has no signature)."""
    ls = t[:65536].splitlines()[:40]
    if len(ls) >= 12 and re.fullmatch(r"\s*\d+\s*", ls[0]) and re.fullmatch(r"\s*\d+\s*", ls[1]) \
            and all(len(l.split()) == 3 for l in ls[2:6]) and all(len(l.split()) == 4 for l in ls[6:10]):
        return Result("PTS/PTX/XYZ text", "PTX")
    if ext == "pts" and ls and re.fullmatch(r"\s*\d+\s*", ls[0]) and all(_numbers(l) and 3 <= len(l.split()) <= 7 for l in ls[1:6]):
        return Result("PTS/PTX/XYZ text", "PTS")
    if ext == "xyz" and len(ls) >= 3 and all(_numbers(l) and 3 <= len(l.split()) <= 9 for l in ls[:5]):
        return Result("PTS/PTX/XYZ text", "XYZ")
    return None


def sniff_text(t, ts):
    """Text detectors with a distinctive first line, run early in sample_table.identify_stream."""
    for fn in (fbx_ascii_result, usda_result, x3d_classic_result, pcd_result, lws_result, smd_result, md5_result,
               maya_ascii_result, cgm_clear_result, dwf_ascii_result, nrrd_result):
        r = fn(ts)
        if r:
            return r
    return None


def sniff_text_late(t):
    """Text detectors that rest on content statistics: run after every first-line signature failed."""
    for fn in (hpgl_result, abaqus_result, ldraw_result, openscad_result):
        r = fn(t)
        if r:
            return r
    return point_text_result(t, "")  # PTX only: PTS/XYZ need the extension (ext_assisted)


# --------------------------------------------------------------------------------------------
# XML (document root decides)
# --------------------------------------------------------------------------------------------
def collada_result(s):
    if not re.search(r"<COLLADA\b", s):
        return None
    m = re.search(r'<COLLADA[^>]*\sversion="([\d.]+)"', s)
    return Result("Collada DAE", m.group(1) if m else "version missing")


def x3d_xml_result(s):
    if not re.search(r"<X3D\b", s):
        return None
    m = re.search(r"""<X3D[^>]*\sversion=["']([\d.]+)["']""", s)
    return Result("X3D", "X3D XML %s" % m.group(1) if m else "X3D XML")


def amf_result(s):
    return Result("AMF", "AMF XML") if re.search(r"<amf\b", s) else None


def _ifc_schema(s):
    """IFC schema of an ifcXML document from its namespace (`.../ifcXML/IFC4/Add2`, `.../IFC2x3/FINAL`)."""
    m = re.search(r"ifcXML/(IFC\w+?)(?:/|\")", s)
    if not m:
        m = re.search(r"schema:\s+(IFC\w+)", s)
    return m.group(1).replace("X", "x") if m else None


def ifcxml_result(s):
    if not (re.search(r"<(?:\w+:)?ifcXML\b", s) or re.search(r"<\w+:iso_10303_28\b", s) and "ifcXML" in s):
        return None
    sch = _ifc_schema(s)
    return Result("IFC", "ifcXML %s" % sch if sch else "ifcXML")


def citygml_result(s):
    if not re.search(r"<(?:\w+:)?CityModel\b", s):
        return None
    vs = re.findall(r"opengis\.net/citygml/(?:[a-z]+/)?(\d\.\d)", s[:8192])
    return Result("CityGML", "CityGML %s" % max(vs) if vs else "CityGML (version not in namespace)")


def gbxml_result(s):
    if not re.search(r"<gbXML\b", s):
        return None
    m = re.search(r'<gbXML[^>]*\sversion="([\d.]+)"', s)
    return Result("gbXML", "gbXML %s" % m.group(1) if m else "gbXML")


def threedxml_plain_result(s):
    if "<Model_3dxml" not in s and "www.3ds.com/xsd/3DXML" not in s:
        return None
    m = re.search(r"<SchemaVersion>([\d.]+)</SchemaVersion>", s)
    g = re.search(r"<Generator>([^<]{1,64})</Generator>", s)
    return Result("CATIA 3DXML", "plain XML schema %s" % m.group(1) if m else "plain XML (schema not found)",
                  g.group(1) if g else "")


def stepxml_result(s):
    """ISO 10303-28 XML: root element `Uos` (units of serialization), namespace usually `urn:iso.org:standard:10303:...`."""
    if re.search(r"<(?:\w+:)?Uos\b", s):
        return Result("STEP-XML (ISO 10303-28)", "STEP-XML (Uos)", "" if "10303" in s else "no 10303 namespace")
    return None


def ogre_result(s):
    """Ogre XML: root `<mesh>` (with sharedgeometry or submeshes) or root `<skeleton>` (with bones)."""
    root = re.match(r"\s*(?:<\?xml[^>]*\?>\s*)?(?:<!--.*?-->\s*)*<(mesh|skeleton)\b", s, re.S)
    if root and root.group(1) == "mesh" and re.search(r"<(?:sharedgeometry|submeshes?)\b", s):
        return Result("Ogre XML", "mesh.xml")
    if root and root.group(1) == "skeleton" and "<bones" in s:
        return Result("Ogre XML", "skeleton.xml")
    return None


XML_SNIFFERS = (collada_result, x3d_xml_result, amf_result, ifcxml_result, citygml_result, gbxml_result,
                threedxml_plain_result, stepxml_result, ogre_result)


def sniff_xml(s):
    for fn in XML_SNIFFERS:
        r = fn(s)
        if r:
            return r
    return None


# --------------------------------------------------------------------------------------------
# JSON
# --------------------------------------------------------------------------------------------
def cityjson_result(doc):
    if isinstance(doc, dict) and doc.get("type") == "CityJSON":
        return Result("CityJSON", "CityJSON %s" % doc.get("version", "?"))
    return None


def cityjson_head_result(t):
    """CityJSON whose text does not parse (truncated fixtures): type and version read from the head."""
    if re.match(r'\s*\{\s*"type"\s*:\s*"CityJSON"', t[:200]):
        m = re.search(r'"version"\s*:\s*"([\d.]+)"', t[:400])
        return Result("CityJSON", "CityJSON %s" % (m.group(1) if m else "?"), "JSON does not parse")
    return None


# --------------------------------------------------------------------------------------------
# zip members
# --------------------------------------------------------------------------------------------
def dwfx_result(low, member):
    if "_rels/.rels" in low and any(n.endswith((".dwfseq", ".fdseq")) for n in low):
        dwf = any(n.startswith("dwf/") for n in low)
        return Result("DWF/DWFx", "DWFx (XPS package)", "with DWF sections" if dwf else "no DWF sections")
    return None


def dwf_zip_result(low, member, prefix):
    """DWF 6: a zip with manifest.xml, optionally behind the 12-byte `(DWF V06.00)` prefix."""
    prefixed = prefix.startswith(b"(DWF V")
    if "manifest.xml" not in low or not (prefixed or any(n.endswith((".w2d", ".w3d")) or "eplot" in n for n in low)):
        return None
    m = re.search(rb'version="([\d.]+)"', member("manifest.xml", 1 << 14))
    ver = m.group(1).decode() if m else "?"
    if prefixed:
        return Result("DWF/DWFx", "%s (zip with prefix)" % prefix[1:11].decode("latin-1"), "manifest %s" % ver)
    return Result("DWF/DWFx", "DWF zip without prefix, manifest %s" % ver)


def bcf_result(low, member):
    if "bcf.version" not in low:
        return None
    m = re.search(rb'VersionId="([\d.]+)"', member("bcf.version", 1 << 12))
    return Result("BCF", "BCF %s zip" % m.group(1).decode() if m else "BCF zip")


def ifczip_result(names, low, member):
    inner = next((n for n in names if n.lower().endswith((".ifc", ".ifcxml"))), None)
    if not inner:
        return None
    d = member(inner, 1 << 16)
    if inner.lower().endswith(".ifc"):
        m = re.search(rb"FILE_SCHEMA\s*\(\s*\(\s*'([^']*)'", d)
        sch = m.group(1).decode("latin-1").replace("X", "x") if m else None
    else:
        r = ifcxml_result(d.decode("utf-8", "replace"))
        sch = r.variant.split(" ", 1)[1] if r and " " in r.variant else None
    return Result("IFC", "ifcZIP %s" % sch if sch else "ifcZIP")


def edrawings_result(low, member):
    if "emodel" not in low or "scene.xml" not in low:
        return None
    m = re.match(rb";; HSF (V[\d.]+)", member("eModel", 64))
    return Result("eDrawings", "HSF %s, zip" % m.group(1).decode() if m else "zip (HSF version not read)")


def creoview_result(low):
    ext = {n.rsplit(".", 1)[-1] for n in low if "." in n}
    if ext & {"pvs", "pvi"} or ("ol" in ext and ext & {"pvs", "pvi", "pvz"}):
        return Result("Creo View", "PVZ zip (%s)" % "/".join(sorted(ext & {"pvi", "pvs", "ol"})))
    return None


def slpk_result(low, member):
    if not any(n in low for n in ("3dscenelayer.json.gz", "3dscenelayer.json")):
        return None
    name = "3dSceneLayer.json.gz" if "3dscenelayer.json.gz" in low else "3dSceneLayer.json"
    d = member(name, 1 << 16)
    if name.endswith(".gz"):
        try:
            d = zlib.decompressobj(31).decompress(d, 1 << 16)
        except zlib.error:
            d = b""
    m = re.search(rb'"version"\s*:\s*"([\d.]+)"', d)
    return Result("I3S SLPK", "SLPK I3S %s" % m.group(1).decode() if m else "SLPK (I3S version not read)")


def zae_result(names, low, member):
    dae = next((n for n in names if n.lower().endswith(".dae")), None)
    if not dae:
        return None
    r = collada_result(member(dae, 1 << 14).decode("utf-8", "replace"))
    return Result("Collada DAE", "zae (zip) %s" % (r.variant if r else "?"))


def sniff_zip(names, low, member, prefix):
    """Zip containers added by this module; the caller keeps its own (3DXML, 3MF, FCStd, Fusion, USDZ, ...)."""
    return (dwfx_result(low, member) or dwf_zip_result(low, member, prefix) or bcf_result(low, member)
            or edrawings_result(low, member) or creoview_result(low) or slpk_result(low, member)
            or zae_result(names, low, member))


# --------------------------------------------------------------------------------------------
# OLE streams
# --------------------------------------------------------------------------------------------
def revit_result(o, names):
    """Revit: `BasicFileInfo` holds UTF-16 text `Format: <year>` (2019+) or `Autodesk Revit <year>` (older)."""
    if "BasicFileInfo" not in names or "Formats" not in names:
        return None
    b = o.stream("BasicFileInfo", 1 << 16) or b""
    m = re.search(utf16("Format: ") + rb"((?:\d\x00){4})", b) or re.search(utf16("Autodesk Revit ") + rb"((?:\d\x00){4})", b)
    year = m.group(1).decode("utf-16-le") if m else "?"
    kind = "family/template" if "PartAtom" in names else "project" if "ProjectInformation" in names else "other"
    return Result("Autodesk Revit", "%s %s" % (year, kind))


def dgn_v8_result(names):
    if "Dgn~H" in names or "Dgn~S" in names:
        return Result("MicroStation DGN", "V8 (OLE2)", "ODA Teigha" if "Oda~SH" in names else "")
    return None


def max_result(names):
    if "ClassDirectory3" in names and "Scene" in names:
        return Result("3ds Max", "OLE (ClassDirectory3)")
    return None


def solid_edge_result(o, names):
    """Solid Edge: `BuildVersions` + `DocVersion2` + Parasolid streams; the low 16 bits of the first
    BuildVersions word are the version number (104 = ST4)."""
    if not ({"BuildVersions", "DocVersion2"} <= set(names) and ("PARASOLID" in names or "PSMroots" in names)):
        return None
    b = o.stream("BuildVersions", 64) or b""
    v = u16(b, 0)
    return Result("Solid Edge", "Solid Edge V%d" % v if v else "Solid Edge (version not read)")


def inventor_stamp(o):
    """Inventor: RSeDb carries the database stamp (0x4016.. rising with the writing release) twice around the
    last-save FILETIME; no release string is stored in readable form."""
    b = o.stream("RSeDb", 128) or b""
    if len(b) < 42 or b[16:20] != b"\x1f\0\0\0":
        return None
    stamp = u16(b, 22)
    return stamp if stamp and (stamp >> 8) == 0x40 else None


def sniff_ole(o, names):
    return (revit_result(o, names) or dgn_v8_result(names) or max_result(names) or solid_edge_result(o, names)
            or solidworks_ole_result(names))


# --------------------------------------------------------------------------------------------
# SolidWorks 2015+ container (rule: marker 00 00 00 04 at +4 and a valid first entry header)
# --------------------------------------------------------------------------------------------
def _nibble_swap(b):
    return bytes(((c & 0xF) << 4) | (c >> 4) for c in b)


def solidworks_result(path, size, h):
    """SolidWorks 2015+: 4 bytes, `00 00 00 04`, then zip-like local headers (`14 00 06 00 08 00`, time, date, crc,
    csize, usize, namelen, extralen, little endian) whose names are nibble-swapped.  The entry
    `_MO_VERSION_NNNNN/...` gives the release: 2007 + N/1000 (inferred from the pattern 8000 = 2015 ... 19000 = 2026)."""
    if size < 4096 or h[4:8] != b"\0\0\0\x04":
        return None
    o = h.find(b"\x14\0\x06\0\x08\0", 8, 128)  # first entry header: right after a short random prefix
    nl = u16(h, o + 22) if o > 0 else None
    if not nl or not 1 <= nl <= 128 or not re.match(rb"[ -~]+$", _nibble_swap(h[o + 26:o + 26 + nl])):
        return None
    try:
        with open(path, "rb") as f:
            d = f.read(16 << 20)
    except OSError:
        return Result("SolidWorks", "2015+ container, release not read")
    for m in re.finditer(rb"\x14\x00\x06\x00\x08\x00", d):
        o = m.start()
        n = u16(d, o + 22)
        if not n or not 1 <= n <= 128:
            continue
        mm = re.match(rb"_MO_VERSION_(\d{4,6})/", _nibble_swap(d[o + 26:o + 26 + n]))
        if mm:
            return Result("SolidWorks", "2015+ container, SW%d" % (2007 + int(mm.group(1)) // 1000),
                          "_MO_VERSION_%s" % mm.group(1).decode())
    return Result("SolidWorks", "2015+ container, release not found")


# --------------------------------------------------------------------------------------------
# Extension-assisted rules (content alone is not a signature): the only place where the extension counts
# --------------------------------------------------------------------------------------------
def ext_assisted(ext, h, t):
    """HDF5-based legacy Alembic (.abc), plain-number point files (.pts/.xyz), X3D binary (.x3db)."""
    r = hdf5_alembic_result(h, ext)
    if r:
        return r
    if ext in ("pts", "xyz"):
        return point_text_result(t, ext)
    if ext == "x3db" and (h[:4] == b"\xe0\0\0\x01" or h[:4] == b"$EXI"):
        return Result("X3D", "X3D binary (Fast Infoset/EXI)")
    return None


# --------------------------------------------------------------------------------------------
# glTF extension rows
# --------------------------------------------------------------------------------------------
def gltf_ext_names(doc):
    """Names of the extensions a glTF document uses or requires (list, sorted)."""
    out = set()
    for key in ("extensionsUsed", "extensionsRequired"):
        v = doc.get(key)
        if isinstance(v, list):
            out.update(x for x in v if isinstance(x, str))
    return sorted(out)


def gltf_ext_note(doc):
    ext = gltf_ext_names(doc)
    return "ext:" + ",".join(ext) if ext else ""


def ole_for(path):
    try:
        return Ole(path)
    except Exception:
        return None


def solidworks_ole_result(names):
    """SolidWorks before the 2015 container: an OLE file with `_MO_VERSION_NNNN` storages (same release rule)."""
    for n in names:
        m = re.match(r"_MO_VERSION_(\d{4,6})$", n)
        if m:
            sw = 2007 + int(m.group(1)) // 1000
            return Result("SolidWorks", "pre-2015 (OLE), SW%d" % sw if sw < 2015 else "OLE container, SW%d" % sw,
                          "_MO_VERSION_%s" % m.group(1))
    return None
