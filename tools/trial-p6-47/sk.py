"""P6-47 harness through the job queue. submit(name,...) -> job; show(name)."""
import os,re,subprocess,sys,json
from collections import Counter
sys.path.insert(0,'/tmp/claude-1000/s/785382798137/scratchpad/p647')
from h import BN,UN,u16,u32,s32,tasks,S,WT,R
import gen as G
def sites(m,**kw):
    d=G.gen(R+f'/INSTALHD/WORLD/NET/{m}.NET',**kw)[0]
    _,_,_,off,s,_=G.parse_b(d);return s
def script(target,minutes,every,seed,sel,mod,extra=()):
    st=[(150,'move:400,296'),(155,'click:400,296'),(200,'move:400,296'),(205,'click:400,296'),(300,'move:318,528'),(305,'click:318,528'),(290,f'dbg:poke 498db4 {seed} 4')]
    if target.isdigit(): st.append((255,f'dbg:poke 496fe4 {target} 1'))
    else:
        if 'four' in mod: st.append((380,'dbg:poke 1240cbc1 2 1'))
        st+=[(380,f'dbg:str 4e3acc NET\\{target}.NET')]
        if sel: st.append((380,'dbg:poke 4e0730 1 1'))
        st+=[(380,'dbg:call 46c5e3 4e3acc'),(380,'dbg:poke 4e0730 0 1')]
        if 'monsters' not in mod: st.append((380,'dbg:poke 50a9ce 0 2'))
        st+=[(380,'dbg:poke 4e1d20 5 1')]+[(380,f'dbg:poke {0x4e1d20+10*i:x} 255 1') for i in range(1,10)]
        if 'sites' in mod:
            q=sites(target,**mod.get('sites') or {})
            st.append((380,f'dbg:poke 50b18c {len(q)} 2'))
            for i,(t,m) in enumerate(q): st+=[(380,f'dbg:poke {0x50b18e+2*i:x} {t} 2'),(380,f'dbg:poke {0x50b76c+4*i:x} {m} 4'),(380,f'dbg:poke {0x50c324+i:x} 255 1')]
        if 'zones' in mod:
            sites(target,**mod.get('sites') or {})
            print(target,'zones',len(G.ZONES))
            for i,z in enumerate(G.ZONES):
                for k,v in enumerate(z+(1,)): st.append((380,f'dbg:poke {0x50c614+10*i+2*k:x} {v} 2'))
        if 'res' in mod:
            for c in range(4): st.append((380,f"dbg:res all {mod['res']} {c}"))
    st+=[(380,c) for c in mod.get('cmds',[])]
    st+=list(extra);T0=400;end=int(T0+minutes*1800);t=T0
    while t<=end:
        for a,l in [('508f7c','4'),('4e2f78','1'),('4e2ea8','80'),('5080f4','40'),('51ba3c','2a0'),('51a98c','50'),('5148a0','70'),('512320','2580')]+[(f'{0x51bcfc+0x1144*c+0x18:x}','4') for c in range(4)]:
            st.append((t,f'mem:{a}:{l}'))
        st+=[(t,'dbg:clas'),(t,'dbg:ents'),(t,'bld')];t+=int(every*1800)
    st.sort(key=lambda x:x[0]);return ';'.join(f'{t}t:{c}' for t,c in st),end+5
def submit(name,target,minutes=40,every=2,rules='original',seed=123456789,sel=1,mod={},extra=(),env={}):
    s,end=script(target,minutes,every,seed,sel,mod,extra)
    e=dict(RL_HEADLESS='1',RL_RULES=rules,RL_LOCKSTEP='1',RL_NO_UPNP='1',RL_TICKS=str(end),RL_SCRIPT=s,**env)
    a=[WT+'/tools/rlq.sh','run','bin','--detach','--cpu','1','--mem','1','--est','400','--timeout','2400']
    for k,v in e.items(): a+=['-e',f'{k}={v}']
    a+=['--','{bin}/rising-lands','--skip-intro']
    r=subprocess.run(a,capture_output=True,text=True,cwd=WT);print(name,r.stdout.strip()[-200:],r.stderr.strip()[-200:])
    j=re.search(r'\bjob\s+(\d+)',r.stdout+r.stderr)
    J=json.load(open(S+'/jobs.json')) if os.path.exists(S+'/jobs.json') else {}
    J[name]=dict(job=j and j[1],target=target,rules=rules,seed=seed,sel=sel,mod=str(mod),minutes=minutes);json.dump(J,open(S+'/jobs.json','w'),indent=1)
