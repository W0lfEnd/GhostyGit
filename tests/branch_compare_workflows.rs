use rustgit_client::{
    branch_compare::{Comparison, FileChange},
    git::Repository,
    navigation::Branch,
};
use std::{
    fs,
    io::Write,
    path::PathBuf,
    process::{Command, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

struct Fixture(PathBuf);
static NEXT_FIXTURE: AtomicU64 = AtomicU64::new(0);

#[test]
fn comparison_reads_a_deep_tree_beyond_the_previous_raw_output_limit() {
    let fixture = Fixture::new();
    let mut importer = Command::new("git")
        .current_dir(&fixture.0)
        .args(["fast-import", "--quiet"])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = std::io::BufWriter::new(importer.stdin.take().unwrap());
    writeln!(input, "blob\nmark :1\ndata 1\nx\ncommit refs/heads/large\ncommitter Fixture <test@example.invalid> 1700000000 +0000\ndata 4\nTree").unwrap();
    let folder = "nested-folder/".repeat(42);
    for index in 0..14_000 {
        writeln!(input, "M 100644 :1 {folder}item-{index:05}.txt").unwrap();
    }
    input.flush().unwrap();
    drop(input);
    assert!(importer.wait().unwrap().success());

    let comparison = fixture.compare("large");
    assert_eq!(comparison.changes.len(), 14_001);
    assert!(
        comparison
            .changes
            .iter()
            .any(|change| change.path(false).ends_with("item-13999.txt"))
    );
}

#[test]
fn historical_tree_and_local_diff_do_not_change_the_checkout() {
    use rustgit_client::revision_browser::Kind;
    let fixture = Fixture::new();
    fixture.write("src/[old] file.txt", b"historical\r\n");
    fixture.commit("Historical folder");
    let revision = fixture.git(&["rev-parse", "HEAD"]);
    fixture.git(&["rm", "-r", "src"]);
    fixture.commit("Remove folder from index");
    let head = fixture.git(&["rev-parse", "HEAD"]);
    let index = fs::read(fixture.0.join(".git/index")).unwrap();
    let repo = fixture.repo();
    let roots = repo.revision_entries(&revision).unwrap();
    assert_eq!(roots[0].name, PathBuf::from("src"));
    assert_eq!(roots[0].kind, Kind::Directory);
    let entries = repo.revision_entries(&roots[0].oid).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].name, PathBuf::from("[old] file.txt"));
    assert_eq!(repo.revision_text(&entries[0]).unwrap(), "historical\n");
    let path = PathBuf::from("src").join(&entries[0].name);
    let deleted = repo.revision_diff_with_local(&path, &entries[0]).unwrap();
    assert!(deleted.text.contains("-historical\n"));
    fixture.write("src/[old] file.txt", b"untracked local text\n");
    let diff = repo.revision_diff_with_local(&path, &entries[0]).unwrap();
    assert!(diff.text.contains("-historical\n"));
    assert!(diff.text.contains("+untracked local text\n"));
    assert_eq!(fs::read(fixture.0.join(".git/index")).unwrap(), index);
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), head);
    assert_eq!(
        fs::read(fixture.0.join(path)).unwrap(),
        b"untracked local text\n"
    );
}
impl Fixture {
    fn new() -> Self {
        let directory = std::env::temp_dir().join(format!(
            "rustgit-comparison-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&directory).unwrap();
        let result = Self(directory);
        for args in [
            vec!["init", "--initial-branch=main"],
            vec!["config", "user.name", "Compare Test"],
            vec!["config", "user.email", "compare@example.invalid"],
            vec!["config", "core.autocrlf", "false"],
            vec!["config", "commit.gpgsign", "false"],
        ] {
            result.git(&args);
        }
        result.write("file.txt", b"base\n");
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
    fn commit(&self, message: &str) {
        self.git(&["add", "."]);
        self.git(&["commit", "-m", message]);
    }
    fn repo(&self) -> Repository {
        Repository::open(&self.0).unwrap()
    }
    fn branch(&self, name: &str) -> Branch {
        self.repo()
            .branches()
            .unwrap()
            .into_iter()
            .find(|branch| branch.name == name)
            .unwrap()
    }
    fn feature(&self) {
        self.git(&["switch", "-c", "feature"]);
        self.write("file.txt", b"feature\n");
        self.commit("Feature");
        self.git(&["switch", "main"]);
    }
    fn compare(&self, name: &str) -> Comparison {
        self.repo()
            .compare_working_tree(&self.branch(name))
            .unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn file<'a>(comparison: &'a Comparison, path: &str) -> &'a FileChange {
    comparison
        .changes
        .iter()
        .find(|change| change.path(false) == std::path::Path::new(path))
        .unwrap()
}

#[test]
fn get_clean_source_stages_only_selected_files_and_keeps_head_and_unrelated_local_work() {
    let fixture = Fixture::new();
    fixture.feature();
    fixture.write("unrelated.txt", b"unrelated staged\n");
    fixture.git(&["add", "unrelated.txt"]);
    fixture.write("unrelated.txt", b"unrelated working\n");
    let head = fixture.git(&["rev-parse", "HEAD"]);
    let unrelated = fixture.git(&["rev-parse", ":unrelated.txt"]);
    let comparison = fixture.compare("feature");
    let index = fs::read(fixture.0.join(".git/index")).unwrap();
    let repo = fixture.repo();
    let prepared = repo
        .prepare_comparison_get(&comparison.plan, &[file(&comparison, "file.txt").clone()])
        .unwrap();
    assert!(prepared.modified().is_empty());
    assert_eq!(fs::read(fixture.0.join(".git/index")).unwrap(), index);
    assert_eq!(fs::read(fixture.0.join("file.txt")).unwrap(), b"base\n");
    repo.apply_comparison_get(&prepared, false).unwrap();
    assert_eq!(fs::read(fixture.0.join("file.txt")).unwrap(), b"feature\n");
    assert_eq!(
        fixture.git(&["rev-parse", ":file.txt"]),
        fixture.git(&["rev-parse", "feature:file.txt"])
    );
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), head);
    assert_eq!(fixture.git(&["rev-parse", ":unrelated.txt"]), unrelated);
    assert_eq!(
        fs::read(fixture.0.join("unrelated.txt")).unwrap(),
        b"unrelated working\n"
    );
}

#[test]
fn get_requires_confirmation_for_staged_and_working_content_and_replaces_both_versions() {
    let fixture = Fixture::new();
    fixture.feature();
    fixture.write("file.txt", b"staged\n");
    fixture.git(&["add", "file.txt"]);
    fixture.write("file.txt", b"working\n");
    let repo = fixture.repo();
    let comparison = fixture.compare("feature");
    let prepared = repo
        .prepare_comparison_get(&comparison.plan, &comparison.changes)
        .unwrap();
    assert_eq!(prepared.modified().len(), 1);
    let index = fs::read(fixture.0.join(".git/index")).unwrap();
    assert!(repo.apply_comparison_get(&prepared, false).is_err());
    assert_eq!(fs::read(fixture.0.join(".git/index")).unwrap(), index);
    assert_eq!(fs::read(fixture.0.join("file.txt")).unwrap(), b"working\n");
    repo.apply_comparison_get(&prepared, true).unwrap();
    assert_eq!(fs::read(fixture.0.join("file.txt")).unwrap(), b"feature\n");
    assert_eq!(fixture.git(&["show", ":file.txt"]), "feature");
    assert!(
        repo.compare_working_tree(&comparison.plan.branch)
            .unwrap()
            .changes
            .is_empty()
    );
}

#[test]
fn get_handles_added_deleted_and_renamed_literal_paths_as_one_selection() {
    let fixture = Fixture::new();
    fixture.write("old/ї [1].txt", b"rename me\n");
    fixture.write("delete.txt", b"delete me\n");
    fixture.commit("Extra files");
    fixture.git(&["switch", "-c", "feature"]);
    fs::create_dir(fixture.0.join("new")).unwrap();
    fixture.git(&["mv", "old/ї [1].txt", "new/ї [1].txt"]);
    fixture.git(&["rm", "delete.txt"]);
    fixture.write("-added [1].txt", b"new content\n");
    fixture.commit("Rename add delete");
    fixture.git(&["switch", "main"]);
    let repo = fixture.repo();
    let comparison = fixture.compare("feature");
    let prepared = repo
        .prepare_comparison_get(&comparison.plan, &comparison.changes)
        .unwrap();
    assert!(prepared.modified().is_empty());
    repo.apply_comparison_get(&prepared, false).unwrap();
    assert!(!fixture.0.join("old/ї [1].txt").exists());
    assert!(!fixture.0.join("delete.txt").exists());
    assert_eq!(
        fs::read(fixture.0.join("new/ї [1].txt")).unwrap(),
        b"rename me\n"
    );
    assert_eq!(
        fs::read(fixture.0.join("-added [1].txt")).unwrap(),
        b"new content\n"
    );
    assert!(
        repo.compare_working_tree(&comparison.plan.branch)
            .unwrap()
            .changes
            .is_empty()
    );
}

#[test]
fn get_rejects_stale_file_index_source_head_and_repository_before_writing() {
    let fixture = Fixture::new();
    fixture.feature();
    fixture.write("file.txt", b"working one\n");
    let repo = fixture.repo();
    let comparison = fixture.compare("feature");
    let prepare = || {
        repo.prepare_comparison_get(&comparison.plan, &comparison.changes)
            .unwrap()
    };
    let prepared = prepare();
    fixture.write("file.txt", b"working two\n");
    assert!(repo.apply_comparison_get(&prepared, true).is_err());
    let prepared = prepare();
    fixture.git(&["add", "file.txt"]);
    assert!(repo.apply_comparison_get(&prepared, true).is_err());
    let prepared = prepare();
    let other = Fixture::new();
    assert!(other.repo().apply_comparison_get(&prepared, true).is_err());
    fixture.git(&["update-ref", "refs/heads/feature", "HEAD"]);
    assert!(repo.apply_comparison_get(&prepared, true).is_err());
    fixture.git(&[
        "update-ref",
        "refs/heads/feature",
        &comparison.plan.revision,
    ]);
    let prepared = prepare();
    fixture.git(&["switch", "-c", "elsewhere"]);
    assert!(repo.apply_comparison_get(&prepared, true).is_err());
    assert_eq!(
        fs::read(fixture.0.join("file.txt")).unwrap(),
        b"working two\n"
    );
    assert_eq!(fixture.git(&["show", ":file.txt"]), "working two");
}

#[test]
fn get_uses_the_current_full_source_reference_and_refuses_removed_paths_before_deleting() {
    let fixture = Fixture::new();
    fixture.feature();
    let comparison = fixture.compare("feature");
    fixture.git(&["tag", "feature", "main"]);
    fixture.git(&["switch", "feature"]);
    fixture.write("file.txt", b"new source\n");
    fixture.commit("New source");
    fixture.git(&["switch", "main"]);
    let repo = fixture.repo();
    let prepared = repo
        .prepare_comparison_get(&comparison.plan, &comparison.changes)
        .unwrap();
    repo.apply_comparison_get(&prepared, false).unwrap();
    assert_eq!(
        fs::read(fixture.0.join("file.txt")).unwrap(),
        b"new source\n"
    );
    fixture.git(&[
        "restore",
        "--source=HEAD",
        "--staged",
        "--worktree",
        "file.txt",
    ]);
    fixture.git(&["switch", "feature"]);
    fixture.git(&["rm", "file.txt"]);
    fixture.commit("Remove source");
    fixture.git(&["switch", "main"]);
    assert!(
        repo.prepare_comparison_get(&comparison.plan, &comparison.changes)
            .is_err()
    );
    assert_eq!(fs::read(fixture.0.join("file.txt")).unwrap(), b"base\n");
}

#[test]
fn get_retains_gits_refusal_to_delete_modified_files_even_after_confirmation() {
    let fixture = Fixture::new();
    fixture.write("delete.txt", b"base deletion\n");
    fixture.commit("Deletion base");
    fixture.git(&["switch", "-c", "feature"]);
    fixture.git(&["rm", "delete.txt"]);
    fixture.write("file.txt", b"source\n");
    fixture.commit("Delete and modify");
    fixture.git(&["switch", "main"]);
    fixture.write("delete.txt", b"local deletion edit\n");
    let repo = fixture.repo();
    let comparison = fixture.compare("feature");
    let prepared = repo
        .prepare_comparison_get(&comparison.plan, &comparison.changes)
        .unwrap();
    assert!(!prepared.modified().is_empty());
    assert!(repo.apply_comparison_get(&prepared, true).is_err());
    assert_eq!(
        fs::read(fixture.0.join("delete.txt")).unwrap(),
        b"local deletion edit\n"
    );
    assert_eq!(fs::read(fixture.0.join("file.txt")).unwrap(), b"base\n");
    fixture.git(&["restore", "--worktree", "delete.txt"]);
    let prepared = repo
        .prepare_comparison_get(&comparison.plan, &comparison.changes)
        .unwrap();
    repo.apply_comparison_get(&prepared, false).unwrap();
    assert!(!fixture.0.join("delete.txt").exists());
}

#[test]
fn get_reads_large_binary_files_without_the_preview_limit_and_rejects_escaped_paths() {
    let fixture = Fixture::new();
    fixture.git(&["switch", "-c", "feature"]);
    let bytes = vec![0xa5; 3 * 1024 * 1024];
    fixture.write("large.bin", &bytes);
    fixture.commit("Large binary");
    fixture.git(&["switch", "main"]);
    let repo = fixture.repo();
    let comparison = fixture.compare("feature");
    let prepared = repo
        .prepare_comparison_get(&comparison.plan, &comparison.changes)
        .unwrap();
    repo.apply_comparison_get(&prepared, false).unwrap();
    assert_eq!(fs::read(fixture.0.join("large.bin")).unwrap(), bytes);
    for path in ["../outside", ".git/index", ".Git/config"] {
        let forged = FileChange::new(None, Some(path.into()), 0o100644);
        assert!(
            repo.prepare_comparison_get(&comparison.plan, &[forged])
                .is_err()
        );
    }
}

#[test]
fn get_supports_file_directory_transitions_without_an_unnecessary_overwrite_prompt() {
    for directory_in_source in [true, false] {
        let fixture = Fixture::new();
        if directory_in_source {
            fixture.write("target", b"old file\n");
        } else {
            fixture.write("target/child.txt", b"old child\n");
        }
        fixture.commit("Transition base");
        fixture.git(&["switch", "-c", "feature"]);
        fixture.git(&["rm", "-r", "target"]);
        if directory_in_source {
            fixture.write("target/child.txt", b"new child\n");
        } else {
            fixture.write("target", b"new file\n");
        }
        fixture.commit("Transition source");
        fixture.git(&["switch", "main"]);
        let repo = fixture.repo();
        let comparison = fixture.compare("feature");
        let prepared = repo
            .prepare_comparison_get(&comparison.plan, &comparison.changes)
            .unwrap();
        assert!(prepared.modified().is_empty());
        repo.apply_comparison_get(&prepared, false).unwrap();
        assert!(
            repo.compare_working_tree(&comparison.plan.branch)
                .unwrap()
                .changes
                .is_empty()
        );
    }
}

#[test]
fn get_resolves_selected_conflicts_and_preserves_the_merge_operation() {
    let fixture = Fixture::new();
    fixture.feature();
    fixture.write("file.txt", b"main conflict\n");
    fixture.commit("Main conflict");
    let result = Command::new("git")
        .arg("-C")
        .arg(&fixture.0)
        .args(["merge", "feature"])
        .output()
        .unwrap();
    assert!(!result.status.success());
    let repo = fixture.repo();
    let comparison = fixture.compare("feature");
    let prepared = repo
        .prepare_comparison_get(&comparison.plan, &comparison.changes)
        .unwrap();
    assert_eq!(prepared.modified().len(), 1);
    repo.apply_comparison_get(&prepared, true).unwrap();
    assert_eq!(fs::read(fixture.0.join("file.txt")).unwrap(), b"feature\n");
    assert!(fixture.git(&["ls-files", "--unmerged"]).is_empty());
    assert!(fixture.0.join(".git/MERGE_HEAD").exists());
}

#[test]
fn get_uses_tag_and_remote_namespaces_and_confirms_an_untracked_destination() {
    let fixture = Fixture::new();
    fixture.feature();
    fixture.git(&["tag", "-a", "feature", "main", "-m", "Main tag"]);
    fixture.git(&[
        "update-ref",
        "refs/remotes/origin/feature",
        "refs/heads/feature",
    ]);
    let repo = fixture.repo();
    let branches = repo.navigation_menu(&Default::default()).unwrap();
    for branch in branches
        .references
        .iter()
        .filter(|branch| branch.tag && branch.name == "feature" || !branch.local && !branch.tag)
    {
        fixture.write("file.txt", b"local\n");
        let comparison = repo.compare_working_tree(branch).unwrap();
        let prepared = repo
            .prepare_comparison_get(&comparison.plan, &comparison.changes)
            .unwrap();
        repo.apply_comparison_get(&prepared, true).unwrap();
        let expected = if branch.tag {
            b"base\n".as_slice()
        } else {
            b"feature\n".as_slice()
        };
        assert_eq!(fs::read(fixture.0.join("file.txt")).unwrap(), expected);
        fixture.git(&[
            "restore",
            "--source=HEAD",
            "--staged",
            "--worktree",
            "file.txt",
        ]);
    }
    fixture.git(&["switch", "feature"]);
    fixture.write("new.txt", b"source new\n");
    fixture.commit("New file");
    fixture.git(&["switch", "main"]);
    let comparison = fixture.compare("feature");
    fixture.write("new.txt", b"untracked collision\n");
    let prepared = repo
        .prepare_comparison_get(&comparison.plan, &[file(&comparison, "new.txt").clone()])
        .unwrap();
    assert_eq!(prepared.modified().len(), 1);
    assert!(repo.apply_comparison_get(&prepared, false).is_err());
    repo.apply_comparison_get(&prepared, true).unwrap();
    assert_eq!(
        fs::read(fixture.0.join("new.txt")).unwrap(),
        b"source new\n"
    );
}

#[test]
fn preview_skips_unchanged_content_and_reloads_changes_without_moving_the_source_revision() {
    let fixture = Fixture::new();
    fixture.feature();
    let repo = fixture.repo();
    let comparison = fixture.compare("feature");
    let change = file(&comparison, "file.txt");
    let initial = repo
        .comparison_preview(&comparison.plan, change, false, None)
        .unwrap();
    assert!(initial.diff.unwrap().text.contains("+feature\n"));
    // An unchanged preview must not read the source blob or run Git diff.
    let oid = &change.branch.as_ref().unwrap().oid;
    let blob = fixture
        .0
        .join(".git/objects")
        .join(&oid[..2])
        .join(&oid[2..]);
    let saved = blob.with_extension("test-backup");
    fs::rename(&blob, &saved).unwrap();
    fixture.write("file.txt", b"base\r\n");
    let unchanged = repo
        .comparison_preview(&comparison.plan, change, false, Some(initial.stamp))
        .unwrap();
    assert!(unchanged.diff.is_none());
    assert_eq!(unchanged.stamp, initial.stamp);
    fs::rename(saved, blob).unwrap();
    fixture.git(&["update-ref", "refs/heads/feature", "HEAD"]);
    fixture.write("file.txt", b"external change\n");
    let updated = repo
        .comparison_preview(&comparison.plan, change, false, Some(initial.stamp))
        .unwrap();
    let patch = updated.diff.unwrap().text;
    assert!(patch.contains("-external change\n") && patch.contains("+feature\n"));
    assert_ne!(updated.stamp, initial.stamp);
    let swapped = repo
        .comparison_preview(&comparison.plan, change, true, Some(updated.stamp))
        .unwrap();
    let patch = swapped.diff.unwrap().text;
    assert!(patch.contains("-feature\n") && patch.contains("+external change\n"));
    let newer = fixture.compare("feature");
    let new_source = repo
        .comparison_preview(
            &newer.plan,
            file(&newer, "file.txt"),
            false,
            Some(updated.stamp),
        )
        .unwrap();
    assert!(new_source.diff.unwrap().text.contains("+base\n"));
    fs::remove_file(fixture.0.join("file.txt")).unwrap();
    assert!(
        repo.comparison_preview(&comparison.plan, change, false, Some(updated.stamp))
            .is_err()
    );
    fixture.write("file.txt", b"recreated\n");
    assert!(
        repo.comparison_preview(&comparison.plan, change, false, None)
            .unwrap()
            .diff
            .unwrap()
            .text
            .contains("-recreated\n")
    );
}

#[test]
fn comparison_uses_working_content_keeps_the_index_and_pins_the_selected_revision() {
    let fixture = Fixture::new();
    fixture.feature();
    fixture.write("file.txt", b"staged\n");
    fixture.git(&["add", "file.txt"]);
    fixture.write("file.txt", b"working\n");
    fixture.write("untracked.txt", b"untracked\n");
    let head = fixture.git(&["rev-parse", "HEAD"]);
    let index = fs::read(fixture.0.join(".git/index")).unwrap();
    let objects = fixture.git(&["count-objects", "-v"]);
    let comparison = fixture.compare("feature");
    assert_eq!(comparison.changes.len(), 1);
    let change = file(&comparison, "file.txt");
    let patch = fixture
        .repo()
        .comparison_diff(&comparison.plan, change, false)
        .unwrap()
        .text;
    assert!(patch.contains("-working\n") && patch.contains("+feature\n"));
    assert!(!patch.contains("staged"));
    let patch = fixture
        .repo()
        .comparison_diff(&comparison.plan, change, true)
        .unwrap()
        .text;
    assert!(patch.contains("-feature\n") && patch.contains("+working\n"));
    fixture.git(&["update-ref", "refs/heads/feature", "HEAD"]);
    fixture.write("file.txt", b"later working\n");
    let patch = fixture
        .repo()
        .comparison_diff(&comparison.plan, change, false)
        .unwrap()
        .text;
    assert!(patch.contains("-later working\n") && patch.contains("+feature\n"));
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), head);
    assert_eq!(fs::read(fixture.0.join(".git/index")).unwrap(), index);
    assert_eq!(fixture.git(&["count-objects", "-v"]), objects);
}

