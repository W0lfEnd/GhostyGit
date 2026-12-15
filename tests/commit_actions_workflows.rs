use rustgit_client::git::Repository;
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
            "rustgit-commit-actions-{}-{}-{}",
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

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}
use rustgit_client::commit_actions::{HistoryEdit, HistoryEditResult, Operation, ResetMode};

#[test]
fn undo_commit_restores_the_draft_without_changing_the_index_or_working_files() {
    let fixture = Fixture::new();
    let parent = fixture.git(&["rev-parse", "HEAD"]);
    fs::write(fixture.repo.join("file.txt"), "committed\n").unwrap();
    fixture.git(&["commit", "-am", "Undo this", "-m", "Commit body"]);
    let head = fixture.git(&["rev-parse", "HEAD"]);
    fs::write(fixture.repo.join("staged.txt"), "staged\n").unwrap();
    fixture.git(&["add", "staged.txt"]);
    fs::write(fixture.repo.join("file.txt"), "working\n").unwrap();
    fs::write(fixture.repo.join("unknown.txt"), "untracked\n").unwrap();
    let index = fs::read(fixture.repo.join(".git/index")).unwrap();

    let repo = fixture.client();
    assert_eq!(repo.history_edit_availability(&head).unwrap(), (true, true));
    let plan = repo
        .prepare_history_edit(HistoryEdit::Undo, &head, "main")
        .unwrap();
    let HistoryEditResult::Undone { message, paths } = repo.apply_history_edit(plan, None).unwrap()
    else {
        panic!("Undo did not return a commit draft");
    };
    assert_eq!(paths, vec![PathBuf::from("file.txt")]);
    assert_eq!(message.trim_end(), "Undo this\n\nCommit body");
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), parent);
    assert_eq!(fixture.git(&["rev-parse", "ORIG_HEAD"]), head);
    assert_eq!(fs::read(fixture.repo.join(".git/index")).unwrap(), index);
    assert_eq!(
        fixture.git(&["diff", "--cached", "--name-only"]),
        "file.txt\nstaged.txt"
    );
    assert_eq!(
        fs::read_to_string(fixture.repo.join("file.txt")).unwrap(),
        "working\n"
    );
    assert_eq!(
        fs::read_to_string(fixture.repo.join("unknown.txt")).unwrap(),
        "untracked\n"
    );
}

#[test]
fn reword_an_older_commit_preserves_trees_authors_and_the_dirty_checkout() {
    let fixture = Fixture::new();
    let base = fixture.git(&["rev-parse", "HEAD"]);
    fs::write(fixture.repo.join("file.txt"), "selected\n").unwrap();
    fixture.git(&[
        "commit",
        "-am",
        "Target",
        "--author",
        "Ірина <iryna@example.invalid>",
        "--date",
        "2024-06-12T09:00:01+02:00",
    ]);
    let target = fixture.git(&["rev-parse", "HEAD"]);
    let original_target_tree = fixture.git(&["rev-parse", "HEAD^{tree}"]);
    fs::write(fixture.repo.join("file.txt"), "newer\n").unwrap();
    fixture.git(&["commit", "-am", "Newer", "-m", "# Keep this body"]);
    let head = fixture.git(&["rev-parse", "HEAD"]);
    let head_tree = fixture.git(&["rev-parse", "HEAD^{tree}"]);
    let old_author = fixture.git(&["show", "-s", "--format=%an <%ae> %aI", &target]);
    fs::write(fixture.repo.join("file.txt"), "staged\n").unwrap();
    fixture.git(&["add", "file.txt"]);
    fs::write(fixture.repo.join("file.txt"), "working\n").unwrap();
    let index = fs::read(fixture.repo.join(".git/index")).unwrap();

    let repo = fixture.client();
    assert_eq!(
        repo.history_edit_availability(&target).unwrap(),
        (false, true)
    );
    let plan = repo
        .prepare_history_edit(HistoryEdit::Reword, &target, "main")
        .unwrap();
    assert_eq!(plan.original_message.trim_end(), "Target");
    let HistoryEditResult::Reworded { id } = repo
        .apply_history_edit(plan, Some("Новий заголовок\n\nТіло".into()))
        .unwrap()
    else {
        panic!("Expected a rewritten commit");
    };
    assert_eq!(fixture.git(&["rev-parse", "HEAD^"]), id);
    assert_ne!(id, target);
    assert_ne!(fixture.git(&["rev-parse", "HEAD"]), head);
    assert_eq!(fixture.git(&["rev-parse", "HEAD^^"]), base);
    assert_eq!(fixture.git(&["rev-parse", "HEAD^{tree}"]), head_tree);
    assert_eq!(
        fixture.git(&["rev-parse", "HEAD^^{tree}"]),
        original_target_tree
    );
    assert_eq!(
        fixture.git(&["show", "-s", "--format=%B", &id]),
        "Новий заголовок\n\nТіло"
    );
    assert_eq!(
        fixture.git(&["show", "-s", "--format=%B", "HEAD"]),
        "Newer\n\n# Keep this body"
    );
    assert_eq!(
        fixture.git(&["show", "-s", "--format=%an <%ae> %aI", &id]),
        old_author
    );
    assert_eq!(fs::read(fixture.repo.join(".git/index")).unwrap(), index);
    assert_eq!(
        fs::read_to_string(fixture.repo.join("file.txt")).unwrap(),
        "working\n"
    );
}

