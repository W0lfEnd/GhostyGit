use rustgit_client::git::Repository;
use std::{
    fs,
    path::PathBuf,
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

static NEXT: AtomicU64 = AtomicU64::new(0);

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let fixture = Self(std::env::temp_dir().join(format!(
                "rustgit-rollback-{}-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            )));
        fs::create_dir(&fixture.0).unwrap();
        for args in [
            vec!["init", "--initial-branch=main"],
            vec!["config", "user.name", "Rollback Test"],
            vec!["config", "user.email", "rollback@example.invalid"],
            vec!["config", "core.autocrlf", "false"],
            vec!["config", "commit.gpgsign", "false"],
        ] {
            fixture.git(&args);
        }
        fixture
    }
    fn git(&self, args: &[&str]) -> String {
        let output = Command::new("git")
            .arg("-C")
            .arg(&self.0)
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().into()
    }
    fn write(&self, path: &str, content: &str) {
        fs::write(self.0.join(path), content).unwrap();
    }
    fn read(&self, path: &str) -> String {
        fs::read_to_string(self.0.join(path)).unwrap()
    }
    fn commit(&self) {
        self.git(&["add", "."]);
        self.git(&["commit", "-m", "Base"]);
    }
    fn repo(&self) -> Repository {
        Repository::open(&self.0).unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn rollback_restores_selected_index_and_worktree_without_touching_other_edits_or_head() {
    let fixture = Fixture::new();
    fixture.write("selected", "base\n");
    fixture.write("other", "other base\n");
    fixture.commit();
    fixture.write("selected", "staged\n");
    fixture.write("other", "other staged\n");
    fixture.git(&["add", "."]);
    fixture.write("selected", "working\n");
    fixture.write("other", "other working\n");
    fixture.write("untracked", "keep\n");
    let head = fixture.git(&["rev-parse", "HEAD"]);
    let other_index = fixture.git(&["rev-parse", ":other"]);
    let repo = fixture.repo();
    let selected = repo
        .changes()
        .unwrap()
        .into_iter()
        .find(|c| c.path == std::path::Path::new("selected"))
        .unwrap();
    let prepared = repo.prepare_rollback(&[selected]).unwrap();
    assert_eq!(prepared.entries.len(), 2);
    fixture.write("other", "new unrelated edit\n");
    repo.apply_rollback(&prepared, &prepared.included, false)
        .unwrap();
    assert_eq!(fixture.read("selected"), "base\n");
    assert_eq!(fixture.git(&["show", ":selected"]), "base");
    assert_eq!(fixture.read("other"), "new unrelated edit\n");
    assert_eq!(fixture.git(&["rev-parse", ":other"]), other_index);
    assert_eq!(fixture.read("untracked"), "keep\n");
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), head);
}

#[test]
fn rollback_new_files_keeps_local_copies_by_default_and_deletes_only_chosen_additions() {
    let fixture = Fixture::new();
    fixture.write("keep", "keep\n");
    fixture.write("remove", "remove\n");
    fixture.git(&["add", "."]);
    let repo = fixture.repo();
    let prepared = repo.prepare_rollback(&repo.changes().unwrap()).unwrap();
    assert!(prepared.entries.iter().all(|entry| entry.added));
    let keep = prepared
        .entries
        .iter()
        .position(|entry| entry.change.path == std::path::Path::new("keep"))
        .unwrap();
    repo.apply_rollback(&prepared, &[keep], false).unwrap();
    assert_eq!(fixture.read("keep"), "keep\n");
    assert_eq!(fixture.git(&["ls-files"]), "remove");
    let remaining = repo
        .changes()
        .unwrap()
        .into_iter()
        .filter(|c| !c.untracked())
        .collect::<Vec<_>>();
    let prepared = repo.prepare_rollback(&remaining).unwrap();
    repo.apply_rollback(&prepared, &prepared.included, true)
        .unwrap();
    assert!(!fixture.0.join("remove").exists());
    assert_eq!(fixture.read("keep"), "keep\n");
    assert!(fixture.git(&["ls-files"]).is_empty());
}

#[test]
fn rollback_rename_restores_original_and_removes_destination_but_keeps_unrelated_file() {
    let fixture = Fixture::new();
    fixture.write("before", "original\n");
    fixture.commit();
    fixture.git(&["mv", "before", "after"]);
    fixture.write("after", "modified rename\n");
    fixture.write("outside", "keep\n");
    let repo = fixture.repo();
    let selected = repo
        .changes()
        .unwrap()
        .into_iter()
        .filter(|c| !c.untracked())
        .collect::<Vec<_>>();
    let prepared = repo.prepare_rollback(&selected).unwrap();
    repo.apply_rollback(&prepared, &prepared.included, false)
        .unwrap();
    assert_eq!(fixture.read("before"), "original\n");
    assert!(!fixture.0.join("after").exists());
    assert_eq!(fixture.read("outside"), "keep\n");
    assert_eq!(fixture.git(&["ls-files"]), "before");
}

#[test]
fn rollback_refuses_stale_worktree_index_and_branch_before_any_write() {
    let fixture = Fixture::new();
    fixture.write("file", "base\n");
    fixture.commit();
    fixture.write("file", "initial\n");
    let repo = fixture.repo();
    for kind in ["working", "index", "branch"] {
        let changes = repo.changes().unwrap();
        let prepared = repo.prepare_rollback(&changes).unwrap();
        match kind {
            "working" => fixture.write("file", "changed\n"),
            "index" => {
                fixture.git(&["add", "file"]);
            }
            _ => {
                fixture.git(&["switch", "-c", "other"]);
            }
        }
        let content = fixture.read("file");
        let index = fs::read(fixture.0.join(".git/index")).unwrap();
        assert!(
            repo.apply_rollback(&prepared, &prepared.included, false)
                .is_err()
        );
        assert_eq!(fixture.read("file"), content);
        assert_eq!(fs::read(fixture.0.join(".git/index")).unwrap(), index);
    }
}

#[test]
fn rollback_restores_deleted_files_and_treats_pathspec_characters_literally() {
    let fixture = Fixture::new();
    fixture.write("[literal].txt", "literal\n");
    fixture.write("l.txt", "other\n");
    fixture.commit();
    fs::remove_file(fixture.0.join("[literal].txt")).unwrap();
    fixture.write("l.txt", "keep edit\n");
    let repo = fixture.repo();
    let selected = repo
        .changes()
        .unwrap()
        .into_iter()
        .filter(|c| c.path == std::path::Path::new("[literal].txt"))
        .collect::<Vec<_>>();
    let prepared = repo.prepare_rollback(&selected).unwrap();
    repo.apply_rollback(&prepared, &prepared.included, false)
        .unwrap();
    assert_eq!(fixture.read("[literal].txt"), "literal\n");
    assert_eq!(fixture.read("l.txt"), "keep edit\n");
}

#[test]
fn rollback_refuses_untracked_and_outdated_selections_and_empty_or_invalid_confirmation() {
    let fixture = Fixture::new();
    fixture.write("file", "base\n");
    fixture.commit();
    fixture.write("file", "edit\n");
    fixture.write("untracked", "keep\n");
    let repo = fixture.repo();
    let changes = repo.changes().unwrap();
    assert!(repo.prepare_rollback(&changes).is_err());
    let selected = changes
        .into_iter()
        .filter(|c| !c.untracked())
        .collect::<Vec<_>>();
    let prepared = repo.prepare_rollback(&selected).unwrap();
    assert!(repo.apply_rollback(&prepared, &[], true).is_err());
    assert!(repo.apply_rollback(&prepared, &[usize::MAX], true).is_err());
    fixture.git(&["add", "file"]);
    assert!(repo.prepare_rollback(&selected).is_err());
    assert_eq!(fixture.read("file"), "edit\n");
    assert_eq!(fixture.read("untracked"), "keep\n");
}

#[test]
fn rollback_restores_head_version_of_conflicted_file_and_clears_its_index_stages() {
    let fixture = Fixture::new();
    fixture.write("file", "base\n");
    fixture.commit();
    fixture.git(&["switch", "-c", "feature"]);
    fixture.write("file", "feature\n");
    fixture.commit();
    fixture.git(&["switch", "main"]);
    fixture.write("file", "main\n");
    fixture.commit();
    assert!(
        !Command::new("git")
            .arg("-C")
            .arg(&fixture.0)
            .args(["merge", "feature"])
            .output()
            .unwrap()
            .status
            .success()
    );
    let repo = fixture.repo();
    let prepared = repo.prepare_rollback(&repo.changes().unwrap()).unwrap();
    repo.apply_rollback(&prepared, &prepared.included, false)
        .unwrap();
    assert_eq!(fixture.read("file"), "main\n");
    assert!(fixture.git(&["ls-files", "--unmerged"]).is_empty());
    assert!(fixture.0.join(".git/MERGE_HEAD").exists());
}
