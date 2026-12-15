use rustgit_client::{
    commit_selection::FileChange,
    diff::{Document, RowKind},
    git::Repository,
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
        let root = std::env::temp_dir().join(format!(
            "rustgit-selection-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let result = Self(root);
        for args in [
            vec!["init", "--initial-branch=main"],
            vec!["config", "user.name", "Selection Test"],
            vec!["config", "user.email", "selection@example.invalid"],
            vec!["config", "commit.gpgsign", "false"],
            vec!["config", "core.autocrlf", "false"],
        ] {
            result.git(&args);
        }
        fs::write(result.0.join("old.txt"), "base\n").unwrap();
        result.commit("Base");
        result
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
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().into()
    }
    fn commit(&self, message: &str) -> String {
        self.git(&["add", "--all"]);
        self.git(&["commit", "--allow-empty", "-m", message]);
        self.git(&["rev-parse", "HEAD"])
    }
    fn repo(&self) -> Repository {
        Repository::open(&self.0).unwrap()
    }
    fn selected(&self, ids: &[String]) -> Vec<FileChange> {
        self.repo().selected_commit_changes(ids).unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn selected_gaps_compound_rename_and_content_without_including_unselected_files() {
    let fixture = Fixture::new();
    fixture.git(&["mv", "old.txt", "renamed ї.txt"]);
    let first = fixture.commit("Rename");
    fs::write(fixture.0.join("unselected.txt"), "unselected\n").unwrap();
    fixture.commit("Not selected");
    fs::write(fixture.0.join("renamed ї.txt"), "latest\n").unwrap();
    let last = fixture.commit("Edit");
    let changes = fixture.selected(&[first, last]);
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].kind(), b'R');
    assert_eq!(
        changes[0].before.as_ref().unwrap().path,
        PathBuf::from("old.txt")
    );
    assert_eq!(changes[0].path(), std::path::Path::new("renamed ї.txt"));
    let diff = fixture.repo().selected_change_diff(&changes[0]).unwrap();
    assert!(diff.text.contains("-base"));
    assert!(diff.text.contains("+latest"));
    assert!(!diff.text.contains("unselected"));
    let document = Document::parse(diff.text, diff.truncated);
    assert!(document.rows().any(|row| row.kind == RowKind::Changed));
}

#[test]
fn rename_chains_keep_the_original_path_and_identical_contents_remain_visible() {
    let fixture = Fixture::new();
    fixture.git(&["mv", "old.txt", "middle.txt"]);
    let first = fixture.commit("First rename");
    fixture.git(&["mv", "middle.txt", "last.txt"]);
    let second = fixture.commit("Second rename");
    let changes = fixture.selected(&[first, second]);
    assert_eq!(changes.len(), 1);
    assert_eq!(
        changes[0].before.as_ref().unwrap().path,
        PathBuf::from("old.txt")
    );
    assert_eq!(
        changes[0].after.as_ref().unwrap().path,
        PathBuf::from("last.txt")
    );
    let diff = fixture.repo().selected_change_diff(&changes[0]).unwrap();
    let document = Document::parse(diff.text, diff.truncated);
    assert_eq!(document.row_count(), 1);
    assert!(document.changes.is_empty());
    assert_eq!(
        document.line(document.row(0).after.as_ref().unwrap()),
        "base"
    );
}

#[test]
fn add_then_delete_disappears_but_delete_then_add_keeps_both_source_changes() {
    let fixture = Fixture::new();
    fs::write(fixture.0.join("temporary.txt"), "temporary\n").unwrap();
    let add = fixture.commit("Add temporary");
    fs::remove_file(fixture.0.join("temporary.txt")).unwrap();
    let delete = fixture.commit("Delete temporary");
    assert!(fixture.selected(&[add, delete]).is_empty());
    fs::remove_file(fixture.0.join("old.txt")).unwrap();
    let delete = fixture.commit("Delete original");
    fs::write(fixture.0.join("old.txt"), "replacement\n").unwrap();
    let add = fixture.commit("Replacement");
    let changes = fixture.selected(&[delete, add]);
    assert_eq!(changes.len(), 2);
    assert_eq!(changes[0].kind(), b'A');
    assert_eq!(changes[1].kind(), b'D');
    assert_eq!(changes[0].path(), changes[1].path());
    assert!(
        fixture
            .repo()
            .selected_change_diff(&changes[0])
            .unwrap()
            .text
            .contains("+replacement")
    );
    assert!(
        fixture
            .repo()
            .selected_change_diff(&changes[1])
            .unwrap()
            .text
            .contains("-base")
    );
}

#[test]
fn root_merge_binary_and_gitlink_changes_use_their_actual_content_objects() {
    let fixture = Fixture::new();
    let base = fixture.git(&["rev-parse", "HEAD"]);
    let root = fixture.selected(std::slice::from_ref(&base));
    assert_eq!(root.len(), 1);
    assert_eq!(root[0].kind(), b'A');
    fs::write(fixture.0.join("binary.bin"), [0, 1, 2, 3]).unwrap();
    let binary = fixture.commit("Binary");
    let changes = fixture.selected(&[binary]);
    let diff = fixture.repo().selected_change_diff(&changes[0]).unwrap();
    assert!(Document::parse(diff.text, diff.truncated).binary);
    fixture.git(&["mv", "binary.bin", "renamed.bin"]);
    let renamed = fixture.commit("Rename binary");
    let change = fixture.selected(&[renamed]).remove(0);
    let diff = fixture.repo().selected_change_diff(&change).unwrap();
    assert!(diff.text.starts_with("Binary files are identical"));
    fixture.git(&[
        "update-index",
        "--add",
        "--cacheinfo",
        &format!("160000,{base},submodule"),
    ]);
    fixture.git(&["commit", "-m", "Gitlink"]);
    let link = fixture.git(&["rev-parse", "HEAD"]);
    let changes = fixture.selected(&[link]);
    assert_eq!(changes[0].after.as_ref().unwrap().mode, 0o160000);
    assert!(
        fixture
            .repo()
            .selected_change_diff(&changes[0])
            .unwrap()
            .text
            .contains(&format!("+Subproject commit {base}"))
    );
    fixture.git(&["rm", "--cached", "submodule"]);
    fixture.commit("Remove test gitlink");
    fixture.git(&["switch", "-c", "side"]);
    fs::write(fixture.0.join("side.txt"), "side\n").unwrap();
    fixture.commit("Side");
    fixture.git(&["switch", "main"]);
    fixture.git(&["merge", "--no-ff", "side", "-m", "Merge"]);
    let changes = fixture.selected(&[fixture.git(&["rev-parse", "HEAD"])]);
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].path(), std::path::Path::new("side.txt"));
}

