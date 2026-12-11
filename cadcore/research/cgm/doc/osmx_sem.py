"""OSMX semantic layer: a stream as objects with named fields, names as strings.

decode(d) -> Doc (dict); build(Doc) -> bytes. The name table is not stored: build() makes it
from the names in first-use order (objects, relations, extension records), then Doc['extra_names'].
"""
import struct
from osmx import compact, put_compact, put_frame, frame, parse, u32, P32, put_ref

# ---------------- reader
class Rd:
    def __init__(s, b, names): s.b = b; s.i = 0; s.n = names
    def end(s): return s.i >= len(s.b)
    def peek(s): return s.b[s.i]
    def u8(s): s.i += 1; return s.b[s.i - 1]
    def raw(s, n): s.i += n; return s.b[s.i - n:s.i]
    def c(s): v, s.i = compact(s.b, s.i); return v
    def sc(s):
        v = s.c(); return v - (1 << 32) if v >= 1 << 31 else v
    def r(s):
        x = s.b[s.i]
        if x == 0x32: v = u32(s.b, s.i + 1) - 1; s.i += 5
        else: assert 0x34 <= x <= 0xfd, 'ref %02x at %d' % (x, s.i); v = x - 0x34; s.i += 1
        return s.n[v].decode('latin1')
    def u32(s): v = u32(s.b, s.i); s.i += 4; return v
    def link(s): assert s.u8() == 0xe5; return s.raw(s.u32())
    def guid(s): assert s.u8() == 0xf6; return s.raw(16)
    def fe(s):
        if s.peek() == 0xfe: s.i += 1; return True
        return False

# ---------------- writer
class Wr:
    def __init__(s, pool): s.o = bytearray(); s.p = pool
    def u8(s, v): s.o.append(v)
    def raw(s, b): s.o += b
    def c(s, v): s.o += put_compact(v)
    def sc(s, v): s.o += put_compact(v & 0xffffffff)
    def r(s, name): s.o += put_ref(s.p.ref(name))
    def link(s, b): s.o += b'\xe5' + P32(len(b)) + b
    def guid(s, g): s.o += b'\xf6' + g

class Pool:
    """name table in first-use order"""
    def __init__(s): s.ix = {}; s.names = []
    def ref(s, name):
        if name not in s.ix: s.ix[name] = len(s.names); s.names.append(name)
        return s.ix[name]

# ---------------- attribute values
REAL = (0x07, 0x15); REF = (0x12, 0x1d)
def rd_real(R):
    x = R.peek()
    if x == 0xe6: R.u8(); return ('f64', struct.unpack('<d', R.raw(8))[0])
    if x in (0xe7, 0xe8, 0xe9): return ('k', R.u8())
    return ('c', R.c())
def wr_real(W, v):
    if v[0] == 'f64': W.u8(0xe6); W.raw(struct.pack('<d', v[1]))
    elif v[0] == 'k': W.u8(v[1])
    else: W.c(v[1])

def rd_value(R, kind, inlist=False):
    if R.fe(): return None
    if kind in REAL: return rd_real(R)
    if kind in REF: return ('r', R.r())
    if kind == 0x18:
        n = R.c(); y = R.peek()
        if y == 0xe5: t = ('link', R.link())
        elif y == 0xec: R.u8(); t = ('str', R.raw(R.u8()))
        else: assert y == 0xe8, 'r18'; R.u8(); t = ('e8', R.raw(2))
        return ('obj', n, t, R.c() if inlist else None)
    if kind == 0x0a:
        n = R.c(); z = R.c(); return ('bytes', z, R.raw(n))
    return ('c', R.c())
def wr_value(W, kind, v):
    if v is None: W.u8(0xfe); return
    if kind in REAL: wr_real(W, v); return
    if v[0] == 'r': W.r(v[1]); return
    if v[0] == 'obj':
        W.c(v[1]); t = v[2]
        if t[0] == 'link': W.link(t[1])
        elif t[0] == 'str': W.u8(0xec); W.u8(len(t[1])); W.raw(t[1])
        else: W.u8(0xe8); W.raw(t[1])
        if v[3] is not None: W.c(v[3])
        return
    if v[0] == 'bytes': W.c(len(v[2])); W.c(v[1]); W.raw(v[2]); return
    W.c(v[1])

# ---------------- object header (layout A)
def rd_header(R):
    h = {'f0': R.u8(), 'f1': R.u8(), 'class': R.r(), 'name': R.r(), 'id': None}
    assert R.u8() == 0xea; h['id'] = R.u32()
    if R.peek() == 0xfe: R.u8(); h['guid'] = R.guid(); h['stamp'] = None
    else: h['stamp'] = (R.c(), R.u8()); h['guid'] = None
    h['x8'] = R.c() if h['f1'] & 8 else None
    h['t'] = [R.c(), R.c(), R.c()]
    h['mode'] = R.u8()
    h['refs'] = [R.r() for _ in range(R.c())] if h['f0'] & 8 else None
    if R.peek() == 0xe5: h['link'] = R.link()
    elif R.peek() == 0xfd: R.u8(); h['link'] = 'fd'
    else: h['link'] = None
    h['end'] = R.c()
    assert R.end(), 'header'
    return h
