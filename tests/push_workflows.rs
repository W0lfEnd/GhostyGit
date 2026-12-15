use rustgit_client::{
    git::Repository,
    push::{
        Attempt, Options, RebaseWarning, Recovery, Rejected, Tags, Target, UpdateMethod,
        UpdateResult,
    },
};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};

struct Fixture {
    root: PathBuf,
    local: PathBuf,
    remote: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("rustgit-push-{}-{unique}", std::process::id()));
        let local = root.join("local");
        let remote = root.join("remote.git");
        fs::create_dir_all(&local).unwrap();
        git_at(&local, &["init", "--initial-branch=main"]);
        git_at(&root, &["init", "--bare", remote.to_str().unwrap()]);
        for (key, value) in [
            ("user.name", "Push Test"),
            ("user.email", "push@example.invalid"),
            ("commit.gpgsign", "false"),
            ("core.autocrlf", "false"),
            ("core.hooksPath", ".git/hooks"),
        ] {
            git_at(&local, &["config", key, value]);
        }
        let fixture = Self {
            root,
            local,
            remote,
        };
        fixture.commit("README.md", "base\n", "Base");
        fixture.git(&["remote", "add", "origin", fixture.remote.to_str().unwrap()]);
        fixture.git(&["push", "-u", "origin", "main"]);
        fixture
    }

    fn git(&self, args: &[&str]) -> String {
        git_at(&self.local, args)
    }
    fn repo(&self) -> Repository {
        Repository::open(&self.local).unwrap()
    }
    fn commit(&self, path: &str, content: &str, message: &str) {
        let path = self.local.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
        self.git(&["add", "--all"]);
        self.git(&["commit", "-m", message]);
    }
    fn remote_id(&self, branch: &str) -> String {
        git_at(
            &self.remote,
            &["rev-parse", &format!("refs/heads/{branch}")],
        )
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn revision_push_previews_and_publishes_only_the_selected_prefix() {
    let fixture = Fixture::new();
    fixture.commit("selected.txt", "selected\n", "Selected commit");
    let selected = fixture.git(&["rev-parse", "HEAD"]);
    fixture.git(&["branch", "aaa-also-contains-selected"]);
    fixture.commit("later.txt", "later\n", "Later commit");
    let head = fixture.git(&["rev-parse", "HEAD"]);
    fs::write(fixture.local.join("README.md"), "staged\n").unwrap();
    fixture.git(&["add", "README.md"]);
    fs::write(fixture.local.join("README.md"), "unstaged\n").unwrap();
    let index = fixture.git(&["write-tree"]);
    let repo = fixture.repo();
    let plan = repo.push_plan_for_revision(&selected).unwrap();
    assert_eq!(plan.source_branch.as_deref(), Some("main"));
    assert_eq!(plan.source_label(), &selected[..8]);
    assert_eq!(plan.target.as_ref().unwrap().branch, "main");
    assert!(!plan.can_set_upstream);
    let (commits, more) = repo.push_page(&plan, 0).unwrap();
    assert!(!more);
    assert_eq!(commits.len(), 1);
    assert_eq!(commits[0].id, selected);
    let files = repo.push_changes(&plan).unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].path, Path::new("selected.txt"));
    repo.push_previewed(&plan, Options::default()).unwrap();
    assert_eq!(fixture.remote_id("main"), selected);
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), head);
    assert_eq!(fixture.git(&["write-tree"]), index);
    assert_eq!(
        fs::read_to_string(fixture.local.join("README.md")).unwrap(),
        "unstaged\n"
    );
}

#[test]
fn retargeting_a_revision_keeps_its_id_and_never_sets_an_upstream() {
    let fixture = Fixture::new();
    let base = fixture.remote_id("main");
    fixture.git(&["switch", "-c", "topic"]);
    fixture.commit("selected.txt", "selected\n", "Topic commit");
    let selected = fixture.git(&["rev-parse", "HEAD"]);
    fixture.git(&["remote", "remove", "origin"]);
    let repo = fixture.repo();
    let plan = repo.push_plan_for_revision(&selected).unwrap();
    let source = plan.revision_source().unwrap().clone();
    assert!(plan.target.is_none());

    fixture.git(&["switch", "main"]);
    fixture.git(&["remote", "add", "review", fixture.remote.to_str().unwrap()]);
    fixture.git(&[
        "config",
        "remote.review.push",
        "refs/heads/topic:refs/heads/review-topic",
    ]);
    let plan = repo
        .retarget_revision_push(source.clone(), None, false)
        .unwrap();
    assert_eq!(plan.target.as_ref().unwrap().branch, "review-topic");
    let typed = Target {
        remote: "review".into(),
        branch: "manual-target".into(),
    };
    let mapped = repo
        .retarget_revision_push(source.clone(), Some(typed.clone()), true)
        .unwrap();
    assert_eq!(mapped.target.as_ref().unwrap().branch, "review-topic");
    let plan = repo
        .retarget_revision_push(source, Some(typed.clone()), false)
        .unwrap();
    assert_eq!(plan.source_branch.as_deref(), Some("topic"));
    assert_eq!(plan.source_id.as_deref(), Some(selected.as_str()));
    assert_eq!(plan.target.as_ref(), Some(&typed));
    repo.push_previewed(
        &plan,
        Options {
            set_upstream: true,
            ..Options::default()
        },
    )
    .unwrap();
    assert_eq!(fixture.remote_id("manual-target"), selected);
    assert_eq!(fixture.remote_id("main"), base);
    assert!(
        fixture
            .git(&["for-each-ref", "--format=%(upstream)", "refs/heads/topic"])
            .is_empty()
    );
}

#[test]
fn revision_without_containing_branch_uses_current_name_or_unique_detached_name() {
    let fixture = Fixture::new();
    let base = fixture.remote_id("main");
    fixture.git(&["switch", "--detach", "HEAD"]);
    fixture.commit("detached.txt", "detached\n", "Detached commit");
    let selected = fixture.git(&["rev-parse", "HEAD"]);
    fixture.git(&["push", "origin", &format!("{base}:refs/heads/detached")]);
    let repo = fixture.repo();
    let plan = repo.push_plan_for_revision(&selected).unwrap();
    assert!(plan.source_branch.is_none());
    assert_eq!(plan.target.as_ref().unwrap().branch, "detached1");
    fixture.git(&["switch", "-c", "other"]);
    fixture.git(&["reset", "--hard", &base]);
    fixture.git(&["config", "branch.other.remote", "origin"]);
    fixture.git(&["config", "branch.other.merge", "refs/heads/main"]);
    let plan = repo.push_plan_for_revision(&selected).unwrap();
    assert!(plan.source_branch.is_none());
    assert_eq!(plan.target.as_ref().unwrap().branch, "other");
    assert_eq!(plan.source_id.as_deref(), Some(selected.as_str()));
    assert!(repo.push_plan_for_revision("HEAD").is_err());
}

