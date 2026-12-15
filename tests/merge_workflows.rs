use rustgit_client::{
    git::{Repository, SyncOperation},
    worker::{Request, Response, Worker},
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

struct Fixture {
    path: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("rustgit-merge-{}-{nonce}", std::process::id()));
        fs::create_dir(&path).unwrap();
        let fixture = Self { path };
        for args in [
            vec!["init", "--initial-branch=main"],
            vec!["config", "user.name", "Merge Test"],
            vec!["config", "user.email", "merge@example.invalid"],
            vec!["config", "commit.gpgsign", "false"],
            vec!["config", "core.autocrlf", "false"],
        ] {
            fixture.git(&args);
        }
        fixture
    }
    fn output(&self, args: &[&str]) -> std::process::Output {
        Command::new("git")
            .arg("--literal-pathspecs")
            .args(args)
            .current_dir(&self.path)
            .output()
            .unwrap()
    }
    fn git(&self, args: &[&str]) -> String {
        let output = self.output(args);
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().into()
    }
    fn write(&self, name: &str, value: &str) {
        fs::write(self.path.join(name), value).unwrap();
    }
    fn repo(&self) -> Repository {
        Repository::open(&self.path).unwrap()
    }
    fn merge(&self) {
        self.git(&["switch", "main"]);
        self.git(&["commit", "--allow-empty", "-m", "Main"]);
        self.git(&["merge", "--no-ff", "--no-commit", "feature"]);
        assert!(self.repo().merge_in_progress().unwrap());
    }
    fn simple_merge() -> Self {
        let fixture = Self::new();
        fixture.write("selected.txt", "base\n");
        fixture.write("other.txt", "base\n");
        fixture.git(&["add", "."]);
        fixture.git(&["commit", "-m", "Base"]);
        fixture.git(&["switch", "-c", "feature"]);
        fixture.write("selected.txt", "selected\n");
        fixture.write("other.txt", "other\n");
        fixture.git(&["add", "."]);
        fixture.git(&["commit", "-m", "Feature"]);
        fixture.merge();
        fixture
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[test]
fn merge_selection_requires_approval_and_preserves_excluded_index_entries() {
    let fixture = Fixture::new();
    for name in ["selected.txt", "other.txt", "removed.txt", "old.txt"] {
        fixture.write(name, "base\n");
    }
    fixture.git(&["add", "."]);
    fixture.git(&["commit", "-m", "Base"]);
    fixture.git(&["switch", "-c", "feature"]);
    fixture.write("selected.txt", "feature\n");
    fixture.write("other.txt", "staged\n");
    fixture.git(&["rm", "removed.txt"]);
    fixture.git(&["mv", "old.txt", "new.txt"]);
    fixture.write("added.txt", "staged addition\n");
    fixture.write("[а].txt", "unicode addition\n");
    fixture.git(&["add", "."]);
    fixture.git(&["commit", "-m", "Feature"]);
    fixture.merge();
    fixture.write("other.txt", "working content differs\n");
    fixture.write("selected.txt", "working selected\n");
    fixture.write("untracked.txt", "do not include\n");
    fs::remove_file(fixture.path.join("added.txt")).unwrap();
    fixture.git(&["update-index", "--chmod=+x", "other.txt"]);
    let excluded_args = [
        "ls-files",
        "--stage",
        "--",
        "other.txt",
        "removed.txt",
        "old.txt",
        "new.txt",
        "added.txt",
        "[а].txt",
    ];
    let saved = fixture.git(&excluded_args);
    let head = fixture.git(&["rev-parse", "HEAD"]);
    let selected = vec![PathBuf::from("selected.txt")];
    let repo = fixture.repo();
    let excluded = repo.merge_exclusions(&selected).unwrap();
    assert!(!excluded.contains(&PathBuf::from("untracked.txt")));
    assert!(
        repo.commit_selected(&selected, "Merge", false)
            .unwrap_err()
            .to_string()
            .contains("Confirm")
    );
    assert_eq!(fixture.git(&excluded_args), saved);
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), head);
    repo.commit_selected_with_exclusions(&selected, "Merge", false, &excluded)
        .unwrap();
    assert!(!repo.merge_in_progress().unwrap());
    assert_eq!(
        fixture
            .git(&["rev-list", "--parents", "-1", "HEAD"])
            .split_whitespace()
            .count(),
        3
    );
    assert_eq!(
        fixture.git(&["show", "HEAD:selected.txt"]),
        "working selected"
    );
    assert_eq!(fixture.git(&["show", "HEAD:other.txt"]), "base");
    assert_eq!(fixture.git(&["show", "HEAD:removed.txt"]), "base");
    assert_eq!(fixture.git(&excluded_args), saved);
    assert_eq!(
        fs::read_to_string(fixture.path.join("other.txt")).unwrap(),
        "working content differs\n"
    );
    assert!(!fixture.path.join("added.txt").exists());
    assert!(
        repo.changes()
            .unwrap()
            .iter()
            .any(|change| change.path == Path::new("untracked.txt") && change.untracked())
    );
    assert!(
        !fs::read_dir(fixture.path.join(".git"))
            .unwrap()
            .any(|entry| entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with("rustgit-staged-recovery-"))
    );
}