#[test]
fn comparison_preserves_renames_and_separates_added_removed_and_untracked_paths() {
    let fixture = Fixture::new();
    fixture.write("folder/old ї.txt", b"rename content\n");
    fixture.write("removed.txt", b"removed\n");
    fixture.commit("More files");
    fixture.git(&["switch", "-c", "feature"]);
    fixture.git(&["mv", "folder/old ї.txt", "folder/new ї.txt"]);
    fixture.git(&["rm", "removed.txt"]);
    fixture.write("added.txt", b"added\n");
    fixture.commit("Rename add remove");
    fixture.git(&["switch", "main"]);
    fixture.write("local.txt", b"local\n");
    fixture.git(&["add", "local.txt"]);
    fixture.write("ignored-by-comparison.txt", b"untracked\n");
    let comparison = fixture.compare("feature");
    assert_eq!(comparison.changes.len(), 4);
    let renamed = file(&comparison, "folder/new ї.txt");
    assert_eq!(renamed.kind(false), b'R');
    assert_eq!(renamed.path(true), std::path::Path::new("folder/old ї.txt"));
    assert_eq!(file(&comparison, "added.txt").kind(false), b'A');
    assert_eq!(file(&comparison, "removed.txt").kind(false), b'D');
    assert_eq!(file(&comparison, "local.txt").kind(false), b'D');
    assert_eq!(file(&comparison, "added.txt").kind(true), b'D');
    assert!(
        !fixture
            .repo()
            .comparison_diff(&comparison.plan, renamed, false)
            .unwrap()
            .truncated
    );
}