#[test]
fn selected_diffs_preserve_git_objects_dirty_files_and_index_and_ignore_external_diff() {
    let fixture = Fixture::new();
    fs::write(fixture.0.join("old.txt"), "committed\n").unwrap();
    let id = fixture.commit("Edit");
    fs::write(fixture.0.join("old.txt"), "staged\n").unwrap();
    fixture.git(&["add", "old.txt"]);
    fs::write(fixture.0.join("old.txt"), "working\n").unwrap();
    fixture.git(&["config", "diff.external", "invalid-external-diff-command"]);
    let index = fixture.git(&["write-tree"]);
    let objects = fixture.git(&["count-objects", "-v"]);
    let head = fixture.git(&["rev-parse", "HEAD"]);
    let changes = fixture.selected(&[id]);
    let diff = fixture.repo().selected_change_diff(&changes[0]).unwrap();
    assert!(diff.text.contains("-base"));
    assert!(diff.text.contains("+committed"));
    assert_eq!(fixture.git(&["write-tree"]), index);
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), head);
    assert_eq!(
        fs::read_to_string(fixture.0.join("old.txt")).unwrap(),
        "working\n"
    );
    assert_eq!(fixture.git(&["count-objects", "-v"]), objects);
    assert!(
        fixture
            .repo()
            .selected_commit_changes(&["--all".into()])
            .is_err()
    );
    assert!(
        fixture
            .repo()
            .selected_commit_changes(&["f".repeat(40)])
            .is_err()
    );
    let cancellation = rustgit_client::cancellation::Cancellation::new();
    cancellation.cancel();
    let repo = fixture.repo();
    assert!(
        cancellation
            .run(|| repo.selected_commit_changes(&[head]))
            .is_err()
    );
}

#[test]
fn a_large_selected_addition_has_an_explicit_bounded_preview() {
    let fixture = Fixture::new();
    fs::write(fixture.0.join("large.txt"), "large line\n".repeat(250_000)).unwrap();
    let id = fixture.commit("Large file");
    let change = fixture.selected(&[id]).remove(0);
    let diff = fixture.repo().selected_change_diff(&change).unwrap();
    assert!(diff.truncated);
    assert!(diff.text.len() <= rustgit_client::git::DIFF_LIMIT);
    assert!(diff.text.contains("+large line"));
}
