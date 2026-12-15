use rustgit_client::{
    git::{Change, Repository},
    shelf::State,
};
use std::{
    fs,
    path::PathBuf,
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let fixture = Self(std::env::temp_dir().join(format!(
                "rustgit-shelf-{}-{}-{}",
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
            vec!["config", "user.name", "Shelf Test"],
            vec!["config", "user.email", "shelf@example.invalid"],
            vec!["config", "core.autocrlf", "false"],
            vec!["config", "commit.gpgsign", "false"],
        ] {
            fixture.git(&args);
        }
        fixture.write("file.txt", b"base\n");
        fixture.write("other.txt", b"other base\n");
        fixture.git(&["add", "."]);
        fixture.git(&["commit", "-m", "Base"]);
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
    fn write(&self, path: &str, bytes: &[u8]) {
        let path = self.0.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
    fn repo(&self) -> Repository {
        Repository::open(&self.0).unwrap()
    }
    fn selected(&self, path: &str) -> Vec<Change> {
        self.repo()
            .changes()
            .unwrap()
            .into_iter()
            .filter(|change| change.path == std::path::Path::new(path))
            .collect()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn selected_shelf_keeps_unrelated_staged_and_working_data_and_stashes() {
    let f = Fixture::new();
    let repo = f.repo();
    f.write("file.txt", b"selected staged\n");
    f.write("other.txt", b"unrelated staged\n");
    f.git(&["add", "."]);
    f.write("file.txt", b"selected working\n");
    f.write("other.txt", b"unrelated working\n");
    f.write("untracked.txt", b"untracked\n");
    let head = f.git(&["rev-parse", "HEAD"]);
    let other_index = f.git(&["rev-parse", ":other.txt"]);
    let shelf = repo
        .shelve_changes(&f.selected("file.txt"), "Відкладені зміни")
        .unwrap();
    assert_eq!(shelf.message, "Відкладені зміни");
    assert_eq!(shelf.state, State::Active);
    assert_eq!(
        f.git(&["show", &format!("{}:file.txt", shelf.oid)]),
        "selected working"
    );
    assert_eq!(
        f.git(&["show", &format!("{}^2:file.txt", shelf.oid)]),
        "selected staged"
    );
    assert_eq!(f.git(&["show", ":file.txt"]), "base");
    assert_eq!(fs::read(f.0.join("file.txt")).unwrap(), b"base\n");
    assert_eq!(f.git(&["rev-parse", ":other.txt"]), other_index);
    assert_eq!(
        fs::read(f.0.join("other.txt")).unwrap(),
        b"unrelated working\n"
    );
    assert_eq!(fs::read(f.0.join("untracked.txt")).unwrap(), b"untracked\n");
    assert_eq!(f.git(&["rev-parse", "HEAD"]), head);
    assert!(repo.stashes().unwrap().is_empty());
    assert_eq!(repo.history_revisions().unwrap(), vec![head]);
    repo.apply_shelf(&shelf, true).unwrap();
    assert_eq!(
        fs::read(f.0.join("file.txt")).unwrap(),
        b"selected working\n"
    );
    assert_eq!(repo.shelves().unwrap()[0].state, State::Applied);
    assert_eq!(f.git(&["rev-parse", ":other.txt"]), other_index);
    assert_eq!(
        fs::read(f.0.join("other.txt")).unwrap(),
        b"unrelated working\n"
    );
}

#[test]
fn shelf_preserves_binary_rename_deletion_and_literal_untracked_addition() {
    let f = Fixture::new();
    f.git(&["mv", "file.txt", "перейменовано [1].txt"]);
    f.git(&["rm", "other.txt"]);
    let binary: Vec<_> = (0..3 * 1024 * 1024).map(|i| (i % 251) as u8).collect();
    f.write("-новий [1].bin", &binary);
    let repo = f.repo();
    let shelf = repo
        .shelve_changes(&repo.changes().unwrap(), "Binary and paths")
        .unwrap();
    assert!(repo.changes().unwrap().is_empty());
    assert!(f.0.join("file.txt").exists());
    assert!(f.0.join("other.txt").exists());
    assert!(!f.0.join("перейменовано [1].txt").exists());
    assert!(!f.0.join("-новий [1].bin").exists());
    assert!(!repo.stash_files(&shelf.oid).unwrap().is_empty());
    repo.apply_shelf(&shelf, false).unwrap();
    assert!(!f.0.join("file.txt").exists());
    assert!(!f.0.join("other.txt").exists());
    assert_eq!(
        fs::read(f.0.join("перейменовано [1].txt")).unwrap(),
        b"base\n"
    );
    assert_eq!(fs::read(f.0.join("-новий [1].bin")).unwrap(), binary);
    assert_eq!(repo.shelves().unwrap()[0].state, State::Active);
}

#[test]
fn shelf_lifecycle_keeps_objects_through_gc_and_rejects_stale_actions() {
    let f = Fixture::new();
    f.write("file.txt", b"saved\n");
    let repo = f.repo();
    let shelf = repo
        .shelve_changes(&f.selected("file.txt"), "Saved")
        .unwrap();
    repo.delete_shelf(&shelf).unwrap();
    assert!(repo.delete_shelf(&shelf).is_err());
    assert!(repo.apply_shelf(&shelf, false).is_err());
    let deleted = repo.shelves().unwrap().remove(0);
    assert_eq!(deleted.state, State::Deleted);
    assert!(repo.apply_shelf(&deleted, false).is_err());
    f.git(&["gc", "--prune=now"]);
    repo.restore_shelf(&deleted).unwrap();
    let shelf = repo.shelves().unwrap().remove(0);
    repo.apply_shelf(&shelf, true).unwrap();
    let applied = repo.shelves().unwrap().remove(0);
    repo.delete_shelf(&applied).unwrap();
    let deleted = repo.shelves().unwrap().remove(0);
    assert_eq!(deleted.state, State::DeletedApplied);
    repo.restore_shelf(&deleted).unwrap();
    assert_eq!(repo.shelves().unwrap()[0].state, State::Applied);
    assert_eq!(fs::read(f.0.join("file.txt")).unwrap(), b"saved\n");
}

#[test]
fn conflicting_unshelve_keeps_shelf_and_local_content_for_recovery() {
    let f = Fixture::new();
    f.write("file.txt", b"shelved\n");
    let repo = f.repo();
    let shelf = repo
        .shelve_changes(&f.selected("file.txt"), "Conflict")
        .unwrap();
    f.write("file.txt", b"committed after shelf\n");
    f.git(&["add", "."]);
    f.git(&["commit", "-m", "Later"]);
    assert!(repo.apply_shelf(&shelf, true).is_err());
    assert_eq!(repo.shelves().unwrap()[0].state, State::Active);
    assert!(repo.changes().unwrap().iter().any(Change::conflicted));
    let file = fs::read_to_string(f.0.join("file.txt")).unwrap();
    assert!(file.contains("committed after shelf"));
    assert!(file.contains("shelved"));
    assert!(
        repo.shelve_changes(&repo.changes().unwrap(), "Conflict again")
            .is_err()
    );
}

#[test]
fn invalid_selection_and_unsafe_paths_do_not_change_files_or_index() {
    let f = Fixture::new();
    f.write("file.txt", b"local\n");
    let repo = f.repo();
    let index = fs::read(f.0.join(".git/index")).unwrap();
    assert!(repo.shelve_changes(&[], "Empty").is_err());
    let mut selected = f.selected("file.txt");
    selected[0].path = PathBuf::from("../escape.txt");
    assert!(repo.shelve_changes(&selected, "Escape").is_err());
    assert!(
        repo.shelve_changes(&f.selected("file.txt"), "bad\0name")
            .is_err()
    );
    assert!(repo.shelves().unwrap().is_empty());
    assert_eq!(fs::read(f.0.join(".git/index")).unwrap(), index);
    assert_eq!(fs::read(f.0.join("file.txt")).unwrap(), b"local\n");
}

#[test]
fn selected_staged_addition_deleted_in_worktree_remains_in_saved_index() {
    let f = Fixture::new();
    f.write("new.txt", b"staged addition\n");
    f.git(&["add", "new.txt"]);
    fs::remove_file(f.0.join("new.txt")).unwrap();
    let repo = f.repo();
    let shelf = repo
        .shelve_changes(&f.selected("new.txt"), "Staged only")
        .unwrap();
    assert!(repo.changes().unwrap().is_empty());
    assert_eq!(
        f.git(&["show", &format!("{}^2:new.txt", shelf.oid)]),
        "staged addition"
    );
    assert!(
        repo.stash_files(&shelf.oid)
            .unwrap()
            .contains(&PathBuf::from("new.txt"))
    );
    assert!(
        repo.shelf_diff(&shelf, std::path::Path::new("new.txt"))
            .unwrap()
            .text
            .contains("staged addition")
    );
}

#[test]
fn rename_keeps_saved_content_timestamp_and_identity_and_rejects_old_revision() {
    let f = Fixture::new();
    f.write("file.txt", b"shelved\n");
    let repo = f.repo();
    let shelf = repo
        .shelve_changes(&f.selected("file.txt"), "Original")
        .unwrap();
    repo.rename_shelf(&shelf, "Перейменований shelf").unwrap();
    assert!(repo.delete_shelf(&shelf).is_err());
    let renamed = repo.shelves().unwrap().remove(0);
    assert_eq!(renamed.id, shelf.id);
    assert_eq!(renamed.timestamp, shelf.timestamp);
    assert_eq!(renamed.message, "Перейменований shelf");
    assert_eq!(
        f.git(&["rev-parse", &format!("{}^{{tree}}", renamed.oid)]),
        f.git(&["rev-parse", &format!("{}^{{tree}}", shelf.oid)])
    );
    repo.apply_shelf(&renamed, false).unwrap();
    assert_eq!(fs::read(f.0.join("file.txt")).unwrap(), b"shelved\n");
}

#[test]
fn rollback_failure_keeps_a_durable_shelf_and_working_files() {
    let f = Fixture::new();
    f.write("file.txt", b"local\n");
    let repo = f.repo();
    let selected = f.selected("file.txt");
    fs::write(f.0.join(".git/index.lock"), b"test lock").unwrap();
    let error = repo.shelve_changes(&selected, "Recovery").unwrap_err();
    assert!(error.to_string().contains("remain in shelf"));
    assert_eq!(fs::read(f.0.join("file.txt")).unwrap(), b"local\n");
    let shelf = repo.shelves().unwrap().remove(0);
    assert_eq!(
        f.git(&["show", &format!("{}:file.txt", shelf.oid)]),
        "local"
    );
    fs::remove_file(f.0.join(".git/index.lock")).unwrap();
    assert_eq!(repo.shelves().unwrap()[0].state, State::Active);
}
