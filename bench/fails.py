import json,re,sys
for l in open(sys.argv[1]):
    r=json.loads(l)
    if not r["answer"] and (len(sys.argv)<3 or r["id"] in sys.argv[2:]):
        print("########",r["id"]); o=r["output"]
        for m in re.findall(r"(?m)^\d+\. .*\n.*\n.*",o): print("  ",m.replace("\n"," | ")[:260])
        i=o.find("Not available"); print("  ",o[i:i+700].replace("\n","\n   ") if i>=0 else "")
