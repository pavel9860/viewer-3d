import struct, v5
def release(f):
    e={x['name']:x['data'] for x in v5.entries(f)}
    p,h=e['Project'],e['ProjectHeader']; prev=255; d=bytearray()
    for c in p: prev^=c; d.append(prev)
    n=struct.unpack('<%dI'%(len(h)//4),h); k=0; it=[]
    for L in n: it.append(bytes(d[k:k+L]).decode('latin1')); k+=L
    rel=[x for x in it if x.startswith('Part V5R')]
    return rel[-1][5:] if rel else '?'
