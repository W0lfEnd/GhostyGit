use rustgit_client::git::{LOG_PAGE_SIZE, Repository, SyncOperation};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};

struct Fixture {
    path: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("rustgit-test-{}-{unique}", std::process::id()));
        fs::create_dir(&path).unwrap();
        let fixture = Self { path };
        fixture.git(&["init", "--initial-branch=main"]);
        fixture.git(&["config", "user.name", "Test User"]);
        fixture.git(&["config", "user.email", "test@example.invalid"]);
        fixture.git(&["config", "commit.gpgsign", "false"]);
        fixture.git(&["config", "core.autocrlf", "false"]);
        fixture
    }
    fn git(&self, args: &[&str]) -> String {
        let output = Command::new("git")
            .current_dir(&self.path)
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    }
    fn write(&self, path: &str, value: &str) {
        fs::write(self.path.join(path), value).unwrap();
    }
    fn repo(&self) -> Repository {
        Repository::open(&self.path).unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn behind_main() -> (Fixture, Fixture, String) {
    let upstream = Fixture::new();
    upstream.write("draft.txt", "base\n");
    upstream.git(&["add", "--", "draft.txt"]);
    upstream.git(&["commit", "-m", "Base"]);
    upstream.git(&["branch", "-m", "trunk"]);
    let local = Fixture::new();
    local.git(&[
        "remote",
        "add",
        "team/origin",
        upstream.path.to_str().unwrap(),
    ]);
    local.git(&["fetch", "team/origin"]);
    local.git(&["switch", "--create", "main", "--track", "team/origin/trunk"]);
    local.git(&["switch", "--create", "feature", "--no-track"]);
    upstream.write("incoming.txt", "upstream update\n");
    upstream.git(&["add", "--", "incoming.txt"]);
    upstream.git(&["commit", "-m", "Upstream update"]);
    let expected = upstream.git(&["rev-parse", "HEAD"]);
    (local, upstream, expected)
}

fn local_branch(repo: &Repository, name: &str) -> rustgit_client::navigation::Branch {
    repo.branches()
        .unwrap()
        .into_iter()
        .find(|branch| branch.local && branch.name == name)
        .unwrap()
}

#[test]
fn branch_menu_detects_configured_remotes_before_the_first_fetch() {
    let fixture = Fixture::new();
    let repo = fixture.repo();
    let menu = || repo.navigation_menu(&Default::default()).unwrap();
    assert!(!menu().has_remotes);

    fixture.git(&["remote", "add", "origin", "."]);
    let with_remote = menu();
    assert!(with_remote.has_remotes);
    assert!(with_remote.references.iter().all(|branch| branch.local));

    fixture.git(&["remote", "remove", "origin"]);
    assert!(!menu().has_remotes);
}

#[test]
fn update_current_branch_integrates_its_upstream_and_rejects_a_stale_selection() {
    let (local, _upstream, expected) = behind_main();
    local.git(&["switch", "main"]);
    local.git(&["config", "pull.rebase", "false"]);
    local.write("local.txt", "local commit\n");
    local.git(&["add", "--", "local.txt"]);
    local.git(&["commit", "-m", "Local update"]);
    local.git(&["fetch", "team/origin"]);
    let repo = local.repo();
    let target = local_branch(&repo, "main");
    assert!(target.current);
    assert_eq!((target.ahead, target.behind), (1, 1));
    let previous = local.git(&["rev-parse", "HEAD"]);
    assert_eq!(
        repo.update_branch(&target).unwrap(),
        "Updated branch 'main'."
    );
    assert_eq!(local.git(&["branch", "--show-current"]), "main");
    assert_eq!(local.git(&["rev-parse", "HEAD^1"]), previous);
    assert_eq!(local.git(&["rev-parse", "HEAD^2"]), expected);
    assert!(local.path.join("incoming.txt").is_file());
    assert_eq!(
        repo.update_branch(&target).unwrap(),
        "Branch 'main' is already up to date."
    );
    local.git(&["switch", "feature"]);
    let other = local.git(&["rev-parse", "HEAD"]);
    assert!(
        repo.update_branch(&target)
            .unwrap_err()
            .0
            .contains("current branch changed")
    );
    assert_eq!(local.git(&["rev-parse", "HEAD"]), other);
}

#[test]
fn update_inactive_branch_uses_its_configured_remote_and_preserves_the_active_worktree() {
    let (local, _upstream, expected) = behind_main();
    let repo = local.repo();
    let target = local_branch(&repo, "main");
    local.write("draft.txt", "staged\n");
    local.git(&["add", "--", "draft.txt"]);
    local.write("draft.txt", "working copy\n");
    local.write("scratch.txt", "untracked\n");
    local.git(&["config", "fetch.prune", "true"]);
    local.git(&["update-ref", "refs/remotes/team/origin/other", "HEAD"]);
    let original_head = local.git(&["rev-parse", "HEAD"]);
    let index = local.git(&["write-tree"]);
    let fetch_head = fs::read(local.path.join(".git/FETCH_HEAD")).unwrap();

    assert_eq!(
        repo.update_inactive_branch(&target).unwrap(),
        "Updated branch 'main'."
    );
    assert_eq!(local.git(&["rev-parse", "refs/heads/main"]), expected);
    assert_eq!(
        local.git(&["rev-parse", "refs/remotes/team/origin/trunk"]),
        expected
    );
    assert_eq!(
        local.git(&["rev-parse", "refs/remotes/team/origin/other"]),
        original_head
    );
    assert_eq!(local.git(&["branch", "--show-current"]), "feature");
    assert_eq!(local.git(&["rev-parse", "HEAD"]), original_head);
    assert_eq!(local.git(&["write-tree"]), index);
    assert_eq!(
        fs::read(local.path.join(".git/FETCH_HEAD")).unwrap(),
        fetch_head
    );
    assert_eq!(
        fs::read_to_string(local.path.join("draft.txt")).unwrap(),
        "working copy\n"
    );
    assert_eq!(
        fs::read_to_string(local.path.join("scratch.txt")).unwrap(),
        "untracked\n"
    );
    assert!(!local.path.join("incoming.txt").exists());
    assert_eq!(
        repo.update_inactive_branch(&target).unwrap(),
        "Branch 'main' is already up to date."
    );
}

#[test]
fn update_inactive_branch_refuses_divergence_and_a_stale_current_branch_selection() {
    let (local, _upstream, _) = behind_main();
    let repo = local.repo();
    let target = local_branch(&repo, "main");
    let tracking = local.git(&["rev-parse", "refs/remotes/team/origin/trunk"]);
    local.git(&["switch", "main"]);
    assert!(
        repo.update_inactive_branch(&target)
            .unwrap_err()
            .0
            .contains("current branch")
    );
    local.write("local-only.txt", "local commit\n");
    local.git(&["add", "--", "local-only.txt"]);
    local.git(&["commit", "-m", "Diverged"]);
    let divergent = local.git(&["rev-parse", "HEAD"]);
    local.git(&["switch", "feature"]);

    assert!(repo.update_inactive_branch(&target).is_err());
    assert_eq!(local.git(&["rev-parse", "refs/heads/main"]), divergent);
    assert_eq!(
        local.git(&["rev-parse", "refs/remotes/team/origin/trunk"]),
        tracking
    );
    assert_eq!(local.git(&["branch", "--show-current"]), "feature");
    local.git(&["branch", "--unset-upstream", "main"]);
    assert!(
        repo.update_inactive_branch(&target)
            .unwrap_err()
            .0
            .contains("no tracked remote")
    );
}

#[test]
fn update_inactive_branch_does_not_follow_a_symbolic_tracking_ref() {
    let (local, _upstream, expected) = behind_main();
    let repo = local.repo();
    let active = local.git(&["rev-parse", "HEAD"]);
    let tracking = "refs/remotes/team/origin/trunk";
    local.git(&["symbolic-ref", tracking, "refs/heads/feature"]);
    let target = local_branch(&repo, "main");

    repo.update_inactive_branch(&target).unwrap();
    assert_eq!(local.git(&["rev-parse", "refs/heads/main"]), expected);
    assert_eq!(local.git(&["rev-parse", "HEAD"]), active);
    assert_eq!(local.git(&["symbolic-ref", tracking]), "refs/heads/feature");
}

#[test]
fn update_inactive_branch_fast_forwards_a_linked_worktree_at_its_own_root() {
    let (local, _upstream, expected) = behind_main();
    let linked = local.path.join("linked worktree");
    local.git(&["worktree", "add", linked.to_str().unwrap(), "main"]);
    let original_head = local.git(&["rev-parse", "HEAD"]);
    let target = local_branch(&local.repo(), "main");
    local.write("draft.txt", "active edits\n");
    fs::write(linked.join("draft.txt"), "linked edits\n").unwrap();

    assert_eq!(
        local.repo().update_inactive_branch(&target).unwrap(),
        "Updated branch 'main'."
    );
    assert_eq!(local.git(&["rev-parse", "refs/heads/main"]), expected);
    assert_eq!(local.git(&["branch", "--show-current"]), "feature");
    assert_eq!(local.git(&["rev-parse", "HEAD"]), original_head);
    assert_eq!(
        fs::read_to_string(local.path.join("draft.txt")).unwrap(),
        "active edits\n"
    );
    assert_eq!(
        fs::read_to_string(linked.join("draft.txt")).unwrap(),
        "linked edits\n"
    );
    assert!(linked.join("incoming.txt").exists());
    assert!(!local.path.join("incoming.txt").exists());
}

#[test]
fn update_project_uses_the_selected_strategy_and_restores_local_changes() {
    use rustgit_client::{
        project_update::{Operation, Outcome},
        push::UpdateMethod,
    };

    for method in [UpdateMethod::Merge, UpdateMethod::Rebase] {
        let (local, _upstream, upstream_tip) = behind_main();
        local.git(&["switch", "main"]);
        local.write("local.txt", "local commit\n");
        local.git(&["add", "local.txt"]);
        local.git(&["commit", "-m", "Local commit"]);
        let local_tip = local.git(&["rev-parse", "HEAD"]);
        local.git(&["config", "pull.ff", "only"]);
        local.write("draft.txt", "previous stash\n");
        local.git(&["stash", "push", "-m", "Existing stash"]);
        let stash = local.git(&["rev-parse", "refs/stash"]);
        local.write("draft.txt", "staged\n");
        local.git(&["add", "draft.txt"]);
        local.write("draft.txt", "unstaged too\n");
        local.write("notes.txt", "untracked\n");
        let repo = local.repo();
        let plan = repo.project_update_plan().unwrap().unwrap();
        assert_eq!(plan.upstream_name(), "team/origin/trunk");
        assert!(matches!(
            repo.update_project(
                &plan,
                &Operation::Update {
                    method,
                    skip_dialog: false,
                    approval: None,
                }
            )
            .unwrap(),
            Outcome::Complete(_)
        ));
        if method == UpdateMethod::Merge {
            assert_eq!(local.git(&["rev-parse", "HEAD^1"]), local_tip);
            assert_eq!(local.git(&["rev-parse", "HEAD^2"]), upstream_tip);
        } else {
            assert_eq!(local.git(&["rev-parse", "HEAD^1"]), upstream_tip);
            assert_ne!(local.git(&["rev-parse", "HEAD"]), local_tip);
            assert_eq!(local.git(&["log", "-1", "--format=%s"]), "Local commit");
        }
        assert_eq!(local.git(&["branch", "--show-current"]), "main");
        assert_eq!(local.git(&["show", ":draft.txt"]), "staged");
        assert_eq!(
            fs::read_to_string(local.path.join("draft.txt")).unwrap(),
            "unstaged too\n"
        );
        assert_eq!(
            fs::read_to_string(local.path.join("notes.txt")).unwrap(),
            "untracked\n"
        );
        assert_eq!(local.git(&["rev-parse", "refs/stash"]), stash);
        assert!(repo.saved_updates().unwrap().is_empty());
    }
}

#[test]
fn project_rebase_waits_for_published_commit_confirmation() {
    use rustgit_client::{
        project_update::{Operation, Outcome},
        push::{RebaseWarning, UpdateMethod},
    };

    let (local, _upstream, upstream_tip) = behind_main();
    local.git(&["switch", "main"]);
    local.write("local.txt", "local commit\n");
    local.git(&["add", "local.txt"]);
    local.git(&["commit", "-m", "Published local commit"]);
    let published = local.git(&["rev-parse", "HEAD"]);
    local.git(&["update-ref", "refs/remotes/team/origin/main", &published]);
    local.write("draft.txt", "working changes\n");
    let repo = local.repo();
    let plan = repo.project_update_plan().unwrap().unwrap();
    let operation = |approval| Operation::Update {
        method: UpdateMethod::Rebase,
        skip_dialog: false,
        approval,
    };
    let Outcome::Confirm(confirmation) = repo.update_project(&plan, &operation(None)).unwrap()
    else {
        panic!("expected a warning for the published commit");
    };
    assert_eq!(confirmation.warning, RebaseWarning::PublishedCommits);
    assert_eq!(local.git(&["rev-parse", "HEAD"]), published);
    assert_eq!(local.git(&["status", "--short"]), "M draft.txt");
    assert!(repo.saved_updates().unwrap().is_empty());

    assert!(matches!(
        repo.update_project(&plan, &operation(Some(confirmation)))
            .unwrap(),
        Outcome::Complete(_)
    ));
    assert_eq!(local.git(&["rev-parse", "HEAD^"]), upstream_tip);
    assert_eq!(local.git(&["status", "--short"]), "M draft.txt");
}

#[test]
fn project_reset_rechecks_the_branch_and_preserves_dirty_files() {
    use rustgit_client::project_update::{Operation, Outcome};

    let (local, _upstream, upstream_tip) = behind_main();
    local.git(&["switch", "main"]);
    local.write("local.txt", "local commit\n");
    local.git(&["add", "local.txt"]);
    local.git(&["commit", "-m", "Local commit"]);
    let original = local.git(&["rev-parse", "HEAD"]);
    let repo = local.repo();
    let plan = repo.project_update_plan().unwrap().unwrap();

    local.git(&["switch", "feature"]);
    assert!(repo.update_project(&plan, &Operation::Reset).is_err());
    assert_eq!(local.git(&["rev-parse", "refs/heads/main"]), original);
    local.git(&["switch", "main"]);
    local.write("incoming.txt", "untracked collision\n");
    assert!(repo.update_project(&plan, &Operation::Reset).is_err());
    assert_eq!(local.git(&["rev-parse", "HEAD"]), original);
    assert_eq!(
        fs::read_to_string(local.path.join("incoming.txt")).unwrap(),
        "untracked collision\n"
    );
    fs::remove_file(local.path.join("incoming.txt")).unwrap();
    local.write("draft.txt", "unrelated edit\n");
    assert!(matches!(
        repo.update_project(&plan, &Operation::Reset).unwrap(),
        Outcome::Complete(_)
    ));
    assert_eq!(local.git(&["rev-parse", "HEAD"]), upstream_tip);
    assert_eq!(
        local.git(&["rev-parse", "--abbrev-ref", "@{upstream}"]),
        "team/origin/trunk"
    );
    assert_eq!(
        fs::read_to_string(local.path.join("draft.txt")).unwrap(),
        "unrelated edit\n"
    );
}

#[test]
fn native_watcher_tracks_files_and_linked_worktree_metadata() {
    use rustgit_client::watch::{CHANGES, HISTORY, Listener, Monitor, PREVIEW};
    use std::{
        thread,
        time::{Duration, Instant},
    };
    fn wait(listener: &Listener, expected: u8) {
        let start = Instant::now();
        let mut received = 0;
        while start.elapsed() < Duration::from_secs(5) {
            received |= listener.take();
            if received & expected == expected {
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
        panic!("Expected watcher flags {expected}, received {received}");
    }
    let fixture = Fixture::new();
    fixture.write("tracked.txt", "base\n");
    fixture.git(&["add", "."]);
    fixture.git(&["commit", "-m", "Base"]);
    let linked = fixture.path.join("linked");
    fixture.git(&["worktree", "add", "-b", "linked", linked.to_str().unwrap()]);
    let repo = Repository::open(&linked).unwrap();
    assert_eq!(repo.metadata_directories().unwrap().len(), 2);
    let (monitor, listener) = Monitor::new(&repo).unwrap();
    listener.target().set(Some(linked.join("tracked.txt")));
    fs::write(linked.join("tracked.txt"), "changed\n").unwrap();
    wait(&listener, CHANGES | PREVIEW);
    let metadata = repo.metadata_directories().unwrap();
    let specific = metadata
        .iter()
        .find(|path| path.ends_with("linked"))
        .unwrap();
    fs::write(specific.join("HEAD"), "ref: refs/heads/other\n").unwrap();
    wait(&listener, HISTORY);
    // The pending queue stays bounded even if the UI does not consume events.
    for index in 0..100 {
        fs::write(linked.join("burst.txt"), index.to_string()).unwrap();
    }
    wait(&listener, CHANGES);
    drop(monitor);
}

#[test]
fn unborn_repository_supports_status_diff_and_initial_commit() {
    let fixture = Fixture::new();
    fixture.write("hello.txt", "hello\n");
    let repo = fixture.repo();
    let snapshot = repo.snapshot().unwrap();
    assert_eq!(snapshot.branch, "main");
    assert!(snapshot.commits.is_empty());
    assert_eq!(snapshot.changes.len(), 1);
    assert!(
        repo.working_diff(&snapshot.changes[0])
            .unwrap()
            .text
            .contains("+hello")
    );
    repo.commit_selected(&["hello.txt".into()], "Initial commit", false)
        .unwrap();
    assert!(repo.snapshot().unwrap().changes.is_empty());
    let (log, _) = repo.log_page(0).unwrap();
    assert_eq!(log[0].subject, "Initial commit");
    assert_eq!(
        repo.commit_files(&log[0].id).unwrap(),
        vec![PathBuf::from("hello.txt")]
    );
}

#[test]
fn log_keeps_reference_names_unambiguous() {
    use rustgit_client::references::{Kind, parse};
    let fixture = Fixture::new();
    fixture.write("tracked.txt", "base\n");
    fixture.git(&["add", "."]);
    fixture.git(&["commit", "-m", "Base"]);
    fixture.git(&["branch", "origin/main"]);
    fixture.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    fixture.git(&["tag", "v1"]);
    let (commits, _) = fixture.repo().log_page(0).unwrap();
    let refs = parse(&commits[0].decorations);
    for (name, kind) in [
        ("HEAD", Kind::Head),
        ("main", Kind::Local),
        ("origin/main", Kind::Local),
        ("origin/main", Kind::Remote),
        ("v1", Kind::Tag),
    ] {
        assert!(
            refs.iter()
                .any(|reference| reference.name == name && reference.kind == kind),
            "{refs:?}"
        );
    }
}

#[test]
fn selected_commit_preserves_unselected_staged_content() {
    let fixture = Fixture::new();
    fixture.write("selected.txt", "old\n");
    fixture.write("other.txt", "old\n");
    fixture.git(&["add", "."]);
    fixture.git(&["commit", "-m", "Initial"]);
    fixture.write("selected.txt", "selected\n");
    fixture.write("other.txt", "staged\n");
    fixture.git(&["add", "other.txt"]);
    fixture
        .repo()
        .commit_selected(&["selected.txt".into()], "Only selected", false)
        .unwrap();
    assert_eq!(fixture.git(&["show", "HEAD:other.txt"]), "old");
    assert_eq!(fixture.git(&["show", ":other.txt"]), "staged");
    assert_eq!(
        fixture.git(&["diff", "--cached", "--name-only"]),
        "other.txt"
    );
    assert_eq!(fixture.git(&["show", "HEAD:selected.txt"]), "selected");
}

#[test]
fn literal_unicode_and_glob_names_do_not_select_other_files() {
    let fixture = Fixture::new();
    fixture.write("[a].txt", "literal\n");
    fixture.write("a.txt", "other\n");
    fixture.write("зміни.txt", "unicode\n");
    let repo = fixture.repo();
    repo.commit_selected(
        &["[a].txt".into(), "зміни.txt".into()],
        "Literal paths",
        false,
    )
    .unwrap();
    let tracked = fixture.git(&["ls-files"]);
    assert!(tracked.contains("[a].txt"));
    assert!(!tracked.lines().any(|line| line == "a.txt"));
    assert_eq!(repo.snapshot().unwrap().changes[0].path, Path::new("a.txt"));
}

#[test]
fn empty_message_does_not_change_the_index() {
    let fixture = Fixture::new();
    fixture.write("new.txt", "new");
    assert!(
        fixture
            .repo()
            .commit_selected(&["new.txt".into()], " \n", false)
            .is_err()
    );
    assert!(fixture.git(&["ls-files"]).is_empty());
}

#[test]
fn history_pages_have_no_duplicate_boundary_and_detect_the_end() {
    let fixture = Fixture::new();
    let mut import = Command::new("git")
        .current_dir(&fixture.path)
        .args(["fast-import", "--quiet"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stream = import.stdin.take().unwrap();
    for index in 0..LOG_PAGE_SIZE + 5 {
        let message = format!("Commit {index}");
        write!(stream, "commit refs/heads/main\ncommitter Test User <test@example.invalid> {} +0000\ndata {}\n{}\n\n", 1_700_000_000 + index, message.len(), message).unwrap();
    }
    drop(stream);
    let output = import.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let repo = fixture.repo();
    let (first, more) = repo.log_page(0).unwrap();
    let (second, more_second) = repo.log_page(LOG_PAGE_SIZE).unwrap();
    assert_eq!(first.len(), LOG_PAGE_SIZE);
    assert!(more);
    assert_eq!(second.len(), 5);
    assert!(!more_second);
    assert!(first.iter().all(|a| second.iter().all(|b| a.id != b.id)));
}

#[test]
fn staged_and_unstaged_changes_share_the_full_working_diff() {
    let fixture = Fixture::new();
    fixture.write("file.txt", "original\n");
    fixture.git(&["add", "."]);
    fixture.git(&["commit", "-m", "Initial"]);
    fixture.write("file.txt", "staged\n");
    fixture.git(&["add", "."]);
    fixture.write("file.txt", "working\n");
    let repo = fixture.repo();
    let snapshot = repo.snapshot().unwrap();
    let diff = repo.working_diff(&snapshot.changes[0]).unwrap();
    assert!(diff.text.contains("-original"));
    assert!(diff.text.contains("+working"));
}

#[test]
fn unborn_staged_file_preview_includes_later_working_changes() {
    let fixture = Fixture::new();
    fixture.write("file.txt", "staged\n");
    fixture.git(&["add", "."]);
    fixture.write("file.txt", "working\n");
    let repo = fixture.repo();
    let changes = repo.changes().unwrap();
    assert!(
        repo.working_diff(&changes[0])
            .unwrap()
            .text
            .contains("+working")
    );
}

#[test]
fn merge_commit_lists_and_previews_changes_against_its_first_parent() {
    let fixture = Fixture::new();
    fixture.write("base.txt", "base\n");
    fixture.git(&["add", "."]);
    fixture.git(&["commit", "-m", "Base"]);
    fixture.git(&["switch", "-c", "feature"]);
    fixture.write("feature.txt", "feature\n");
    fixture.git(&["add", "."]);
    fixture.git(&["commit", "-m", "Feature"]);
    fixture.git(&["switch", "main"]);
    fixture.write("main.txt", "main\n");
    fixture.git(&["add", "."]);
    fixture.git(&["commit", "-m", "Main"]);
    fixture.git(&["merge", "--no-ff", "feature", "-m", "Merge"]);
    let repo = fixture.repo();
    let (commits, _) = repo.log_page(0).unwrap();
    assert_eq!(commits[0].parents.len(), 2);
    assert_eq!(
        repo.commit_files(&commits[0].id).unwrap(),
        vec![PathBuf::from("feature.txt")]
    );
    assert!(
        repo.commit_diff(&commits[0].id, Path::new("feature.txt"))
            .unwrap()
            .text
            .contains("+feature")
    );
}

#[test]
fn push_fetch_and_pull_work_against_a_local_remote() {
    let fixture = Fixture::new();
    fixture.write("file.txt", "initial\n");
    fixture.git(&["add", "file.txt"]);
    fixture.git(&["commit", "-m", "Initial"]);
    let remote = fixture.path.join("remote.git");
    let remote_text = remote.to_str().unwrap();
    fixture.git(&["init", "--bare", remote_text]);
    fixture.git(&["remote", "add", "origin", remote_text]);
    fixture.git(&["push", "--set-upstream", "origin", "main"]);
    let other = Fixture::new();
    other.git(&["remote", "add", "origin", remote_text]);
    other.git(&["fetch", "origin"]);
    other.git(&["reset", "--hard", "origin/main"]);
    other.git(&["branch", "--set-upstream-to=origin/main", "main"]);
    other.write("file.txt", "remote update\n");
    other.git(&["add", "file.txt"]);
    other.git(&["commit", "-m", "Remote"]);
    other.repo().synchronize(SyncOperation::Push).unwrap();
    fixture.repo().synchronize(SyncOperation::Fetch).unwrap();
    fixture.repo().synchronize(SyncOperation::Pull).unwrap();
    assert_eq!(
        fs::read_to_string(fixture.path.join("file.txt")).unwrap(),
        "remote update\n"
    );
}

#[test]
fn history_pins_revisions_while_new_commits_arrive() {
    let fixture = Fixture::new();
    fixture.write("file.txt", "old\n");
    fixture.git(&["add", "file.txt"]);
    fixture.git(&["commit", "-m", "Old"]);
    let repo = fixture.repo();
    let revisions = repo.history_revisions().unwrap();
    fixture.write("file.txt", "new\n");
    fixture.git(&["add", "file.txt"]);
    fixture.git(&["commit", "-m", "New"]);
    assert_eq!(
        repo.log_page_at(0, "", &revisions).unwrap().0[0].subject,
        "Old"
    );
    assert_eq!(repo.log_page(0).unwrap().0[0].subject, "New");
}

#[test]
fn history_search_matches_full_messages_and_hashes() {
    let fixture = Fixture::new();
    fixture.write("file.txt", "first\n");
    fixture.git(&["add", "file.txt"]);
    fixture.git(&["commit", "-m", "Old subject\n\nUnique body needle"]);
    let old = fixture.git(&["rev-parse", "HEAD"]);
    fixture.write("file.txt", "second\n");
    fixture.git(&["add", "file.txt"]);
    fixture.git(&["commit", "-m", "New subject"]);
    let repo = fixture.repo();
    let revisions = repo.history_revisions().unwrap();
    let matches = repo.log_page_at(0, "BODY NEEDLE", &revisions).unwrap().0;
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0].id, old);
    let matches = repo.log_page_at(0, &old[..12], &revisions).unwrap().0;
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0].id, old);
    assert!(
        repo.log_page_at(0, "missing text", &revisions)
            .unwrap()
            .0
            .is_empty()
    );
}
