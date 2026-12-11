import v5
def containers(f):
    ents=v5.entries(f); d=v5.stream(f,'Data'); out={}
    by={e['name']:e for e in ents}
    for a,k,i,items in v5.sections(d):
        cls=items[1][1].split(b'\0')[0].decode()
        if len(items)<3 or len(items[2][1])<16: continue
        g=items[2][1]; name='Cont_%x_%x_%x_%x'%tuple(int.from_bytes(g[j:j+4],'big') for j in (0,4,8,12))
        if name in by: out[cls]=by[name]['data']
    return out