#[test]
fn a_rejected_revision_push_cannot_start_a_branch_update() {
    let fixture = Fixture::new();
    diverge(&fixture, false);
    let selected = fixture.git(&["rev-parse", "HEAD"]);
    let remote = fixture.remote_id("main");
    let index = fixture.git(&["write-tree"]);
    let repo = fixture.repo();
    let plan = repo.push_plan_for_revision(&selected).unwrap();
    assert!(repo.push_attempt(&plan, Options::default()).is_err());
    let rejected = Rejected {
        plan,
        options: Options::default(),
        message: String::new(),
        merge_commits: false,
        preferred: UpdateMethod::Merge,
    };
    assert!(
        repo.recover_rejected_push(&rejected, UpdateMethod::Merge)
            .is_err()
    );
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), selected);
    assert_eq!(fixture.git(&["write-tree"]), index);
    assert_eq!(fixture.remote_id("main"), remote);
}

#[test]
fn selected_branch_push_keeps_head_index_and_working_changes() {
    let fixture = Fixture::new();
    fixture.git(&["switch", "-c", "feature/ї"]);
    fixture.commit("feature.txt", "selected branch\n", "Feature commit");
    let feature = fixture.git(&["rev-parse", "HEAD"]);
    fixture.git(&["switch", "main"]);
    fixture.commit("main.txt", "main only\n", "Main commit");
    let main = fixture.git(&["rev-parse", "HEAD"]);
    fs::write(fixture.local.join("README.md"), "staged\n").unwrap();
    fixture.git(&["add", "README.md"]);
    fs::write(fixture.local.join("README.md"), "working\n").unwrap();
    let index = fixture.git(&["write-tree"]);
    let repo = fixture.repo();
    let plan = repo.push_plan_for_branch("feature/ї", None).unwrap();
    assert_eq!(plan.source_branch.as_deref(), Some("feature/ї"));
    assert_eq!(plan.source_id.as_deref(), Some(feature.as_str()));
    assert_eq!(plan.target.as_ref().unwrap().branch, "feature/ї");
    let commits = repo.push_page(&plan, 0).unwrap().0;
    assert_eq!(commits.len(), 1);
    assert_eq!(commits[0].id, feature);
    repo.push_previewed(&plan, Options::default()).unwrap();
    assert_eq!(fixture.remote_id("feature/ї"), feature);
    assert_ne!(fixture.remote_id("main"), main);
    assert_eq!(fixture.git(&["branch", "--show-current"]), "main");
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), main);
    assert_eq!(fixture.git(&["write-tree"]), index);
    assert_eq!(
        fs::read_to_string(fixture.local.join("README.md")).unwrap(),
        "working\n"
    );
    assert_eq!(
        fixture.git(&["config", "branch.feature/ї.merge"]),
        "refs/heads/feature/ї"
    );
}

#[test]
fn selected_branch_plan_survives_head_switch_but_rejects_changed_or_deleted_source() {
    let fixture = Fixture::new();
    fixture.git(&["branch", "feature/ї"]);
    let repo = fixture.repo();
    let plan = repo.push_plan_for_branch("feature/ї", None).unwrap();
    fixture.git(&["switch", "-c", "other"]);
    repo.push_previewed(&plan, Options::default()).unwrap();
    let plan = repo.push_plan_for_branch("feature/ї", None).unwrap();
    fixture.commit("other.txt", "new\n", "Other");
    fixture.git(&["branch", "-f", "feature/ї", "HEAD"]);
    assert!(repo.push_previewed(&plan, Options::default()).is_err());
    let plan = repo.push_plan_for_branch("feature/ї", None).unwrap();
    fixture.git(&["branch", "-D", "feature/ї"]);
    assert!(repo.push_previewed(&plan, Options::default()).is_err());
    assert!(repo.push_plan_for_branch("feature/ї", None).is_err());
    assert!(repo.push_plan_for_branch("--help", None).is_err());
    assert_eq!(fixture.git(&["branch", "--show-current"]), "other");
}

#[test]
fn selected_branch_remote_mapping_uses_that_branch_instead_of_head() {
    let fixture = Fixture::new();
    fixture.git(&["branch", "feature/ї"]);
    fixture.git(&["remote", "add", "review", fixture.remote.to_str().unwrap()]);
    fixture.git(&[
        "config",
        "--add",
        "remote.review.push",
        "refs/heads/main:refs/heads/wrong",
    ]);
    fixture.git(&[
        "config",
        "--add",
        "remote.review.push",
        "refs/heads/feature/ї:refs/heads/review-feature",
    ]);
    let target = Target {
        remote: "review".into(),
        branch: "feature/ї".into(),
    };
    let repo = fixture.repo();
    let mapped = repo
        .choose_push_remote_for_branch(target.clone(), false, Some("feature/ї"))
        .unwrap();
    assert_eq!(mapped.branch, "review-feature");
    assert_eq!(
        repo.choose_push_remote_for_branch(target.clone(), true, Some("feature/ї"))
            .unwrap(),
        target
    );
}

#[test]
fn rejected_noncurrent_branch_push_does_not_offer_update_or_change_head() {
    let fixture = Fixture::new();
    fixture.git(&["switch", "-c", "feature/ї"]);
    fixture.git(&["push", "-u", "origin", "feature/ї"]);
    fixture.commit("local.txt", "local\n", "Local feature");
    let feature = fixture.git(&["rev-parse", "HEAD"]);
    fixture.git(&["switch", "main"]);
    let main = fixture.git(&["rev-parse", "HEAD"]);
    let external = fixture.root.join("external");
    git_at(
        &fixture.root,
        &[
            "clone",
            "--branch",
            "feature/ї",
            fixture.remote.to_str().unwrap(),
            external.to_str().unwrap(),
        ],
    );
    git_at(&external, &["config", "user.name", "External"]);
    git_at(
        &external,
        &["config", "user.email", "external@example.invalid"],
    );
    git_at(&external, &["config", "commit.gpgsign", "false"]);
    fs::write(external.join("remote.txt"), "remote\n").unwrap();
    git_at(&external, &["add", "."]);
    git_at(&external, &["commit", "-m", "Remote feature"]);
    git_at(&external, &["push"]);
    let repo = fixture.repo();
    let plan = repo.push_plan_for_branch("feature/ї", None).unwrap();
    assert!(repo.push_attempt(&plan, Options::default()).is_err());
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), main);
    assert_eq!(fixture.git(&["rev-parse", "feature/ї"]), feature);
    assert_eq!(fixture.git(&["branch", "--show-current"]), "main");
}

fn git_at(path: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(path)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "")
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().into()
}

fn diverge(fixture: &Fixture, conflict: bool) {
    let external = fixture.root.join("external");
    fixture.git(&[
        "worktree",
        "add",
        "-b",
        "external",
        external.to_str().unwrap(),
        "origin/main",
    ]);
    fs::write(
        external.join(if conflict { "README.md" } else { "remote.txt" }),
        "remote update\n",
    )
    .unwrap();
    git_at(&external, &["add", "."]);
    git_at(&external, &["commit", "-m", "Remote update"]);
    git_at(&external, &["push", "origin", "HEAD:main"]);
    fixture.commit(
        if conflict { "README.md" } else { "local.txt" },
        "local update\n",
        "Local update",
    );
}