#[test]
fn rejected_merge_hook_restores_excluded_staged_content_and_allows_retry() {
    let fixture = Fixture::simple_merge();
    let hook = fixture.path.join(".git/hooks/pre-commit");
    fs::write(
        &hook,
        "#!/bin/sh\necho 'merge hook rejection' >&2\nexit 1\n",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let repo = fixture.repo();
    let selected = vec![PathBuf::from("selected.txt")];
    let excluded = repo.merge_exclusions(&selected).unwrap();
    let staged = fixture.git(&["ls-files", "--stage", "--", "other.txt"]);
    let head = fixture.git(&["rev-parse", "HEAD"]);
    let merge_head = fixture.git(&["rev-parse", "MERGE_HEAD"]);
    let error = repo
        .commit_selected_with_exclusions(&selected, "Retry merge", false, &excluded)
        .unwrap_err();
    assert!(error.to_string().contains("merge hook rejection"));
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), head);
    assert_eq!(fixture.git(&["rev-parse", "MERGE_HEAD"]), merge_head);
    assert_eq!(
        fixture.git(&["ls-files", "--stage", "--", "other.txt"]),
        staged
    );
    fs::remove_file(hook).unwrap();
    repo.commit_selected_with_exclusions(&selected, "Retry merge", false, &excluded)
        .unwrap();
    assert_eq!(
        fixture.git(&["show", "-s", "--format=%s", "HEAD"]),
        "Retry merge"
    );
    assert_eq!(
        fixture.git(&["ls-files", "--stage", "--", "other.txt"]),
        staged
    );
}

#[test]
fn unresolved_conflicts_block_commit_before_any_index_mutation() {
    let fixture = Fixture::new();
    fixture.write("conflict.txt", "base\n");
    fixture.git(&["add", "."]);
    fixture.git(&["commit", "-m", "Base"]);
    fixture.git(&["switch", "-c", "feature"]);
    fixture.write("conflict.txt", "feature\n");
    fixture.git(&["commit", "-am", "Feature"]);
    fixture.git(&["switch", "main"]);
    fixture.write("conflict.txt", "main\n");
    fixture.git(&["commit", "-am", "Main"]);
    assert!(!fixture.output(&["merge", "feature"]).status.success());
    fixture.write("untracked.txt", "unrelated\n");
    let index = fs::read(fixture.path.join(".git/index")).unwrap();
    let repo = fixture.repo();
    let error = repo
        .commit_selected(&["untracked.txt".into()], "Do not commit", false)
        .unwrap_err();
    assert!(error.to_string().contains("unresolved conflicts"));
    assert_eq!(fs::read(fixture.path.join(".git/index")).unwrap(), index);
    fixture.write("conflict.txt", "resolved\n");
    fixture.git(&["add", "conflict.txt"]);
    repo.commit_selected(&["conflict.txt".into()], "Resolved merge", false)
        .unwrap();
    assert_eq!(
        fixture
            .git(&["rev-list", "--parents", "-1", "HEAD"])
            .split_whitespace()
            .count(),
        3
    );
}

