use rustgit_client::{git::Repository, navigation::DIRECTORY_PAGE};
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

struct Fixture {
    root: PathBuf,
    repo: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        static NEXT_FIXTURE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "rustgit-navigation-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed)
        ));
        let repo = root.join("navigation-fixture");
        fs::create_dir_all(&repo).unwrap();
        let fixture = Self { root, repo };
        for args in [
            vec!["init", "--initial-branch=main"],
            vec!["config", "user.name", "Navigation Test"],
            vec!["config", "user.email", "navigation@example.invalid"],
            vec!["config", "commit.gpgsign", "false"],
            vec!["config", "core.autocrlf", "false"],
            vec!["config", "core.hooksPath", ".git/hooks"],
        ] {
            fixture.git(&args);
        }
        fs::write(fixture.repo.join("file.txt"), "base\n").unwrap();
        fixture.git(&["add", "."]);
        fixture.git(&["commit", "-m", "Base"]);
        fixture
    }
    fn output(&self, args: &[&str]) -> Output {
        Command::new("git")
            .arg("--literal-pathspecs")
            .args(args)
            .current_dir(&self.repo)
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
    fn client(&self) -> Repository {
        Repository::open(&self.repo).unwrap()
    }
}

#[test]
fn local_branch_deletion_offers_upstream_removal_and_checks_remote_lease() {
    let fixture = Fixture::new();
    let remote = fixture.root.join("remote.git");
    let remote = remote.to_str().unwrap();
    fixture.git(&["init", "--bare", "--initial-branch=main", remote]);
    fixture.git(&["remote", "add", "origin", remote]);
    fixture.git(&["push", "origin", "main"]);
    fixture.git(&["branch", "topic"]);
    fixture.git(&["push", "-u", "origin", "topic"]);
    let repo = fixture.client();
    let selected = || {
        repo.branches()
            .unwrap()
            .into_iter()
            .find(|branch| branch.local && branch.name == "topic")
            .unwrap()
    };
    fixture.git(&["branch", "--track", "another", "origin/topic"]);
    let blocked = repo.delete_local_branch(&selected()).unwrap();
    assert!(blocked.tracked.is_none());
    repo.restore_deleted_branch(&blocked).unwrap();
    fixture.git(&["branch", "-D", "another"]);

    let deleted = repo.delete_local_branch(&selected()).unwrap();
    assert_eq!(
        deleted.tracked.as_ref().unwrap().reference,
        "refs/heads/topic"
    );
    assert!(
        !fixture
            .git(&["ls-remote", "origin", "refs/heads/topic"])
            .is_empty()
    );
    fixture.git(&["commit", "--allow-empty", "-m", "Advance the remote branch"]);
    fixture.git(&["push", "origin", "HEAD:refs/heads/topic"]);
    assert!(repo.delete_tracked_branch(&deleted).is_err());
    assert!(
        !fixture
            .git(&["ls-remote", "origin", "refs/heads/topic"])
            .is_empty()
    );
    fixture.git(&["branch", "--track", "topic", "origin/topic"]);
    let current = repo.delete_local_branch(&selected()).unwrap();
    assert!(repo.delete_tracked_branch(&current).is_ok());
    assert!(
        fixture
            .git(&["ls-remote", "origin", "refs/heads/topic"])
            .is_empty()
    );
    assert!(
        !fixture
            .git(&["ls-remote", "origin", "refs/heads/main"])
            .is_empty()
    );
    fixture.git(&["push", "origin", "HEAD:refs/heads/direct"]);
    let refs = repo.branches().unwrap();
    let remote_ref = |name| {
        refs.iter()
            .find(|branch| !branch.local && branch.name == name)
            .unwrap()
    };
    assert!(
        repo.delete_remote_branch(remote_ref("origin/main"))
            .is_err()
    );
    assert!(
        repo.delete_remote_branch(remote_ref("origin/direct"))
            .is_ok()
    );
    assert!(
        fixture
            .git(&["ls-remote", "origin", "refs/heads/direct"])
            .is_empty()
    );
}

#[test]
fn delete_unmerged_branch_restores_its_tip_and_upstream_without_changing_working_content() {
    let fixture = Fixture::new();
    fixture.git(&["switch", "-c", "feature/ї"]);
    fixture.git(&["commit", "--allow-empty", "-m", "Unmerged work"]);
    let tip = fixture.git(&["rev-parse", "HEAD"]);
    fixture.git(&["switch", "main"]);
    fixture.git(&["tag", "feature/ї"]);
    fixture.git(&["config", "branch.feature/ї.remote", "."]);
    fixture.git(&["config", "branch.feature/ї.merge", "refs/heads/main"]);
    fs::write(fixture.repo.join("file.txt"), "staged\n").unwrap();
    fixture.git(&["add", "file.txt"]);
    fs::write(fixture.repo.join("file.txt"), "working\n").unwrap();
    let head = fixture.git(&["rev-parse", "HEAD"]);
    let index = fixture.git(&["write-tree"]);
    let repo = fixture.client();
    let branch = repo
        .branches()
        .unwrap()
        .into_iter()
        .find(|branch| branch.name == "feature/ї")
        .unwrap();
    let deleted = repo.delete_local_branch(&branch).unwrap();
    assert!(deleted.unmerged);
    assert_eq!(deleted.id, tip);
    assert!(deleted.warning.is_none());
    assert!(
        !fixture
            .output(&["show-ref", "--verify", "refs/heads/feature/ї"])
            .status
            .success()
    );
    assert_eq!(fixture.git(&["rev-parse", "refs/tags/feature/ї"]), head);
    assert!(!repo.restore_deleted_branch(&deleted).unwrap().warning);
    assert_eq!(fixture.git(&["rev-parse", "refs/heads/feature/ї"]), tip);
    assert_eq!(fixture.git(&["config", "branch.feature/ї.remote"]), ".");
    assert_eq!(
        fixture.git(&["config", "branch.feature/ї.merge"]),
        "refs/heads/main"
    );
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), head);
    assert_eq!(fixture.git(&["write-tree"]), index);
    assert_eq!(
        fs::read_to_string(fixture.repo.join("file.txt")).unwrap(),
        "working\n"
    );
}