def parse(text):
    out=[];cur=None;p=None
    for l in text.splitlines():
        if l.startswith('[mem 5080a8'): continue
        if l.startswith('[mem '):
            a,_,h=l[5:].partition('] ');b=bytes.fromhex(h.strip()[1:-1].replace(', ',''))
            if a=='508f7c': cur=dict(tick=u32(b,0),units=[Counter() for _ in range(5)],bld=[Counter() for _ in range(5)],con=0,raw={},att={});out.append(cur)
            elif a=='4e2f78': cur['screen']=b[0]
            elif a=='4e2ea8': cur['stock']=[[u16(b,(c*4+k)*8+2) for k in (1,2,0)] for c in range(4)]
            elif a=='5080f4': cur['tech']=[list(b[c*16:c*16+4]) for c in range(4)]
            else: cur['raw'][a]=b
        elif cur is None:
            if 'panicked' in l or 'violation' in l: print('  !!',l)
        elif l.startswith('[bld] ') and ' own=' in l:
            m=re.match(r'\[bld\] (\d+) own=(\d+) t1=(\w+) t2=(\w+)',l);o,t,s=int(m[2]),int(m[3],16),int(m[4],16)
            if o<5 and s!=4: cur['units'][o][UN[t]]+=1
        elif l.startswith('[ent] '):
            m=re.match(r'\[ent\] \d+ owner=(\d+) state=(\d+) type=(\d+)',l);o,s,t=map(int,m.groups())
            if o==200 or s==2: cur['con']+=1
            elif o<5 and t<22: cur['bld'][o][BN[t]]+=1
        elif l.startswith('[clan] '):
            m=re.match(r'\[clan\] (\d) ctrl=(\d) aliados=(\d+) atitude=\[(.*)\]',l);cur['att'][int(m[1])]=(m[3],m[4])
        elif 'panicked' in l or 'violation' in l or 'error' in l.lower(): print('  !!',l)
    return out
def fmt(c,drop=()): return ' '.join(f'{k}{v if v>1 else ""}' for k,v in sorted(c.items(),key=lambda x:-x[1]) if k not in drop) or '-'
def show(ser,clans=(0,1,2,3),at=None):
    for s in ser:
        mi=round(s['tick']/1800)
        if at and mi not in at: continue
        print(f"-- {mi} min (screen {s.get('screen',0):#x}, building {s['con']}), monsters {sum(s['units'][4].values())}")
        for c in clans:
            e=s['raw']['51ba3c'][c*0xa8:];pl=s['raw'][f'{0x51bcfc+0x1144*c+0x18:x}'][0]
            print(f"  {c} F/S/M {s['stock'][c]} tech {sum(s['tech'][c])} | {fmt(s['bld'][c],('wall',))} | {sum(s['units'][c].values())}: {fmt(s['units'][c])} | econ{u32(e,0x4c)} plan{pl} t[{tasks(s,c)}] att {s['att'].get(c,('',''))[1]} al {s['att'].get(c,('',''))[0]}")
def text(name):
    J=json.load(open(S+'/jobs.json'));j=J[name]['job']
    p=S+f'/{name}.log'
    if os.path.exists(p): return open(p,errors='replace').read()
    return None
Q='/home/pedro/development/rising-lands-rust/local/queue'
def text(name):
    import sqlite3
    J=json.load(open(S+'/jobs.json'));j=J[name]['job']
    r=subprocess.run([WT+'/tools/rlq.sh','wait',j],capture_output=True,text=True,cwd=WT)
    db=sqlite3.connect(f'file:{Q}/queue.db?mode=ro',uri=True)
    t=db.execute('select id from tasks where job=?',(j,)).fetchone()[0]
    return subprocess.run([WT+'/tools/rlq.sh','log',str(t)],capture_output=True,cwd=WT).stdout.decode(errors='replace')
if __name__=='__main__':
    for n in sys.argv[2:]:
        print('=====',n);s=parse(text(n));show(s,at=eval(sys.argv[1]) if sys.argv[1]!='-' else None)
