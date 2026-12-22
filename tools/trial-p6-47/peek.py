from sk import *
J=json.load(open(S+'/jobs.json'))
import sqlite3
db=sqlite3.connect(f'file:{Q}/queue.db?mode=ro',uri=True)
for n in sys.argv[2:]:
    r=db.execute('select id,state,attempt from tasks where job=?',(J[n]['job'],)).fetchone()
    f=f'{Q}/logs/{r[0]}.a{max(r[2],1)}.log'
    if not os.path.exists(f): print('=====',n,r,'no log');continue
    t=open(f,errors='replace').read();t=t[:t.rfind('\n[mem 508f7c')] if r[1]=='running' else t
    print('=====',n,r[1]);show(parse(t),at=eval(sys.argv[1]) if sys.argv[1]!='-' else None)