#[test]
fn delete_rejects_current_remote_tag_removed_and_linked_worktree_branches() {
    let fixture = Fixture::new();
    let repo = fixture.client();
    let mut branch = repo.branches().unwrap().remove(0);
    branch.current = false;
    assert!(
        repo.delete_local_branch(&branch)
            .unwrap_err()
            .to_string()
            .contains("current branch")
    );
    fixture.git(&["branch", "linked"]);
    let linked = repo
        .branches()
        .unwrap()
        .into_iter()
        .find(|branch| branch.name == "linked")
        .unwrap();
    let worktree = fixture.root.join("linked-worktree");
    fixture.git(&["worktree", "add", worktree.to_str().unwrap(), "linked"]);
    assert!(repo.delete_local_branch(&linked).is_err());
    assert!(
        fixture
            .output(&["show-ref", "--verify", "refs/heads/linked"])
            .status
            .success()
    );
    let mut invalid = linked.clone();
    invalid.local = false;
    assert!(repo.delete_local_branch(&invalid).is_err());
    invalid.local = true;
    invalid.tag = true;
    assert!(repo.delete_local_branch(&invalid).is_err());
    invalid.tag = false;
    invalid.reference = "refs/remotes/origin/linked".into();
    assert!(repo.delete_local_branch(&invalid).is_err());
    fixture.git(&["branch", "removed"]);
    let removed = repo
        .branches()
        .unwrap()
        .into_iter()
        .find(|branch| branch.name == "removed")
        .unwrap();
    fixture.git(&["branch", "-d", "removed"]);
    assert!(repo.delete_local_branch(&removed).is_err());
}

#[test]
fn restore_rejects_reused_names_and_a_different_repository_and_retains_retry_data() {
    let fixture = Fixture::new();
    fixture.git(&["branch", "restore-me"]);
    let repo = fixture.client();
    let branch = repo
        .branches()
        .unwrap()
        .into_iter()
        .find(|branch| branch.name == "restore-me")
        .unwrap();
    let deleted = repo.delete_local_branch(&branch).unwrap();
    assert!(!deleted.unmerged);
    fixture.git(&["commit", "--allow-empty", "-m", "Later"]);
    fixture.git(&["branch", "restore-me"]);
    let other_tip = fixture.git(&["rev-parse", "refs/heads/restore-me"]);
    assert!(repo.restore_deleted_branch(&deleted).is_err());
    assert_eq!(
        fixture.git(&["rev-parse", "refs/heads/restore-me"]),
        other_tip
    );
    let other = Fixture::new();
    assert!(other.client().restore_deleted_branch(&deleted).is_err());
    fixture.git(&["branch", "-d", "restore-me"]);
    assert!(!repo.restore_deleted_branch(&deleted).unwrap().warning);
    assert_eq!(
        fixture.git(&["rev-parse", "refs/heads/restore-me"]),
        deleted.id
    );
}

#[test]
fn partial_delete_and_restore_report_actual_ref_changes_and_restore_upstream_once() {
    let fixture = Fixture::new();
    fixture.git(&["branch", "partial"]);
    fixture.git(&["config", "branch.partial.remote", "."]);
    fixture.git(&["config", "branch.partial.merge", "refs/heads/main"]);
    let repo = fixture.client();
    let branch = repo
        .branches()
        .unwrap()
        .into_iter()
        .find(|branch| branch.name == "partial")
        .unwrap();
    let lock = fixture.repo.join(".git/config.lock");
    fs::write(&lock, "another writer\n").unwrap();
    let deleted = repo.delete_local_branch(&branch).unwrap();
    assert!(deleted.warning.is_some());
    assert!(
        !fixture
            .output(&["show-ref", "--verify", "refs/heads/partial"])
            .status
            .success()
    );
    let restored = repo.restore_deleted_branch(&deleted).unwrap();
    assert!(restored.warning);
    assert_eq!(
        fixture.git(&["rev-parse", "refs/heads/partial"]),
        deleted.id
    );
    fs::remove_file(lock).unwrap();
    let second = repo.delete_local_branch(&branch).unwrap();
    assert!(!repo.restore_deleted_branch(&second).unwrap().warning);
    assert_eq!(
        fixture.git(&["config", "--get-all", "branch.partial.remote"]),
        "."
    );
    assert_eq!(
        fixture.git(&["config", "--get-all", "branch.partial.merge"]),
        "refs/heads/main"
    );
}

