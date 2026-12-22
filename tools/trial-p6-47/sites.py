import struct,os,sys
from collections import Counter
R=os.path.expanduser('~/development/rising-lands-re/original/')
bn='light barr sanct store farm wshop libr lab hangar wall ctow gtow port circus garage monast market crystal helip hosp fusion t21'.split()
def parse(f): return parse_b(open(f,"rb").read())
def parse_b(d):
    U=lambda a,fmt:struct.unpack_from('<'+fmt,d,a)
    at=0x50030;B=[];N=[]
    c,s=U(at,'2H');at+=4
    for _ in range(c):
        r=d[at+2:at+2+s];B.append((r[4],bn[r[8]],r[2],r[3]));at+=2+s
    c,s=U(at,'2H');at+=4
    for _ in range(c): N.append((d[at+2],d[at+3],d[at+10],d[at+11]));at+=2+s
    n,=U(at,'H');at+=2+4*n;n,s=U(at,'2H');at+=4+n*s
    off=at;n,=U(at,'H');at+=2;S=[]
    for _ in range(n): S.append(U(at,'HI'));at+=6
    n,s=U(at,'2H');Z=[U(at+4+10*i,'5H') for i in range(n)]
    return d,B,N,off,S,Z
if __name__=='__main__':
    for m in sys.argv[1:]:
        d,B,N,off,S,Z=parse(R+f'WORLD/MONDE{m}.ETA')
        print(m,[b for b in B if b[1]!='wall'][:12])
        c=Counter(tuple(bn[k] for k in range(21) if not mk>>k&1) for t,mk in S)
        for k,v in c.most_common(14): print('  ',v,k)
        for t,mk in S[:12]: print('   ',t&255,t>>8,hex(mk))
        print('  zones',Z[:8], 'unused tiles',sum(t==0xffff for t,_ in S))
        for cl in range(4):
            q=[b for b in B if b[0]==cl and b[1]=='sanct']
            if q:
                x,y=q[0][2:]
                ds=[(max(abs((t&255)-x),abs((t>>8)-y)),mk) for t,mk in S]
                print('  clan',cl,(x,y),{r:dict(Counter(bn[k] for dd,mk in ds if dd<=r for k in range(21) if not mk>>k&1)) for r in (20,)})
