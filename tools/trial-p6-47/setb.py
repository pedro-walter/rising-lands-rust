from sk import *
def stock(f,s,clans=(1,2,3)): return [f'dbg:call 46799c {k} {n:x} {c}' for c in clans for k,n in ((1,f),(2,s))]
if __name__=='__main__':
    for m in ('CIRQUE','MASSIF','CHAMPS','ALIBABA','CRANE'):
        submit(f'S-{m.lower()}',m,40,every=2,mod={'sites':{'gap':3},'zones':1,'cmds':stock(300,200)})
    for m in ('CIRQUE','CHAMPS','ALIBABA','CRANE'):
        submit(f'Y-{m.lower()}',m,40,every=2,mod={'sites':{'gap':3},'zones':1})