#[test]
fn oversized_upstream_configuration_stops_deletion_before_ref_changes() {
    let fixture = Fixture::new();
    fixture.git(&["branch", "too-large"]);
    fixture.git(&["config", "branch.too-large.remote", &"r".repeat(4097)]);
    let repo = fixture.client();
    let branch = repo
        .branches()
        .unwrap()
        .into_iter()
        .find(|branch| branch.name == "too-large")
        .unwrap();
    assert!(
        repo.delete_local_branch(&branch)
            .unwrap_err()
            .to_string()
            .contains("size limit")
    );
    assert_eq!(
        fixture.git(&["rev-parse", "refs/heads/too-large"]),
        branch.id
    );
}

#[test]
fn deleted_branch_review_uses_the_reported_upstream_instead_of_head_or_a_same_name_tag() {
    let fixture = Fixture::new();
    fixture.git(&["branch", "upstream"]);
    fixture.git(&["switch", "-c", "review"]);
    fixture.git(&["commit", "--allow-empty", "-m", "Discarded commit"]);
    let tip = fixture.git(&["rev-parse", "HEAD"]);
    fixture.git(&["switch", "main"]);
    fixture.git(&["merge", "--ff-only", "review"]);
    fixture.git(&["tag", "upstream"]);
    fixture.git(&["config", "branch.review.remote", "."]);
    fixture.git(&["config", "branch.review.merge", "refs/heads/upstream"]);
    let repo = fixture.client();
    let branch = repo
        .branches()
        .unwrap()
        .into_iter()
        .find(|branch| branch.name == "review")
        .unwrap();
    let deleted = repo.delete_local_branch(&branch).unwrap();
    assert!(deleted.unmerged);
    assert_eq!(deleted.base_label(), Some("upstream"));
    let revisions = repo.deleted_branch_revisions(&deleted).unwrap();
    let (page, more) = repo.log_page_at(0, "", &revisions).unwrap();
    assert!(!more);
    assert_eq!(page.len(), 1);
    assert_eq!(page[0].id, tip);
    fixture.git(&["update-ref", "refs/heads/upstream", &tip]);
    assert!(
        repo.log_page_at(0, "", &repo.deleted_branch_revisions(&deleted).unwrap())
            .unwrap()
            .0
            .is_empty()
    );
    assert_eq!(repo.log_page_at(0, "", &revisions).unwrap().0[0].id, tip);
    fixture.git(&["branch", "-d", "upstream"]);
    assert!(repo.deleted_branch_revisions(&deleted).is_err());
    assert!(!repo.restore_deleted_branch(&deleted).unwrap().warning);
    assert_eq!(fixture.git(&["rev-parse", "refs/heads/review"]), tip);
}

#[test]
fn deleted_branch_review_tracks_a_detached_base_and_reports_missing_or_wrong_repositories() {
    let fixture = Fixture::new();
    fixture.git(&["switch", "-c", "review"]);
    fs::write(fixture.repo.join("file.txt"), "review\n").unwrap();
    fixture.git(&["commit", "-am", "Review file"]);
    fixture.git(&["switch", "--detach", "main"]);
    let base = fixture.git(&["rev-parse", "HEAD"]);
    let repo = fixture.client();
    let branch = repo
        .branches()
        .unwrap()
        .into_iter()
        .find(|branch| branch.name == "review")
        .unwrap();
    let deleted = repo.delete_local_branch(&branch).unwrap();
    assert_eq!(deleted.base_label(), Some(base.as_str()));
    let (page, _) = repo
        .log_page_at(0, "", &repo.deleted_branch_revisions(&deleted).unwrap())
        .unwrap();
    assert_eq!(page.len(), 1);
    assert_eq!(
        repo.commit_files(&page[0].id).unwrap(),
        vec![PathBuf::from("file.txt")]
    );
    assert!(
        repo.commit_diff(&page[0].id, &PathBuf::from("file.txt"))
            .unwrap()
            .text
            .contains("review")
    );
    assert!(
        Fixture::new()
            .client()
            .deleted_branch_revisions(&deleted)
            .is_err()
    );
    fixture.git(&["branch", "merged", "HEAD"]);
    let merged = repo
        .branches()
        .unwrap()
        .into_iter()
        .find(|branch| branch.name == "merged")
        .unwrap();
    let merged = repo.delete_local_branch(&merged).unwrap();
    assert!(repo.deleted_branch_revisions(&merged).is_err());
}

