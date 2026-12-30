"""Read each page with each reader and count how many of the chosen sentences come back.

  run.py NAME colchis,colchis-browser,trafilatura,firecrawl,jina

NAME.json holds the addresses (draw.py) and NAME.truth.json what Chrome showed on each (truth.mjs, truthpdf.py).
FIRECRAWL is a Firecrawl key. An answer that is only "too many requests" is not a result: delete it from NAME.raw
and run again."""
import json, os, random, re, subprocess, sys, tempfile, time, unicodedata, urllib.request, concurrent.futures as cf
name = sys.argv[1]; readers = sys.argv[2].split(",")
draw, truth = json.load(open(f"{name}.json")), json.load(open(f"{name}.truth.json"))
COL = os.environ.get("COLCHIS", "colchis")
raw = f"{name}.raw"; os.makedirs(raw, exist_ok=True)
flat = lambda t: re.sub(r"[\W_]+", "", unicodedata.normalize("NFKC", t).casefold())
def plain(md):
    md = re.sub(r"!\[[^\]]*\]\([^)]*\)", " ", md)
    md = re.sub(r"\[([^\]]*)\]\((?:[^()\s]|\([^()]*\))*(?:\s\"[^\"]*\")?\)", r"\1", md)
    return re.sub(r"<[^>\n]{1,300}>", " ", md)
def found(s, text):
    f = flat(s)
    if f in text: return True
    # Allow small differences, such as a footnote number inside the sentence.
    n = 12; parts = [f[i:i+n] for i in range(0, max(1, len(f)-n), 4)]
    return sum(p in text for p in parts) >= 0.85 * len(parts)
def colchis(url, render=False):
    with tempfile.TemporaryDirectory() as d:
        env = {"HOME": d, "PATH": "/usr/bin" if render else "/nonexistent", "COLCHIS_DATA": d}
        r = subprocess.run([COL, "read", url, "--json", "--tokens", "200000"], capture_output=True, text=True, env=env, timeout=90)
        out = json.loads(r.stdout or "[{}]")[0]
        return out.get("text", ""), out.get("code", "")
def traf(url):
    import trafilatura
    h = trafilatura.fetch_url(url)
    return (trafilatura.extract(h, output_format="markdown", include_tables=True, include_links=True) or "", "") if h else ("", "no page")
def api(url, body, headers):
    q = urllib.request.Request(url, data=json.dumps(body).encode() if body else None, headers={"content-type": "application/json", "user-agent": "colchis-comparison/1.0", **headers})
    try: return json.load(urllib.request.urlopen(q, timeout=120)), ""
    except urllib.error.HTTPError as e: return {}, f"HTTP {e.code} " + e.read()[:200].decode(errors="replace")
def firecrawl(url):
    time.sleep(4)  # the free key allows 20 requests a minute
    v, e = api("https://api.firecrawl.dev/v2/scrape", {"url": url, "formats": ["markdown"], "maxAge": 0}, {"authorization": "Bearer " + os.environ["FIRECRAWL"]})
    d = v.get("data") or {}
    return d.get("markdown") or "", e or str((d.get("metadata") or {}).get("statusCode", ""))
def jina(url):
    v, e = api("https://r.jina.ai/", {"url": url}, {"accept": "application/json", "x-no-cache": "true"})
    time.sleep(3.2)
    return (v.get("data") or {}).get("content") or "", e
RUN = {"colchis": colchis, "colchis-browser": lambda u: colchis(u, True), "trafilatura": traf, "firecrawl": firecrawl, "jina": jina}
def one(reader, group, url):
    p = f"{raw}/{reader}-{re.sub(r'[^a-zA-Z0-9]+', '-', url)[:150]}.json"
    if not os.path.exists(p):
        t = time.time()
        try: text, note = RUN[reader](url)
        except Exception as e: text, note = "", type(e).__name__ + " " + str(e)[:150]
        json.dump({"text": text, "note": note, "s": round(time.time() - t - {"jina": 3.2, "firecrawl": 4}.get(reader, 0), 2)}, open(p, "w"))
    return json.load(open(p))
rng = random.Random(7); rows = []
for group, urls in draw.items():
    for u in urls:
        t = truth.get(u) or {}
        c = sorted(set(t.get("sentences") or []))
        if len(c) < 3 or (t.get("status") or 200) >= 400 or re.search("Client Challenge|Just a moment|you are human|Checking your browser", t.get("title") or ""): continue
        rows.append((group, u, rng.sample(c, min(5, len(c)))))
res = {}
for r in readers:
    with cf.ThreadPoolExecutor(1 if r in ("jina","firecrawl","colchis-browser") else 3) as ex:
        for (g, u, want), got in zip(rows, ex.map(lambda x: one(r, x[0], x[1]), rows)):
            text = flat(plain(got["text"]))
            res.setdefault(u, {"group": g, "sentences": want})[r] = {"hit": sum(found(s, text) for s in want), "of": len(want), "chars": len(got["text"]), "s": got["s"], "note": got["note"], "miss": [s for s in want if not found(s, text)]}
json.dump(res, open(f"{name}.result.json", "w"), indent=1, ensure_ascii=False)
for g in [*draw, "all"]:
    for r in readers:
        x = [v[r] for v in res.values() if g in ("all", v["group"])]
        if not x: continue
        s = sorted(i["s"] for i in x)
        print(f"{g:8} {r:15} pages {len(x):3}  sentences {sum(i['hit'] for i in x)}/{sum(i['of'] for i in x)} = {sum(i['hit']/i['of'] for i in x)/len(x):.0%}  complete {sum(i['hit']==i['of'] for i in x)}  nothing {sum(i['hit']==0 for i in x)}  chars {sum(i['chars'] for i in x)//len(x)}  median {s[len(s)//2]}s")