#[test]
fn merge_with_an_unchanged_tree_can_finish_without_selected_files() {
    let fixture = Fixture::new();
    fixture.git(&["commit", "--allow-empty", "-m", "Base"]);
    fixture.git(&["switch", "-c", "feature"]);
    fixture.git(&["commit", "--allow-empty", "-m", "Feature"]);
    fixture.merge();
    let repo = fixture.repo();
    assert!(repo.snapshot().unwrap().merging);
    assert!(repo.changes().unwrap().is_empty());
    repo.commit_selected(&[], "Merge histories", false).unwrap();
    assert_eq!(
        fixture
            .git(&["rev-list", "--parents", "-1", "HEAD"])
            .split_whitespace()
            .count(),
        3
    );
}

#[test]
fn failed_pull_retains_conflict_details_from_git_stdout() {
    let fixture = Fixture::new();
    fixture.write("conflict.txt", "base\n");
    fixture.git(&["add", "."]);
    fixture.git(&["commit", "-m", "Base"]);
    let remote = Fixture::new();
    remote.git(&["fetch", fixture.path.to_str().unwrap(), "main"]);
    remote.git(&["reset", "--hard", "FETCH_HEAD"]);
    remote.write("conflict.txt", "remote\n");
    remote.git(&["commit", "-am", "Remote"]);
    fixture.git(&["remote", "add", "origin", remote.path.to_str().unwrap()]);
    fixture.git(&["fetch", "origin"]);
    fixture.git(&["branch", "--set-upstream-to=origin/main"]);
    fixture.git(&["config", "pull.rebase", "false"]);
    fixture.write("conflict.txt", "local\n");
    fixture.git(&["commit", "-am", "Local"]);
    let error = fixture
        .repo()
        .synchronize(SyncOperation::Pull)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("CONFLICT") && error.contains("conflict.txt"),
        "{error}"
    );
    assert!(
        fixture
            .repo()
            .changes()
            .unwrap()
            .iter()
            .any(|change| change.conflicted())
    );
}

#[test]
fn worker_rechecks_exclusions_after_the_confirmation() {
    let fixture = Fixture::simple_merge();
    let (worker, events) = Worker::new();
    let repo = fixture.repo();
    let index = fs::read(fixture.path.join(".git/index")).unwrap();
    assert!(worker.submit(
        1,
        Some(repo.clone()),
        Request::Commit {
            paths: vec!["selected.txt".into()],
            message: "Merge".into(),
            amend: false,
            push: false,
            confirmed_exclusions: None
        }
    ));
    let Response::MergeExcluded { excluded, retry } =
        events.recv_blocking().unwrap().result.unwrap()
    else {
        panic!("Expected merge confirmation");
    };
    assert_eq!(excluded, vec![PathBuf::from("other.txt")]);
    assert_eq!(fs::read(fixture.path.join(".git/index")).unwrap(), index);
    fixture.write("new-exclusion.txt", "new\n");
    fixture.git(&["add", "new-exclusion.txt"]);
    assert!(worker.submit(2, Some(repo.clone()), *retry));
    let Response::MergeExcluded { excluded, retry } =
        events.recv_blocking().unwrap().result.unwrap()
    else {
        panic!("Expected a renewed confirmation");
    };
    assert!(excluded.contains(&PathBuf::from("new-exclusion.txt")));
    assert!(worker.submit(3, Some(repo), *retry));
    assert!(matches!(
        events.recv_blocking().unwrap().result.unwrap(),
        Response::Mutation {
            committed: true,
            ..
        }
    ));
    assert_eq!(fixture.git(&["show", ":new-exclusion.txt"]), "new");
}
