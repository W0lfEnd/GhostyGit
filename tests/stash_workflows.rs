use rustgit_client::{
    git::Repository,
    stash::{CreateOptions, Removal},
    worker::{Request, Worker},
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
        let f = Self(std::env::temp_dir().join(format!(
                "rustgit-stash-{}-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            )));
        fs::create_dir(&f.0).unwrap();
        for args in [
            vec!["init", "--initial-branch=main"],
            vec!["config", "user.name", "Stash Test"],
            vec!["config", "user.email", "stash@example.invalid"],
            vec!["config", "core.autocrlf", "false"],
            vec!["config", "commit.gpgsign", "false"],
        ] {
            f.git(&args);
        }
        f.write("file.txt", b"base\n");
        f.write(".gitignore", b"ignored.txt\n");
        f.git(&["add", "."]);
        f.git(&["commit", "-m", "Base"]);
        f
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
        fs::write(self.0.join(path), bytes).unwrap();
    }
    fn repo(&self) -> Repository {
        Repository::open(&self.0).unwrap()
    }
    fn save(&self, name: &str) -> rustgit_client::stash::Stash {
        self.write("file.txt", format!("{name}\n").as_bytes());
        self.repo()
            .create_stash(&CreateOptions {
                message: name.into(),
                ..Default::default()
            })
            .unwrap()
            .0
            .unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn stash_creation_preserves_both_versions_head_untracked_and_ignored_by_default() {
    let f = Fixture::new();
    let head = f.git(&["rev-parse", "HEAD"]);
    f.write("file.txt", b"staged\n");
    f.git(&["add", "file.txt"]);
    f.write("file.txt", b"working\n");
    f.write("новий [1].txt", b"untracked\n");
    f.write("ignored.txt", b"ignored\n");
    let repo = f.repo();
    let stash = repo
        .create_stash(&CreateOptions {
            message: "  Ї --message  ".into(),
            ..Default::default()
        })
        .unwrap()
        .0
        .unwrap();
    assert!(stash.message.ends_with("Ї --message"));
    assert_eq!(
        f.git(&["show", &format!("{}:file.txt", stash.id)]),
        "working"
    );
    assert_eq!(
        f.git(&["show", &format!("{}^2:file.txt", stash.id)]),
        "staged"
    );
    assert_eq!(f.git(&["rev-parse", "HEAD"]), head);
    assert_eq!(f.git(&["show", ":file.txt"]), "base");
    assert_eq!(fs::read(f.0.join("file.txt")).unwrap(), b"base\n");
    assert_eq!(fs::read(f.0.join("новий [1].txt")).unwrap(), b"untracked\n");
    assert_eq!(fs::read(f.0.join("ignored.txt")).unwrap(), b"ignored\n");
    repo.restore_stash_entry(&stash, false, true).unwrap();
    assert_eq!(f.git(&["show", ":file.txt"]), "staged");
    assert_eq!(fs::read(f.0.join("file.txt")).unwrap(), b"working\n");
}

#[test]
fn keep_index_and_include_untracked_follow_git_options_and_keep_ignored_files() {
    let f = Fixture::new();
    f.write("file.txt", b"staged\n");
    f.git(&["add", "file.txt"]);
    let staged = f.git(&["write-tree"]);
    f.write("file.txt", b"working\n");
    f.write("-new [1].bin", &[0, 1, 2, 0, 255]);
    f.write("ignored.txt", b"ignored\n");
    let stash = f
        .repo()
        .create_stash(&CreateOptions {
            message: "Keep index".into(),
            keep_index: true,
            include_untracked: true,
        })
        .unwrap()
        .0
        .unwrap();
    assert_eq!(f.git(&["write-tree"]), staged);
    assert_eq!(fs::read(f.0.join("file.txt")).unwrap(), b"staged\n");
    assert!(!f.0.join("-new [1].bin").exists());
    assert_eq!(fs::read(f.0.join("ignored.txt")).unwrap(), b"ignored\n");
    assert_eq!(
        f.git(&["show", &format!("{}:file.txt", stash.id)]),
        "working"
    );
    assert!(
        f.repo()
            .stash_files(&stash.id)
            .unwrap()
            .contains(&PathBuf::from("-new [1].bin"))
    );
}

#[test]
fn no_changes_and_untracked_only_do_not_create_an_unrequested_stash() {
    let f = Fixture::new();
    let repo = f.repo();
    assert!(
        repo.create_stash(&CreateOptions::default())
            .unwrap()
            .0
            .is_none()
    );
    f.write("new.txt", b"new\n");
    assert!(
        repo.create_stash(&CreateOptions::default())
            .unwrap()
            .0
            .is_none()
    );
    assert!(repo.stashes().unwrap().is_empty());
    let stash = repo
        .create_stash(&CreateOptions {
            include_untracked: true,
            ..Default::default()
        })
        .unwrap()
        .0
        .unwrap();
    assert!(!f.0.join("new.txt").exists());
    repo.restore_stash_entry(&stash, true, false).unwrap();
    assert_eq!(fs::read(f.0.join("new.txt")).unwrap(), b"new\n");
    assert!(repo.stashes().unwrap().is_empty());
}

#[test]
fn drop_removes_the_selected_reflog_entry_when_two_entries_share_the_same_object() {
    let f = Fixture::new();
    let stash = f.save("Original");
    f.save("Middle");
    f.git(&["stash", "store", "-m", "Second entry", &stash.id]);
    let repo = f.repo();
    let entries = repo.stashes().unwrap();
    assert_eq!(entries[0].id, entries[2].id);
    let plan = Removal::new(repo.root.clone(), entries.clone(), Some(entries[2].clone())).unwrap();
    let index = fs::read(f.0.join(".git/index")).unwrap();
    repo.remove_stashes(&plan).unwrap();
    let remaining = repo.stashes().unwrap();
    assert_eq!(remaining.len(), 2);
    assert_eq!(remaining[0].message, "Second entry");
    assert_eq!(fs::read(f.0.join(".git/index")).unwrap(), index);
    assert_eq!(fs::read(f.0.join("file.txt")).unwrap(), b"base\n");
}

#[test]
fn stale_drop_and_clear_confirmations_keep_new_stashes_and_local_data() {
    let f = Fixture::new();
    f.save("First");
    let repo = f.repo();
    let entries = repo.stashes().unwrap();
    let drop = Removal::new(repo.root.clone(), entries.clone(), Some(entries[0].clone())).unwrap();
    let clear = Removal::new(repo.root.clone(), entries, None).unwrap();
    f.save("Second");
    f.write("file.txt", b"local after prompt\n");
    let index = fs::read(f.0.join(".git/index")).unwrap();
    assert!(repo.remove_stashes(&drop).is_err());
    assert!(repo.remove_stashes(&clear).is_err());
    assert_eq!(repo.stashes().unwrap().len(), 2);
    assert_eq!(fs::read(f.0.join(".git/index")).unwrap(), index);
    assert_eq!(
        fs::read(f.0.join("file.txt")).unwrap(),
        b"local after prompt\n"
    );
}

#[test]
fn clear_removes_all_stash_refs_and_reflogs_and_keeps_current_work() {
    let f = Fixture::new();
    f.save("First");
    f.save("Second");
    f.write("file.txt", b"current work\n");
    let repo = f.repo();
    let plan = Removal::new(repo.root.clone(), repo.stashes().unwrap(), None).unwrap();
    let head = f.git(&["rev-parse", "HEAD"]);
    repo.remove_stashes(&plan).unwrap();
    assert!(repo.stashes().unwrap().is_empty());
    assert!(!f.0.join(".git/refs/stash").exists());
    assert!(!f.0.join(".git/logs/refs/stash").exists());
    assert_eq!(f.git(&["rev-parse", "HEAD"]), head);
    assert_eq!(fs::read(f.0.join("file.txt")).unwrap(), b"current work\n");
}

#[test]
fn removal_rejects_other_repositories_and_invalid_or_missing_entries() {
    let f = Fixture::new();
    let other = Fixture::new();
    let entry = f.save("First");
    let repo = f.repo();
    let entries = repo.stashes().unwrap();
    let removal = Removal::new(repo.root.clone(), entries.clone(), None).unwrap();
    assert!(other.repo().remove_stashes(&removal).is_err());
    assert!(Removal::new(repo.root.clone(), Vec::new(), None).is_err());
    let mut invalid = entry.clone();
    invalid.selector = "refs/heads/main".into();
    assert!(Removal::new(repo.root.clone(), vec![invalid], None).is_err());
    let mut missing = entry;
    missing.message = "Wrong entry".into();
    assert!(Removal::new(repo.root.clone(), entries, Some(missing)).is_err());
    assert_eq!(repo.stashes().unwrap().len(), 1);
}

#[test]
fn pop_restores_content_and_removes_the_selected_duplicate_entry() {
    let f = Fixture::new();
    let original = f.save("Saved working content");
    f.save("Middle");
    f.git(&["stash", "store", "-m", "Keep this duplicate", &original.id]);
    let repo = f.repo();
    let entries = repo.stashes().unwrap();
    repo.restore_stash_entry(&entries[2], true, false).unwrap();
    assert_eq!(
        fs::read(f.0.join("file.txt")).unwrap(),
        b"Saved working content\n"
    );
    assert_eq!(repo.stashes().unwrap().len(), 2);
    assert_eq!(repo.stashes().unwrap()[0].message, "Keep this duplicate");
}

#[test]
fn stale_selected_entry_refuses_apply_before_changing_the_worktree() {
    let f = Fixture::new();
    let entry = f.save("First");
    f.save("Second");
    let repo = f.repo();
    assert!(repo.restore_stash_entry(&entry, false, false).is_err());
    assert_eq!(fs::read(f.0.join("file.txt")).unwrap(), b"base\n");
    assert_eq!(repo.stashes().unwrap().len(), 2);
}

#[test]
fn removing_a_saved_update_removes_its_recovery_record_without_affecting_other_stashes() {
    let f = Fixture::new();
    let saved = f.save("Saved update");
    let user = f.save("User stash");
    let state = format!(
        "[{{\"id\":\"{}\",\"branch\":\"main\",\"phase\":\"Ready\"}}]",
        saved.id
    );
    f.write(".git/rustgit-saved-updates.json", state.as_bytes());
    let repo = f.repo();
    let entries = repo.stashes().unwrap();
    repo.remove_stashes(
        &Removal::new(repo.root.clone(), entries.clone(), Some(entries[1].clone())).unwrap(),
    )
    .unwrap();
    assert!(repo.saved_updates().unwrap().is_empty());
    assert_eq!(repo.stashes().unwrap()[0].id, user.id);
}

#[test]
fn create_rejects_a_changed_branch_through_the_worker_and_invalid_messages() {
    let f = Fixture::new();
    f.write("file.txt", b"local\n");
    let repo = f.repo();
    let (worker, events) = Worker::new();
    assert!(worker.submit(
        1,
        Some(repo.clone()),
        Request::CreateStash(CreateOptions::default(), "another branch".into())
    ));
    assert!(events.recv_blocking().unwrap().result.is_err());
    assert!(
        repo.create_stash(&CreateOptions {
            message: "bad\0message".into(),
            ..Default::default()
        })
        .is_err()
    );
    assert!(repo.stashes().unwrap().is_empty());
    assert_eq!(fs::read(f.0.join("file.txt")).unwrap(), b"local\n");
}
