"""Compare native Rebased undo states with the recorded command fixture."""

import argparse
import base64
import json
from pathlib import Path

root = Path(__file__).resolve().parent.parent
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--update", action="store_true")
args = parser.parse_args()
java = (root / "scripts/ReferenceUiProbe.java").read_text(encoding="utf-8")
definitions = java.split("String[][] cases={", 1)[1].split("};", 1)[0]
cases = {}
for line in definitions.splitlines():
    line = line.strip().rstrip(",")
    if not line:
        continue
    name, initial, *commands = json.loads("[" + line[1:-1] + "]")
    cases[name] = {"initial": initial, "commands": commands, "states": {}}
count = 0
for line in (root / "artifacts/reference-undo/undo-typing-oracle.txt").read_text(encoding="utf-8-sig").splitlines():
    if not line or line.startswith("#"):
        continue
    name, phase, text = line.split("\t")
    cases[name]["states"][phase] = base64.b64decode(text).decode("utf-8")
    count += 1
if len(cases) != 16 or count != 76:
    raise SystemExit(f"The undo oracle count changed: {len(cases)}, {count}")
for name, case in cases.items():
    undo = [text for phase, text in case["states"].items() if phase.startswith("undo")]
    redo = [text for phase, text in case["states"].items() if phase.startswith("redo")]
    if not undo or undo[-1] != case["initial"] or len(redo) != len(undo) or redo[-1] != case["states"]["after"]:
        raise SystemExit(f"The undo fixture did not restore both states: {name}")
destination = root / "tests/data/undo-typing-oracle.json"
if args.update:
    destination.write_text(json.dumps(cases, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
elif json.loads(destination.read_text(encoding="utf-8")) != cases:
    raise SystemExit("The native undo states differ from the recorded fixture.")
print(json.dumps({"result": "passed", "cases": len(cases), "states": count}))