#[test]
fn history_edits_recheck_branch_and_protection_at_confirmation() {
    let fixture = Fixture::new();
    fixture.git(&["commit", "--allow-empty", "-m", "Local"]);
    let head = fixture.git(&["rev-parse", "HEAD"]);
    let repo = fixture.client();
    let undo = repo
        .prepare_history_edit(HistoryEdit::Undo, &head, "main")
        .unwrap();
    let reword = repo
        .prepare_history_edit(HistoryEdit::Reword, &head, "main")
        .unwrap();
    fixture.git(&["update-ref", "refs/remotes/origin/main", &head]);
    assert_eq!(
        repo.history_edit_availability(&head).unwrap(),
        (false, false)
    );
    assert!(
        repo.apply_history_edit(undo, None)
            .unwrap_err()
            .0
            .contains("protected branch")
    );
    fixture.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
    fixture.git(&["switch", "-c", "other"]);
    assert!(
        repo.apply_history_edit(reword, Some("Do not write".into()))
            .unwrap_err()
            .0
            .contains("branch changed")
    );
    assert_eq!(fixture.git(&["rev-parse", "main"]), head);
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), head);
}

#[test]
fn a_side_branch_cannot_be_reworded_and_the_initial_commit_cannot_be_undone() {
    let fixture = Fixture::new();
    let base = fixture.git(&["rev-parse", "HEAD"]);
    let repo = fixture.client();
    assert!(
        repo.prepare_history_edit(HistoryEdit::Undo, &base, "main")
            .is_err()
    );
    assert!(
        repo.prepare_history_edit(HistoryEdit::Reword, &base, "main")
            .unwrap()
            .initial_commit
    );
    fixture.git(&["switch", "-c", "side"]);
    fixture.git(&["commit", "--allow-empty", "-m", "Side"]);
    let side = fixture.git(&["rev-parse", "HEAD"]);
    fixture.git(&["switch", "main"]);
    assert_eq!(
        repo.history_edit_availability(&side).unwrap(),
        (false, false)
    );
    assert!(
        repo.prepare_history_edit(HistoryEdit::Reword, &side, "main")
            .is_err()
    );
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), base);
}

