"""Compare native Rebased caret mapping with the recorded fixture."""
import argparse
import base64
import json
from pathlib import Path

root = Path(__file__).resolve().parent.parent
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--update", action="store_true")
args = parser.parse_args()
source = (root / "artifacts/reference-editor-mapping/editor-mapping-oracle.txt").read_text(encoding="utf-8-sig")
cases = {}
for line in source.splitlines():
    if line.startswith("# CASE\t"):
        _, name, initial, value, start, end, whole = line.split("\t")
        if name in cases:
            raise SystemExit("The native mapping fixture returned a duplicate case.")
        cases[name] = dict(initial=base64.b64decode(initial).decode("utf-8"), value=base64.b64decode(value).decode("utf-8"), start=int(start), end=int(end), whole=whole == "true", states={})
    elif line.startswith("# EVENT\t"):
        _, name, start, old, new, whole = line.split("\t")
        if "event" in cases[name]:
            raise SystemExit("The native mapping fixture returned two events for one replacement.")
        cases[name]["event"] = dict(start_utf16=int(start), old_utf16=int(old), new_utf16=int(new), whole=whole == "true")
    elif line and not line.startswith("#"):
        name, phase, text, caret, start, end = line.split("\t")
        if phase in cases[name]["states"]:
            raise SystemExit("The native mapping fixture returned a duplicate state.")
        cases[name]["states"][phase] = dict(text=base64.b64decode(text).decode("utf-8"), caret=int(caret), start=int(start), end=int(end))
if len(cases) < 300 or len({name.rsplit("-", 1)[0] for name in cases}) != 44:
    raise SystemExit("The native mapping fixture returned an incomplete seed matrix.")
for case in cases.values():
    if set(case["states"]) != ({"before", "after", "reverse", "repeat"} if "event" in case else {"before", "after"}) or case["initial"] != case["states"]["before"]["text"]:
        raise SystemExit("The native mapping fixture returned incomplete states.")
target = root / "tests/data/editor-mapping-oracle.json"
if args.update:
    target.write_text(json.dumps(cases, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
elif json.loads(target.read_text(encoding="utf-8")) != cases:
    raise SystemExit("The native mapping states differ from the recorded fixture.")
print(json.dumps(dict(result="passed", cases=len(cases), states=sum(len(case["states"]) for case in cases.values()))))