def wr_header(W, h):
    W.u8(h['f0']); W.u8(h['f1']); W.r(h['class']); W.r(h['name']); W.u8(0xea); W.raw(P32(h['id']))
    if h['guid'] is not None: W.u8(0xfe); W.guid(h['guid'])
    else: W.c(h['stamp'][0]); W.u8(h['stamp'][1])
    if h['f1'] & 8: W.c(h['x8'])
    for v in h['t']: W.c(v)
    W.u8(h['mode'])
    if h['f0'] & 8: W.c(len(h['refs'])); [W.r(x) for x in h['refs']]
    if h['link'] == 'fd': W.u8(0xfd)
    elif h['link'] is not None: W.link(h['link'])
    W.c(h['end'])

# ---------------- attributes
def rd_attrs(R):
    out = []
    while not R.end() and R.peek() != 0xfe:
        a = {'name': R.r(), 'key': R.c()}
        assert R.peek() in (0xe8, 0xe9), 'type'
        t = R.raw(3 if R.peek() == 0xe8 else 4); a['type'] = t; a['tname'] = R.r()
        if R.fe(): a['value'] = None
        elif t[1] & 0x20:
            n = R.c()
            if not n: a['value'] = ('list', None, [])
            else:
                z = R.c()
                a['value'] = ('list', z, R.raw(n) if t[2] == 0x0a else [rd_value(R, t[2], True) for _ in range(n)])
        else: a['value'] = ('one', rd_value(R, t[2]))
        if len(t) == 4 and t[3] & 1:
            assert R.u8() == 0x88
            b = {'r1': [rd_value(R, 7) for _ in range(R.c())], 'z': [R.c(), R.c(), R.c()]}
            b['k1'] = R.sc(); b['refs1'] = [R.r() for _ in range(max(0, -b['k1']))]
            b['r2'] = [rd_value(R, 7) for _ in range(R.c())]
            b['k2'] = R.sc(); b['refs2'] = [R.r() for _ in range(max(0, -b['k2']))]
            a['block'] = b
        assert R.u8() == 0xfe, 'end'
        out.append(a)
    closed = not R.end()
    if closed: R.u8()
    return out, closed
def wr_attrs(W, attrs, closed):
    for a in attrs:
        W.r(a['name']); W.c(a['key']); t = a['type']; W.raw(t); W.r(a['tname'])
        v = a['value']
        if v is None: W.u8(0xfe)
        elif v[0] == 'list':
            if v[1] is None: W.c(0)
            else:
                W.c(len(v[2])); W.c(v[1])
                if t[2] == 0x0a: W.raw(v[2])
                else: [wr_value(W, t[2], x) for x in v[2]]
        else: wr_value(W, t[2], v[1])
        if 'block' in a:
            b = a['block']; W.u8(0x88)
            W.c(len(b['r1'])); [wr_value(W, 7, x) for x in b['r1']]
            for v in b['z']: W.c(v)
            W.sc(b['k1']); [W.r(x) for x in b['refs1']]
            W.c(len(b['r2'])); [wr_value(W, 7, x) for x in b['r2']]
            W.sc(b['k2']); [W.r(x) for x in b['refs2']]
        W.u8(0xfe)
    if closed: W.u8(0xfe)

# ---------------- trailer
def rd_trailer(R, kind):
    t = {'param': None, 'stamp': None, 'guid': None}
    if R.end(): return t
    if kind == 2:
        a = R.c(); k = R.c(); b = R.c(); unit = R.r()
        t['param'] = {'a': a, 'kind': k, 'b': b, 'unit': unit, 'value': rd_value(R, k)}
    if R.end(): return t
    if R.peek() == 0xfe: R.u8(); t['guid'] = R.guid()
    else: t['stamp'] = (R.c(), R.u8())
    assert R.end(), 'trailer'
    return t
def wr_trailer(W, t):
    p = t['param']
    if p: W.c(p['a']); W.c(p['kind']); W.c(p['b']); W.r(p['unit']); wr_value(W, p['kind'], p['value'])
    if t['guid'] is not None: W.u8(0xfe); W.guid(t['guid'])
    elif t['stamp'] is not None: W.c(t['stamp'][0]); W.u8(t['stamp'][1])

# ---------------- relations (one record per object)
def rd_hv(R):
    x = R.peek()
    if x == 0xe5: return ('link', R.link())
    if x == 0xf6: return ('guid', R.guid())
    return ('c', R.c())