#[test]
fn reset_modes_preserve_the_expected_index_and_working_files() {
    for mode in [
        ResetMode::Soft,
        ResetMode::Mixed,
        ResetMode::Hard,
        ResetMode::Keep,
    ] {
        let fixture = Fixture::new();
        let base = fixture.git(&["rev-parse", "HEAD"]);
        fs::write(fixture.repo.join("file.txt"), "next\n").unwrap();
        fixture.git(&["commit", "-am", "Next"]);
        fs::write(fixture.repo.join("untracked.txt"), "keep\n").unwrap();
        let repo = fixture.client();
        let prepared = repo
            .prepare_commit_operation(Operation::Reset(mode), &base, "main")
            .unwrap();
        repo.apply_commit_operation(
            prepared.operation,
            &prepared.id,
            &prepared.head,
            &prepared.branch,
        )
        .unwrap();
        assert_eq!(fixture.git(&["rev-parse", "HEAD"]), base);
        assert_eq!(
            fs::read_to_string(fixture.repo.join("untracked.txt")).unwrap(),
            "keep\n"
        );
        let keep = matches!(mode, ResetMode::Soft | ResetMode::Mixed);
        assert_eq!(
            fs::read_to_string(fixture.repo.join("file.txt")).unwrap(),
            if keep { "next\n" } else { "base\n" }
        );
        assert_eq!(
            fixture.git(&["diff", "--cached", "--name-only"]),
            if mode == ResetMode::Soft {
                "file.txt"
            } else {
                ""
            }
        );
    }
}

#[test]
fn reset_rejects_changed_head_and_branch_after_confirmation() {
    let fixture = Fixture::new();
    let base = fixture.git(&["rev-parse", "HEAD"]);
    let repo = fixture.client();
    let prepared = repo
        .prepare_commit_operation(Operation::Reset(ResetMode::Hard), &base, "main")
        .unwrap();
    fixture.git(&["commit", "--allow-empty", "-m", "External change"]);
    let next = fixture.git(&["rev-parse", "HEAD"]);
    assert!(
        repo.apply_commit_operation(
            prepared.operation,
            &prepared.id,
            &prepared.head,
            &prepared.branch
        )
        .is_err()
    );
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), next);
    let prepared = repo
        .prepare_commit_operation(Operation::Reset(ResetMode::Hard), &base, "main")
        .unwrap();
    fixture.git(&["switch", "-c", "other"]);
    assert!(
        repo.apply_commit_operation(
            prepared.operation,
            &prepared.id,
            &prepared.head,
            &prepared.branch
        )
        .is_err()
    );
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), next);
    assert!(
        repo.prepare_commit_operation(Operation::Revert, &base, "main")
            .is_err()
    );
}

#[test]
fn revert_creates_a_commit_and_cherry_pick_replays_the_selected_commit() {
    let fixture = Fixture::new();
    let base = fixture.git(&["rev-parse", "HEAD"]);
    fs::write(fixture.repo.join("file.txt"), "next\n").unwrap();
    fixture.git(&["commit", "-am", "Next"]);
    let next = fixture.git(&["rev-parse", "HEAD"]);
    let repo = fixture.client();
    let prepared = repo
        .prepare_commit_operation(Operation::Revert, &next, "main")
        .unwrap();
    repo.apply_commit_operation(
        prepared.operation,
        &prepared.id,
        &prepared.head,
        &prepared.branch,
    )
    .unwrap();
    assert_eq!(
        fs::read_to_string(fixture.repo.join("file.txt")).unwrap(),
        "base\n"
    );
    assert_ne!(fixture.git(&["rev-parse", "HEAD"]), base);
    fixture.git(&["switch", "-c", "picked", &base]);
    let prepared = repo
        .prepare_commit_operation(Operation::CherryPick, &next, "picked")
        .unwrap();
    repo.apply_commit_operation(
        prepared.operation,
        &prepared.id,
        &prepared.head,
        &prepared.branch,
    )
    .unwrap();
    assert_eq!(
        fs::read_to_string(fixture.repo.join("file.txt")).unwrap(),
        "next\n"
    );
    assert_eq!(fixture.git(&["log", "-1", "--format=%s"]), "Next");
}

