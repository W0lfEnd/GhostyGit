from pathlib import Path
import subprocess
import sys


def git(path, *args):
    return subprocess.check_output(["git", "-C", str(path), *args], stderr=subprocess.PIPE, text=True).strip()


root = Path(sys.argv[1]).resolve()
root.mkdir(parents=True)
remote, client, writer = (root / name for name in ("remote.git", "rejection-fixture", "writer"))
subprocess.run(["git", "init", "--bare", "--initial-branch=main", str(remote)], check=True, capture_output=True)
client.mkdir()
git(client, "init", "--initial-branch=main")
for key, value in (("user.name", "Rejection Test"), ("user.email", "rejection@example.invalid"), ("commit.gpgsign", "false"), ("core.autocrlf", "false")):
    git(client, "config", key, value)
(client / "README.md").write_text("base\n", encoding="utf-8")
git(client, "add", ".")
git(client, "commit", "-m", "Base")
git(client, "remote", "add", "origin", str(remote))
git(client, "push", "--set-upstream", "origin", "main")
subprocess.run(["git", "clone", str(remote), str(writer)], check=True, capture_output=True)
for key, value in (("user.name", "Rejection Test"), ("user.email", "rejection@example.invalid"), ("commit.gpgsign", "false"), ("core.autocrlf", "false")):
    git(writer, "config", key, value)
(writer / "remote.txt").write_text("remote\n", encoding="utf-8")
git(writer, "add", ".")
git(writer, "commit", "-m", "Remote update")
git(writer, "push")
(client / "local.txt").write_text("local\n", encoding="utf-8")
git(client, "add", ".")
git(client, "commit", "-m", "Local update")
print(client)
