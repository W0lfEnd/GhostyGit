"""Create an isolated history fixture without external remotes."""

from pathlib import Path
import os
import subprocess
import sys

root = Path(sys.argv[1]).resolve()
count = int(sys.argv[2]) if len(sys.argv) > 2 else 6_000
if root.exists():
    raise SystemExit(f"The fixture destination already exists: {root}")
root.mkdir(parents=True)
environment = os.environ.copy()
environment.update(GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull)


def git(*arguments):
    return subprocess.run(
        ["git", *arguments], cwd=root, env=environment, check=True, capture_output=True
    ).stdout.decode("utf-8").strip()


git("init", "--initial-branch=master")
git("config", "user.name", "History Test")
git("config", "user.email", "history@example.invalid")
process = subprocess.Popen(
    ["git", "fast-import", "--quiet"], cwd=root, env=environment,
    stdin=subprocess.PIPE, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE,
)
for index in range(count):
    subject = "Oldest history marker" if index == 0 else f"History commit {index:06d} — зміни 🚀"
    message = subject.encode("utf-8")
    content = f"Version {index}\n".encode("utf-8")
    header = (
        f"commit refs/heads/master\n"
        f"committer History Test <history@example.invalid> {1_700_000_000 + index} +0000\n"
        f"data {len(message)}\n"
    ).encode("ascii")
    process.stdin.write(header + message + b"\nM 100644 inline version.txt\n")
    process.stdin.write(f"data {len(content)}\n".encode("ascii") + content + b"\n")
process.stdin.close()
errors = process.stderr.read()
if process.wait() != 0:
    raise SystemExit(errors.decode("utf-8", errors="replace"))
git("reset", "--hard", "HEAD")
print(root)