fn interrupted_dirty_update() -> (Fixture, String) {
    let fixture = Fixture::new();
    fixture.commit("dirty.txt", "base\n", "Track dirty file");
    diverge(&fixture, true);
    fs::write(fixture.local.join("dirty.txt"), "staged\n").unwrap();
    fixture.git(&["add", "dirty.txt"]);
    fs::write(fixture.local.join("dirty.txt"), "working\n").unwrap();
    let rejected = rejected(&fixture);
    assert!(
        fixture
            .repo()
            .recover_rejected_push(&rejected, UpdateMethod::Merge)
            .is_err()
    );
    let entries = fixture.repo().saved_updates().unwrap();
    assert_eq!(entries.len(), 1);
    (fixture, entries[0].id.clone())
}

fn finish_fixture_merge(fixture: &Fixture) {
    fs::write(fixture.local.join("README.md"), "resolved\n").unwrap();
    fixture.git(&["add", "README.md"]);
    fixture.git(&["commit", "-m", "Resolved merge"]);
}

#[test]
fn saved_update_restores_after_reopening_and_keeps_a_newer_user_stash() {
    let (fixture, saved) = interrupted_dirty_update();
    let reopened = Repository::open(&fixture.local).unwrap();
    assert_eq!(reopened.snapshot().unwrap().saved_updates[0].id, saved);
    assert!(
        reopened
            .restore_stash(&saved, true, true)
            .unwrap_err()
            .to_string()
            .contains("Finish")
    );
    assert_eq!(
        reopened.saved_updates().unwrap()[0].phase,
        rustgit_client::stash::Phase::Ready
    );
    finish_fixture_merge(&fixture);
    fs::write(fixture.local.join("newer.txt"), "newer user stash\n").unwrap();
    fixture.git(&["add", "newer.txt"]);
    fixture.git(&["stash", "push", "-m", "Newer user stash"]);
    let user_stash = fixture.git(&["rev-parse", "refs/stash"]);
    reopened.restore_stash(&saved, true, true).unwrap();
    assert_eq!(fixture.git(&["show", ":dirty.txt"]), "staged");
    assert_eq!(
        fs::read_to_string(fixture.local.join("dirty.txt")).unwrap(),
        "working\n"
    );
    assert_eq!(fixture.git(&["rev-parse", "refs/stash"]), user_stash);
    assert!(reopened.saved_updates().unwrap().is_empty());
    assert!(
        !reopened
            .stashes()
            .unwrap()
            .iter()
            .any(|entry| entry.id == saved)
    );
}

#[test]
fn failed_restoration_keeps_its_backup_and_blocks_accidental_reapplication() {
    let (fixture, saved) = interrupted_dirty_update();
    finish_fixture_merge(&fixture);
    fixture.commit("dirty.txt", "updated content\n", "Changed after update");
    let repo = fixture.repo();
    assert!(repo.restore_stash(&saved, true, true).is_err());
    assert_eq!(
        repo.saved_updates().unwrap()[0].phase,
        rustgit_client::stash::Phase::Failed
    );
    let index = fs::read(fixture.local.join(".git/index")).unwrap();
    let content = fs::read(fixture.local.join("dirty.txt")).unwrap();
    assert!(
        repo.restore_stash(&saved, true, true)
            .unwrap_err()
            .to_string()
            .contains("earlier restoration")
    );
    assert_eq!(fs::read(fixture.local.join(".git/index")).unwrap(), index);
    assert_eq!(fs::read(fixture.local.join("dirty.txt")).unwrap(), content);
    fs::write(fixture.local.join("dirty.txt"), "reviewed resolution\n").unwrap();
    fixture.git(&["add", "dirty.txt"]);
    repo.finish_stash_restore(&saved, false).unwrap();
    assert!(repo.saved_updates().unwrap().is_empty());
    assert!(
        repo.stashes()
            .unwrap()
            .iter()
            .any(|entry| entry.id == saved)
    );
    assert_eq!(fixture.git(&["show", ":dirty.txt"]), "reviewed resolution");
}

#[test]
fn stash_preview_includes_index_only_changes_and_untracked_unicode_paths() {
    let fixture = Fixture::new();
    fs::write(fixture.local.join("README.md"), "index only\n").unwrap();
    fixture.git(&["add", "README.md"]);
    fs::write(fixture.local.join("README.md"), "base\n").unwrap();
    fs::write(fixture.local.join("[зміни].txt"), "untracked content\n").unwrap();
    fixture.git(&[
        "stash",
        "push",
        "--include-untracked",
        "-m",
        "Збережені зміни",
    ]);
    let repo = fixture.repo();
    let stashes = repo.stashes().unwrap();
    assert_eq!(stashes.len(), 1);
    assert!(stashes[0].message.contains("Збережені зміни"));
    let id = &stashes[0].id;
    let files = repo.stash_files(id).unwrap();
    assert!(files.contains(&PathBuf::from("README.md")));
    assert!(files.contains(&PathBuf::from("[зміни].txt")));
    assert!(
        repo.stash_diff(id, Path::new("README.md"))
            .unwrap()
            .text
            .contains("+index only")
    );
    assert!(
        repo.stash_diff(id, Path::new("[зміни].txt"))
            .unwrap()
            .text
            .contains("+untracked content")
    );
    repo.restore_stash(id, false, true).unwrap();
    assert_eq!(fixture.git(&["show", ":README.md"]), "index only");
    assert_eq!(
        fs::read_to_string(fixture.local.join("README.md")).unwrap(),
        "base\n"
    );
    assert_eq!(repo.stashes().unwrap().len(), 1);
}

#[test]
fn stash_can_restore_into_a_new_branch_and_pop_only_the_selected_entry() {
    let fixture = Fixture::new();
    fs::write(fixture.local.join("README.md"), "staged\n").unwrap();
    fixture.git(&["add", "README.md"]);
    fs::write(fixture.local.join("README.md"), "working\n").unwrap();
    fixture.git(&["stash", "push", "-m", "Selected"]);
    let id = fixture.git(&["rev-parse", "refs/stash"]);
    fs::write(fixture.local.join("README.md"), "newer\n").unwrap();
    fixture.git(&["stash", "push", "-m", "Newer"]);
    let other = fixture.git(&["rev-parse", "refs/stash"]);
    fixture
        .repo()
        .branch_from_stash(&id, "restored-branch")
        .unwrap();
    assert_eq!(
        fixture.git(&["branch", "--show-current"]),
        "restored-branch"
    );
    assert_eq!(fixture.git(&["show", ":README.md"]), "staged");
    assert_eq!(
        fs::read_to_string(fixture.local.join("README.md")).unwrap(),
        "working\n"
    );
    assert_eq!(fixture.git(&["rev-parse", "refs/stash"]), other);
    assert_eq!(fixture.repo().stashes().unwrap().len(), 1);
}