#[test]
fn deleted_review_worker_pages_keep_the_opening_range_after_the_base_moves() {
    use rustgit_client::worker::{Request, Response, Worker};
    use std::{io::Write, process::Stdio, sync::Arc};
    let fixture = Fixture::new();
    let base = fixture.git(&["rev-parse", "HEAD"]);
    let mut stream = String::new();
    for index in 0..221 {
        let message = format!("Review {index}");
        stream.push_str(&format!("commit refs/heads/review\nmark :{}\ncommitter Review <review@example.invalid> {} +0000\ndata {}\n{message}\nfrom {}\n", index+1, 1700000000+index, message.len(), if index == 0 {base.clone()} else {format!(":{index}")}));
        if index == 0 || index == 220 {
            let content = format!("selected {index}\n");
            stream.push_str(&format!(
                "M 100644 inline file.txt\ndata {}\n{content}",
                content.len()
            ));
        }
        stream.push('\n');
    }
    let mut process = Command::new("git")
        .arg("-C")
        .arg(&fixture.repo)
        .args(["fast-import", "--quiet"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    process
        .stdin
        .take()
        .unwrap()
        .write_all(stream.as_bytes())
        .unwrap();
    let output = process.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let repo = fixture.client();
    let branch = repo
        .branches()
        .unwrap()
        .into_iter()
        .find(|branch| branch.name == "review")
        .unwrap();
    let deleted = Arc::new(repo.delete_local_branch(&branch).unwrap());
    let (worker, events) = Worker::new();
    assert!(worker.submit(
        1,
        Some(repo.clone()),
        Request::DeletedHistory(deleted.clone())
    ));
    let Response::HistoryReset(first, more, _) = events.recv_blocking().unwrap().result.unwrap()
    else {
        panic!("expected review history")
    };
    assert_eq!(first.commits.len(), 200);
    assert!(more);
    assert_eq!(first.commits[0].subject, "Review 220");
    fixture.git(&["update-ref", "refs/heads/main", &deleted.id]);
    assert!(worker.submit(2, Some(repo.clone()), Request::More(200)));
    let Response::History(pages, loaded, more) = events.recv_blocking().unwrap().result.unwrap()
    else {
        panic!("expected second history page")
    };
    assert_eq!(loaded, 221);
    assert!(!more);
    assert_eq!(pages[0].commits.last().unwrap().subject, "Review 0");
    assert!(worker.submit(3, Some(repo.clone()), Request::HistoryPages(vec![0])));
    let Response::History(pages, _, _) = events.recv_blocking().unwrap().result.unwrap() else {
        panic!("expected stored history page")
    };
    assert_eq!(pages[0].commits[0].id, first.commits[0].id);
    assert!(worker.submit(
        4,
        Some(repo.clone()),
        Request::SelectedCommitChanges(vec![0..1, 220..221])
    ));
    let Response::SelectedChanges(changes) = events.recv_blocking().unwrap().result.unwrap() else {
        panic!("expected selected file changes")
    };
    assert_eq!(changes.len(), 1);
    assert!(worker.submit(
        5,
        Some(repo.clone()),
        Request::SelectedChangeDiff(Arc::new(changes[0].clone()))
    ));
    let Response::Diff(diff) = events.recv_blocking().unwrap().result.unwrap() else {
        panic!("expected combined diff")
    };
    assert!(diff.patch.contains("-base"));
    assert!(diff.patch.contains("+selected 220"));
    assert!(worker.submit(
        6,
        Some(repo.clone()),
        Request::SelectedCommitChanges(std::iter::once(0..221).collect())
    ));
    let Response::SelectedChanges(all) = events.recv_blocking().unwrap().result.unwrap() else {
        panic!("expected all selected changes")
    };
    assert_eq!(all, changes);
    assert!(worker.submit(
        7,
        Some(repo),
        Request::SelectedCommitChanges(std::iter::once(0..222).collect())
    ));
    assert!(events.recv_blocking().unwrap().result.is_err());
}

#[test]
fn rename_current_branch_preserves_content_tags_tracking_and_other_configuration() {
    let fixture = Fixture::new();
    fixture.git(&["tag", "main"]);
    fixture.git(&["tag", "feature/ї"]);
    fixture.git(&["config", "branch.main.remote", "."]);
    fixture.git(&["config", "branch.main.merge", "refs/heads/main"]);
    fixture.git(&["config", "branch.main.pushRemote", "publish"]);
    fixture.git(&["config", "branch.main.description", "Keep this description"]);
    fs::write(fixture.repo.join("file.txt"), "staged\n").unwrap();
    fixture.git(&["add", "file.txt"]);
    fs::write(fixture.repo.join("file.txt"), "working\n").unwrap();
    let index = fixture.git(&["write-tree"]);
    let head = fixture.git(&["rev-parse", "HEAD"]);
    let repo = fixture.client();
    let branch = repo
        .branches()
        .unwrap()
        .into_iter()
        .find(|branch| branch.local && branch.name == "main")
        .unwrap();
    assert!(
        !repo
            .rename_branch(&branch, "feature/ї", false)
            .unwrap()
            .warning
    );
    assert_eq!(repo.snapshot().unwrap().branch, "feature/ї");
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), head);
    assert_eq!(fixture.git(&["write-tree"]), index);
    assert_eq!(
        fs::read_to_string(fixture.repo.join("file.txt")).unwrap(),
        "working\n"
    );
    assert_eq!(fixture.git(&["tag", "--list"]), "feature/ї\nmain");
    assert_eq!(fixture.git(&["config", "branch.feature/ї.remote"]), ".");
    assert_eq!(
        fixture.git(&["config", "branch.feature/ї.merge"]),
        "refs/heads/main"
    );
    assert_eq!(
        fixture.git(&["config", "branch.feature/ї.pushRemote"]),
        "publish"
    );
    assert_eq!(
        fixture.git(&["config", "branch.feature/ї.description"]),
        "Keep this description"
    );
    let renamed = repo
        .branches()
        .unwrap()
        .into_iter()
        .find(|branch| branch.local)
        .unwrap();
    repo.rename_branch(&renamed, "without-upstream", true)
        .unwrap();
    assert!(
        !fixture
            .output(&["config", "--get", "branch.without-upstream.remote"])
            .status
            .success()
    );
    assert!(
        !fixture
            .output(&["config", "--get", "branch.without-upstream.merge"])
            .status
            .success()
    );
    assert_eq!(
        fixture.git(&["config", "branch.without-upstream.pushRemote"]),
        "publish"
    );
    assert_eq!(
        fixture.git(&["config", "branch.without-upstream.description"]),
        "Keep this description"
    );
}

