#!/usr/bin/env python3
"""Resolve the @tokens from official sources today, then check every answer regex against its gold page."""
import json,re,subprocess,sys,pathlib,time
D=pathlib.Path(__file__).parent; UA="Colchis-bench/0.1 (benchmark gold check)"
def get(u):
    r=subprocess.run(["curl","-gsL","-m","40","--compressed","-A",UA,u],capture_output=True)
    b=r.stdout
    if b[:4]==b"%PDF":
        b=subprocess.run(["pdftotext","-layout","-","-"],input=b,capture_output=True).stdout
    return b.decode("utf8","replace")
def J(u): return json.loads(get(u))
G={}
try: OLD=json.load(open(D/"gold.json")).get("values",{}) # keep the last value when a quota runs out
except OSError: OLD={}
def t(k,f):
    try: G[k]=f()
    except Exception as e: G[k]=OLD.get(k); print("gold failed",k,repr(e)[:120],file=sys.stderr)
e=re.escape
t("ollama_latest",lambda:e(J("https://api.github.com/repos/ollama/ollama/releases/latest")["tag_name"].lstrip("v")))
t("rust_latest",lambda:e(re.search(r'\[pkg\.rust\]\s+version = "([\d.]+)',get("https://static.rust-lang.org/dist/channel-rust-stable.toml"))[1]))
for c in("tokio","smithay"): t(c+"_latest",lambda:e(J("https://crates.io/api/v1/crates/"+c)["crate"]["max_stable_version"]))
t("express_latest",lambda:e(J("https://registry.npmjs.org/express/latest")["version"]))
t("unemployment",lambda:e(J("https://api.bls.gov/publicAPI/v1/timeseries/data/LNS14000000")["Results"]["series"][0]["data"][0]["value"]))
def debt():
    v=J("https://api.fiscaldata.treasury.gov/services/api/fiscal_service/v2/accounting/od/debt_to_penny?sort=-record_date&page[size]=1")["data"][0]["tot_pub_debt_out_amt"]
    n=float(v); return e(v)+"|"+e(f"{n:,.2f}")+"|"+e(f"{n/1e12:.2f}")+r"\d* ?trillion"
t("debt",debt)
t("nobel",lambda:"|".join(e(l["knownName"]["en"].split()[-1]) for l in J("https://api.nobelprize.org/2.1/nobelPrize/che/2026")[0]["laureates"]))
t("fedora",lambda:J("https://endoflife.date/api/fedora.json")[0]["cycle"])
t("kernel",lambda:e(J("https://www.kernel.org/releases.json")["latest_stable"]["version"]))
t("commoncrawl",lambda:J("https://index.commoncrawl.org/collinfo.json")[0]["id"])
def quake():
    f=max(J("https://earthquake.usgs.gov/earthquakes/feed/v1.0/summary/4.5_week.geojson")["features"],key=lambda x:x["properties"]["mag"])["properties"]
    return e(f["place"].split(" of ")[-1])
t("quake",quake)
t("mcp",lambda:re.search(r"current.{0,80}?(\d{4}-\d\d-\d\d)",get("https://modelcontextprotocol.io/specification/versioning.md"),re.S)[1])
print(json.dumps(G,indent=1))
out=[]
for l in open(D/"questions.tsv"):
    if l.startswith("#"): continue
    i,c,q,a,s,u=l.rstrip("\n").split("\t")
    for m in re.findall(r"@(\w+)",a): a=a.replace("@"+m,G.get(m) or "UNRESOLVED")
    x=get(u); ok=bool(re.search(a,x))
    print("ok " if ok else "BAD",i,len(x),"" if ok else a+" "+x[:80].replace("\n"," "))
    out.append(dict(id=i,cls=c,q=q,answer=a,source=s,gold=u,gold_ok=ok)); time.sleep(.3)
out={"date":time.strftime("%F"),"values":G,"questions":out}
(D/"gold.json").write_text(json.dumps(out,indent=1))