#[test]
fn pending_update_records_belong_to_their_linked_worktree() {
    let (fixture, saved) = interrupted_dirty_update();
    let linked = fixture.root.join("linked");
    fixture.git(&["worktree", "add", "-b", "linked", linked.to_str().unwrap()]);
    let repo = Repository::open(linked).unwrap();
    assert!(repo.saved_updates().unwrap().is_empty());
    assert!(
        repo.stashes()
            .unwrap()
            .iter()
            .any(|entry| entry.id == saved)
    );
    assert_eq!(fixture.repo().saved_updates().unwrap().len(), 1);
}

#[test]
fn oversized_recovery_metadata_stops_saving_without_hiding_the_repository() {
    let fixture = Fixture::new();
    diverge(&fixture, false);
    fs::write(fixture.local.join("README.md"), "unsaved\n").unwrap();
    let rejected = rejected(&fixture);
    fs::write(
        fixture.local.join(".git/rustgit-saved-updates.json"),
        vec![b' '; 64 * 1024 + 1],
    )
    .unwrap();
    let repo = fixture.repo();
    assert!(repo.snapshot().unwrap().recovery_error.is_some());
    let index = fs::read(fixture.local.join(".git/index")).unwrap();
    assert!(
        repo.recover_rejected_push(&rejected, UpdateMethod::Merge)
            .unwrap_err()
            .to_string()
            .contains("size limit")
    );
    assert_eq!(fs::read(fixture.local.join(".git/index")).unwrap(), index);
    assert_eq!(
        fs::read_to_string(fixture.local.join("README.md")).unwrap(),
        "unsaved\n"
    );
    assert!(repo.stashes().unwrap().is_empty());
}

#[test]
fn queued_restore_rejects_a_branch_switch_before_applying_the_stash() {
    use rustgit_client::worker::{Request, Worker};
    let fixture = Fixture::new();
    fs::write(fixture.local.join("README.md"), "saved\n").unwrap();
    fixture.git(&["stash", "push", "-m", "Selected"]);
    let id = fixture.git(&["rev-parse", "refs/stash"]);
    fixture.git(&["switch", "-c", "another"]);
    let (worker, events) = Worker::new();
    assert!(worker.submit(
        1,
        Some(fixture.repo()),
        Request::RestoreStash {
            entry: None,
            id: id.clone(),
            pop: true,
            reinstate_index: true,
            finish: false,
            branch: None,
            expected_branch: "main".into()
        }
    ));
    let event = events.recv_blocking().unwrap();
    assert!(
        event
            .result
            .err()
            .unwrap()
            .to_string()
            .contains("current branch changed")
    );
    assert_eq!(
        fs::read_to_string(fixture.local.join("README.md")).unwrap(),
        "base\n"
    );
    assert_eq!(fixture.git(&["rev-parse", "refs/stash"]), id);
}

fn rejected(fixture: &Fixture) -> Box<Rejected> {
    let repo = fixture.repo();
    match repo
        .push_attempt(&repo.push_plan(None).unwrap(), Options::default())
        .unwrap()
    {
        Attempt::Rejected(rejected) => rejected,
        Attempt::Complete(message) => panic!("Expected rejection: {message}"),
    }
}

#[test]
fn rejected_tracked_push_merges_remote_changes_then_pushes_both_histories() {
    let fixture = Fixture::new();
    diverge(&fixture, false);
    let head = fixture.git(&["rev-parse", "HEAD"]);
    let index = fs::read(fixture.local.join(".git/index")).unwrap();
    let remote = fixture.remote_id("main");
    let rejected = rejected(&fixture);
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), head);
    assert_eq!(fs::read(fixture.local.join(".git/index")).unwrap(), index);
    assert_eq!(fixture.remote_id("main"), remote);
    let plan = fixture
        .repo()
        .recover_rejected_push(&rejected, UpdateMethod::Merge)
        .unwrap();
    assert_eq!(
        fixture
            .git(&["rev-list", "--parents", "-1", "HEAD"])
            .split_whitespace()
            .count(),
        3
    );
    assert_eq!(
        fixture.git(&["show", "-s", "--format=%s", "HEAD"]),
        "Merge remote-tracking branch 'origin/main'"
    );
    fixture
        .repo()
        .push_previewed(&plan, rejected.options)
        .unwrap();
    assert_eq!(
        fixture.remote_id("main"),
        fixture.git(&["rev-parse", "HEAD"])
    );
    assert_eq!(
        git_at(&fixture.remote, &["show", "main:local.txt"]),
        "local update"
    );
    assert_eq!(
        git_at(&fixture.remote, &["show", "main:remote.txt"]),
        "remote update"
    );
}

#[test]
fn rejected_push_rebase_preserves_staged_working_and_untracked_content() {
    let fixture = Fixture::new();
    diverge(&fixture, false);
    // Preserve an older user stash as well as the new, partially staged change.
    fs::write(fixture.local.join("README.md"), "older stash\n").unwrap();
    fixture.git(&["stash", "push", "-m", "User stash"]);
    let original_stash = fixture.git(&["rev-parse", "refs/stash"]);
    fs::write(fixture.local.join("README.md"), "staged\n").unwrap();
    fixture.git(&["add", "README.md"]);
    fs::write(fixture.local.join("README.md"), "working\n").unwrap();
    fs::write(fixture.local.join("untracked.txt"), "untracked\n").unwrap();
    let staged = fixture.git(&["ls-files", "--stage", "--", "README.md"]);
    let rejected = rejected(&fixture);
    let old = rejected.plan.source_id.clone();
    let repo = fixture.repo();
    let plan = repo
        .recover_rejected_push(&rejected, UpdateMethod::Rebase)
        .unwrap();
    assert_ne!(plan.source_id, old);
    assert_eq!(fixture.git(&["show", "HEAD^:remote.txt"]), "remote update");
    assert_eq!(
        fixture.git(&["ls-files", "--stage", "--", "README.md"]),
        staged
    );
    assert_eq!(
        fs::read_to_string(fixture.local.join("README.md")).unwrap(),
        "working\n"
    );
    assert_eq!(
        fs::read_to_string(fixture.local.join("untracked.txt")).unwrap(),
        "untracked\n"
    );
    assert_eq!(fixture.git(&["rev-parse", "refs/stash"]), original_stash);
    repo.push_previewed(&plan, rejected.options).unwrap();
    assert_eq!(git_at(&fixture.remote, &["show", "main:README.md"]), "base");
}

