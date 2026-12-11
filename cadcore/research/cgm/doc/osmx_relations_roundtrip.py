import sys,collections; S=sys.argv[1]; sys.path.insert(0,S+'/py'); import osmx,corpus
from osmx import u32
c=collections.Counter(); ex={}
for fl,k,d,r in corpus.streams(S,int(sys.argv[2]),sys.argv[3] if len(sys.argv)>3 else 'all.txt'):
    if r['version']<0xa0: continue
    objs=list(corpus.objects(r)); types=[]
    for b in objs:
        if b[0] in (0,2,7) and b[1:3]==b'\x7c\x06':
            q=1+u32(b,3); L=u32(b,q+2); RA=osmx.R(b[q+6:q+L]); osmx.attributes(RA); types.append(osmx.attr_types(RA.t))
        else: types.append(None)
    rb=r['relations']; q=0; out=b''; ok=True
    try:
        while q<len(rb):
            assert rb[q:q+2]==b'\x7c\x09','09'; L9=u32(rb,q+2); fr=rb[q+6:q+L9]; q+=L9
            RH=osmx.R(fr); f,idx=osmx.relation_head(RH); p=RH.i
            assert fr[p:p+2]==b'\x7c\x0a','0a'; L=u32(fr,p+2); assert p+L==len(fr),'0a len'; RB=osmx.R(fr[p+6:p+L])
            if idx is not None:
                assert idx<len(types) and types[idx] is not None,'idx'
                osmx.relation_body(RB,types[idx])
            else: osmx.relation_body(RB,{})
            assert RB.i==L-6,'body len'
            out+=osmx.put_frame(9,osmx.put_toks(RH.t)+osmx.put_frame(10,osmx.put_toks(RB.t)))
        res='identical' if out==rb else 'differs'
    except (AssertionError,KeyError,ValueError,IndexError) as e: res='fail '+str(e)[:24]; ex.setdefault(res,(k,rb[max(0,q-20):q+80].hex(' ')))
    c[res]+=1
for k,v in c.most_common(): print(v,k,ex.get(k,''))