#[test]
fn rename_noncurrent_branch_does_not_checkout_or_replace_refs_and_rejects_stale_selection() {
    let fixture = Fixture::new();
    fixture.git(&["branch", "topic"]);
    fixture.git(&["tag", "topic"]);
    fixture.git(&["update-ref", "refs/remotes/origin/topic", "HEAD"]);
    let repo = fixture.client();
    let references = repo.branches().unwrap();
    let topic = references
        .iter()
        .find(|branch| branch.local && branch.name == "topic")
        .unwrap();
    let remote = references.iter().find(|branch| !branch.local).unwrap();
    let head = fixture.git(&["rev-parse", "HEAD"]);
    for name in [
        "main",
        "topic",
        "main/child",
        "",
        "bad..name",
        "--help",
        "bad.lock",
        "HEAD",
    ] {
        assert!(repo.rename_branch(topic, name, false).is_err(), "{name}");
        assert_eq!(fixture.git(&["rev-parse", "HEAD"]), head);
        assert_eq!(repo.snapshot().unwrap().branch, "main");
    }
    assert!(repo.rename_branch(remote, "remote-renamed", false).is_err());
    repo.rename_branch(topic, "renamed/ї", true).unwrap();
    assert_eq!(repo.snapshot().unwrap().branch, "main");
    assert_eq!(fixture.git(&["rev-parse", "refs/heads/renamed/ї"]), head);
    assert_eq!(fixture.git(&["rev-parse", "refs/tags/topic"]), head);
    assert_eq!(
        fixture.git(&["rev-parse", "refs/remotes/origin/topic"]),
        head
    );
    assert!(repo.rename_branch(topic, "stale", false).is_err());
    assert!(
        !fixture
            .output(&["show-ref", "--verify", "refs/heads/stale"])
            .status
            .success()
    );
}

#[test]
fn failed_rename_preserves_tracking_and_all_refs() {
    let fixture = Fixture::new();
    fixture.git(&["config", "branch.main.remote", "."]);
    fixture.git(&["config", "branch.main.merge", "refs/heads/main"]);
    let repo = fixture.client();
    let branch = repo.branches().unwrap().remove(0);
    let refs = fixture.git(&["show-ref"]);
    let config = fs::read(fixture.repo.join(".git/config")).unwrap();
    fs::write(fixture.repo.join(".git/config.lock"), "locked\n").unwrap();
    assert!(repo.rename_branch(&branch, "other", true).is_err());
    assert_eq!(fixture.git(&["show-ref"]), refs);
    assert_eq!(fs::read(fixture.repo.join(".git/config")).unwrap(), config);
    assert_eq!(repo.snapshot().unwrap().branch, "main");
}

#[test]
fn rename_reports_a_partial_result_when_configuration_locks_after_the_ref_move() {
    let fixture = Fixture::new();
    fixture.git(&["config", "branch.main.remote", "."]);
    fixture.git(&["config", "branch.main.merge", "refs/heads/main"]);
    let hook = fixture.repo.join(".git/hooks/reference-transaction");
    fs::create_dir_all(hook.parent().unwrap()).unwrap();
    fs::write(&hook, b"#!/bin/sh\nif [ \"$1\" = committed ]; then\n while read old new ref; do\n  if [ \"$ref\" = refs/heads/main ] && [ \"$new\" = 0000000000000000000000000000000000000000 ]; then\n   printf locked > \"$(git rev-parse --path-format=absolute --git-path config.lock)\"\n  fi\n done\nfi\nexit 0\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let repo = fixture.client();
    let branch = repo.branches().unwrap().remove(0);
    let head = fixture.git(&["rev-parse", "HEAD"]);
    let result = repo.rename_branch(&branch, "renamed", false).unwrap();
    assert!(result.warning);
    let message = result.message;
    assert!(message.contains("Git reported a rename error"), "{message}");
    assert_eq!(repo.snapshot().unwrap().branch, "renamed");
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), head);
    assert_eq!(fixture.git(&["config", "branch.main.remote"]), ".");
    assert!(fixture.repo.join(".git/config.lock").exists());
}

