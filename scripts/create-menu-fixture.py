from pathlib import Path
import json
import os
import subprocess
import sys


def git(path, *args):
    return subprocess.check_output(
        ["git", "-C", str(path), *args], stderr=subprocess.PIPE, text=True, encoding="utf-8"
    ).strip()


def initialize(path, branch):
    path.mkdir()
    git(path, "init", "--initial-branch=" + branch)
    for key, value in (
        ("user.name", "Menu Test"),
        ("user.email", "menu@example.invalid"),
        ("commit.gpgsign", "false"),
        ("core.autocrlf", "false"),
        ("core.hooksPath", ".git/hooks"),
    ):
        git(path, "config", key, value)
    (path / "README.md").write_text("# Menu fixture\n", encoding="utf-8")
    git(path, "add", ".")
    git(path, "commit", "-m", "Base")


root = Path(sys.argv[1]).resolve()
root.mkdir(parents=True)
repo, other, reference, remote, data = (
    root / name for name in ("push-fixture", "visual-fixture", "rebased", "remote.git", "data")
)
initialize(repo, "main")
(repo / "src").mkdir()
(repo / "src/main.rs").write_text('fn main() { println!("base"); }\n', encoding="utf-8")
(repo / ".gitignore").write_text("target/\n", encoding="utf-8")
git(repo, "add", ".")
git(repo, "commit", "-m", "Add source")
git(repo, "tag", "v1.0")
git(repo, "branch", "feature/ї")
git(repo, "switch", "-c", "blocked")
(repo / "src/main.rs").write_text('fn main() { println!("other branch"); }\n', encoding="utf-8")
git(repo, "commit", "-am", "Change source on blocked branch")
git(repo, "switch", "main")
subprocess.run(["git", "init", "--bare", "--initial-branch=main", str(remote)], check=True, capture_output=True)
git(repo, "remote", "add", "origin", str(remote))
git(repo, "push", "-u", "origin", "main")
git(repo, "update-ref", "refs/remotes/origin/server", "HEAD")
for number in range(2):
    git(repo, "commit", "--allow-empty", "-m", f"Ahead {number + 1}")
(repo / "src/main.rs").write_text('fn main() { println!("local change"); }\n', encoding="utf-8")
initialize(other, "master")
initialize(reference, "master")
data.mkdir()
# Existing smoke tests use the original Local/Remote layout. Other projects keep app defaults.
if "--all-refs" not in sys.argv[2:]:
    key = str(repo.resolve())
    if os.name == "nt":
        if not key.startswith("\\\\?\\"):
            key = "\\\\?\\" + key
        key = key.lower()
    hashed = 0xCBF29CE484222325
    for byte in key.encode("utf-8"):
        hashed = ((hashed ^ byte) * 0x100000001B3) & 0xFFFFFFFFFFFFFFFF
    projects = data / "projects"
    projects.mkdir()
    (projects / f"{hashed:016x}.branches.json").write_text(json.dumps([key, {
        "filter_actions": True, "size": None, "group_by_directory": True,
        "show_recent": False, "show_tags": False,
    }]), encoding="utf-8")
(data / "recent-projects.json").write_text(json.dumps([
    {"path": str(path), "name": path.name, "branch": "master"}
    for path in (other, reference)
]), encoding="utf-8")
print(json.dumps({
    "repo": str(repo), "other": str(other), "reference": str(reference),
    "remote": str(remote), "data": str(data), "root": str(root),
}, ensure_ascii=False))
