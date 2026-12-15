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
definitions = source.split("private static String[][] caretCases()", 1)[1].split("return new String[][] {", 1)[1].split("};", 1)[0]
cases = {}
for line in definitions.splitlines():
    line = line.strip().rstrip(",")
    if not line:
        continue
    name, initial, *commands = json.loads("[" + line[1:-1] + "]")
    cases[name] = dict(initial=initial, commands=commands, transparent=name.startswith("transparent-"), states={})
output = (root / "artifacts/reference-caret/caret-oracle.txt").read_text(encoding="utf-8-sig")
if "# transparent_default=false" not in output:
    raise SystemExit("The reference default for transparent caret movement changed.")
count = 0
for line in output.splitlines():
    if not line or line.startswith("#"):
        continue
    name, phase, text, caret, start, end = line.split("\t")
    if phase in cases[name]["states"]:
        raise SystemExit("The reference returned a duplicate state.")
    cases[name]["states"][phase] = dict(text=base64.b64decode(text).decode("utf-8"), caret=int(caret), start=int(start), end=int(end))
    count += 1
if len(cases) != 18 or any(set(case["states"]) != {f"step{i+1}" for i in range(len(case["commands"]))} for case in cases.values()):
    raise SystemExit("The focused history oracle returned an incomplete case.")
target = root / "tests/data/caret-oracle.json"
if args.update:
    target.write_text(json.dumps(cases, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
elif json.loads(target.read_text(encoding="utf-8")) != cases:
    raise SystemExit("The focused history states differ from the recorded fixture.")
print(json.dumps(dict(result="passed", cases=len(cases), states=count)))