#[test]
fn rejected_push_update_stops_on_conflicts_and_keeps_dirty_changes_in_stash() {
    let fixture = Fixture::new();
    diverge(&fixture, true);
    fs::write(fixture.local.join("dirty.txt"), "saved before update\n").unwrap();
    fixture.git(&["add", "dirty.txt"]);
    let rejected = rejected(&fixture);
    let remote = fixture.remote_id("main");
    let error = fixture
        .repo()
        .recover_rejected_push(&rejected, UpdateMethod::Merge)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("CONFLICT") && error.contains("Local changes remain saved in stash"),
        "{error}"
    );
    assert_eq!(fixture.remote_id("main"), remote);
    assert!(fixture.repo().merge_in_progress().unwrap());
    assert_eq!(
        fixture.git(&["show", "refs/stash:dirty.txt"]),
        "saved before update"
    );
}

#[test]
fn rejection_recovery_rechecks_source_and_tracking_before_changing_files() {
    let fixture = Fixture::new();
    diverge(&fixture, false);
    let rejected = rejected(&fixture);
    fixture.git(&["config", "branch.main.merge", "refs/heads/another"]);
    let error = fixture
        .repo()
        .recover_rejected_push(&rejected, UpdateMethod::Merge)
        .unwrap_err();
    assert!(error.to_string().contains("tracked branch changed"));
    fixture.git(&["config", "branch.main.merge", "refs/heads/main"]);
    fixture.commit("later.txt", "later\n", "Later");
    let error = fixture
        .repo()
        .recover_rejected_push(&rejected, UpdateMethod::Rebase)
        .unwrap_err();
    assert!(error.to_string().contains("source changed"));
    assert_eq!(fixture.git(&["show", "-s", "--format=%s", "HEAD"]), "Later");
}

#[test]
fn untracked_push_target_and_hook_rejection_do_not_offer_update() {
    let fixture = Fixture::new();
    diverge(&fixture, false);
    let repo = fixture.repo();
    fixture.git(&["branch", "--unset-upstream"]);
    let plan = repo
        .push_plan(Some(Target {
            remote: "origin".into(),
            branch: "main".into(),
        }))
        .unwrap();
    assert!(repo.push_attempt(&plan, Options::default()).is_err());
    fixture.git(&["branch", "--set-upstream-to=origin/main"]);
    let hook = fixture.local.join(".git/hooks/pre-push");
    fs::write(
        &hook,
        "#!/bin/sh\nprintf '!\\tHEAD:refs/heads/main\\t[rejected] (fetch first)\\n' >&2\nexit 1\n",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    }
    assert!(
        repo.push_attempt(&repo.push_plan(None).unwrap(), Options::default())
            .is_err()
    );
}

#[test]
fn ordinary_unpushed_merge_does_not_trigger_the_conflict_merge_warning() {
    let fixture = Fixture::new();
    diverge(&fixture, false);
    fixture.git(&["switch", "-c", "side"]);
    fixture.commit("side.txt", "side\n", "Side");
    fixture.git(&["switch", "main"]);
    fixture.git(&["merge", "--no-ff", "side", "-m", "Unpushed merge"]);
    assert!(!rejected(&fixture).merge_commits);
}

fn conflict_merge(fixture: &Fixture) {
    fixture.git(&["switch", "-c", "side"]);
    fixture.commit("README.md", "side\n", "Side change");
    fixture.git(&["switch", "main"]);
    fixture.commit("README.md", "main\n", "Main change");
    let output = Command::new("git")
        .current_dir(&fixture.local)
        .args(["merge", "side"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    fs::write(fixture.local.join("README.md"), "resolved merge\n").unwrap();
    fixture.git(&["add", "README.md"]);
    fixture.git(&["commit", "-m", "Resolved merge"]);
}

#[test]
fn automatic_rebase_warns_about_conflict_merges_and_can_merge_instead() {
    let fixture = Fixture::new();
    diverge(&fixture, false);
    conflict_merge(&fixture);
    let rejected = rejected(&fixture);
    assert!(rejected.merge_commits);
    let head = fixture.git(&["rev-parse", "HEAD"]);
    let index = fs::read(fixture.local.join(".git/index")).unwrap();
    let mut recovery = Recovery::new(rejected, UpdateMethod::Rebase, false);
    let UpdateResult::Confirmation(confirmation) =
        fixture.repo().update_rejected_push(&recovery).unwrap()
    else {
        panic!("Expected a merge warning");
    };
    assert_eq!(confirmation.warning, RebaseWarning::MergeCommits);
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), head);
    assert_eq!(fs::read(fixture.local.join(".git/index")).unwrap(), index);
    recovery.merge_instead();
    let UpdateResult::Updated(plan) = fixture.repo().update_rejected_push(&recovery).unwrap()
    else {
        panic!("Merge must not request rebase approval");
    };
    fixture.git(&["merge-base", "--is-ancestor", &head, "HEAD"]);
    fixture
        .repo()
        .push_previewed(&plan, recovery.rejected.options)
        .unwrap();
}

#[test]
fn rebase_requires_approval_for_an_ancestor_published_to_a_protected_branch() {
    let fixture = Fixture::new();
    diverge(&fixture, false);
    let published = fixture.git(&["rev-parse", "HEAD"]);
    fixture.git(&["push", "origin", "HEAD:review"]);
    // Publication appears on the server after the last local fetch.
    git_at(
        &fixture.remote,
        &["update-ref", "refs/heads/master", &published],
    );
    fixture.commit("later.txt", "later\n", "Later local commit");
    fs::write(fixture.local.join("README.md"), "staged\n").unwrap();
    fixture.git(&["add", "README.md"]);
    fs::write(fixture.local.join("README.md"), "working\n").unwrap();
    let head = fixture.git(&["rev-parse", "HEAD"]);
    let index = fs::read(fixture.local.join(".git/index")).unwrap();
    let mut recovery = Recovery::new(rejected(&fixture), UpdateMethod::Rebase, false);
    let UpdateResult::Confirmation(confirmation) =
        fixture.repo().update_rejected_push(&recovery).unwrap()
    else {
        panic!("Expected a published commit warning");
    };
    assert_eq!(confirmation.warning, RebaseWarning::PublishedCommits);
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), head);
    assert_eq!(fs::read(fixture.local.join(".git/index")).unwrap(), index);
    assert!(!fixture.git(&["show-ref"]).contains("refs/stash"));
    recovery.confirm(confirmation);
    let UpdateResult::Updated(plan) = fixture.repo().update_rejected_push(&recovery).unwrap()
    else {
        panic!("Approved rebase did not proceed");
    };
    fixture
        .repo()
        .push_previewed(&plan, recovery.rejected.options)
        .unwrap();
    assert_eq!(fixture.remote_id("master"), published);
    assert_eq!(fixture.git(&["show", ":README.md"]), "staged");
    assert_eq!(
        fs::read_to_string(fixture.local.join("README.md")).unwrap(),
        "working\n"
    );
}

