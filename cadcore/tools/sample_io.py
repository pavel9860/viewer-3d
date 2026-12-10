#!/usr/bin/env python3
"""Shared byte-level helpers of the sample tools: result record, text decoding, bounds-checked OLE reader.

Own code, standard library only; imported by sample_table.py and sample_formats.py.
"""
import struct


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
        self.base = max(512, self.ssz)  # version 4 files (4096-byte sectors) have a 4096-byte header
        self.nsec = max(0, (self.size - self.base) // self.ssz)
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
        return self.read(self.base + s * self.ssz, self.ssz)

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
