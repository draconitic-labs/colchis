#!/usr/bin/env python3
"""Ask one tool every benchmark question and score its raw output.

  run.py NAME [--split dev|test|all] [--file SET.tsv] [--sites SITES.tsv] [--pause SECONDS] [--warm] -- command ... {q} [{s}]

{s}: the site named for the question in SITES.tsv (id, tab, site)

answer: the expected answer appears in the text a model would see
source: an accepted authoritative source is among the results
Questions alternate between dev and test in file order. Only dev may guide changes."""
import json,re,subprocess,sys,time,pathlib,os,tempfile,shutil,statistics as st
D=pathlib.Path(__file__).parent
a=sys.argv[1:]; cut=a.index("--"); cmd=a[cut+1:]; opts=a[:cut]; name=opts[0]
split=opts[opts.index("--split")+1] if "--split" in opts else "dev"
if "--file" in opts: # a question set of its own, always run whole
    split="all"; G=[dict(zip(("id","cls","q","answer","source","gold"),l.rstrip("\n").split("\t"))) for l in open(opts[opts.index("--file")+1]) if l.strip() and not l.startswith("#")]
else: G=json.load(open(D/"gold.json"))["questions"]
Q=[(i,q) for i,q in enumerate(G) if split=="all" or (i%2==0)==(split=="dev")]
tmp=None
env=dict(os.environ)
if "--warm" not in opts:
    tmp=tempfile.mkdtemp(prefix="colchis-bench-",dir=os.path.expanduser("~/.cache")); env["COLCHIS_DATA"]=tmp
S=dict(l.rstrip("\n").split("\t") for l in open(opts[opts.index("--sites")+1]) if l.strip() and l[0]!="#") if "--sites" in opts else {}
rows=[]
pause=float(opts[opts.index("--pause")+1]) if "--pause" in opts else 0 # an agent does not ask twelve questions a minute
for i,q in Q:
    if rows: time.sleep(pause)
    t=time.time()
    p=subprocess.run(["/usr/bin/time","-f","RSS %M"]+[c.replace("{q}",q["q"]).replace("{s}",S.get(q["id"],"")) for c in cmd],capture_output=True,text=True,env=env,timeout=120)
    dt=time.time()-t; o=p.stdout; m=re.search(r"RSS (\d+)",p.stderr)
    urls=" ".join(re.findall(r"https?://[^\s\"'<>)]+",o))
    r=dict(id=q["id"],cls=q["cls"],split="dev" if i%2==0 else "test",answer=bool(re.search(q["answer"],o)),source=bool(re.search(q["source"],urls)),secs=round(dt,2),tokens=len(o)//4,mb=int(m[1])//1024 if m else None)
    rows.append(r); r2=dict(r,output=o)
    print(("A" if r["answer"] else "-")+("S" if r["source"] else "-"),f'{r["secs"]:5.1f}s {r["tokens"]:5d}t {q["id"]}',flush=True)
    (D/"runs").mkdir(exist_ok=True)
    with open(D/"runs"/(name+".raw"),"a" if len(rows)>1 else "w") as f: f.write(json.dumps(r2)+"\n")
if tmp: shutil.rmtree(tmp)
n=len(rows)
s=dict(name=name,split=split,date=time.strftime("%F"),n=n,answer=sum(r["answer"] for r in rows),source=sum(r["source"] for r in rows),both=sum(r["answer"] and r["source"] for r in rows),fresh_answer=sum(r["answer"] for r in rows if r["cls"] in("fresh","release")),fresh_n=sum(r["cls"] in("fresh","release") for r in rows),median_s=st.median(r["secs"] for r in rows),p90_s=sorted(r["secs"] for r in rows)[int(n*.9)],median_tokens=st.median(r["tokens"] for r in rows),max_mb=max(r["mb"] or 0 for r in rows))
print(json.dumps(s)); json.dump(dict(summary=s,rows=rows),open(D/"runs"/(name+".json"),"w"),indent=1)