#[test]
fn rename_updates_a_linked_worktree_head_without_switching_the_main_worktree() {
    let fixture = Fixture::new();
    let linked = fixture.root.join("linked");
    let repo = fixture.client();
    repo.new_worktree(&linked, "linked/old").unwrap();
    let branch = repo
        .branches()
        .unwrap()
        .into_iter()
        .find(|branch| branch.name == "linked/old")
        .unwrap();
    repo.rename_branch(&branch, "linked/new", false).unwrap();
    assert_eq!(repo.snapshot().unwrap().branch, "main");
    assert_eq!(
        Repository::open(&linked)
            .unwrap()
            .snapshot()
            .unwrap()
            .branch,
        "linked/new"
    );
    assert_eq!(fs::read(linked.join("file.txt")).unwrap(), b"base\n");
}

#[test]
fn recent_branches_follow_reflog_order_ignore_deleted_refs_and_stop_at_five() {
    let fixture = Fixture::new();
    for name in ["one", "two", "three", "four", "five", "six", "seven"] {
        fixture.git(&["switch", "-c", name]);
    }
    fixture.git(&["switch", "main"]);
    fixture.git(&["branch", "-D", "six"]);
    fixture.git(&["switch", "five"]);
    let repo = fixture.client();
    let refs = repo.branches().unwrap();
    let recent = repo.recent_checkout_indices(&refs).unwrap();
    let names: Vec<_> = recent
        .iter()
        .map(|index| refs[*index].name.as_str())
        .collect();
    assert_eq!(names, ["five", "main", "seven", "four", "three"]);
    let menu = repo
        .navigation_menu(&rustgit_client::branch_menu::Preferences::default())
        .unwrap();
    assert_eq!(menu.recent.len(), 5);
}

#[test]
fn tag_menu_keeps_annotated_and_lightweight_tags_distinct_from_local_names() {
    let fixture = Fixture::new();
    let base = fixture.git(&["rev-parse", "HEAD"]);
    fixture.git(&["tag", "-a", "release/ї", "-m", "Release"]);
    fixture.git(&["tag", "light/ї"]);
    fixture.git(&["tag", "main"]);
    fs::write(fixture.repo.join("new.txt"), "next\n").unwrap();
    fixture.git(&["add", "new.txt"]);
    fixture.git(&["commit", "-m", "Next"]);
    fixture.git(&["branch", "release/ї", "HEAD"]);
    let repo = fixture.client();
    let menu = repo
        .navigation_menu(&rustgit_client::branch_menu::Preferences::default())
        .unwrap();
    assert_eq!(
        menu.references
            .iter()
            .filter(|reference| reference.tag)
            .count(),
        3
    );
    let tag = menu
        .references
        .iter()
        .find(|reference| reference.tag && reference.name == "release/ї")
        .unwrap();
    assert!(!tag.local);
    assert_ne!(tag.id, base);
    fs::write(fixture.repo.join("file.txt"), "staged\n").unwrap();
    fixture.git(&["add", "file.txt"]);
    fs::write(fixture.repo.join("file.txt"), "working\n").unwrap();
    repo.checkout_branch(tag).unwrap();
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), base);
    assert_eq!(fixture.git(&["branch", "--show-current"]), "");
    let detached = repo
        .navigation_menu(&rustgit_client::branch_menu::Preferences::default())
        .unwrap();
    assert_eq!(detached.current_tag.as_deref(), Some("release/ї"));
    assert!(
        detached
            .references
            .iter()
            .any(|reference| reference.tag && reference.current && reference.name == "release/ї")
    );
    let hidden = repo
        .navigation_menu(&rustgit_client::branch_menu::Preferences {
            show_tags: false,
            ..Default::default()
        })
        .unwrap();
    assert_eq!(hidden.current_tag, detached.current_tag);
    assert!(!hidden.references.iter().any(|reference| reference.tag));
    assert_eq!(fixture.git(&["show", ":file.txt"]), "staged");
    assert_eq!(
        fs::read_to_string(fixture.repo.join("file.txt")).unwrap(),
        "working\n"
    );
    repo.new_branch_from("from-tag", false, Some(&tag.id))
        .unwrap();
    assert_eq!(fixture.git(&["rev-parse", "from-tag"]), base);
    let local = menu
        .references
        .iter()
        .find(|reference| reference.local && reference.name == "release/ї")
        .unwrap();
    repo.checkout_branch(local).unwrap();
    assert_eq!(repo.snapshot().unwrap().branch, "release/ї");
    let local_head = fixture.git(&["rev-parse", "HEAD"]);
    fixture.git(&["tag", "-d", "release/ї"]);
    assert!(
        repo.checkout_branch(tag)
            .unwrap_err()
            .to_string()
            .contains("removed")
    );
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), local_head);
}