#[test]
fn full_references_distinguish_tags_remotes_and_detached_head_and_survive_removed_sources() {
    let fixture = Fixture::new();
    fixture.feature();
    fixture.git(&["tag", "feature", "main"]);
    fixture.git(&[
        "update-ref",
        "refs/remotes/origin/feature",
        "refs/heads/feature",
    ]);
    let local = fixture.compare("feature");
    let remote = fixture.compare("origin/feature");
    assert_eq!(local.plan.revision, remote.plan.revision);
    let tag = Branch {
        name: "feature".into(),
        reference: "refs/tags/feature".into(),
        tag: true,
        ..fixture.branch("feature")
    };
    assert!(
        fixture
            .repo()
            .compare_working_tree(&tag)
            .unwrap()
            .changes
            .is_empty()
    );
    fixture.git(&["switch", "--detach", "main"]);
    let detached = fixture.compare("feature");
    assert_eq!(detached.plan.current, "HEAD");
    fixture.git(&["branch", "-D", "feature"]);
    assert!(
        fixture
            .repo()
            .compare_working_tree(&local.plan.branch)
            .is_err()
    );
    assert!(
        fixture
            .repo()
            .comparison_diff(&local.plan, &local.changes[0], false)
            .unwrap()
            .text
            .contains("+feature")
    );
    let blob = fixture.git(&["rev-parse", "HEAD:file.txt"]);
    fixture.git(&["update-ref", "refs/tags/blob", &blob]);
    let mut invalid = tag;
    invalid.name = "blob".into();
    invalid.reference = "refs/tags/blob".into();
    assert!(fixture.repo().compare_working_tree(&invalid).is_err());
}

