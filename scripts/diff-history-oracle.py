"""Compare native history states across the panels of File Cache Conflict."""
import argparse
import base64
import json
from pathlib import Path

root = Path(__file__).resolve().parent.parent
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--update", action="store_true")
args = parser.parse_args()
source = (root / "artifacts/reference-diff-history/diff-history-oracle.txt").read_text(encoding="utf-8-sig")
if "left_file=DiffContentFactory LightVirtualFile:" not in source or "right_file=LightVirtualFile:" not in source:
    raise SystemExit("The diff editors do not use the expected separate virtual files.")
cases = {}
count = 0
for line in source.splitlines():
    if not line or line.startswith("#"):
        continue
    name, phase, text, caret, start, end = line.split("\t")
    case = cases.setdefault(name, {})
    if phase in case:
        raise SystemExit("The diff history oracle returned a duplicate state.")
    case[phase] = dict(text=base64.b64decode(text).decode("utf-8"), caret=int(caret), start=int(start), end=int(end))
    count += 1
if count != 27 or len(cases) != 8:
    raise SystemExit("The diff history oracle returned an incomplete result.")
target = root / "tests/data/diff-history-oracle.json"
if args.update:
    target.write_text(json.dumps(cases, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
elif json.loads(target.read_text(encoding="utf-8")) != cases:
    raise SystemExit("The diff history states differ from the recorded fixture.")
print(json.dumps(dict(result="passed", cases=len(cases), states=count)))
