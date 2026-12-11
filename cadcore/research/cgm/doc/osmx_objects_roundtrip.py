import sys,collections; S=sys.argv[1]; sys.path.insert(0,S+'/py'); import osmx,corpus
from osmx import u32
c=collections.Counter(); ex={}
for fl,k,d,r in corpus.streams(S,int(sys.argv[2]),sys.argv[3] if len(sys.argv)>3 else 'all.txt'):
    if r['version']<0xa0: continue
    for b in corpus.objects(r):
        if b[0] not in (0,2,7) or b[1:3]!=b'\x7c\x06': c[('skip kind',b[0])]+=1; continue
        try:
            h=b[7:1+u32(b,3)]; RH=osmx.R(h); osmx.header_a(RH); assert RH.i==len(h),'hdr len'
            q=1+u32(b,3); L=u32(b,q+2); a=b[q+6:q+L]; RA=osmx.R(a); osmx.attributes(RA); assert RA.i==len(a),'att len'
            t=b[q+L:]; RT=osmx.R(t)
            osmx.trailer(RT,b[0])
            assert RT.i==len(t),'trl len'
            enc=bytes([b[0]])+osmx.put_frame(6,osmx.put_toks(RH.t))+osmx.put_frame(7,osmx.put_toks(RA.t))+osmx.put_toks(RT.t)
            res='identical' if enc==b else 'differs'
        except AssertionError as e: res='parse '+str(e)
        c[(k if res!='identical' else '', res)]+=1
        if res!='identical': ex.setdefault((k,res),(b.hex(' ')[:300], enc.hex(' ')[:300] if res=='differs' else ''))
for k,v in c.most_common(): print(v,k)
for k,v in list(ex.items())[:4]: print(k); print(' ',v[0]); print(' ',v[1])
