import json
from pathlib import Path
import subprocess
import sys


def git(path, *args):
    return subprocess.check_output(["git", "-C", str(path), *args], stderr=subprocess.PIPE, text=True).strip()


root = Path(sys.argv[1]).resolve()
root.mkdir(parents=True)
remote, client, writer = (root / name for name in ("remote.git", "sync-fixture", "writer"))
subprocess.run(["git", "init", "--bare", "--initial-branch=main", str(remote)], check=True, capture_output=True)
client.mkdir()
git(client, "init", "--initial-branch=main")
for path in (client,):
    git(path, "config", "user.name", "Sync Test")
    git(path, "config", "user.email", "sync@example.invalid")
    git(path, "config", "commit.gpgsign", "false")
    git(path, "config", "core.autocrlf", "false")
for name in ("conflict.txt", "other.txt"):
    (client / name).write_text("base\n", encoding="utf-8")
git(client, "add", ".")
git(client, "commit", "-m", "Base")
git(client, "remote", "add", "origin", str(remote))
git(client, "push", "--set-upstream", "origin", "main")
git(client, "config", "pull.rebase", "false")
subprocess.run(["git", "clone", str(remote), str(writer)], check=True, capture_output=True)
git(writer, "config", "user.name", "Sync Test")
git(writer, "config", "user.email", "sync@example.invalid")
git(writer, "config", "commit.gpgsign", "false")
git(writer, "config", "core.autocrlf", "false")
(writer / "remote.txt").write_text("fast forward\n", encoding="utf-8")
git(writer, "add", ".")
git(writer, "commit", "-m", "Remote fast forward")
git(writer, "push")
(root / "expected.json").write_text(json.dumps({"fast_forward": git(writer, "rev-parse", "HEAD")}), encoding="utf-8")
print(client)
