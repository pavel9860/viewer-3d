#!/usr/bin/env python3
"""Feature records of cadcore (cadcli features) against the Python semantic layer (research/cgm/doc/osmx_sem.py).

usage: feature_compare.py CADCLI LIST [--limit N]      LIST: one CATPart path per line
For every part whose CATPrtCont the Python layer decodes, the C++ records must have the same objects in the same order:
id, kind, class (type), name, containment (_FtrList: parent, children) and, as a second figure, the parameters.
Prints the agreement counts; exits 1 on any disagreement of the first kind. Python is the reference (U6).
"""
import os, struct, subprocess, sys
sys.dont_write_bytecode = True
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', 'research', 'cgm', 'doc'))
import conts, osmx_sem as S

def esc(t):
    return t.replace('\\', '\\\\').replace('\t', '\\t').replace('\n', '\\n').replace('|', '\\p')

def real_text(x):
    for p in range(1, 18):
        s = '%.*g' % (p, x)
        if float(s) == x: return s
    return s

def hexs(b, limit):
    return b[:limit].hex() + ('...' if len(b) > limit else '')

def val(v, real):
    if v is None: return ''
    t = v[0]
    if t == 'f64': return real_text(v[1])
    if t == 'k':
        if real: return {0xe7: '1', 0xe8: '0', 0xe9: '-1'}.get(v[1], 'const %02x' % v[1])
        return 'const %02x' % v[1]
    if t == 'c': return str(v[1])
    if t == 'r': return v[1]
    if t == 'obj':
        s = 'ref %d' % v[1]; tg = v[2]
        if tg[0] == 'str': s += ' "%s"' % tg[1].decode('latin1')
        elif tg[1]: s += (' link ' if tg[0] == 'link' else ' ') + hexs(tg[1], 8)
        return s
    if t == 'bytes': return 'bytes %d' % len(v[2])
    return '?' + t

def attr_param(a):
    kind = a['type'][2]; real = kind in (0x07, 0x15); v = a['value']
    if v is None: return None
    if v[0] == 'list':
        if v[1] is None: return None
        if kind == 0x0a: txt = 'bytes %d' % len(v[2])
        else: txt = '[' + ' '.join('-' if x is None else val(x, real) for x in v[2]) + ']'
    else: txt = val(v[1], real)
    return (a['name'], txt) if txt else None

def python_side(path):
    cs = conts.containers(path); d = cs.get('CATPrtCont')
    if d is None or not d.startswith(b'OSMX'): return None
    doc = S.decode(d)
    objs = doc['objects']; by = {o['header']['id']: i for i, o in enumerate(objs)}
    kids = [[] for _ in objs]; parent = [-1] * len(objs)
    for i, o in enumerate(objs):
        r = o['relation']
        if not r: continue
        for name, v in r['values']:
            if name != '_FtrList' or v[0] != 'list': continue
            for rv, _ in v[2]:
                if rv is None: continue
                j = by[rv[1]]
                kids[i].append(j)
                if parent[j] < 0 and j != i: parent[j] = i
    out = []
    for i, o in enumerate(objs):
        h = o['header']; ps = []
        for a in o['attrs']:
            p = attr_param(a)
            if p: ps.append('%s=%s' % (esc(p[0]), esc(p[1])))
        pr = o['trailer']['param']
        if pr: ps.append('value=%s%s' % (esc(val(pr['value'], pr['kind'] in (7, 0x15))), ' ' + esc(pr['unit']) if pr['unit'] else ''))
        for name, code, v in (o['ext'] or []):
            if v is None: t = ''
            elif v[0] == 'r': t = v[1]
            elif v[0] == 'packed': t = 'packed ' + hexs(v[2], 24)
            elif code == 6: t = val(v, True)
            else: t = str(v[1])
            ps.append('%s=%s' % (esc(name), esc(t)))
        out.append(('\t'.join([str(i), str(h['id']), str(o['kind']), esc(h['class']), esc(h['name']), str(parent[i]), ','.join(map(str, kids[i]))]), '|'.join(ps)))
    return out

def main():
    cli, lst = sys.argv[1], sys.argv[2]
    limit = int(sys.argv[4]) if len(sys.argv) > 4 and sys.argv[3] == '--limit' else None
    files = [l for l in open(lst).read().split('\n') if l][:limit]
    cpp = {}; cur = None
    for k in range(0, len(files), 50):
        r = subprocess.run([cli, 'features'] + files[k:k + 50], capture_output=True)
        # bytes as latin-1, like the Python layer's names (no newline translation: strings hold CR LF)
        for line in r.stdout.decode('latin1').split('\n'):
            f = line.split('\t')
            if len(f) > 1 and f[0] in ('P', 'N', 'E'): f[1] = f[1].encode('latin1').decode('utf-8', 'replace')
            if f[0] == 'P': cur = f[1]; cpp[cur] = {'complete': f[2] == '1', 'rows': []}
            elif f[0] == 'F': cpp[cur]['rows'].append(('\t'.join(f[1:8]), f[8] if len(f) > 8 else ''))
            elif f[0] in ('N', 'E'): cpp[f[1]] = {'complete': None, 'rows': None}
    total = same = psame = py_ok = outline = none = 0; bad = []
    for f in files:
        total += 1
        try: ref = python_side(f)
        except Exception: ref = None
        c = cpp.get(f)
        if ref is not None:
            py_ok += 1
            if c and c['rows'] is not None and c['complete'] and [r[0] for r in c['rows']] == [r[0] for r in ref]:
                same += 1
                if [r[1] for r in c['rows']] == [r[1] for r in ref]: psame += 1
                else: bad.append(('params', f))
            else: bad.append(('records', f))
        elif c and c['rows'] is not None: outline += 1
        else: none += 1
    print('parts %d: python decodes %d, records identical %d, parameters identical %d; no Python decode but outline/records: %d; no container: %d' % (total, py_ok, same, psame, outline, none))
    for b in bad[:20]: print('DIFF', *b)
    return 1 if any(b[0] == 'records' for b in bad) else 0
sys.exit(main())
