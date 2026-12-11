import struct
def pool_name(b,k):
    x=b[k]
    if x==0x32: return struct.unpack_from('<I',b,k+1)[0]-1,k+5
    return x-0x34,k+1
def objects(d):
    """(offset, flag, header bytes after 7c06 len) of each 7c05 object, and the name table."""
    i=d.find(b'\x7c\x04'); q=i+6; out=[]
    while d[q:q+2]==b'\x7c\x05':
        L=struct.unpack_from('<I',d,q+2)[0]; hl=struct.unpack_from('<I',d,q+9)[0]
        out.append((q,d[q+6],d[q+13:q+7+hl],d[q:q+L])); q+=L
    j=d.rfind(b'\x7c\x0b'); j+=struct.unpack_from('<I',d,j+2)[0]+1; assert d[j:j+2]==b'\x7c\x02'; p=d[j+6:]
    # compact count
    n,k=compact(p,0)
    names=[]
    for _ in range(n):
        l=p[k]; k+=1
        if l==0: l=struct.unpack_from('<I',p,k)[0]+1; k+=4
        names.append(p[k:k+l-1].decode('latin1')); k+=l-1
    return out,names

def compact(b,k):
    x=b[k]
    if x==0x80: return struct.unpack_from('<I',b,k+1)[0],k+5
    if 0x81<=x<=0xd0: return x-0x81,k+1
    if 0xd1<=x<=0xef: return (x-0xd1)*256+b[k+1],k+2
    raise ValueError('compact %x at %d'%(x,k))
