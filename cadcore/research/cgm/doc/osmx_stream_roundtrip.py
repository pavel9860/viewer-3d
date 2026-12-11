import sys,collections; S=sys.argv[1]; sys.path.insert(0,S+'/py'); import osmx,corpus
c=collections.Counter()
for fl,k,d,r in corpus.streams(S,100000,sys.argv[2]):
    try: res='identical' if osmx.encode_full(osmx.decode(d))==d else 'differs'
    except Exception as e: res='open: '+(str(e)[:30] or type(e).__name__)
    c[(k if k in ('CATPrtCont','CATProdCont') else 'other',res)]+=1
for k,v in sorted(c.items()): print(v,k)
