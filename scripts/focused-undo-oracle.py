"""Compare focused Rebased Undo and Redo states with the recorded fixture."""
import argparse
import base64
import json
from pathlib import Path

root = Path(__file__).resolve().parent.parent
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--update", action="store_true")
args = parser.parse_args()
source = (root / "scripts/ReferenceUiProbe.java").read_text(encoding="utf-8")
definitions = source.split("String[][] cases={", 1)[1].split("};", 1)[0]
cases = {}
for line in definitions.splitlines():
    line = line.strip().rstrip(",")
    if not line:
        continue
    name, initial, *commands = json.loads("[" + line[1:-1] + "]")
    cases[name] = dict(initial=initial, commands=commands, states={})
output = (root / "artifacts/reference-caret/focused-undo-oracle.txt").read_text(encoding="utf-8-sig")
count = 0
for line in output.splitlines():
    if not line or line.startswith("#"):
        continue
    name, phase, text, caret, start, end = line.split("\t")
    if phase in cases[name]["states"]:
        raise SystemExit("The reference returned a duplicate state.")
    cases[name]["states"][phase] = dict(text=base64.b64decode(text).decode("utf-8"), caret=int(caret), start=int(start), end=int(end))
    count += 1
if len(cases) != 16 or count != 78 or any("after" not in case["states"] or "undo1" not in case["states"] or "redo1" not in case["states"] for case in cases.values()):
    raise SystemExit("The focused history oracle returned an incomplete case.")
target = root / "tests/data/focused-undo-oracle.json"
if args.update:
    target.write_text(json.dumps(cases, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
elif json.loads(target.read_text(encoding="utf-8")) != cases:
    raise SystemExit("The focused history states differ from the recorded fixture.")
print(json.dumps(dict(result="passed", cases=len(cases), states=count)))
