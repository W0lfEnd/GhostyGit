import pathlib
import subprocess
import sys

root = pathlib.Path(sys.argv[1]).resolve()
repo = root / "conflict-fixture"
repo.mkdir(parents=True)


def git(*args, success=True):
    result = subprocess.run(
        ["git", "--literal-pathspecs", *args], cwd=repo, capture_output=True, check=False
    )
    if (result.returncode == 0) != success:
        raise RuntimeError(result.stderr.decode("utf-8", errors="replace"))


def write(name, text):
    (repo / name).write_bytes(text.encode("utf-8"))


git("init", "--initial-branch=main")
for key, value in [
    ("user.name", "Conflict Test"),
    ("user.email", "conflicts@example.invalid"),
    ("commit.gpgsign", "false"),
    ("core.autocrlf", "false"),
]:
    git("config", key, value)

large = "".join(f"unchanged text row {row:05d} content\n" for row in range(40000))
for name in ["[ї].txt", "edit.txt", "other.txt", "unrelated.txt"]:
    write(name, "base\n")
write("zlarge.txt", "base first line\n" + large)
git("add", ".")
git("commit", "-m", "Base")
git("switch", "-c", "feature")
for name in ["[ї].txt", "edit.txt", "other.txt"]:
    write(name, "feature\n")
write("zlarge.txt", "feature first line\n" + large)
git("commit", "-am", "Feature")
git("switch", "main")
for name in ["[ї].txt", "edit.txt", "other.txt"]:
    write(name, "main\n")
write("zlarge.txt", "main first line\n" + large)
git("commit", "-am", "Main")
git("merge", "feature", success=False)
write("unrelated.txt", "staged\n")
git("add", "unrelated.txt")
write("unrelated.txt", "working\n")
write("untracked.txt", "keep\n")
print(repo)