#[test]
fn a_tag_to_a_blob_reports_checkout_error_without_mutating_head_or_files() {
    let fixture = Fixture::new();
    let head = fixture.git(&["rev-parse", "HEAD"]);
    let blob = fixture.git(&["hash-object", "-w", "file.txt"]);
    fixture.git(&["tag", "blob", &blob]);
    let repo = fixture.client();
    let menu = repo
        .navigation_menu(&rustgit_client::branch_menu::Preferences::default())
        .unwrap();
    let tag = menu
        .references
        .iter()
        .find(|reference| reference.tag)
        .unwrap();
    assert!(repo.checkout_branch(tag).is_err());
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), head);
    assert_eq!(
        fs::read_to_string(fixture.repo.join("file.txt")).unwrap(),
        "base\n"
    );
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn commit_file_statuses_include_root_additions_deletions_edits_and_renames() {
    let fixture = Fixture::new();
    fixture.git(&["config", "diff.renames", "true"]);
    let repo = fixture.client();
    let root = fixture.git(&["rev-parse", "HEAD"]);
    let statuses = |id: &str| {
        repo.commit_file_statuses(id)
            .unwrap()
            .into_iter()
            .map(|file| (file.path.to_string_lossy().into_owned(), file.status))
            .collect::<Vec<_>>()
    };
    assert_eq!(statuses(&root), [("file.txt".into(), b'A')]);
    fs::write(fixture.repo.join("deleted.txt"), "this file is removed\n").unwrap();
    fs::write(
        fixture.repo.join("renamed source.txt"),
        "this content is moved\n",
    )
    .unwrap();
    fixture.git(&["add", "."]);
    fixture.git(&["commit", "-m", "Add files"]);
    fixture.git(&["mv", "renamed source.txt", "renamed destination.txt"]);
    fixture.git(&["rm", "--", "deleted.txt"]);
    fs::write(fixture.repo.join("file.txt"), "this content is modified\n").unwrap();
    fs::write(fixture.repo.join("added.txt"), "this file is new\n").unwrap();
    fixture.git(&["add", "."]);
    fixture.git(&["commit", "-m", "Mixed changes"]);
    let latest = fixture.git(&["rev-parse", "HEAD"]);
    assert_eq!(
        statuses(&latest),
        [
            ("added.txt".into(), b'A'),
            ("deleted.txt".into(), b'D'),
            ("file.txt".into(), b'M'),
            ("renamed destination.txt".into(), b'R'),
        ]
    );
    fixture.git(&["commit", "--allow-empty", "-m", "Empty"]);
    assert!(statuses(&fixture.git(&["rev-parse", "HEAD"])).is_empty());
}

#[test]
fn branches_report_tracking_counts_and_omit_remote_symbolic_head() {
    let fixture = Fixture::new();
    fixture.git(&["config", "remote.team/origin.url", "."]);
    fixture.git(&[
        "config",
        "remote.team/origin.fetch",
        "+refs/heads/*:refs/remotes/team/origin/*",
    ]);
    fixture.git(&["update-ref", "refs/remotes/team/origin/main", "HEAD"]);
    fixture.git(&[
        "symbolic-ref",
        "refs/remotes/team/origin/HEAD",
        "refs/remotes/team/origin/main",
    ]);
    fixture.git(&["branch", "--set-upstream-to=team/origin/main", "main"]);
    fixture.git(&["commit", "--allow-empty", "-m", "Ahead"]);
    let branches = fixture.client().branches().unwrap();
    assert_eq!(branches.len(), 2);
    assert_eq!(branches[0].name, "main");
    assert!(branches[0].current && branches[0].local);
    assert_eq!(branches[0].upstream, "team/origin/main");
    assert_eq!(branches[0].ahead, 1);
    assert_eq!(branches[0].behind, 0);
    assert!(!branches[1].local);
}

#[test]
fn new_branch_checkout_and_revision_keep_local_edits_and_reject_options() {
    let fixture = Fixture::new();
    let repo = fixture.client();
    fs::write(fixture.repo.join("file.txt"), "local edit\n").unwrap();
    repo.new_branch("feature/ї", true).unwrap();
    assert_eq!(fixture.git(&["branch", "--show-current"]), "feature/ї");
    repo.new_branch("saved", false).unwrap();
    let main = repo
        .branches()
        .unwrap()
        .into_iter()
        .find(|branch| branch.name == "main")
        .unwrap();
    repo.checkout_branch(&main).unwrap();
    assert_eq!(
        fs::read_to_string(fixture.repo.join("file.txt")).unwrap(),
        "local edit\n"
    );
    repo.checkout_revision("saved").unwrap();
    assert!(
        !fixture
            .output(&["symbolic-ref", "--quiet", "HEAD"])
            .status
            .success()
    );
    let head = fixture.git(&["rev-parse", "HEAD"]);
    assert!(repo.checkout_revision("--help").is_err());
    assert!(repo.new_branch("--invalid", true).is_err());
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), head);
}

#[test]
fn new_branch_uses_the_selected_branch_revision_instead_of_head() {
    let fixture = Fixture::new();
    let base = fixture.git(&["rev-parse", "HEAD"]);
    fixture.git(&["commit", "--allow-empty", "-m", "Later"]);
    let head = fixture.git(&["rev-parse", "HEAD"]);
    let repo = fixture.client();
    repo.new_branch_from("selected/ї", false, Some(&base))
        .unwrap();
    assert_eq!(fixture.git(&["rev-parse", "selected/ї"]), base);
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), head);
    assert!(
        repo.new_branch_from("invalid", true, Some("--help"))
            .is_err()
    );
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), head);
}

