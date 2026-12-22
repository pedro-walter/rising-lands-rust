"""Headless skirmish harness (P6-47). run(name, mission|net map, ...) -> per-clan series."""
import os,re,subprocess,sys,json,struct
from collections import Counter
S='/tmp/claude-1000/s/785382798137/scratchpad/p647'
WT='/home/pedro/development/rising-lands-rust/.claude/worktrees/agent-a03fca182aa499517'
R=os.path.expanduser('~/development/rising-lands-re/original')
BN='light barr sanct store farm wshop libr lab hangar wall ctow gtow port circus garage monast market crystal helip hosp fusion t21'.split()
# order of RISING.INI unit sections
UN='soldier firekeeper captain bear priest farmer mechanic builder thief colonist messenger spyder bunker harvester trapper sun heli zeppelin spider ant mastaar lizard boar footman turtle rhino'.split()
PRE="nice -n 19 ionice -c 3 taskset -c 0-5,8-13".split()
def u16(b,o): return b[o]|b[o+1]<<8
def u32(b,o): return int.from_bytes(b[o:o+4],'little')
def s32(b,o): return int.from_bytes(b[o:o+4],'little',signed=True)
def run(name,target,minutes=30,every=2,rules='original',seed=123456789,install=None,disc=None,sel=1,extra=(),timeout=1500,binary=None,shots=()):
    ud=f'{S}/ud/{name}';os.makedirs(ud,exist_ok=True)
    st=[(150,'move:400,296'),(155,'click:400,296'),(200,'move:400,296'),(205,'click:400,296')]
    if isinstance(target,int): st.append((255,f'dbg:poke 496fe4 {target} 1'))
    st+=[(300,'move:318,528'),(305,'click:318,528'),(306,f'dbg:poke 498db4 {seed} 4'),(290,f'dbg:poke 498db4 {seed} 4')]
    if not isinstance(target,int):
        st+=[(380,f'dbg:str 4e3acc NET\\{target}')]+([(380,'dbg:poke 4e0730 1 1')] if sel else [])+[(380,'dbg:call 46c5e3 4e3acc'),(380,'dbg:poke 4e0730 0 1')]
    st+=list(extra)
    T0=400;end=T0+minutes*1800
    for t in list(range(T0,end+1,int(every*1800))):
        for a,l in [('508f7c','4'),('4e2f78','1'),('4e2ea8','80'),('49a0c8','43620'),('5080f4','40'),('508080','30'),
                    ('51b84c','1f0'),('51ba3c','2a0'),('51a98c','50'),('50b18c','2'),('5148a0','70'),('512320','2580'),('51a9e0','c80')]:
            st.append((t,f'mem:{a}:{l}'))
        st.append((t,'dbg:clas'));st.append((t,'bld'))
    for t,p in shots: st.append((t,f'shot:{p}'))
    st.sort(key=lambda x:x[0])
    e={k:v for k,v in os.environ.items() if not k.startswith('RL_')}
    e.update(RL_INSTALL=install or R+'/INSTALHD',RL_DISC=disc or R,RL_HEADLESS='1',RL_USERDIR=ud,RL_RULES=rules,RL_LOCKSTEP='1',RL_NO_UPNP='1',
             RL_TICKS=str(end+5))
    sf=f'{S}/ud/{name}.script';e['RL_SCRIPT']=';'.join(f'{t}t:{c}' for t,c in st)
    log=f'{S}/ud/{name}.log'
    with open(log,'w') as f:
        try: rc=subprocess.run(PRE+[binary or WT+'/target/release/rising-lands','--skip-intro'],env=e,stdout=f,stderr=f,timeout=timeout,cwd=ud).returncode
        except subprocess.TimeoutExpired: rc='TIMEOUT'
    return parse(log),rc
def parse(log):
    out=[];cur=None
    for l in open(log,errors='replace'):
        if l.startswith('[mem '):
            a,_,h=l[5:].partition('] ');b=bytes.fromhex(h.strip()[1:-1].replace(', ',''))
            if a=='508f7c': cur={'tick':u32(b,0),'units':[Counter() for _ in range(5)],'bld':[Counter() for _ in range(5)],'con':0,'raw':{}};out.append(cur)
            elif a=='4e2f78': cur['screen']=b[0]
            elif a=='4e2ea8': cur['stock']=[[u16(b,(c*4+k)*8+2) for k in (1,2,0)] for c in range(4)]
            elif a=='49a0c8':
                for i in range(1000):
                    r=b[i*0x114:i*0x114+0x114]
                    if r[5]==0: continue
                    if r[4]==200 or r[5]==2: cur['con']+=1
                    elif r[4]<5 and r[8]<22: cur['bld'][r[4]][BN[r[8]]]+=1
            elif a=='5080f4': cur['tech']=[list(b[c*16:c*16+4]) for c in range(4)];
            else: cur['raw'][a]=b
        elif l.startswith('[bld] ') and ' own=' in l:
            m=re.match(r'\[bld\] (\d+) own=(\d+) t1=(\w+) t2=(\w+)',l)
            o,t,s=int(m[2]),int(m[3],16),int(m[4],16)
            if o<5 and s!=4 and int(m[1])>0: cur['units'][o][UN[t] if t<26 else t]+=1
        elif cur is not None and l.startswith(('CLA','[clas','[dbg]')): cur.setdefault('clas',[]).append(l.strip())
    return out
def tasks(s,c):
    i=s32(s['raw']['5148a0'],0x10+c*16);o=[];b=s['raw']['512320']
    while 0<=i<100 and len(o)<100: o.append(u16(b,i*0x60+0x5a));i=s32(b,i*0x60)
    return ' '.join(f'{k:x}' + (f'*{n}' if n>1 else '') for k,n in sorted(Counter(o).items()))
def show(ser,clans=(1,2,3),every=1):
    for s in ser[::every]:
        print(f"-- {s['tick']/1800:.1f} min screen {s.get('screen'):#x} under construction {s['con']}")
        for c in clans:
            e=s['raw']['51ba3c'][c*0xa8:]
            cs=s['raw']['51a98c'][c*16:c*16+16]
            print(f"  {c} F/S/M {s['stock'][c]} tech {s['tech'][c]} bld {dict(s['bld'][c])} units {dict(s['units'][c])} | econ {u32(e,0x4c)} opened {e[0x9c]}{e[0x9d]} st {cs.hex()} tasks {tasks(s,c)}")