#[test]
fn publication_on_an_unprotected_branch_or_tag_does_not_require_approval() {
    let fixture = Fixture::new();
    diverge(&fixture, false);
    fixture.git(&["push", "origin", "HEAD:review"]);
    fixture.git(&["tag", "published-tag"]);
    fixture.git(&["push", "origin", "refs/tags/published-tag"]);
    let recovery = Recovery::new(rejected(&fixture), UpdateMethod::Rebase, false);
    assert!(matches!(
        fixture.repo().update_rejected_push(&recovery).unwrap(),
        UpdateResult::Updated(_)
    ));
}

#[test]
fn changed_upstream_invalidates_the_rebase_confirmation() {
    let fixture = Fixture::new();
    diverge(&fixture, false);
    fixture.git(&["push", "origin", "HEAD:master"]);
    let mut recovery = Recovery::new(rejected(&fixture), UpdateMethod::Rebase, false);
    let UpdateResult::Confirmation(confirmation) =
        fixture.repo().update_rejected_push(&recovery).unwrap()
    else {
        panic!("Expected publication warning");
    };
    recovery.confirm(confirmation);
    let external = fixture.root.join("external");
    fs::write(external.join("remote-later.txt"), "later remote\n").unwrap();
    git_at(&external, &["add", "."]);
    git_at(
        &external,
        &["commit", "-m", "Remote moved during confirmation"],
    );
    git_at(&external, &["push", "origin", "HEAD:main"]);
    let head = fixture.git(&["rev-parse", "HEAD"]);
    let UpdateResult::Confirmation(confirmation) =
        fixture.repo().update_rejected_push(&recovery).unwrap()
    else {
        panic!("Expected a renewed warning");
    };
    assert_eq!(confirmation.warning, RebaseWarning::PublishedCommits);
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), head);
}

#[test]
fn newly_published_commits_require_a_new_approval() {
    let fixture = Fixture::new();
    diverge(&fixture, false);
    fixture.git(&["push", "origin", "HEAD:master"]);
    fixture.commit("later.txt", "later\n", "Later local commit");
    let mut recovery = Recovery::new(rejected(&fixture), UpdateMethod::Rebase, false);
    let UpdateResult::Confirmation(confirmation) =
        fixture.repo().update_rejected_push(&recovery).unwrap()
    else {
        panic!("Expected publication warning");
    };
    recovery.confirm(confirmation);
    fixture.git(&["push", "origin", "HEAD:master"]);
    let head = fixture.git(&["rev-parse", "HEAD"]);
    let UpdateResult::Confirmation(confirmation) =
        fixture.repo().update_rejected_push(&recovery).unwrap()
    else {
        panic!("Newly published commits need approval");
    };
    assert_eq!(confirmation.warning, RebaseWarning::PublishedCommits);
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), head);
}

#[test]
fn protected_branch_lookup_handles_a_remote_name_with_a_slash() {
    let fixture = Fixture::new();
    diverge(&fixture, false);
    fixture.git(&["push", "origin", "HEAD:master"]);
    fixture.git(&[
        "remote",
        "add",
        "team/origin",
        fixture.remote.to_str().unwrap(),
    ]);
    fixture.git(&["fetch", "team/origin"]);
    fixture.git(&["update-ref", "-d", "refs/remotes/origin/master"]);
    fixture.git(&["config", "branch.main.remote", "team/origin"]);
    let recovery = Recovery::new(rejected(&fixture), UpdateMethod::Rebase, false);
    let UpdateResult::Confirmation(confirmation) =
        fixture.repo().update_rejected_push(&recovery).unwrap()
    else {
        panic!("Expected publication warning");
    };
    assert_eq!(confirmation.warning, RebaseWarning::PublishedCommits);
}

#[test]
fn remote_hook_rejection_reports_the_error_without_updating_history() {
    let fixture = Fixture::new();
    fixture.commit("local.txt", "local\n", "Local");
    let hook = fixture.remote.join("hooks/pre-receive");
    fs::write(
        &hook,
        "#!/bin/sh\necho 'Remote policy rejected this push' >&2\nexit 1\n",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let repo = fixture.repo();
    let plan = repo.push_plan(None).unwrap();
    let remote = fixture.remote_id("main");
    let error = match repo.push_attempt(&plan, Options::default()) {
        Err(error) => error,
        _ => panic!("A remote hook rejection must not offer an update"),
    };
    assert!(error.to_string().contains("Remote policy rejected"));
    assert_eq!(fixture.remote_id("main"), remote);
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), plan.source_id.unwrap());
}

#[test]
fn same_name_tag_keeps_the_current_branch_and_push_target_unambiguous() {
    let fixture = Fixture::new();
    fixture.git(&["tag", "main"]);
    fixture.commit("README.md", "next\n", "Next");
    let repo = fixture.repo();
    assert_eq!(repo.snapshot().unwrap().branch, "main");
    let plan = repo.push_plan(None).unwrap();
    assert_eq!(plan.source_branch.as_deref(), Some("main"));
    assert_eq!(plan.target.as_ref().unwrap().branch, "main");
    repo.push_previewed(&plan, Options::default()).unwrap();
    assert_eq!(
        fixture.remote_id("main"),
        fixture.git(&["rev-parse", "HEAD"])
    );
    assert_eq!(git_at(&fixture.remote, &["tag"]), "");
}

#[test]
fn explicit_push_only_sends_previewed_branch_and_keeps_tags_unchecked() {
    let fixture = Fixture::new();
    fixture.git(&["branch", "other"]);
    fixture.git(&["push", "origin", "other"]);
    let old_other = fixture.remote_id("other");
    fixture.commit("README.md", "main\n", "Main change");
    let main_id = fixture.git(&["rev-parse", "HEAD"]);
    fixture.git(&["tag", "v1"]);
    fixture.git(&["checkout", "other"]);
    fixture.commit("other.txt", "other\n", "Other change");
    fixture.git(&["checkout", "main"]);
    fixture.git(&["config", "push.default", "matching"]);
    fixture.git(&["config", "push.followTags", "true"]);
    let repo = fixture.repo();
    let plan = repo.push_plan(None).unwrap();
    let (commits, more) = repo.push_page(&plan, 0).unwrap();
    assert!(!more);
    assert_eq!(
        commits
            .iter()
            .map(|c| c.subject.as_str())
            .collect::<Vec<_>>(),
        ["Main change"]
    );
    repo.push_previewed(&plan, Options::default()).unwrap();
    assert_eq!(fixture.remote_id("main"), main_id);
    assert_eq!(fixture.remote_id("other"), old_other);
    assert_eq!(git_at(&fixture.remote, &["tag"]), "");
}

#[test]
fn preview_is_local_pins_history_and_rejects_a_changed_source() {
    let fixture = Fixture::new();
    fixture.commit("README.md", "one\n", "First outgoing");
    let repo = fixture.repo();
    let plan = repo.push_plan(None).unwrap();
    // Moving the bare repository proves that a preview does not contact it.
    fs::rename(&fixture.remote, fixture.root.join("offline.git")).unwrap();
    let offline = repo.push_plan(None).unwrap();
    assert_eq!(offline.destination_id, plan.destination_id);
    fixture.commit("README.md", "two\n", "New unreviewed commit");
    let (commits, _) = repo.push_page(&plan, 0).unwrap();
    assert_eq!(commits.len(), 1);
    assert_eq!(commits[0].subject, "First outgoing");
    assert!(
        repo.push_previewed(&plan, Options::default())
            .unwrap_err()
            .0
            .contains("source changed")
    );
}

