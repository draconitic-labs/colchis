import json, os, re, subprocess, sys, urllib.request
name = sys.argv[1]; draw = json.load(open(f"{name}.json")); T = f"{name}.truth.json"; t = json.load(open(T)); os.makedirs("pdf", exist_ok=True)
for u in draw["pdf"]:
    f = "pdf/" + re.sub(r"[^a-zA-Z0-9]+", "-", u)[-100:]
    if not os.path.exists(f): subprocess.run(["curl", "-sL", "-m", "90", "-A", "Mozilla/5.0 (X11; Linux x86_64) Chrome/147", "-o", f, u])
    txt = subprocess.run(["pdftotext", "-q", "-enc", "UTF-8", f, "-"], capture_output=True).stdout.decode(errors="replace")
    out = []
    for para in re.split(r"\n\s*\n|\f", txt):
        p = re.sub(r"\s+", " ", re.sub(r"(\w)-\n(\w)", r"\1\2", para)).strip()
        out += [s for s in re.split(r"(?<=[.!?])\s+(?=[A-Z\"“])", p) if 40 <= len(s) <= 400 and len(s.split()) >= 7 and s[-1] in ".!?”\"" and s[0].isupper()]
    t[u] = {"group": "pdf", "status": 200, "title": "", "all": len(txt), "sentences": sorted(set(out)), "pages": txt.count("\f")}
    print(len(out), txt.count("\f"), u[:100])
json.dump(t, open(T, "w"), indent=1, ensure_ascii=False)
