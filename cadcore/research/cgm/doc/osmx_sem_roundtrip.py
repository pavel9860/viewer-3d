"""Semantic round trip: decode every OSMX stream of a file list to semantics, build back, compare bytes.
usage: osmx_sem_roundtrip.py <dir with list> <list>"""
import sys, collections, osmx_sem, corpus
c = collections.Counter()
for fl, k, d, r in corpus.streams(sys.argv[1], 100000, sys.argv[2]):
    kk = k if k in ('CATPrtCont', 'CATProdCont') else 'other'
    try: res = 'identical' if osmx_sem.build(osmx_sem.decode(d)) == d else 'differs'
    except Exception as e: res = 'open: ' + (str(e)[:28] or type(e).__name__)
    c[(kk, res)] += 1
for k, v in sorted(c.items()): print(v, k)