#[test]
fn new_branch_excludes_other_remote_history_and_sets_its_upstream() {
    let fixture = Fixture::new();
    fixture.git(&["checkout", "-b", "feature/nested"]);
    fixture.commit("new.txt", "new\n", "New branch change");
    let repo = fixture.repo();
    let plan = repo.push_plan(None).unwrap();
    assert!(plan.new_branch());
    assert_eq!(plan.target.as_ref().unwrap().branch, "feature/nested");
    assert_eq!(repo.push_page(&plan, 0).unwrap().0.len(), 1);
    repo.push_previewed(&plan, Options::default()).unwrap();
    assert_eq!(
        fixture.git(&["rev-parse", "--abbrev-ref", "@{upstream}"]),
        "origin/feature/nested"
    );
    assert_eq!(
        fixture.remote_id("feature/nested"),
        fixture.git(&["rev-parse", "HEAD"])
    );
}

#[test]
fn tracking_and_configured_push_ref_determine_the_default_target() {
    let fixture = Fixture::new();
    fixture.git(&["config", "branch.main.merge", "refs/heads/review"]);
    let repo = fixture.repo();
    assert!(
        repo.push_plan(Some(Target {
            remote: "origin".into(),
            branch: "main".into()
        }))
        .unwrap()
        .can_set_upstream
    );
    assert_eq!(
        repo.push_plan(None).unwrap().target.unwrap().branch,
        "review"
    );
    fixture.git(&[
        "config",
        "remote.origin.push",
        "refs/heads/*:refs/heads/review/*",
    ]);
    assert_eq!(
        repo.push_plan(None).unwrap().target.unwrap().branch,
        "review/main"
    );
    fixture.git(&["config", "remote.origin.push", "main:refs/for/main"]);
    assert_eq!(
        repo.push_plan(None).unwrap().target.unwrap().reference(),
        "refs/for/main"
    );
    let custom = Target {
        remote: "origin".into(),
        branch: "custom".into(),
    };
    assert_eq!(
        repo.push_plan(Some(custom.clone())).unwrap().target,
        Some(custom)
    );
    assert!(
        repo.push_plan(Some(Target {
            remote: "missing".into(),
            branch: "main".into()
        }))
        .is_err()
    );
    assert!(
        repo.push_plan(Some(Target {
            remote: "origin".into(),
            branch: "bad..branch".into()
        }))
        .is_err()
    );
}

#[test]
fn define_remote_checks_access_before_configuration_and_fetches_only_when_requested() {
    let fixture = Fixture::new();
    let repo = fixture.repo();
    let before = fs::read(fixture.local.join(".git/config")).unwrap();
    repo.check_remote_url(fixture.remote.to_str().unwrap())
        .unwrap();
    assert_eq!(fs::read(fixture.local.join(".git/config")).unwrap(), before);
    assert!(
        repo.check_remote_url(fixture.root.join("missing.git").to_str().unwrap())
            .is_err()
    );
    assert_eq!(fs::read(fixture.local.join(".git/config")).unwrap(), before);
    repo.add_remote("backup", fixture.remote.to_str().unwrap())
        .unwrap();
    assert!(
        repo.push_plan(None)
            .unwrap()
            .remotes
            .contains(&"backup".into())
    );
    assert!(
        fixture
            .git(&[
                "for-each-ref",
                "--format=%(refname)",
                "refs/remotes/backup/"
            ])
            .is_empty()
    );
    repo.fetch_remote("backup").unwrap();
    assert_eq!(
        fixture.git(&["rev-parse", "refs/remotes/backup/main"]),
        fixture.remote_id("main")
    );
    assert!(repo.add_remote("backup", "different.git").is_err());
    assert_eq!(
        fixture.git(&["remote", "get-url", "backup"]),
        fixture.remote.to_str().unwrap()
    );
    assert!(repo.add_remote("bad name", "different.git").is_err());
    assert!(repo.add_remote("--mirror", "different.git").is_err());
}

#[test]
fn remote_selection_honors_its_push_mapping_until_the_branch_is_edited() {
    let fixture = Fixture::new();
    fixture.git(&["remote", "add", "backup", fixture.remote.to_str().unwrap()]);
    fixture.git(&[
        "config",
        "remote.backup.push",
        "refs/heads/*:refs/heads/review/*",
    ]);
    let repo = fixture.repo();
    let choice = Target {
        remote: "backup".into(),
        branch: "main".into(),
    };
    assert_eq!(
        repo.choose_push_remote(choice.clone(), false)
            .unwrap()
            .branch,
        "review/main"
    );
    assert_eq!(
        repo.choose_push_remote(choice, true).unwrap().branch,
        "main"
    );
    fixture.git(&["config", "remote.origin.push", "main:main"]);
    assert!(!repo.push_plan(None).unwrap().can_set_upstream);
}

#[test]
fn branch_typing_follows_the_reference_cleanup_and_keeps_incomplete_suffixes() {
    use rustgit_client::push::{clean_branch_name, valid_ref_name};
    assert_eq!(
        clean_branch_name("feature/перевірка  2"),
        "feature/перевірка-2"
    );
    assert_eq!(clean_branch_name("///.topic/./part..one"), "topic/part.one");
    assert_eq!(clean_branch_name("review@{topic?*:[\\\""), "reviewtopic");
    assert_eq!(clean_branch_name("topic/"), "topic/");
    assert!(!valid_ref_name("topic/"));
    assert!(!valid_ref_name("topic.lock"));
    assert!(valid_ref_name("feature/перевірка-2"));
}

#[test]
fn outgoing_changes_compose_add_modify_delete_and_rename_with_unicode_paths() {
    let fixture = Fixture::new();
    fixture.commit("додано.txt", "added\n", "Add file");
    fixture.commit("додано.txt", "changed\n", "Modify new file");
    fixture.commit("temporary.txt", "temporary\n", "Add temporary file");
    fixture.git(&["rm", "temporary.txt"]);
    fixture.git(&["mv", "README.md", "renamed.md"]);
    fixture.git(&["commit", "-m", "Remove temporary and rename readme"]);
    let repo = fixture.repo();
    let plan = repo.push_plan(None).unwrap();
    let changes = repo.push_changes(&plan).unwrap();
    assert_eq!(changes.len(), 2);
    let added = changes
        .iter()
        .find(|c| c.path == Path::new("додано.txt"))
        .unwrap();
    assert_eq!(added.index, b'A');
    let renamed = changes
        .iter()
        .find(|c| c.path == Path::new("renamed.md"))
        .unwrap();
    assert_eq!(renamed.index, b'R');
    assert_eq!(
        renamed.original_path.as_deref(),
        Some(Path::new("README.md"))
    );
    let first = repo.push_page(&plan, 0).unwrap().0.remove(0);
    let first_changes = repo.commit_changes(&first.id).unwrap();
    assert_eq!(first_changes.len(), 2);
}