#[test]
fn binary_empty_and_large_files_have_bounded_diffs() {
    let fixture = Fixture::new();
    fixture.git(&["branch", "feature"]);
    fixture.write("binary.bin", b"a\0b");
    fixture.write("empty.txt", b"");
    fixture.write("large.txt", &vec![b'x'; 3 * 1024 * 1024]);
    fixture.git(&["add", "."]);
    let comparison = fixture.compare("feature");
    let repo = fixture.repo();
    assert!(
        repo.comparison_diff(&comparison.plan, file(&comparison, "binary.bin"), false)
            .unwrap()
            .text
            .contains("Binary files")
    );
    assert!(
        !repo
            .comparison_diff(&comparison.plan, file(&comparison, "empty.txt"), false)
            .unwrap()
            .truncated
    );
    let diff = repo
        .comparison_diff(&comparison.plan, file(&comparison, "large.txt"), false)
        .unwrap();
    assert!(diff.truncated);
    assert!(diff.text.len() <= 2 * 1024 * 1024);
}

#[test]
fn comparison_reads_conflict_markers_without_resolving_or_changing_stages() {
    let fixture = Fixture::new();
    fixture.feature();
    fixture.write("file.txt", b"main\n");
    fixture.commit("Main");
    let output = Command::new("git")
        .arg("-C")
        .arg(&fixture.0)
        .args(["merge", "--no-edit", "feature"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stages = fixture.git(&["ls-files", "--unmerged"]);
    let comparison = fixture.compare("feature");
    assert!(
        fixture
            .repo()
            .comparison_diff(&comparison.plan, file(&comparison, "file.txt"), false)
            .unwrap()
            .text
            .contains("<<<<<<< HEAD")
    );
    assert_eq!(fixture.git(&["ls-files", "--unmerged"]), stages);
    assert!(fixture.0.join(".git/MERGE_HEAD").exists());
}

#[test]
fn missing_files_other_repositories_and_escaped_paths_return_errors() {
    let fixture = Fixture::new();
    fixture.feature();
    let comparison = fixture.compare("feature");
    let change = &comparison.changes[0];
    let other = Fixture::new();
    assert!(
        other
            .repo()
            .comparison_diff(&comparison.plan, change, false)
            .is_err()
    );
    let escaped = FileChange::new(
        change.branch.clone(),
        Some("../outside.txt".into()),
        change.working_mode,
    );
    assert!(
        fixture
            .repo()
            .comparison_diff(&comparison.plan, &escaped, false)
            .is_err()
    );
    fs::remove_file(fixture.0.join("file.txt")).unwrap();
    assert!(
        fixture
            .repo()
            .comparison_diff(&comparison.plan, change, false)
            .is_err()
    );
}

#[test]
fn comparison_normalizes_text_line_endings_and_keeps_mode_only_changes_visible() {
    let fixture = Fixture::new();
    fixture.write("file.txt", b"base\r\n");
    fixture.commit("CRLF base");
    fixture.git(&["branch", "feature"]);
    fixture.write("file.txt", b"working\r\n");
    fixture.git(&["update-index", "--chmod=+x", "file.txt"]);
    let comparison = fixture.compare("feature");
    let diff = fixture
        .repo()
        .comparison_diff(&comparison.plan, file(&comparison, "file.txt"), false)
        .unwrap();
    assert!(diff.text.contains("-working\n") && diff.text.contains("+base\n"));
    assert!(!diff.text.contains('\r'));
    fixture.write("file.txt", b"base\r\n");
    let comparison = fixture.compare("feature");
    assert_eq!(comparison.changes.len(), 1);
    assert_eq!(comparison.changes[0].kind(false), b'M');
    assert!(
        fixture
            .repo()
            .comparison_diff(&comparison.plan, &comparison.changes[0], false)
            .unwrap()
            .text
            .contains(" base\n")
    );
}

#[test]
fn comparison_reads_gitlink_revisions_from_the_actual_submodule_working_tree() {
    let fixture = Fixture::new();
    let source = Fixture::new();
    let old = source.git(&["rev-parse", "HEAD"]);
    fixture.git(&[
        "-c",
        "protocol.file.allow=always",
        "clone",
        source.0.to_str().unwrap(),
        "module",
    ]);
    fixture.commit("Add gitlink");
    fixture.git(&["branch", "feature"]);
    let nested = Fixture(fixture.0.join("module"));
    nested.git(&["config", "user.name", "Submodule Test"]);
    nested.git(&["config", "user.email", "submodule@example.invalid"]);
    nested.git(&["config", "commit.gpgsign", "false"]);
    nested.write("file.txt", b"nested change\n");
    nested.commit("Nested change");
    let new = nested.git(&["rev-parse", "HEAD"]);
    let comparison = fixture.compare("feature");
    let diff = fixture
        .repo()
        .comparison_diff(&comparison.plan, file(&comparison, "module"), false)
        .unwrap();
    assert!(
        diff.text.contains(&format!("-Subproject commit {new}"))
            && diff.text.contains(&format!("+Subproject commit {old}"))
    );
}

#[test]
fn a_large_comparison_includes_every_file_without_changing_the_index() {
    let fixture = Fixture::new();
    let blob = fixture.git(&["rev-parse", "HEAD:file.txt"]);
    let mut input = Vec::new();
    for index in 0..20_000 {
        write!(&mut input, "100644 {blob}\twide/file-{index:05}.txt\0").unwrap();
    }
    let mut child = Command::new("git")
        .arg("-C")
        .arg(&fixture.0)
        .args(["update-index", "-z", "--index-info"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(&input).unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    fixture.git(&["commit", "-m", "Large comparison tree"]);
    let before = fs::read(fixture.0.join(".git/index")).unwrap();
    let head = fixture.git(&["rev-parse", "HEAD"]);
    let comparison = fixture
        .repo()
        .compare_working_tree(&fixture.branch("main"))
        .unwrap();
    assert_eq!(comparison.changes.len(), 20_000);
    assert!(
        comparison
            .changes
            .iter()
            .all(|change| change.working_path().is_none())
    );
    assert_eq!(fs::read(fixture.0.join(".git/index")).unwrap(), before);
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), head);
}
