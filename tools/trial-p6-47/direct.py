"""Runs a game directly: direct.py seconds name map minutes every  -> ud/name.log"""
from sk import *;import time
def go(n,m,minutes,every,secs,mod={'sites':{}},rules='original',**kw):
    s,end=script(m,minutes,every,123456789,1,mod);ud=f'{S}/ud/{n}';os.makedirs(ud,exist_ok=True)
    e={k:v for k,v in os.environ.items() if not k.startswith('RL_')};e.update(RL_INSTALL=R+'/INSTALHD',RL_DISC=R,RL_USERDIR=ud,RL_HEADLESS='1',RL_RULES=rules,RL_LOCKSTEP='1',RL_NO_UPNP='1',RL_TICKS=str(end),RL_SCRIPT=s)
    from h import PRE
    t=time.time()
    with open(f'{S}/ud/{n}.log','w') as f: r=subprocess.run(PRE+['timeout',str(secs),WT+'/target/release/rising-lands','--skip-intro'],env=e,stdout=f,stderr=f,cwd=ud)
    print(n,'rc',r.returncode,f'{time.time()-t:.0f}s');return parse(open(f'{S}/ud/{n}.log',errors='replace').read())
if __name__=='__main__': show(go(sys.argv[2],sys.argv[3],int(sys.argv[4]),float(sys.argv[5]),sys.argv[1]),clans=(1,2,3))
