"""Compare the isolated Rebased Rust token dump with the recorded fixture."""

import argparse
import base64
import hashlib
import json
from pathlib import Path

root = Path(__file__).resolve().parent.parent
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--update", action="store_true")
args = parser.parse_args()
corpus = root / "tests/data/syntax-rust-cases.tsv"
dump = root / "artifacts/reference-syntax/syntax-rust-oracle.txt"
destination = root / "tests/data/syntax-rust-oracle.json"
cases = {}
for line in corpus.read_text(encoding="utf-8").splitlines():
    if line and not line.startswith("#"):
        name, encoded = line.split("\t")
        cases[name] = {"source": base64.b64decode(encoded).decode("utf-8"), "tokens": []}
count = 0
for line in dump.read_text(encoding="utf-8-sig").splitlines():
    if not line or line.startswith("#"):
        continue
    name, start, end, foreground, background, font, effect, effect_color, scope = line.split("\t")
    if background != "-" or effect_color != "-" or effect != "BOXED":
        raise SystemExit("The oracle contains an unsupported text effect.")
    cases[name]["tokens"].append({
        "start": int(start), "end": int(end), "foreground": int(foreground, 16) & 0xffffff,
        "font": int(font), "scope": base64.b64decode(scope).decode("utf-8"),
    })
    count += 1
if len(cases) != 18 or count != 903:
    raise SystemExit(f"The oracle case or token count changed: {len(cases)}, {count}")
if args.update:
    destination.write_text(json.dumps(cases, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
elif json.loads(destination.read_text(encoding="utf-8")) != cases:
    raise SystemExit("The native Rust syntax oracle differs from the recorded fixture.")
grammar = root / "assets/syntax/rust.tmLanguage.json"
runtime_grammar = root / ".references/runtime/rebased-1.1.24/plugins/textmate-plugin/lib/bundles/rust/syntaxes/rust.tmLanguage.json"
if grammar.read_bytes() != runtime_grammar.read_bytes():
    raise SystemExit("The Rust grammar differs from the pinned runtime grammar.")
print(json.dumps({"result": "passed", "cases": len(cases), "tokens": count,
                  "grammar_sha256": hashlib.sha256(grammar.read_bytes()).hexdigest(),
                  "corpus_sha256": hashlib.sha256(corpus.read_bytes()).hexdigest()}))
