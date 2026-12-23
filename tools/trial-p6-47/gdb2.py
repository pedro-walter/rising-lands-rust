from direct import *;from setb import stock;import signal,time
w,secs,N=sys.argv[1],int(sys.argv[2]),int(sys.argv[3])
st=[f'dbg:res {k} {n} {c}' for c in (1,2,3) for k,n in (('food',300),('stone',200))]
if w=='m5': s,end=script('5',40,1,123456789,1,{},[(402,c) for c in st]);r='original'
else: s,end=script('CRANE',40,1,123456789,1,{'sites':{'gap':3},'zones':1,'cmds':stock(300,200)});r='fixed'
ud=f'{S}/ud/gdb-{w}';os.makedirs(ud,exist_ok=True)
e={k:v for k,v in os.environ.items() if not k.startswith('RL_')};e.update(RL_INSTALL=R+'/INSTALHD',RL_DISC=R,RL_USERDIR=ud,RL_HEADLESS='1',RL_LOCKSTEP='1',RL_RULES=r,RL_NO_UPNP='1',RL_TICKS=str(end),RL_SCRIPT=s)
from h import PRE
a=PRE+['gdb','-q','-batch','-ex','set pagination off','-ex','set debuginfod enabled off','-ex','handle SIGINT stop print nopass','-ex',f'run --skip-intro > {ud}/game.log 2>&1']+sum([['-ex','bt 30','-ex','continue'] for _ in range(N)],[])+['-ex','kill',WT+'/target/release/rising-lands']
p=subprocess.Popen(a,env=e,stdout=open(ud+'/bt.txt','w'),stderr=subprocess.STDOUT);time.sleep(secs)
for i in range(N+1):
    for x in subprocess.run(['pgrep','-P',str(p.pid)],capture_output=True,text=True).stdout.split():
        if 'rising' in open(f'/proc/{x}/comm').read(): os.kill(int(x),signal.SIGINT)
    time.sleep(2)
time.sleep(1);p.poll() is None and p.kill()
