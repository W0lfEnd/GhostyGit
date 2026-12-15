"""Compare native Rebased navigation with the recorded fixture."""
import argparse
import base64
import json
import struct
from pathlib import Path

root = Path(__file__).resolve().parent.parent
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--update", action="store_true")
args = parser.parse_args()
source = (root / "scripts/ReferenceUiProbe.java").read_text(encoding="utf-8")
definitions = source.split("private static String[][] navigationCases()", 1)[1].split("return new String[][] {", 1)[1].split("};", 1)[0]
cases = {}
for line in definitions.splitlines():
    line = line.strip().rstrip(",")
    if not line:
        continue
    name, initial, *commands = json.loads("[" + line[1:-1] + "]")
    for rust in (False, True):
        cases[("rust-" if rust else "") + name] = dict(initial=initial, commands=commands, rust=rust, states={})
count = 0
ranges = []
for line in (root / "artifacts/reference-navigation/navigation-oracle.txt").read_text(encoding="utf-8-sig").splitlines():
    if line.startswith("# CHAR\t"):
        _, start, end, flags = line.split("\t")
        ranges.append((int(start), int(end), int(flags)))
    elif line.startswith("# HIGHLIGHTER\t"):
        _, name, highlighter = line.split("\t")
        cases[name]["highlighter"] = highlighter
    elif line.startswith("# OPTIONS\t"):
        _, name, options = line.split("\t")
        cases[name]["options"] = options
    elif line and not line.startswith("#"):
        name, phase, text, caret, start, end = line.split("\t")
        if phase in cases[name]["states"]:
            raise SystemExit("The native navigation fixture returned a duplicate state.")
        cases[name]["states"][phase] = dict(text=base64.b64decode(text).decode("utf-8"), caret=int(caret), start=int(start), end=int(end))
        count += 1
if len(cases) != 60 or any(set(case["states"]) != {f"step{i+1}" for i in range(len(case["commands"]))} for case in cases.values()):
    raise SystemExit("The native navigation fixture returned an incomplete case.")
if any("TextMate" not in case.get("highlighter", "") for case in cases.values() if case["rust"]):
    raise SystemExit("A Rust navigation editor did not use the native TextMate highlighter.")
target = root / "tests/data/navigation-oracle.json"
properties = root / "assets/navigation/char-properties.bin"
if not ranges or ranges[0][0] != 0 or ranges[-1][1] != 65535 or any(a[1]+1 != b[0] for a,b in zip(ranges,ranges[1:])):
    raise SystemExit("The native character classification does not cover UTF-16.")
encoded = b"".join(struct.pack("<HHB", *entry) for entry in ranges)
if args.update:
    target.write_text(json.dumps(cases, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    properties.parent.mkdir(parents=True, exist_ok=True)
    properties.write_bytes(encoded)
elif json.loads(target.read_text(encoding="utf-8")) != cases:
    raise SystemExit("The native navigation states differ from the recorded fixture.")
elif properties.read_bytes() != encoded:
    raise SystemExit("The native navigation character properties changed.")
print(json.dumps(dict(result="passed", cases=len(cases), states=count)))
