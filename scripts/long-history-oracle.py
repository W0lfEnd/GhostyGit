"""Compare native Rebased history for long editing groups with the recorded fixture."""
import argparse
import json
from pathlib import Path

root=Path(__file__).resolve().parent.parent
parser=argparse.ArgumentParser(description=__doc__)
parser.add_argument("--update",action="store_true")
args=parser.parse_args()
source=(root/"scripts/ReferenceUiProbe.java").read_text(encoding="utf-8")
definitions=source.split("private static String[][] longCases()",1)[1].split("return new String[][] {",1)[1].split("};",1)[0]
cases={}
for line in definitions.splitlines():
    line=line.strip().rstrip(",")
    if not line:continue
    name,initial,*commands=json.loads("["+line[1:-1]+"]")
    cases[name]={"initial":initial,"commands":commands,"states":{}}
count=0
for line in (root/"artifacts/reference-long-history/long-history-oracle.txt").read_text(encoding="utf-8-sig").splitlines():
    if not line or line.startswith("#"):continue
    name,phase,sha256,size,caret,start,end=line.split("\t")
    cases[name]["states"][phase]={"sha256":sha256,"bytes":int(size),"caret":int(caret),"start":int(start),"end":int(end)}
    count+=1
if len(cases)!=4 or count!=12:raise SystemExit(f"The long history oracle count changed: {len(cases)}, {count}")
target=root/"tests/data/long-history-oracle.json"
if args.update:target.write_text(json.dumps(cases,ensure_ascii=False,indent=2)+"\n",encoding="utf-8")
elif json.loads(target.read_text(encoding="utf-8"))!=cases:raise SystemExit("The native long history states differ from the recorded fixture.")
print(json.dumps({"result":"passed","cases":len(cases),"states":count}))
