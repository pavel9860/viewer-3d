import sys,collections,traceback; S=sys.argv[1]; sys.path.insert(0,S+'/py'); import conts,osmx
fs=[l.split('\t')[-1] for l in open(sys.argv[2]).read().split('\n') if l]
c=collections.Counter(); bad=[]
for f in fs:
    try: cs=conts.containers(f)
    except Exception: c['unreadable file']+=1; continue
    for k,d in cs.items():
        if not d.startswith(b'OSMX'): continue
        try:
            e=osmx.encode(osmx.parse(d)); ok=e==d
            c[(k,'identical' if ok else 'differs')]+=1
            if not ok: bad.append((k,f))
        except Exception as ex: c[(k,'error '+str(ex)[:60])]+=1; bad.append((k,f,str(ex)))
for k,v in sorted(c.items(),key=str): print(v,k)
for b in bad[:5]: print(b)
