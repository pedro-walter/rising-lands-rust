from sites import *
import sys
for f in [R+f'INSTALHD/WORLD/NET/{m}.NET' for m in('CIRQUE','MASSIF','CHAMPS','CRANE','ALIBABA')]+[R+f'WORLD/MONDE{m}.ETA' for m in('05','10','15','16','18')]:
    d,B,N,off,S,Z=parse(f);cls=d[0x30004:0x40004]
    # food per 0x1d..0x34, scrap/goods 0x42..44
    def food(x,y,r): return sum(cls[j*256+i]-0x1c for j in range(max(0,y-r),min(256,y+r+1)) for i in range(max(0,x-r),min(256,x+r+1)) if 0x1d<=cls[j*256+i]<=0x34)
    print(f.split('/')[-1],'total food',sum(c-0x1c for c in cls if 0x1d<=c<=0x34),'field centres(1c)',cls.count(0x1c))
    for c,k,x,y in sorted(B):
        if k!='sanct': continue
        st=sorted((max(abs((t&255)-x),abs((t>>8)-y)),t) for t,m in S if not m>>3&1)[:6]
        print('   ',c,(x,y),'food within 10/20/30/40',[food(x+3,y+2,r) for r in(10,20,30,40)],'store sites (dist, food within 12)',[(q,food((t&255)+2,(t>>8)+2,12)) for q,t in st])
