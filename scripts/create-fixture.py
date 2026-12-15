"""Create a local repository for UI comparisons without external remotes."""

from datetime import datetime, timedelta, timezone
from pathlib import Path
import os
import subprocess
import sys

root = Path(sys.argv[1] if len(sys.argv) > 1 else ".references/visual-fixture").resolve()
if root.exists():
    raise SystemExit(f"The fixture destination already exists: {root}")
root.mkdir(parents=True)
environment = os.environ.copy()
environment.update(GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull)
stamp = datetime(2026, 6, 17, 18, 0, tzinfo=timezone.utc)


def git(*arguments):
    return subprocess.run(
        ["git", *arguments], cwd=root, env=environment, check=True, capture_output=True
    ).stdout.decode("utf-8").strip()


def write(path, content):
    target = root / path
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_text(content, encoding="utf-8")


def commit(message, index):
    date = (stamp + timedelta(minutes=index * 10)).isoformat()
    environment.update(GIT_AUTHOR_DATE=date, GIT_COMMITTER_DATE=date)
    git("add", "--all")
    git("commit", "-m", message)


git("init", "--initial-branch=master")
git("config", "user.name", "detachhead")
git("config", "user.email", "fixture@example.invalid")
git("config", "commit.gpgsign", "false")
git("config", "core.autocrlf", "false")
write("README.md", "# Visual comparison fixture\n\nA local test repository.\n")
write("src/main.rs", 'fn main() {\n    println!("Hello, world!");\n}\n')
write("src/settings.rs", "pub const PAGE_SIZE: usize = 100;\n")
write(".gitignore", "/target/\n/.idea/\n")
commit("Create the Git client", 0)
for index, subject in enumerate([
    "Add repository selection", "Show local changes", "Add the commit message editor",
    "Load commit history in pages", "Add file tree navigation", "Show author and date columns",
    "Preserve staged changes during commit", "Handle Unicode file names", "Add keyboard navigation",
    "Refresh repository status", "Show commit details", "Add the dark theme", "Add the Git graph",
    "Load file contents on demand", "Bound the diff preview cache", "Improve the commit panel",
    "Add the toolbar icons", "Preserve the panel layout", "Add the diff viewer", "Handle deleted files",
], start=1):
    write("src/settings.rs", f"pub const PAGE_SIZE: usize = {100 + index};\n")
    commit(subject, index)
git("switch", "-c", "feature/diff")
write("src/diff.rs", "pub struct DiffPreview;\n")
commit("Add side by side comparison", 21)
git("switch", "master")
write("tests/workflows.rs", "#[test]\nfn commit_preserves_the_index() {}\n")
commit("Test the commit workflow", 22)
git("merge", "--no-ff", "feature/diff", "-m", "Merge diff improvements")
write("README.md", "# Visual comparison fixture\n\nReview, commit, and push your changes.\n")
write("src/main.rs", 'fn main() {\n    println!("RustGit Client");\n}\n')
write("notes.txt", "An untracked file.\n")
write("src/new_file.rs", "pub struct Untracked;\n")
print(root)
