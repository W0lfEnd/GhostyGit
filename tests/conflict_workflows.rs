use rustgit_client::{
    conflict::Side,
    git::{DIFF_LIMIT, Repository},
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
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
            std::env::temp_dir().join(format!("rustgit-conflicts-{}-{nonce}", std::process::id()));
        fs::create_dir(&path).unwrap();
        let fixture = Self { path };
        for args in [
            vec!["init", "--initial-branch=main"],
            vec!["config", "user.name", "Conflict Test"],
            vec!["config", "user.email", "conflict@example.invalid"],
            vec!["config", "commit.gpgsign", "false"],
            vec!["config", "core.autocrlf", "false"],
        ] {
            fixture.git(&args);
        }
        fixture
    }
    fn output(&self, args: &[&str]) -> Output {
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
    fn write(&self, name: &str, value: impl AsRef<[u8]>) {
        fs::write(self.path.join(name), value).unwrap();
    }
    fn commit(&self, message: &str) {
        self.git(&["add", "."]);
        self.git(&["commit", "-m", message]);
    }
    fn repo(&self) -> Repository {
        Repository::open(&self.path).unwrap()
    }
    fn conflict(names: &[&str]) -> Self {
        let fixture = Self::new();
        for name in names {
            fixture.write(name, "base\n");
        }
        fixture.write("unrelated.txt", "base\n");
        fixture.commit("Base");
        fixture.git(&["switch", "-c", "feature"]);
        for name in names {
            fixture.write(name, "feature\n");
        }
        fixture.commit("Feature");
        fixture.git(&["switch", "main"]);
        for name in names {
            fixture.write(name, "main\n");
        }
        fixture.commit("Main");
        assert!(!fixture.output(&["merge", "feature"]).status.success());
        fixture
    }
    fn index(&self, path: &str) -> Vec<u8> {
        let output = self.output(&["show", &format!(":{path}")]);
        assert!(output.status.success());
        output.stdout
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[test]
fn accept_sides_preserves_unrelated_index_and_literal_unicode_paths() {
    let fixture = Fixture::conflict(&["[ї].txt", "other.txt"]);
    fixture.write("unrelated.txt", "staged\n");
    fixture.git(&["add", "unrelated.txt"]);
    fixture.write("unrelated.txt", "working\n");
    fixture.write("untracked.txt", "keep\n");
    let repo = fixture.repo();
    let conflicts = repo.conflicts().unwrap();
    assert_eq!(conflicts.len(), 2);
    for conflict in &conflicts {
        assert!(!conflict.reversed());
        let side = if conflict.path == Path::new("[ї].txt") {
            Side::Yours
        } else {
            Side::Theirs
        };
        repo.accept_conflict(conflict, side).unwrap();
    }
    assert_eq!(fixture.index("[ї].txt"), b"main\n");
    assert_eq!(fixture.index("other.txt"), b"feature\n");
    assert_eq!(fixture.index("unrelated.txt"), b"staged\n");
    assert_eq!(
        fs::read(fixture.path.join("unrelated.txt")).unwrap(),
        b"working\n"
    );
    assert_eq!(
        fs::read(fixture.path.join("untracked.txt")).unwrap(),
        b"keep\n"
    );
    assert!(repo.conflicts().unwrap().is_empty());
    assert!(repo.merge_in_progress().unwrap());
    fixture.git(&["commit", "-m", "Resolved merge"]);
    assert_eq!(
        fixture
            .git(&["rev-list", "--parents", "-1", "HEAD"])
            .split_whitespace()
            .count(),
        3
    );
}

#[test]
fn manual_merge_reads_all_versions_and_preserves_crlf_bom_and_missing_final_newline() {
    let fixture = Fixture::conflict(&["file.txt"]);
    let path = fixture.path.join("file.txt");
    let working = fs::read_to_string(&path).unwrap().replace('\n', "\r\n");
    fs::write(&path, format!("\u{feff}{working}")).unwrap();
    let repo = fixture.repo();
    let conflict = repo.conflicts().unwrap().remove(0);
    let file = repo.load_merge_file(&conflict).unwrap();
    assert_eq!(file.base, "base\n");
    assert_eq!(file.yours, "main\n");
    assert_eq!(file.theirs, "feature\n");
    assert!(file.result.starts_with('\u{feff}'));
    assert!(!file.result.contains('\r'));
    repo.save_merge_file(&file, "\u{feff}Результат\nобидві зміни")
        .unwrap();
    let expected = "\u{feff}Результат\r\nобидві зміни".as_bytes();
    assert_eq!(fs::read(path).unwrap(), expected);
    assert_eq!(fixture.index("file.txt"), expected);
    assert!(repo.conflicts().unwrap().is_empty());
}

#[test]
fn rebase_swaps_yours_and_theirs_and_does_not_continue_automatically() {
    let fixture = Fixture::conflict(&["file.txt"]);
    fixture.git(&["merge", "--abort"]);
    fixture.git(&["switch", "feature"]);
    assert!(!fixture.output(&["rebase", "main"]).status.success());
    let repo = fixture.repo();
    let conflict = repo.conflicts().unwrap().remove(0);
    assert!(conflict.reversed());
    let file = repo.load_merge_file(&conflict).unwrap();
    assert_eq!(file.yours, "feature\n");
    assert_eq!(file.theirs, "main\n");
    repo.accept_conflict(&conflict, Side::Yours).unwrap();
    assert_eq!(fixture.index("file.txt"), b"feature\n");
    assert!(fixture.path.join(".git/rebase-merge").is_dir());
}

#[test]
fn failed_stash_restore_uses_reverse_sides_after_restart() {
    let fixture = Fixture::new();
    fixture.write("file.txt", "base\n");
    fixture.commit("Base");
    fixture.write("file.txt", "saved local\n");
    fixture.git(&["stash", "push", "-m", "Local"]);
    let stash = fixture.git(&["rev-parse", "refs/stash"]);
    fixture.write("file.txt", "updated\n");
    fixture.commit("Update");
    assert!(fixture.repo().restore_stash(&stash, true, false).is_err());
    let repo = fixture.repo();
    let conflict = repo.conflicts().unwrap().remove(0);
    assert!(conflict.reversed());
    let file = repo.load_merge_file(&conflict).unwrap();
    assert_eq!(file.yours, "saved local\n");
    assert_eq!(file.theirs, "updated\n");
    repo.accept_conflict(&conflict, Side::Yours).unwrap();
    assert_eq!(fixture.index("file.txt"), b"saved local\n");
    assert_eq!(fixture.git(&["rev-parse", "refs/stash"]), stash);
}

#[test]
fn modify_delete_conflicts_accept_the_deleted_side() {
    let fixture = Fixture::new();
    fixture.write("file.txt", "base\n");
    fixture.commit("Base");
    fixture.git(&["switch", "-c", "feature"]);
    fixture.git(&["rm", "file.txt"]);
    fixture.commit("Delete");
    fixture.git(&["switch", "main"]);
    fixture.write("file.txt", "modified\n");
    fixture.commit("Modify");
    assert!(!fixture.output(&["merge", "feature"]).status.success());
    let repo = fixture.repo();
    let conflict = repo.conflicts().unwrap().remove(0);
    assert!(conflict.entry(Side::Theirs).is_none());
    repo.accept_conflict(&conflict, Side::Theirs).unwrap();
    assert!(!fixture.path.join("file.txt").exists());
    assert!(repo.conflicts().unwrap().is_empty());
    assert!(fixture.git(&["ls-files", "--", "file.txt"]).is_empty());
}

#[test]
fn add_add_without_base_uses_working_file_as_reference_base() {
    let fixture = Fixture::new();
    fixture.write("base.txt", "base\n");
    fixture.commit("Base");
    fixture.git(&["switch", "-c", "feature"]);
    fixture.write("added.txt", "feature\n");
    fixture.commit("Add feature");
    fixture.git(&["switch", "main"]);
    fixture.write("added.txt", "main\n");
    fixture.commit("Add main");
    assert!(!fixture.output(&["merge", "feature"]).status.success());
    let repo = fixture.repo();
    let conflict = repo.conflicts().unwrap().remove(0);
    assert!(conflict.base().is_none());
    let file = repo.load_merge_file(&conflict).unwrap();
    assert_eq!(file.base, file.result);
    repo.save_merge_file(&file, "both\n").unwrap();
    assert_eq!(fixture.index("added.txt"), b"both\n");
}

#[test]
fn binary_files_can_accept_a_side_without_text_decoding() {
    let fixture = Fixture::new();
    fixture.write("binary.dat", b"base\0\xff");
    fixture.commit("Base");
    fixture.git(&["switch", "-c", "feature"]);
    fixture.write("binary.dat", b"feature\0\xfe");
    fixture.commit("Feature");
    fixture.git(&["switch", "main"]);
    fixture.write("binary.dat", b"main\0\xfd");
    fixture.commit("Main");
    assert!(!fixture.output(&["merge", "feature"]).status.success());
    let repo = fixture.repo();
    let conflict = repo.conflicts().unwrap().remove(0);
    assert!(repo.load_merge_file(&conflict).is_err());
    repo.accept_conflict(&conflict, Side::Theirs).unwrap();
    assert_eq!(fixture.index("binary.dat"), b"feature\0\xfe");
    assert_eq!(
        fs::read(fixture.path.join("binary.dat")).unwrap(),
        b"feature\0\xfe"
    );
}

#[test]
fn text_merge_limit_does_not_truncate_or_prevent_accepting_large_files() {
    let fixture = Fixture::conflict(&["file.txt"]);
    let repo = fixture.repo();
    let conflict = repo.conflicts().unwrap().remove(0);
    fixture.write("file.txt", vec![b'x'; DIFF_LIMIT + 1]);
    let error = repo.load_merge_file(&conflict).err().unwrap().to_string();
    assert!(error.contains("2 MiB"), "{error}");
    assert_eq!(
        fs::metadata(fixture.path.join("file.txt")).unwrap().len(),
        DIFF_LIMIT as u64 + 1
    );
    repo.accept_conflict(&conflict, Side::Yours).unwrap();
    assert_eq!(fixture.index("file.txt"), b"main\n");
}

#[test]
fn external_working_edit_prevents_saving_a_stale_merge_result() {
    let fixture = Fixture::conflict(&["file.txt"]);
    let repo = fixture.repo();
    let conflict = repo.conflicts().unwrap().remove(0);
    let file = repo.load_merge_file(&conflict).unwrap();
    fixture.write("file.txt", "external edit\n");
    let index = fixture.git(&["ls-files", "--unmerged"]);
    assert!(
        repo.save_merge_file(&file, "stale\n")
            .unwrap_err()
            .to_string()
            .contains("working file changed")
    );
    assert_eq!(
        fs::read_to_string(fixture.path.join("file.txt")).unwrap(),
        "external edit\n"
    );
    assert_eq!(fixture.git(&["ls-files", "--unmerged"]), index);
}

#[test]
fn external_resolution_prevents_side_acceptance_and_manual_save() {
    let fixture = Fixture::conflict(&["file.txt"]);
    let repo = fixture.repo();
    let conflict = repo.conflicts().unwrap().remove(0);
    let file = repo.load_merge_file(&conflict).unwrap();
    fixture.write("file.txt", "external resolution\n");
    fixture.git(&["add", "file.txt"]);
    assert!(repo.accept_conflict(&conflict, Side::Theirs).is_err());
    assert!(repo.save_merge_file(&file, "stale\n").is_err());
    assert_eq!(fixture.index("file.txt"), b"external resolution\n");
    assert_eq!(
        fs::read(fixture.path.join("file.txt")).unwrap(),
        b"external resolution\n"
    );
}

#[test]
fn merge_result_staging_respects_git_attributes() {
    let fixture = Fixture::conflict(&["file.txt"]);
    fixture.write(".gitattributes", "file.txt text eol=crlf\n");
    fixture.git(&["add", ".gitattributes"]);
    let repo = fixture.repo();
    let conflict = repo.conflicts().unwrap().remove(0);
    let file = repo.load_merge_file(&conflict).unwrap();
    repo.save_merge_file(&file, "line one\nline two\n").unwrap();
    assert_eq!(fixture.index("file.txt"), b"line one\nline two\n");
    assert_eq!(fixture.index(".gitattributes"), b"file.txt text eol=crlf\n");
}

#[test]
fn cancelling_a_merge_preview_does_not_change_files_or_index() {
    let fixture = Fixture::conflict(&["file.txt"]);
    let repo = fixture.repo();
    let conflict = repo.conflicts().unwrap().remove(0);
    let index = fixture.git(&["ls-files", "--stage"]);
    let working = fs::read(fixture.path.join("file.txt")).unwrap();
    drop(repo.load_merge_file(&conflict).unwrap());
    assert_eq!(fixture.git(&["ls-files", "--stage"]), index);
    assert_eq!(fs::read(fixture.path.join("file.txt")).unwrap(), working);
}

#[cfg(unix)]
#[test]
fn merge_refuses_a_symbolic_link_parent_and_preserves_executable_permissions() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let fixture = Fixture::conflict(&["file.txt"]);
    let path = fixture.path.join("file.txt");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    let repo = fixture.repo();
    let conflict = repo.conflicts().unwrap().remove(0);
    let file = repo.load_merge_file(&conflict).unwrap();
    repo.save_merge_file(&file, "resolved\n").unwrap();
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o755
    );
    fixture.git(&["merge", "--abort"]);
    fixture.git(&["mv", "file.txt", "folder.txt"]);
    fixture.git(&["commit", "-m", "Rename"]);
    // A symlink leaf must not be followed by the text editor.
    assert!(!fixture.output(&["merge", "feature"]).status.success());
    let conflict = repo.conflicts().unwrap().remove(0);
    let path = fixture.path.join(&conflict.path);
    fs::remove_file(&path).unwrap();
    symlink("unrelated.txt", &path).unwrap();
    assert!(repo.load_merge_file(&conflict).is_err());
    assert_eq!(fixture.index("unrelated.txt"), b"base\n");
}
