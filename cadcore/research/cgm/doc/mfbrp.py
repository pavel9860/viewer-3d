import struct
def parse(d):
    """CATMFBRP: header, node records, counted leaf records; returns (nodes, leaves, rest offset)."""
    assert d[:2]==b'\x0f\x00'
    q=2; one,=struct.unpack_from('<I',d,q); q+=4; z=d[q]; q+=1
    nn,=struct.unpack_from('<I',d,q); q+=4
    def rec(q):
        k,=struct.unpack_from('<H',d,q); e,l=struct.unpack_from('<II',d,q+2)
        return (k,e,d[q+10:q+10+l]),q+10+l
    nodes=[]
    for _ in range(nn): r,q=rec(q); nodes.append(r)
    nl,=struct.unpack_from('<I',d,q); q+=4; leaves=[]
    for _ in range(nl): r,q=rec(q); leaves.append(r)
    return (one,z,nn,nl),nodes,leaves,q
def leaf(b):
    par,=struct.unpack_from('<I',b,0); assert b[4]==0 and b[5:7]==b'\0\0'
    L,=struct.unpack_from('<H',b,7); p=9; lab=''
    if L: n,=struct.unpack_from('<I',b,p); p+=4; lab=b[p:p+n].decode(); p+=n; assert L==4+n
    z,flag,m=struct.unpack_from('<HHH',b,p); p+=6; assert z==0
    extra=list(struct.unpack_from('<%dI'%m,b,p)); p+=4*m
    one,four,cid=struct.unpack_from('<HHI',b,p); p+=8; assert one==1 and four==4 and b[p]==0 and p+1==len(b)
    return par,lab,flag,cid,extra
def node(b):
    assert b[0]==0
    stamp=b[1:9]; four,fid,flag,n=struct.unpack_from('<HIBI',b,9); assert four==4; p=20
    kids=list(struct.unpack_from('<%dI'%n,b,p)); p+=4*n
    z,one,four2,cid=struct.unpack_from('<HHHI',b,p); p+=10; assert z==0 and one==1 and four2==4
    return stamp,fid,flag,kids,cid,b[p:]
