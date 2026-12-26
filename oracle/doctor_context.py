"""Compare `adzuki doctor context` with `bean-doctor context`: the balances before and after a sample of
transactions.

Usage: uv run doctor_context.py ADZUKI_BIN LEDGER [--cases N] [--seed S]
"""
import re,subprocess,sys,random
import argparse
ap=argparse.ArgumentParser(); ap.add_argument("adzuki"); ap.add_argument("ledger"); ap.add_argument("--cases",type=int,default=30); ap.add_argument("--seed",type=int,default=3); A=ap.parse_args()
E=A.ledger; lines=open(E).read().split('\n')
cands=[i+1 for i,l in enumerate(lines) if re.match(r'\d{4}-\d\d-\d\d [*!] ',l)]
random.seed(A.seed); pick=random.sample(cands,min(A.cases,len(cands)))
def py(n):
    out=subprocess.run(["uv","run","bean-doctor","context",E,str(n)],capture_output=True,text=True).stdout
    def sec(name):
        m=re.search(r'\*\* '+name+r' -+\n(.*?)(?:\n\*\*|\Z)',out,re.S)
        res={}; cur=None
        for l in m.group(1).split('\n'):
            if not l.strip(): continue
            m2=re.match(r'(?:  |\* )(\S+:\S+)\s*(.*)$',l)
            if m2: cur=m2.group(1); res.setdefault(cur,[])
            rest=(m2.group(2) if m2 else l).strip()
            if rest and cur: res[cur].append(re.sub(r'\s+',' ',rest))
        return {k:sorted(v) for k,v in res.items()}
    return sec('Balances before transaction'), sec('Balances after transaction')
def ad(n):
    out=subprocess.run([A.adzuki,"doctor","context",E,f"{E}:{n}"],capture_output=True,text=True).stdout
    b={};a={}
    for l in out.split('\n'):
        m=re.match(r'^(\S+:\S+)\s{2,}(.*?)  ->  (.*)$',l)
        if m:
            f=lambda s: [] if s=='0' else sorted(x.strip() for x in re.split(r', (?![^{]*\})',s))
            b[m.group(1)]=f(m.group(2)); a[m.group(1)]=f(m.group(3))
    return b,a
norm=lambda d:{k:sorted(v) for k,v in d.items()}
bad=0
for n in pick:
    p=py(n); q=ad(n)
    if norm(p[0])!=norm(q[0]) or norm(p[1])!=norm(q[1]):
        bad+=1; print("DIFF",n,"\n py",p,"\n ad",q)
print(len(pick),"entries,",bad,"differ")
sys.exit(1 if bad else 0)
