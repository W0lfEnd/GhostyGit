"""Create an isolated linear history for native sorting measurements."""
import json
import subprocess
import sys
from pathlib import Path

root = Path(sys.argv[1]).resolve()
count = int(sys.argv[2]) if len(sys.argv) > 2 else 100_000
if count < 1:
    raise ValueError("The commit count must be positive.")
repo = root / "sort-benchmark"
repo.mkdir(parents=True, exist_ok=False)
subprocess.run(["git", "init", "-b", "main", str(repo)], check=True, stdout=subprocess.DEVNULL)
child = subprocess.Popen(["git", "-C", str(repo), "fast-import", "--quiet"], stdin=subprocess.PIPE)
try:
    for index in range(count):
        message = f"Sort benchmark {index:06}"
        child.stdin.write(f"commit refs/heads/main\ncommitter Benchmark <benchmark@example.invalid> {1700000000+index} +0000\ndata {len(message)}\n{message}\n\n".encode())
finally:
    child.stdin.close()
if child.wait() != 0:
    raise RuntimeError("Git did not create the benchmark history.")
subprocess.run(["git", "-C", str(repo), "reset", "--hard", "HEAD"], check=True, stdout=subprocess.DEVNULL)
head = subprocess.check_output(["git", "-C", str(repo), "rev-parse", "HEAD"], text=True).strip()
print(json.dumps(dict(repo=str(repo), data=str(root / "data"), count=count, head=head)))
