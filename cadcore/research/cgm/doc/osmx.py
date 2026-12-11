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

# ---- objects: token codec. A token is (kind, value); encode(tokens) must give the bytes back.
#  'c' compact number, 's' signed compact (two's complement u32), 'r' name reference, 'u' ea+u32 id,
#  'g' f6+16-byte GUID, 'b' raw bytes, 'k' e5 link (bytes after the length), 'x' ec short string
def put_ref(i): return bytes([0x34+i]) if i<=0xfd-0x34 else b'\x32'+P32(i+1)
def put_tok(t,v):
    if t=='c': return put_compact(v)
    if t=='s': return put_compact(v&0xffffffff)
    if t=='r': return put_ref(v)
    if t=='u': return b'\xea'+P32(v)
    if t=='g': return b'\xf6'+v
    if t=='b': return v
    if t=='k': return b'\xe5'+P32(len(v))+v
    if t=='x': return b'\xec'+bytes([len(v)])+v
    raise ValueError(t)
def put_toks(ts): return b''.join(put_tok(t,v) for t,v in ts)

class R:
    def __init__(s,b): s.b=b; s.i=0; s.t=[]
    def byte(s,n=1): s.t.append(('b',s.b[s.i:s.i+n])); s.i+=n; return s.b[s.i-n]
    def peek(s): return s.b[s.i]
    def c(s): v,s.i=compact(s.b,s.i); s.t.append(('c',v)); return v
    def sc(s):
        v,s.i=compact(s.b,s.i); s.t.append(('s',v)); return v-(1<<32) if v>=1<<31 else v
    def r(s):
        x=s.b[s.i]
        if x==0x32: v=u32(s.b,s.i+1)-1; s.i+=5
        else: assert 0x34<=x<=0xfd,'ref %02x at %d'%(x,s.i); v=x-0x34; s.i+=1
        s.t.append(('r',v)); return v
    def u(s): assert s.b[s.i]==0xea; v=u32(s.b,s.i+1); s.i+=5; s.t.append(('u',v)); return v
    def g(s): assert s.b[s.i]==0xf6; s.t.append(('g',s.b[s.i+1:s.i+17])); s.i+=17
    def k(s): n=u32(s.b,s.i+1); s.t.append(('k',s.b[s.i+5:s.i+5+n])); s.i+=5+n
    def x(s): n=s.b[s.i+1]; s.t.append(('x',s.b[s.i+2:s.i+2+n])); s.i+=2+n

def header_a(R_):
    f0=R_.byte(); f1=R_.byte(); R_.r(); R_.r(); R_.u()
    if R_.peek()==0xfe: R_.byte(); R_.g()
    else: R_.c(); R_.byte()
    if f1&8: R_.c()
    for _ in range(3): R_.c()
    R_.byte()
    if f0&8:
        for _ in range(R_.c()): R_.r()
    if R_.peek()==0xe5: R_.k()
    elif R_.peek()==0xfd: R_.byte()
    R_.c()

def value(R_,kind,inlist=False):
    x=R_.peek()
    if x==0xfe: R_.byte(); return
    if kind in (0x07,0x15):
        if x==0xe6: R_.byte(9); return
        if x in (0xe7,0xe8,0xe9): R_.byte(); return
        R_.c(); return
    if kind in (0x12,0x1d): R_.r(); return
    if kind==0x18:
        R_.c(); y=R_.peek()
        if y==0xe5: R_.k()
        elif y==0xec: R_.x()
        else: assert y==0xe8,'r18'; R_.byte(3)
        if inlist: R_.c()
        return
    if kind==0x0a: n=R_.c(); R_.c(); R_.byte(n) if n else None; return
    R_.c()

def attributes(R_,terminated=True):
    end=len(R_.b)
    while R_.i<end and R_.peek()!=0xfe:
        R_.r(); R_.c()
        assert R_.peek() in (0xe8,0xe9),'type'
        t=R_.b[R_.i:R_.i+(3 if R_.peek()==0xe8 else 4)]; R_.byte(len(t))
        R_.r()
        if R_.peek()==0xfe: R_.byte()
        elif t[1]&0x20:
            n=R_.c()
            if n:
                R_.c()
                if t[2]==0x0a: R_.byte(n)
                else:
                    for _ in range(n): value(R_,t[2],True)
        else: value(R_,t[2])
        if len(t)==4 and t[3]&1:
            assert R_.peek()==0x88; R_.byte()
            for _ in range(R_.c()): value(R_,7)
            for _ in range(3): R_.c()
            for _ in range(-min(0,R_.sc())): R_.r()
            for _ in range(R_.c()): value(R_,7)
            for _ in range(-min(0,R_.sc())): R_.r()
        assert R_.peek()==0xfe,'end'; R_.byte()
    if R_.i<end: R_.byte()   # list end

