"""OSMX stream (feature/product containers): parse to fields, re-encode byte-exact."""
import struct
u32=lambda b,o: struct.unpack_from('<I',b,o)[0]
P32=lambda v: struct.pack('<I',v)

def compact(b,k):
    x=b[k]
    if x==0x80: return u32(b,k+1),k+5
    if 0x81<=x<=0xd0: return x-0x81,k+1
    if 0xd1<=x<=0xe4: return (x-0xd1)*256+b[k+1],k+2
    raise ValueError('compact %x at %d'%(x,k))
def put_compact(v):
    if v<0x50: return bytes([0x81+v])
    if v<0x1400: return bytes([0xd1+(v>>8),v&255])
    return b'\x80'+P32(v)

def frame(d,q,tag):
    assert d[q]==0x7c and d[q+1]==tag,(tag,q,d[q:q+2].hex())
    L=u32(d,q+2); return d[q+6:q+L],q+L
def put_frame(tag,body): return bytes([0x7c,tag])+P32(len(body)+6)+body

def names(p):
    n,k=compact(p,0); out=[]
    for _ in range(n):
        l=p[k]; k+=1
        if l==0: l=u32(p,k)+1; k+=4
        out.append(p[k:k+l-1]); k+=l-1
    assert k==len(p),(k,len(p)); return out
def put_names(ns):
    o=bytearray(put_compact(len(ns)))
    for s in ns:
        o+= bytes([len(s)+1]) if len(s)<49 else b'\0'+P32(len(s))
        o+=s
    return bytes(o)

def parse(d):
    r={}
    assert d[:4]==b'OSMX' and d[5:7]==b'\x82\x00'; r['version']=d[4]; n=u32(d,7); r['options']=d[11:11+n]; q=11+n
    l=d[q]; r['release']=d[q+1:q+l]; q+=l
    r['ls']=None
    if r['version']>=0x9f:
        assert d[q]==0xe7; r['ls']=d[q+1]; q+=2
        if r['version']>=0xa6: assert d[q:q+4]==b'LS=0'; q+=4
    r['names_at']=u32(d,q); q+=4
    r['links_tag']=d[q+1]; r['links'],q=frame(d,q,d[q+1] if d[q+1] in (3,0x0c) else 0x0c)
    r['count'],q=compact(d,q)
    r['objects'],q=frame(d,q,0x04)
    r['relations'],q=frame(d,q,0x08)
    r['tail'],q=frame(d,q,0x0b); assert d[q]==0xfe; q+=1
    assert q==r['names_at'],(q,r['names_at'])
    nb,q=frame(d,q,0x02); r['names']=names(nb); assert q==len(d)
    return r

def encode(r):
    o=bytearray(b'OSMX'+bytes([r['version']])+b'\x82\x00'+P32(len(r['options']))+r['options'])
    o+=bytes([len(r['release'])+1])+r['release']+(b'\xe7'+bytes([r['ls']]) if r['ls'] is not None else b'')+(b'LS=0' if r['version']>=0xa6 else b'')
    body=put_frame(r['links_tag'],r['links'])+put_compact(r['count'])+put_frame(0x04,r['objects'])+put_frame(0x08,r['relations'])+put_frame(0x0b,r['tail'])+b'\xfe'
    o+=P32(len(o)+4+len(body))+body+put_frame(0x02,put_names(r['names']))
    return bytes(o)