def wr_hv(W, v):
    if v[0] == 'link': W.link(v[1])
    elif v[0] == 'guid': W.guid(v[1])
    else: W.c(v[1])
def rd_rv(R):
    x = R.peek()
    if x == 0xfd:   # another object's attribute: object by index, or by link into another document
        R.u8()
        if R.peek() == 0xe5: l = R.link(); return ('fdl', l, R.c(), R.r())
        return ('fd', R.c(), R.r())
    if x == 0x05: R.u8(); return ('05', R.c())
    if x == 0xe5: return ('link', R.link(), R.c())
    return ('c', R.c())
def wr_rv(W, v):
    if v[0] == 'fd': W.u8(0xfd); W.c(v[1]); W.r(v[2])
    elif v[0] == 'fdl': W.u8(0xfd); W.link(v[1]); W.c(v[2]); W.r(v[3])
    elif v[0] == '05': W.u8(0x05); W.c(v[1])
    elif v[0] == 'link': W.link(v[1]); W.c(v[2])
    else: W.c(v[1])

def rd_item(R):
    if R.fe(): return (None, None)
    v = rd_rv(R); return (v, R.c())

def rd_relation(R, types):
    f = R.u8(); h = {'f': f}
    h['ref'] = R.r() if f & 1 else None
    h['idx'] = R.c() if f & 2 else None
    if f & 4: h['b4'] = None if f & 1 else R.u8(); h['v4'] = rd_hv(R)
    h['c8'] = R.c() if f & 8 else None
    h['v10'] = rd_hv(R) if f & 0x10 else None
    h['v40'] = rd_hv(R) if f & 0x40 else None
    body, R.i = frame(R.b, R.i, 0x0a); assert R.end(), 'relation frame'
    B = Rd(body, R.n); vals = []
    while not B.end() and B.peek() != 0xfe:
        name = B.r(); t = types.get(name); assert t is not None, 'name not an attribute'
        if t[1] & 0x20 and B.peek() == 0xfd: vals.append((name, ('one', rd_rv(B))))
        elif t[1] & 0x20:
            k = B.c()
            if not k: vals.append((name, ('list', None, [])))
            else:
                z = B.c(); vals.append((name, ('list', z, [rd_item(B) for _ in range(k)])))
        else: vals.append((name, ('one', rd_rv(B))))
    closed = not B.end()
    if closed: B.u8()
    assert B.end(), 'relation body'
    h['values'] = vals; h['closed'] = closed
    return h
def wr_relation(W, h):
    f = h['f']; W.u8(f)
    if f & 1: W.r(h['ref'])
    if f & 2: W.c(h['idx'])
    if f & 4:
        if not f & 1: W.u8(h['b4'])
        wr_hv(W, h['v4'])
    if f & 8: W.c(h['c8'])
    if f & 0x10: wr_hv(W, h['v10'])
    if f & 0x40: wr_hv(W, h['v40'])
    B = Wr(W.p)
    for name, v in h['values']:
        B.r(name)
        if v[0] == 'list':
            if v[1] is None: B.c(0)
            else:
                B.c(len(v[2])); B.c(v[1])
                for rv, c in v[2]:
                    if rv is None: B.u8(0xfe)
                    else: wr_rv(B, rv); B.c(c)
        else: wr_rv(B, v[1])
    if h['closed']: B.u8(0xfe)
    W.raw(put_frame(0x0a, bytes(B.o)))

# ---------------- extension records (frame 7c 0b, one record per object)
def rd_ext_value(R, code):
    x = R.peek()
    if code == 0: return None
    if code in (11, 14): return ('r', R.r())
    if code == 13: assert 0xe8 <= x <= 0xef, 'packed'; R.u8(); return ('packed', x, R.raw(x - 0xe6))
    if code == 6: return rd_real(R)
    if 2 <= code <= 5: return ('c', R.c())
    raise ValueError('extension code %d' % code)
def wr_ext_value(W, code, v):
    if v is None: return
    if v[0] == 'r': W.r(v[1])
    elif v[0] == 'packed': W.u8(v[1]); W.raw(v[2])
    elif code == 6: wr_real(W, v)
    else: W.c(v[1])
def rd_ext(R):
    out = []
    for _ in range(R.c()):
        name = R.r(); code = R.c(); out.append((name, code, rd_ext_value(R, code)))
    return out
def wr_ext(W, rec):
    W.c(len(rec))
    for name, code, v in rec: W.r(name); W.c(code); wr_ext_value(W, code, v)

# ---------------- link table
def rd_links(R):
    n = R.c(); out = []
    while not R.end():
        e = {'c': R.c(), 'links': []}
        while not R.end() and R.peek() == 0xe5: e['links'].append(R.link())
        e['e6'] = None
        if not R.end() and R.peek() == 0xe6: R.u8(); e['e6'] = R.c()
        out.append(e)
    return n, out
