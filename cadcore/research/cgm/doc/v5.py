# catalog walker (all entries, control-char names) + Data section dumper
import struct
def u32(b,o): return struct.unpack_from('>I',b,o)[0]
def entries(path):
    a=open(path,'rb').read(); off,L=u32(a,8),u32(a,12); c=a[off:off+L]; p=64; p+=u32(c,p)+8; out=[]
    while c[p+4:p+11]!=b'CB__END':
        par=u32(c,p); flags=u32(c,p+4+36); nl=u32(c,p+76); name=c[p+81:p+80+nl-2:2].decode('latin1'); r=p+80+nl; rl=u32(c,r); idd=u32(c,r+4); kind=struct.unpack_from('>H',c,r+8)[0]; size=u32(c,r+14)
        data=b''
        for n in range((rl-30)//20+1):
            t=r+rl-4-20*n
            if u32(c,t)==n and sum(u32(c,t+8+20*k) for k in range(n))==size:
                seg=sorted((u32(c,t+16+20*k),u32(c,t+4+20*k),u32(c,t+8+20*k)) for k in range(n))
                data=b''.join(a[o:o+l] for _,o,l in seg); break
        out.append(dict(id=idd,parent=par,kind=kind,flags=flags,name=name,data=data)); p=r+rl
    return out
def stream(path,name):
    return next(e['data'] for e in entries(path) if e['name']==name)
def sections(d):
    le=lambda o,n: int.from_bytes(d[o:o+n],'little')
    a=0; out=[]
    while a+16<=len(d):
        end=a+8*le(a+4,4); kind=le(a+10,2); idx=le(a+12,4); items=[]; q=a+16
        while q+8<=end:
            ln=8*le(q+4,4)
            if ln<8: break
            items.append((le(q,2),d[q+8:q+ln])); q+=ln
        out.append((a,kind,idx,items)); a=end if end>a else len(d)
    return out
