import sys,conts,osmx
def streams(S,limit=None,lst='all.txt'):
    fs=[l.split('\t')[-1] for l in open(S+'/'+lst).read().split('\n') if l][:limit]
    for f in fs:
        try: cs=conts.containers(f)
        except Exception: continue
        for k,d in cs.items():
            if d.startswith(b'OSMX'): yield f,k,d,osmx.parse(d)
def objects(r):
    ob=r['objects']; q=0
    while ob[q:q+2]==b'\x7c\x05':
        L=osmx.u32(ob,q+2); yield ob[q+6:q+L]; q+=L
