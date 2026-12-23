from sk import *;import sqlite3,io,contextlib
J=json.load(open(S+'/jobs.json'));db=sqlite3.connect(f'file:{Q}/queue.db?mode=ro',uri=True)
def load(n):
    if n not in J: return parse(open(f'{S}/ud/{n}.log',errors='replace').read())
    r=db.execute('select id,state,attempt from tasks where job=?',(J[n]['job'],)).fetchone();f=f'{Q}/logs/{r[0]}.a{max(r[2],1)}.log'
    return parse(open(f,errors='replace').read()) if os.path.exists(f) else None
for n in sys.argv[1:]:
    s=load(n)
    if not s: print('==',n,'no log');continue
    mi=lambda x:round(x['tick']/1800)
    live=[x for x in s if x.get('screen')==0x12];last=live[-1]
    A=lambda x,c:[int(v) for v in x['att'][c][1].split(',')]
    hit={}
    for a,b in zip(live,live[1:]):
        for c in range(4):
            for o in range(4):
                if A(b,c)[o]<A(a,c)[o]: hit.setdefault((o,c),mi(b))
    dead={c:next((mi(x) for x in live if not x['bld'][c]),None) for c in range(4)}
    end=next((mi(x) for x in s if x.get('screen')!=0x12),None)
    print(f"== {n} ({J.get(n,{}).get('job')}): last {mi(last)} min, left the game {end}; first goodwill loss (by,of):min {dict(sorted(hit.items(),key=lambda q:q[1]))}; no buildings left {({c:v for c,v in dead.items() if v is not None})}")
    show([last])