def wr_links(W, n, entries):
    W.c(n)
    for e in entries:
        W.c(e['c']); [W.link(x) for x in e['links']]
        if e['e6'] is not None: W.u8(0xe6); W.c(e['e6'])

# ---------------- whole stream
def decode(d):
    r = parse(d); names = r['names']
    doc = {k: r[k] for k in ('version', 'options', 'release', 'ls', 'links_tag', 'count')}
    if r['links_tag'] == 0x0c: doc['links_count'], doc['links'] = rd_links(Rd(r['links'], names))
    else: doc['links'] = r['links']
    objs = []; ob = r['objects']; q = 0
    while ob[q:q + 2] == b'\x7c\x05':
        L = u32(ob, q + 2); b = ob[q + 6:q + L]; q += L
        kind = b[0]; assert kind in (0, 2, 7) and b[1:3] == b'\x7c\x06', 'object kind %d' % kind
        hb, p = frame(b, 1, 0x06); ab, p = frame(b, p, 0x07)
        o = {'kind': kind, 'header': rd_header(Rd(hb, names))}
        o['attrs'], o['closed'] = rd_attrs_full(ab, names)
        o['trailer'] = rd_trailer(Rd(b[p:], names), kind)
        objs.append(o)
    assert ob[q:] == b'\xde', 'objects end'
    rb = r['relations']; q = 0; k = 0
    while q < len(rb):
        R = Rd(rb, names); body, q = frame(rb, q, 0x09)
        types = {}
        if k < len(objs):
            for a in objs[k]['attrs']: types.setdefault(a['name'], a['type'])
        rel = rd_relation(Rd(body, names), types)
        if k < len(objs): objs[k]['relation'] = rel
        else: doc.setdefault('more_relations', []).append(rel)
        k += 1
    for o in objs[k:]: o['relation'] = None
    R = Rd(r['tail'], names); k = 0
    while not R.end():
        rec = rd_ext(R)
        if k < len(objs): objs[k]['ext'] = rec
        else: doc.setdefault('more_ext', []).append(rec)
        k += 1
    for o in objs[k:]: o['ext'] = None
    doc['objects'] = objs
    # names no record uses, kept in table order after the used ones
    used = build_pool(doc).names
    doc['extra_names'] = [n.decode('latin1') for n in names if n.decode('latin1') not in set(used)]
    return doc

def rd_attrs_full(ab, names):
    R = Rd(ab, names); attrs, closed = rd_attrs(R); assert R.end(), 'attributes'
    return attrs, closed

def encode_parts(doc, pool):
    obj = bytearray()
    for o in doc['objects']:
        H = Wr(pool); wr_header(H, o['header'])
        A = Wr(pool); wr_attrs(A, o['attrs'], o['closed'])
        T = Wr(pool); wr_trailer(T, o['trailer'])
        obj += put_frame(5, bytes([o['kind']]) + put_frame(6, bytes(H.o)) + put_frame(7, bytes(A.o)) + bytes(T.o))
    obj += b'\xde'
    rel = bytearray()
    for h in [o['relation'] for o in doc['objects'] if o['relation'] is not None] + doc.get('more_relations', []):
        W = Wr(pool); wr_relation(W, h); rel += put_frame(9, bytes(W.o))
    E = Wr(pool)
    for rec in [o['ext'] for o in doc['objects'] if o['ext'] is not None] + doc.get('more_ext', []): wr_ext(E, rec)
    return bytes(obj), bytes(rel), bytes(E.o)

def build_pool(doc):
    pool = Pool(); encode_parts(doc, pool); return pool

def build(doc):
    pool = Pool()
    obj, rel, ext = encode_parts(doc, pool)
    for n in doc.get('extra_names', []): pool.ref(n)
    if doc['links_tag'] == 0x0c: L = Wr(pool); wr_links(L, doc['links_count'], doc['links']); links = bytes(L.o)
    else: links = doc['links']
    o = bytearray(b'OSMX' + bytes([doc['version']]) + b'\x82\x00' + P32(len(doc['options'])) + doc['options'])
    o += bytes([len(doc['release']) + 1]) + doc['release']
    if doc['ls'] is not None: o += b'\xe7' + bytes([doc['ls']])
    if doc['version'] >= 0xa6: o += b'LS=0'
    body = put_frame(doc['links_tag'], links) + put_compact(doc['count']) + put_frame(4, obj) + put_frame(8, rel) + put_frame(0x0b, ext) + b'\xfe'
    from osmx import put_names
    o += P32(len(o) + 4 + len(body)) + body + put_frame(2, put_names([n.encode('latin1') for n in pool.names]))
    return bytes(o)
