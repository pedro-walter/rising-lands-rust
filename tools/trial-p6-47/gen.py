"""Test sites for a network map: lots for every building type around each start. gen(map, per_clan, gap, radius) -> bytes."""
import sys,os,struct
from collections import deque,Counter
from sites import parse,parse_b,R,bn
DIM=dict(light=(3,4),barr=(5,6),sanct=(6,5),store=(5,5),farm=(3,4),wshop=(6,6),libr=(6,5),lab=(4,6),hangar=(6,6),wall=(1,1),ctow=(2,3),gtow=(2,3),port=(1,1),circus=(4,5),garage=(4,6),monast=(4,5),market=(4,5),crystal=(2,2),helip=(4,5),hosp=(3,4),fusion=(4,5),t21=(3,4))
K={k:DIM[n] for k,n in enumerate(bn)}
def ground(d): return [0x15d<=v<=0x1a4 for v in struct.unpack_from('<65536H',d,0x10004)]
def gen(f,per=45,gap=2,radius=45):
    d,B,N,off,S,Z=parse(f);assert not S
    g=ground(d);cls=d[0x30004:0x40004]
    W,H=struct.unpack_from('<2H',d,0x5001c)
    good=[g[t] and not 0x42<=cls[t]<=0x44 and (t&255)<W-2 and (t>>8)<H-2 and (t&255)>1 and (t>>8)>1 for t in range(65536)]
    occ=[False]*65536
    def mark(x,y,w,h,m):
        for j in range(y-m,y+h+m):
            for i in range(x-m,x+w+m):
                if 0<=i<256 and 0<=j<256: occ[j*256+i]=True
    st=[]
    for c,k,x,y in B:
        w,h=DIM[k];mark(x,y,w,h,gap if k!='wall' else 1)
        if k=='sanct': st.append((c,x,y))
    out=[];info={}
    lots=[(6,6),(5,6),(4,6),(3,4),(2,3)]
    cand={}
    for c,x0,y0 in sorted(st):
        # tiles reached over buildable ground from around the sanctuary
        seen={};q=deque()
        for j in range(y0-3,y0+8):
            for i in range(x0-3,x0+9):
                t=j*256+i
                if 0<=t<65536 and g[t]: seen[t]=0;q.append(t)
        while q:
            t=q.popleft()
            if seen[t]>=radius: continue
            for u in(t-1,t+1,t-256,t+256):
                if 0<=u<65536 and g[u] and u not in seen: seen[u]=seen[t]+1;q.append(u)
        cand[c]=sorted((v,t) for t,v in seen.items())
    # clans take lots in turn, nearest first; a quarter of them small (towers, farms)
    for size,n in ((0,per*5//9),(3,per*2//9),(4,per*2//9)):
        for r in range(n):
            for c in cand:
                w,h=lots[size]
                for v,t in cand[c]:
                    x,y=t&255,t>>8
                    if all(good[(y+j)*256+x+i] and not occ[(y+j)*256+x+i] for j in range(h) for i in range(w)):
                        mark(x,y,w,h,gap);mk=0x3fffff
                        for k,(a,b) in K.items():
                            if a<=w and b<=h and bn[k] not in('wall','port'): mk&=~(1<<k)
                        out.append((t,mk));info.setdefault(c,Counter())[f'{w}x{h}']+=1;break
    out=out[:750]
    return d[:off]+struct.pack('<H',len(out))+b''.join(struct.pack('<HI',*s) for s in out)+d[off+2:],info,{c:len(v) for c,v in cand.items()}
def install(name,**kw):
    """An install folder of links with the changed maps; returns its path."""
    from h import S
    I=R+'INSTALHD';p=f'{S}/{name}'
    os.makedirs(p+'/WORLD/NET',exist_ok=True)
    for e in os.listdir(I):
        if e.upper()!='WORLD' and not os.path.lexists(p+'/'+e): os.symlink(I+'/'+e,p+'/'+e)
    for m in ('CIRQUE','MASSIF','CHAMPS','CRANE','ALIBABA'):
        b,info,reach=gen(I+f'/WORLD/NET/{m}.NET',**kw)
        q=p+f'/WORLD/NET/{m}.NET'
        if os.path.exists(q): os.remove(q)
        open(q,'wb').write(b);print(m,{c:dict(v) for c,v in info.items()},'reach',reach)
    return p
if __name__=='__main__': print(install('inst-sites'))