#[test]
fn force_push_uses_the_previewed_lease_even_after_background_fetch() {
    let fixture = Fixture::new();
    fixture.commit("README.md", "first\n", "First");
    let repo = fixture.repo();
    let plan = repo.push_plan(None).unwrap();
    // A separate worktree advances the remote after the preview.
    let external = fixture.root.join("external");
    fixture.git(&[
        "worktree",
        "add",
        "-b",
        "external",
        external.to_str().unwrap(),
        "origin/main",
    ]);
    fs::write(external.join("remote.txt"), "remote\n").unwrap();
    git_at(&external, &["add", "."]);
    git_at(&external, &["commit", "-m", "Remote change"]);
    git_at(&external, &["push", "origin", "HEAD:main"]);
    let advanced = fixture.remote_id("main");
    fixture.git(&["fetch", "origin"]);
    let error = repo
        .push_previewed(
            &plan,
            Options {
                force: true,
                ..Options::default()
            },
        )
        .unwrap_err();
    assert!(error.0.contains("failed to push"), "{error}");
    assert_eq!(fixture.remote_id("main"), advanced);
    let updated = repo.push_plan(None).unwrap();
    repo.push_previewed(
        &updated,
        Options {
            force: true,
            ..Options::default()
        },
    )
    .unwrap();
    assert_eq!(
        fixture.remote_id("main"),
        fixture.git(&["rev-parse", "HEAD"])
    );
}

#[test]
fn hook_failure_keeps_remote_unchanged_and_explicit_skip_runs_the_push() {
    let fixture = Fixture::new();
    fixture.commit("README.md", "changed\n", "Outgoing");
    let hook = fixture.local.join(".git/hooks/pre-push");
    fs::write(
        &hook,
        "#!/bin/sh\necho 'Fixture hook rejected the push' >&2\nexit 1\n",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let repo = fixture.repo();
    let plan = repo.push_plan(None).unwrap();
    assert!(plan.has_hook);
    let before = fixture.remote_id("main");
    assert!(
        repo.push_previewed(&plan, Options::default())
            .unwrap_err()
            .0
            .contains("Fixture hook")
    );
    assert_eq!(fixture.remote_id("main"), before);
    repo.push_previewed(
        &plan,
        Options {
            skip_hooks: true,
            ..Options::default()
        },
    )
    .unwrap();
    assert_ne!(fixture.remote_id("main"), before);
}

#[test]
fn tags_all_and_follow_have_different_git_semantics() {
    let fixture = Fixture::new();
    fixture.commit("README.md", "changed\n", "Outgoing");
    fixture.git(&[
        "-c",
        "tag.gpgsign=false",
        "tag",
        "-a",
        "annotated",
        "-m",
        "Release",
    ]);
    fixture.git(&["tag", "lightweight"]);
    let repo = fixture.repo();
    let plan = repo.push_plan(None).unwrap();
    repo.push_previewed(
        &plan,
        Options {
            tags: Tags::Follow,
            ..Options::default()
        },
    )
    .unwrap();
    assert_eq!(git_at(&fixture.remote, &["tag"]), "annotated");
    let plan = repo.push_plan(None).unwrap();
    repo.push_previewed(
        &plan,
        Options {
            tags: Tags::All,
            ..Options::default()
        },
    )
    .unwrap();
    assert_eq!(git_at(&fixture.remote, &["tag"]), "annotated\nlightweight");
}

#[test]
fn outgoing_history_pages_keep_their_boundary_after_remote_refs_change() {
    let fixture = Fixture::new();
    let base = fixture.git(&["rev-parse", "HEAD"]);
    let mut script = String::new();
    for index in 0..1220 {
        let message = format!("Outgoing {index}");
        script.push_str(&format!("commit refs/heads/main\ncommitter Push Test <push@example.invalid> {} +0000\ndata {}\n{message}\n", 1_700_000_000 + index, message.len()));
        if index == 0 {
            script.push_str(&format!("from {base}\n"));
        }
        script.push('\n');
    }
    let mut child = Command::new("git")
        .current_dir(&fixture.local)
        .args(["fast-import", "--quiet"])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(script.as_bytes())
        .unwrap();
    assert!(child.wait().unwrap().success());
    let repo = fixture.repo();
    let plan = repo.push_plan(None).unwrap();
    let (first, more) = repo.push_page(&plan, 0).unwrap();
    assert!(more);
    assert_eq!(first.len(), 200);
    fixture.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    let (second, more) = repo.push_page(&plan, 200).unwrap();
    assert!(more);
    assert_eq!(second.len(), 200);
    assert_eq!(second[0].subject, "Outgoing 1019");
    let (last, more) = repo.push_page(&plan, 1200).unwrap();
    assert!(!more);
    assert_eq!(last.len(), 20);
    assert_eq!(last[19].subject, "Outgoing 0");
    assert!(
        repo.push_page(&repo.push_plan(None).unwrap(), 0)
            .unwrap()
            .0
            .is_empty()
    );
    fixture.git(&["update-ref", "refs/remotes/origin/main", &base]);
    fixture.git(&["checkout", "-b", "new-branch"]);
    let new_branch = repo.push_plan(None).unwrap();
    assert!(new_branch.new_branch());
    let (last, more) = repo.push_page(&new_branch, 800).unwrap();
    assert_eq!(last.len(), 200);
    assert!(!more);
    assert!(repo.push_page(&new_branch, 1000).unwrap().0.is_empty());
}

#[test]
fn preview_handles_detached_head_no_remotes_and_an_unborn_repository() {
    let fixture = Fixture::new();
    fixture.git(&["checkout", "--detach", "HEAD"]);
    fixture.git(&["update-ref", "refs/remotes/origin/detached", "HEAD"]);
    let repo = fixture.repo();
    let plan = repo.push_plan(None).unwrap();
    assert!(plan.source_branch.is_none());
    assert_eq!(plan.target.as_ref().unwrap().branch, "detached1");
    fixture.git(&["remote", "remove", "origin"]);
    let plan = repo.push_plan(None).unwrap();
    assert!(plan.target.is_none());
    assert!(repo.push_page(&plan, 0).unwrap().0.is_empty());
    assert!(repo.push_previewed(&plan, Options::default()).is_err());
    let empty = fixture.root.join("empty");
    fs::create_dir(&empty).unwrap();
    git_at(&empty, &["init", "--initial-branch=main"]);
    let repo = Repository::open(&empty).unwrap();
    let plan = repo.push_plan(None).unwrap();
    assert_eq!(plan.source_branch.as_deref(), Some("main"));
    assert!(plan.source_id.is_none());
    assert!(repo.push_changes(&plan).unwrap().is_empty());
}
