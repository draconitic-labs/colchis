"""Check the references of HALLMARK (https://github.com/rpatrik96/hallmark) with Colchis and count.

    git clone --depth 1 https://github.com/rpatrik96/hallmark
    python3 bench/references/run.py hallmark/data/v1.2/supplement_chatgpt_citations.jsonl out.json

A reference counts as flagged when Colchis says "not found", "differs" or "retracted".
"""
import collections, json, pathlib, subprocess, sys

entries = [json.loads(line) for line in open(sys.argv[1])]
out = pathlib.Path(sys.argv[2])
if not out.exists():
    bib = out.with_suffix(".bib")
    bib.write_text("".join("@%s{%s,\n%s}\n\n" % (e["bibtex_type"], e["bibtex_key"], "".join(f"  {k} = {{{v}}},\n" for k, v in e["fields"].items())) for e in entries))
    found = json.loads(subprocess.run(["colchis", "verify", bib, "--json"], stdout=subprocess.PIPE, check=True).stdout)
    out.write_text(json.dumps({c["label"]: c["state"] for c in found}, indent=0))
state = json.loads(out.read_text())
count = collections.defaultdict(collections.Counter)
for e in entries:
    count[e["label"] if e["label"] == "VALID" else e["hallucination_type"]][state.get(e["bibtex_key"], "not checked")] += 1
for kind, c in count.items():
    print(f"{kind:24}", dict(c))
flagged = lambda c: c["not found"] + c["differs"] + c["retracted"]
sound = count.pop("VALID", collections.Counter())
wrong = sum(count.values(), collections.Counter())
print(f"wrong ones flagged {flagged(wrong)} of {wrong.total()}, not checked {wrong['not checked']}; sound ones flagged {flagged(sound)} of {sound.total()}, not checked {sound['not checked']}")