#[test]
fn checkout_refuses_to_overwrite_local_content() {
    let fixture = Fixture::new();
    fixture.git(&["switch", "-c", "other"]);
    fs::write(fixture.repo.join("file.txt"), "other\n").unwrap();
    fixture.git(&["commit", "-am", "Other"]);
    fixture.git(&["switch", "main"]);
    fs::write(fixture.repo.join("file.txt"), "keep local\n").unwrap();
    let repo = fixture.client();
    let branch = repo
        .branches()
        .unwrap()
        .into_iter()
        .find(|branch| branch.name == "other")
        .unwrap();
    assert!(repo.checkout_branch(&branch).is_err());
    assert_eq!(fixture.git(&["branch", "--show-current"]), "main");
    assert_eq!(
        fs::read_to_string(fixture.repo.join("file.txt")).unwrap(),
        "keep local\n"
    );
}

#[test]
fn remote_checkout_uses_longest_remote_name_and_sets_upstream() {
    let fixture = Fixture::new();
    fixture.git(&["remote", "add", "team", "."]);
    fixture.git(&["config", "remote.team/origin.url", "."]);
    fixture.git(&[
        "config",
        "remote.team/origin.fetch",
        "+refs/heads/*:refs/remotes/team/origin/*",
    ]);
    fixture.git(&["update-ref", "refs/remotes/team/origin/feature/ї", "HEAD"]);
    let repo = fixture.client();
    let branch = repo
        .branches()
        .unwrap()
        .into_iter()
        .find(|branch| !branch.local)
        .unwrap();
    repo.checkout_branch(&branch).unwrap();
    assert_eq!(fixture.git(&["branch", "--show-current"]), "feature/ї");
    assert_eq!(
        fixture.git(&["rev-parse", "--abbrev-ref", "@{upstream}"]),
        "team/origin/feature/ї"
    );
    assert!(repo.checkout_branch(&branch).is_err());
}

#[test]
fn project_tree_pages_one_folder_and_keeps_unicode_and_untracked_files() {
    let fixture = Fixture::new();
    fs::create_dir(fixture.repo.join("src")).unwrap();
    fs::write(fixture.repo.join("src/ї.rs"), "fn main() {}\r\n").unwrap();
    fs::write(fixture.repo.join(".gitignore"), "ignored/\n").unwrap();
    for index in 0..DIRECTORY_PAGE {
        fs::write(fixture.repo.join(format!("item-{index:03}.txt")), "file\n").unwrap();
    }
    let repo = fixture.client();
    let page = repo.project_directory(std::path::Path::new(""), 0).unwrap();
    assert_eq!(page.entries.len(), DIRECTORY_PAGE);
    assert!(page.more);
    assert_eq!(page.entries[0].path, PathBuf::from("src"));
    assert!(page.entries[0].directory);
    assert!(
        !page
            .entries
            .iter()
            .any(|entry| entry.path == std::path::Path::new(".git"))
    );
    let second = repo
        .project_directory(std::path::Path::new(""), DIRECTORY_PAGE)
        .unwrap();
    assert!(!second.more);
    assert_eq!(second.entries.len(), 3);
    let src = repo
        .project_directory(std::path::Path::new("src"), 0)
        .unwrap();
    assert_eq!(src.entries[0].path, PathBuf::from("src/ї.rs"));
    assert_eq!(
        repo.project_file(&src.entries[0].path).unwrap(),
        "fn main() {}\n"
    );
    assert!(
        repo.project_directory(std::path::Path::new(".."), 0)
            .is_err()
    );
    assert!(
        repo.project_file(std::path::Path::new("../outside"))
            .is_err()
    );
    fs::write(fixture.repo.join("binary"), b"\0binary").unwrap();
    assert!(repo.project_file(std::path::Path::new("binary")).is_err());
}

#[test]
fn worktree_uses_a_new_branch_without_switching_the_main_repository() {
    let fixture = Fixture::new();
    let target = fixture.root.join("linked ї");
    fixture
        .client()
        .new_worktree(&target, "worktree/ї")
        .unwrap();
    let linked = Repository::open(&target).unwrap();
    assert_eq!(linked.snapshot().unwrap().branch, "worktree/ї");
    assert_eq!(fixture.git(&["branch", "--show-current"]), "main");
    assert_eq!(
        fs::read_to_string(target.join("file.txt"))
            .unwrap()
            .replace("\r\n", "\n"),
        "base\n"
    );
    assert!(fixture.client().new_worktree(&target, "other").is_err());
    assert_eq!(
        fs::read_to_string(target.join("file.txt")).unwrap(),
        "base\n"
    );
}

#[test]
fn clone_opens_a_local_repository_and_preserves_existing_destination_content_on_error() {
    let fixture = Fixture::new();
    let target = fixture.root.join("cloned ї");
    Repository::clone_repository(fixture.repo.to_str().unwrap(), &target).unwrap();
    assert_eq!(
        Repository::open(&target)
            .unwrap()
            .snapshot()
            .unwrap()
            .branch,
        "main"
    );
    assert_eq!(
        fs::read_to_string(target.join("file.txt"))
            .unwrap()
            .replace("\r\n", "\n"),
        "base\n"
    );
    fs::write(target.join("keep.txt"), "keep\n").unwrap();
    assert!(Repository::clone_repository(fixture.repo.to_str().unwrap(), &target).is_err());
    assert_eq!(
        fs::read_to_string(target.join("keep.txt")).unwrap(),
        "keep\n"
    );
}
