"""Create a Git repository and an isolated local remote for push comparisons."""

from pathlib import Path
import os
import subprocess
import sys

root = Path(sys.argv[1]).resolve()
if root.exists():
    raise SystemExit(f"The fixture destination already exists: {root}")
root.mkdir(parents=True)
repo = root / "push-fixture"
repo.mkdir()
remote = root / "remote.git"
environment = os.environ.copy()
environment.update(GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull)


def git(*args, directory=repo):
    return subprocess.run(
        ["git", *args], cwd=directory, env=environment, check=True, capture_output=True
    ).stdout.decode("utf-8").strip()


git("init", "--initial-branch=main")
git("config", "user.name", "Push Test")
git("config", "user.email", "push@example.invalid")
git("config", "commit.gpgsign", "false")
git("config", "core.autocrlf", "false")
git("config", "core.hooksPath", ".git/hooks")
(repo / ".gitignore").write_text("/.idea/\n", encoding="utf-8")
(repo / "README.md").write_text("# Push fixture\n", encoding="utf-8")
git("add", ".")
git("commit", "-m", "Create the project")
git("init", "--bare", "--initial-branch=main", str(remote), directory=root)
git("remote", "add", "origin", str(remote))
git("push", "--set-upstream", "origin", "main")
(repo / "src").mkdir()
(repo / "src/main.rs").write_text('fn main() { println!("Push fixture"); }\n', encoding="utf-8")
git("add", ".")
git("commit", "-m", "Add the application entry point")
(repo / "README.md").write_text("# Push fixture\n\nReview the outgoing commits.\n", encoding="utf-8")
git("add", ".")
git("commit", "-m", "Document the push workflow")
(repo / "src/main.rs").write_text('fn main() { println!("Commit and Push"); }\n', encoding="utf-8")
idea = repo / ".idea"
idea.mkdir()
(idea / "vcs.xml").write_text(
    '<project version="4"><component name="VcsDirectoryMappings">'
    '<mapping directory="$PROJECT_DIR$" vcs="Git" /></component></project>', encoding="utf-8"
)
print(repo)
