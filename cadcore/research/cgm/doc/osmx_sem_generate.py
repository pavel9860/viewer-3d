"""Generate new OSMX streams from decoded semantics: rename, re-stamp, rebuild; the result must decode to the edited document."""
import sys, copy, osmx_sem as S, corpus, osmx

def remap(x, f):
    if isinstance(x, str): return f(x)
    if isinstance(x, list): return [remap(v, f) for v in x]
    if isinstance(x, tuple): return tuple(remap(v, f) for v in x)
    if isinstance(x, dict): return {k: remap(v, f) for k, v in x.items()}
    return x

def edit(doc, rename, dstamp):
    doc = remap(copy.deepcopy(doc), lambda s: rename.get(s, s))
    for o in doc['objects']:
        h = o['header']
        if h['stamp']: h['stamp'] = (h['stamp'][0] + dstamp, h['stamp'][1])
    return doc

if __name__ == '__main__':
    S_, lst = sys.argv[1], sys.argv[2]; ok = bad = 0
    for fl, k, d, r in corpus.streams(S_, 100000, lst):
        doc = S.decode(d)
        h1 = doc['objects'][1]['header']; old = h1['name']
        rename = {old: 'GeneratedPart_%d' % len(old)}
        for o in doc['objects']:
            if o['header']['class'] == 'Solid': rename[o['header']['name']] = 'Body solid'
        new = edit(doc, rename, 12345)
        b = S.build(new); back = S.decode(b)
        names = set(n.decode('latin1') for n in osmx.parse(b)['names'])
        good = back == new and all(v in names for v in rename.values()) and not (set(rename) & names)
        ok += good; bad += not good
        if not good: print('differs', k, rename)
    print('generated', ok, 'consistent,', bad, 'not')
