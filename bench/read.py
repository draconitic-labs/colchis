#!/usr/bin/env python3
"""Read every gold page with one tool: does the clean text still hold the answer, and how long is it?

  read.py NAME [--file SET.tsv] -- command ... {u}

Pages behind a machine-readable address (JSON, XML, API) are left out, since any tool can copy those."""
import json,re,subprocess,sys,time,pathlib,statistics as st,os,tempfile,shutil
D=pathlib.Path(__file__).parent; cut=sys.argv.index("--"); name=sys.argv[1]; cmd=sys.argv[cut+1:]
G=[q for q in json.load(open(D/"gold.json"))["questions"] if not re.search(r"api|json|\.xml|\.txt|efts|raw\.|\.md$|geojson",q["gold"])]
if "--file" in sys.argv[:cut]:
    keys=("id","cls","q","answer","source","gold")
    G=[dict(zip(keys,l.rstrip("\n").split("\t"))) for l in open(sys.argv[sys.argv.index("--file")+1]) if l.strip() and l[0]!="#"]
    G=[q for q in G if "webservices" not in q["gold"]]
env=dict(os.environ); tmp=tempfile.mkdtemp(prefix="colchis-bench-",dir=os.path.expanduser("~/.cache")); env["COLCHIS_DATA"]=tmp
rows=[]
for q in G:
    t=time.time()
    try: o=subprocess.run([c.replace("{u}",q["gold"]) for c in cmd],capture_output=True,text=True,env=env,timeout=90).stdout
    except subprocess.TimeoutExpired: o=""
    r=dict(id=q["id"],answer=bool(re.search(q["answer"],o)),secs=round(time.time()-t,2),tokens=len(o)//4); rows.append(r)
    print("A" if r["answer"] else "-",f'{r["secs"]:5.1f}s {r["tokens"]:6d}t {q["id"]} {q["gold"][:90]}',flush=True)
shutil.rmtree(tmp)
got=[r for r in rows if r["tokens"]>50]
s=dict(name=name,date=time.strftime("%F"),n=len(rows),answer=sum(r["answer"] for r in rows),read=len(got),median_s=st.median(r["secs"] for r in rows),median_tokens=st.median(r["tokens"] for r in got),total_tokens=sum(r["tokens"] for r in rows))
print(json.dumps(s)); (D/"runs").mkdir(exist_ok=True); json.dump(dict(summary=s,rows=rows),open(D/"runs"/("read-"+name+".json"),"w"),indent=1)
