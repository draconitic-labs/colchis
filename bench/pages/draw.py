"""Draw page addresses: links from Hacker News stories and references cited by random Wikipedia articles."""
import json, random, sys, time, urllib.parse, urllib.request, re, calendar
name, start, end, seed = sys.argv[1], sys.argv[2], sys.argv[3], int(sys.argv[4])
UA = {"User-Agent": "colchis-comparison/1.0 (reading test; support@draconitic.com)"}
get = lambda u: json.load(urllib.request.urlopen(urllib.request.Request(u, headers=UA), timeout=30))
ts = lambda d: calendar.timegm(time.strptime(d, "%Y-%m-%d"))
rng = random.Random(seed)
def hn(q, lo, points):
    out = []
    for day in range(ts(lo), ts(end), 86400):
        r = get("https://hn.algolia.com/api/v1/search_by_date?" + urllib.parse.urlencode({"tags": "story", "query": q, "numericFilters": f"created_at_i>{day},created_at_i<{day+86400},points>{points}", "hitsPerPage": 100, **({"restrictSearchableAttributes": "url"} if q else {})}))
        out += [h["url"] for h in r["hits"] if h.get("url")]
        time.sleep(.3)
    return sorted(set(out))
skip = re.compile(r"(youtube\.com|youtu\.be|twitter\.com|//x\.com|news\.ycombinator|\.(png|jpe?g|mp4|gif|zip)$)", re.I)
def one_per_host(urls, n):
    rng.shuffle(urls); seen, out = set(), []
    for u in urls:
        h = urllib.parse.urlparse(u).netloc
        if h in seen or skip.search(u): continue
        seen.add(h); out.append(u)
        if len(out) == n: break
    return out
links = hn("", start, 100)
pages = one_per_host([u for u in links if not u.lower().endswith(".pdf")], 25)
lo = time.strftime("%Y-%m-%d", time.gmtime(ts(end) - 40 * 86400))
pdfs = one_per_host([u for u in hn("pdf", lo, 5) if u.lower().split("?")[0].endswith(".pdf")], 15)
wiki = []
while len(wiki) < 25:
    r = get("https://en.wikipedia.org/w/api.php?action=query&generator=random&grnnamespace=0&grnlimit=10&prop=extlinks&ellimit=500&format=json")
    for p in r["query"]["pages"].values():
        ext = [e["*"] for e in p.get("extlinks", [])]
        ext = [("https:" + u if u.startswith("//") else u) for u in ext]
        ext = [u for u in ext if u.startswith("http") and not re.search(r"archive\.org|wikipedia|wikidata|wikimedia|doi\.org|worldcat|google\.|viaf|isni|d-nb|id\.loc|\.pdf", u)]
        if ext and len(wiki) < 25:
            u = rng.choice(ext)
            if urllib.parse.urlparse(u).netloc not in {urllib.parse.urlparse(x).netloc for x in wiki}: wiki.append(u)
    time.sleep(7)
json.dump({"news": pages, "cited": wiki, "pdf": pdfs}, open(f"{name}.json", "w"), indent=1)
print(len(pages), len(wiki), len(pdfs))