def trailer(R_,kind):
    """object trailer after the attribute frame, to the end of the object."""
    end=len(R_.b)
    if R_.i==end: return
    if kind==2:
        R_.c(); k=R_.c(); R_.c(); R_.r(); value(R_,k)
    if R_.i==end: return
    if R_.peek()==0xfe: R_.byte(); R_.g()
    else: R_.c(); R_.byte()

def attr_types(attr_tokens):
    """name index -> type bytes, from an object's 7c07 tokens."""
    out={}; ts=attr_tokens
    for j in range(len(ts)-2):
        if ts[j][0]=='r' and ts[j+1][0]=='c' and ts[j+2][0]=='b' and len(ts[j+2][1]) in (3,4) and ts[j+2][1][0] in (0xe8,0xe9):
            out.setdefault(ts[j][1],ts[j+2][1])
    return out

def rel_head_value(R_):
    x=R_.peek()
    if x==0xe5: R_.k()
    elif x==0xf6: R_.g()
    else: R_.c()

def relation_head(R_):
    f=R_.byte(); idx=None
    if f&1: R_.r()
    if f&2: idx=R_.c()
    if f&4:
        if f&1: rel_head_value(R_)
        else: R_.byte(); rel_head_value(R_)
    if f&8: R_.c()
    if f&0x10: rel_head_value(R_)
    if f&0x40: rel_head_value(R_)
    return f,idx

def rel_value(R_):
    x=R_.peek()
    if x==0xfd: R_.byte(); R_.c(); R_.r()
    elif x==0xe5: R_.k()
    else: R_.c()

def relation_body(R_,types):
    end=len(R_.b)
    while R_.i<end and R_.peek()!=0xfe:
        n=R_.r(); t=types.get(n)
        assert t is not None,'name %d not an attribute'%n
        if t[1]&0x20:
            k=R_.c()
            if k:
                R_.c()
                for _ in range(k): rel_value(R_); R_.c()
        else: rel_value(R_)
    if R_.i<end: R_.byte()

# ---- whole stream: decode every part to tokens, encode back
def links_tokens(b):
    R_=R(b); n=R_.c()
    for _ in range(n):
        R_.c()
        while R_.peek()==0xe5: R_.k()
        if R_.i<len(b) and R_.peek()==0xe6: R_.byte(); R_.c()
    assert R_.i==len(b),'links'
    return R_.t

def object_tokens(b):
    """object frame body -> (kind, header tokens, attribute tokens, trailer tokens)"""
    kind=b[0]; assert kind in (0,2,7) and b[1:3]==b'\x7c\x06','object kind %d'%kind
    h=b[7:1+u32(b,3)]; RH=R(h); header_a(RH); assert RH.i==len(h),'header'
    q=1+u32(b,3); assert b[q:q+2]==b'\x7c\x07'; L=u32(b,q+2)
    RA=R(b[q+6:q+L]); attributes(RA); assert RA.i==L-6,'attributes'
    RT=R(b[q+L:]); trailer(RT,kind); assert RT.i==len(RT.b),'trailer'
    return kind,RH.t,RA.t,RT.t
def put_object(o):
    kind,h,a,t=o
    return put_frame(5,bytes([kind])+put_frame(6,put_toks(h))+put_frame(7,put_toks(a))+put_toks(t))

def relations_tokens(rb,types):
    out=[]; q=0
    while q<len(rb):
        assert rb[q:q+2]==b'\x7c\x09'; L9=u32(rb,q+2); fr=rb[q+6:q+L9]; q+=L9
        RH=R(fr); f,idx=relation_head(RH); p=RH.i
        assert fr[p:p+2]==b'\x7c\x0a'; L=u32(fr,p+2); assert p+L==len(fr)
        RB=R(fr[p+6:p+L])
        relation_body(RB,types[len(out)] if len(out)<len(types) else {}); assert RB.i==L-6,'relation'
        out.append((RH.t,RB.t))
    return out
def put_relations(rs): return b''.join(put_frame(9,put_toks(h)+put_frame(10,put_toks(b))) for h,b in rs)

def decode(d):
    r=parse(d)
    r['links']=links_tokens(r['links']) if r['links_tag']==0x0c else r['links']
    ob=r['objects']; q=0; objs=[]
    while ob[q:q+2]==b'\x7c\x05':
        L=u32(ob,q+2); objs.append(object_tokens(ob[q+6:q+L])); q+=L
    assert ob[q:]==b'\xde','objects end'
    r['objects']=objs
    r['relations']=relations_tokens(r['relations'],[attr_types(o[2]) for o in objs])
    return r
def encode_full(r):
    r=dict(r)
    if r['links_tag']==0x0c: r['links']=put_toks(r['links'])
    r['objects']=b''.join(put_object(o) for o in r['objects'])+b'\xde'
    r['relations']=put_relations(r['relations'])
    return encode(r)