#[test]
fn cherry_pick_and_revert_refuse_local_changes_and_preserve_them() {
    let fixture = Fixture::new();
    let head = fixture.git(&["rev-parse", "HEAD"]);
    let repo = fixture.client();
    fs::write(fixture.repo.join("file.txt"), "staged\n").unwrap();
    fixture.git(&["add", "file.txt"]);
    fs::write(fixture.repo.join("file.txt"), "working\n").unwrap();
    let index = fixture.git(&["write-tree"]);
    for operation in [Operation::CherryPick, Operation::Revert] {
        assert!(
            repo.apply_commit_operation(operation, &head, &head, "main")
                .is_err()
        );
        assert_eq!(fixture.git(&["rev-parse", "HEAD"]), head);
        assert_eq!(fixture.git(&["write-tree"]), index);
        assert_eq!(
            fs::read_to_string(fixture.repo.join("file.txt")).unwrap(),
            "working\n"
        );
    }
}

#[test]
fn cherry_pick_conflicts_keep_git_recovery_state() {
    let fixture = Fixture::new();
    fixture.git(&["switch", "-c", "side"]);
    fs::write(fixture.repo.join("file.txt"), "side\n").unwrap();
    fixture.git(&["commit", "-am", "Side"]);
    let side = fixture.git(&["rev-parse", "HEAD"]);
    fixture.git(&["switch", "main"]);
    fs::write(fixture.repo.join("file.txt"), "main\n").unwrap();
    fixture.git(&["commit", "-am", "Main"]);
    let repo = fixture.client();
    let head = fixture.git(&["rev-parse", "HEAD"]);
    assert!(
        repo.apply_commit_operation(Operation::CherryPick, &side, &head, "main")
            .is_err()
    );
    assert!(fixture.repo.join(".git/CHERRY_PICK_HEAD").is_file());
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), head);
    assert!(
        repo.changes()
            .unwrap()
            .iter()
            .any(|change| change.conflicted())
    );
    assert!(
        repo.apply_commit_operation(Operation::Reset(ResetMode::Hard), &side, &head, "main")
            .is_err()
    );
}

#[test]
fn tags_and_patches_use_the_selected_revision_without_changing_head_or_index() {
    let fixture = Fixture::new();
    let base = fixture.git(&["rev-parse", "HEAD"]);
    fs::write(fixture.repo.join("file.txt"), "next\n").unwrap();
    fixture.git(&["commit", "-am", "Next"]);
    let head = fixture.git(&["rev-parse", "HEAD"]);
    let index = fixture.git(&["write-tree"]);
    let repo = fixture.client();
    repo.new_commit_tag("release/ї", &base).unwrap();
    assert_eq!(fixture.git(&["rev-parse", "release/ї"]), base);
    assert!(repo.new_commit_tag("release/ї", &head).is_err());
    assert!(repo.new_commit_tag("--force", &head).is_err());
    assert_eq!(fixture.git(&["rev-parse", "release/ї"]), base);
    let patch = repo.commit_patch(&head).unwrap();
    assert!(patch.contains("+next"));
    assert!(patch.contains("-base"));
    let path = fixture.root.join("selected.patch");
    repo.export_commit_patch(&head, &path).unwrap();
    assert_eq!(fs::read_to_string(path).unwrap(), patch);
    assert!(repo.commit_patch("--all").is_err());
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), head);
    assert_eq!(fixture.git(&["write-tree"]), index);
}

#[test]
fn compare_with_local_accepts_an_immutable_commit_without_a_branch_reference() {
    let fixture = Fixture::new();
    let head = fixture.git(&["rev-parse", "HEAD"]);
    fs::write(fixture.repo.join("file.txt"), "local\n").unwrap();
    let branch = rustgit_client::navigation::Branch {
        reference: head.clone(),
        name: head[..8].into(),
        id: head,
        local: false,
        tag: false,
        current: false,
        upstream: String::new(),
        ahead: 0,
        behind: 0,
    };
    let compared = fixture.client().compare_working_tree(&branch).unwrap();
    assert_eq!(compared.changes.len(), 1);
    assert_eq!(
        compared.changes[0].path(false),
        std::path::Path::new("file.txt")
    );
}
