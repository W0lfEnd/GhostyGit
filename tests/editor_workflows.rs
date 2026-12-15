use rustgit_client::{
    editor_file::hash,
    git::{DIFF_LIMIT, Repository},
    project_search::{Filter, OpenDocuments},
    text_search::Options,
};
use std::{
    fs,
    path::PathBuf,
    process::Command,
    sync::Arc,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

struct Fixture {
    path: PathBuf,
    repo: Repository,
}
impl Fixture {
    fn new() -> Self {
        static NEXT_FIXTURE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "rustgit-editor-{}-{}-{}",
            std::process::id(),
            NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&path).unwrap();
        assert!(
            Command::new("git")
                .args(["init", "--quiet"])
                .arg(&path)
                .status()
                .unwrap()
                .success()
        );
        let repo = Repository::open(&path).unwrap();
        Self { path, repo }
    }

    fn git(&self, arguments: &[&str]) -> Vec<u8> {
        let result = Command::new("git")
            .current_dir(&self.path)
            .args([
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.invalid",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(arguments)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        result.stdout
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[test]
fn project_search_streams_ordered_matches_with_editor_offsets_and_drafts() {
    let fixture = Fixture::new();
    let src = fixture.path.join("src");
    fs::create_dir(&src).unwrap();
    fs::write(fixture.path.join(".gitignore"), "ignored.txt\n").unwrap();
    fs::write(src.join("ignored.txt"), "needle\n").unwrap();
    fs::write(src.join("a.txt"), b"\xef\xbb\xbfbefore\r\nneedle\r\n").unwrap();
    fs::write(src.join("b.txt"), b"disk content\n").unwrap();
    fs::write(src.join("binary.txt"), b"needle\0\n").unwrap();
    for index in 0..32 {
        fs::write(src.join(format!("ordinary-{index:02}.txt")), "other\n").unwrap();
    }
    fs::write(src.join("z.txt"), "needle\n").unwrap();
    fixture.git(&["add", "src/a.txt"]);

    let filter = Filter {
        directory: Some("src".into()),
        ..Filter::default()
    };
    let matcher = Options {
        regex: true,
        ..Options::default()
    }
    .compile("needle$")
    .unwrap()
    .unwrap();
    let mut open = OpenDocuments::new();
    open.insert("src/b.txt".into(), Arc::new("draft needle\n".into()));
    let mut files = Vec::new();
    let mut batches = 0;
    let truncated = fixture
        .repo
        .search_project(&matcher, &open, &filter, |batch| {
            files.extend(batch);
            batches += 1;
            true
        })
        .unwrap();
    assert!(!truncated);
    assert!(batches >= 2);
    assert!(
        files
            .iter()
            .map(|file| file.path.as_path())
            .eq(["src/a.txt", "src/b.txt", "src/z.txt"].map(std::path::Path::new))
    );
    assert_eq!(files[0].hits[0].range, 7..13);
    assert_eq!(files[0].hits[0].line, 2);
    assert_eq!(files[0].fingerprint, hash("before\nneedle\n"));
    assert_eq!(files[1].fingerprint, hash("draft needle\n"));
    assert!(
        fixture
            .repo
            .search_project(&matcher, &open, &filter, |_| false)
            .is_err()
    );
}

#[test]
fn project_search_only_truncates_when_an_additional_match_exists() {
    let fixture = Fixture::new();
    let matcher = Options::default().compile("needle").unwrap().unwrap();
    let open = OpenDocuments::new();
    let filter = Filter::default();
    fs::write(fixture.path.join("a.txt"), "needle\n".repeat(2000)).unwrap();
    for index in 0..32 {
        fs::write(
            fixture.path.join(format!("middle-{index:02}.txt")),
            "other\n",
        )
        .unwrap();
    }
    let count = |count: &mut usize| {
        fixture
            .repo
            .search_project(&matcher, &open, &filter, |files| {
                *count += files.iter().map(|file| file.hits.len()).sum::<usize>();
                true
            })
            .unwrap()
    };
    let mut exact = 0;
    assert!(!count(&mut exact));
    assert_eq!(exact, 2000);
    fs::write(fixture.path.join("z.txt"), "needle\n").unwrap();
    let mut clipped = 0;
    assert!(count(&mut clipped));
    assert_eq!(clipped, exact);
}

#[test]
fn delete_working_files_validates_selection_and_leaves_git_to_report_the_deletion() {
    let fixture = Fixture::new();
    let tracked = fixture.path.join("tracked.txt");
    let untracked = fixture.path.join("untracked.txt");
    fs::write(&tracked, "base").unwrap();
    fixture.git(&["add", "tracked.txt"]);
    fixture.git(&["commit", "-m", "Baseline"]);
    fs::write(&tracked, "modified").unwrap();
    fs::write(&untracked, "untracked").unwrap();

    let selected = fixture.repo.changes().unwrap();
    let mut stale = selected.clone();
    stale[1].worktree = b'M';
    assert!(fixture.repo.delete_working_files(&stale).is_err());
    assert!(tracked.exists() && untracked.exists());

    let index = fixture.git(&["write-tree"]);
    assert_eq!(fixture.repo.delete_working_files(&selected).unwrap(), 2);
    let changes = fixture.repo.changes().unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].worktree, b'D');
    assert_eq!(fixture.git(&["write-tree"]), index);
}

#[test]
fn working_diff_applies_one_block_preserves_the_index_and_rejects_stale_data() {
    let fixture = Fixture::new();
    let file = fixture.path.join("settings.asset");
    fs::write(&file, b"version: old\nunchanged: x\nmode: old\n").unwrap();
    fixture.git(&["add", "settings.asset"]);
    fixture.git(&["commit", "-m", "Add settings"]);
    let index = fixture.git(&["write-tree"]);
    fs::write(&file, b"version: new\nunchanged: x\nmode: new\n").unwrap();
    let change = fixture.repo.changes().unwrap().remove(0);
    let preview = rustgit_client::working_diff::Preview::load(&fixture.repo, &change).unwrap();
    let edits = preview.edits.unwrap();
    let appended = edits.apply(&preview.document, 0, true).unwrap();
    assert_eq!(
        appended,
        "version: new\nversion: old\nunchanged: x\nmode: new\n"
    );
    let reverted = edits.apply(&preview.document, 0, false).unwrap();
    fixture
        .repo
        .apply_working_block(&edits.version, &edits.head, &reverted)
        .unwrap();
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        "version: old\nunchanged: x\nmode: new\n"
    );
    assert_eq!(fixture.git(&["write-tree"]), index);
    assert!(
        fixture
            .repo
            .apply_working_block(&edits.version, &edits.head, &appended)
            .is_err()
    );
    assert_eq!(fs::read_to_string(&file).unwrap(), reverted);
}

#[test]
fn working_diff_distinguishes_missing_sides_empty_files_and_net_no_change() {
    use rustgit_client::{diff::OneSided, working_diff::Preview};
    use std::path::Path;

    let fixture = Fixture::new();
    fs::write(fixture.path.join("removed.txt"), "base text\n").unwrap();
    fixture.git(&["add", "removed.txt"]);
    fixture.git(&["commit", "-m", "Baseline"]);
    fixture.git(&["rm", "removed.txt"]);
    fs::write(fixture.path.join("removed.txt"), "untracked replacement\n").unwrap();
    fs::write(fixture.path.join("empty.txt"), "").unwrap();
    fs::write(fixture.path.join("discarded.txt"), "transient\n").unwrap();
    fixture.git(&["add", "empty.txt", "discarded.txt"]);
    fs::remove_file(fixture.path.join("discarded.txt")).unwrap();

    let snapshot = fixture.repo.snapshot().unwrap();
    assert_eq!(snapshot.changes.len(), 3);
    assert!(
        fixture
            .repo
            .changes()
            .unwrap()
            .iter()
            .any(|change| change.path == Path::new("discarded.txt"))
    );
    let preview = |path, untracked| {
        let change = snapshot
            .changes
            .iter()
            .find(|change| change.path == Path::new(path) && change.untracked() == untracked)
            .unwrap();
        Preview::load(&fixture.repo, change).unwrap()
    };
    let deleted = preview("removed.txt", false);
    assert_eq!(deleted.document.one_sided, Some(OneSided::Removed));
    assert_eq!(
        deleted
            .document
            .line(deleted.document.row(0).before.as_ref().unwrap()),
        "base text"
    );
    let replacement = preview("removed.txt", true);
    assert_eq!(replacement.document.one_sided, Some(OneSided::Added));
    assert_eq!(
        replacement
            .document
            .line(replacement.document.row(0).after.as_ref().unwrap()),
        "untracked replacement"
    );
    let empty = preview("empty.txt", false);
    assert_eq!(empty.document.one_sided, Some(OneSided::Added));
    assert!(empty.document.row_count() == 0);
}

#[test]
fn editor_view_comparison_uses_shared_slices_and_treats_nul_as_text() {
    use rustgit_client::{
        editor_document::Document,
        editor_fragment::{Fragment, Snapshot},
    };
    use std::sync::Arc;
    let fixture = Fixture::new();
    let document = Document::new("prefix|old α\0\nkeep|suffix".into(), DIFF_LIMIT).unwrap();
    let start = document.text().find("old").unwrap();
    let end = document.text().find("|suffix").unwrap();
    let selected = Fragment::new(&document, start..end)
        .unwrap()
        .snapshot(&document)
        .unwrap();
    let left = Snapshot::whole(Arc::new("new β\0\nkeep".into()));
    let diff = fixture.repo.compare_editor_views(&left, &selected).unwrap();
    assert!(!diff.binary && !diff.truncated);
    assert_eq!(
        diff.map.blocks().collect::<Vec<_>>(),
        [rustgit_client::diff_scroll::Block {
            start: [0, 0],
            end: [1, 1],
        }]
    );
    assert_eq!(selected.as_str(), "old α\0\nkeep");
    let equal = fixture.repo.compare_editor_views(&left, &left).unwrap();
    assert!(!equal.binary && !equal.truncated && equal.map.blocks().next().is_none());
    let oversized = Snapshot::whole(Arc::new("x".repeat(DIFF_LIMIT + 1)));
    assert!(
        fixture
            .repo
            .compare_editor_views(&oversized, &left)
            .is_err()
    );
    assert!(!fixture.path.join(".git/index").exists());
}

#[test]
fn compact_editor_comparisons_match_full_git_patch_boundaries_and_scroll() {
    use rustgit_client::{diff::Document, diff_scroll::Map};
    let fixture = Fixture::new();
    let cases = [
        ("", ""),
        ("", "one\n"),
        ("one", ""),
        ("one", "one\n"),
        ("one\n", "one\n\n"),
        ("one\n", "one\nadded"),
        ("old\nkeep\ntail", "new\nkeep\nchanged\n"),
        ("keep\nold\ntail\n", "keep\nnew\nextra\ntail\n"),
        ("a\nb\nc\nd\ne\nf\n", "b\nc\nx\nd\nf\n"),
        ("repeat\nrepeat\nrepeat\n", "repeat\nnew\nrepeat\n"),
        ("old α\0\nkeep\n🦀", "new β\0\nkeep\n🚀\n"),
        ("--- a\n+++ b\n@@ -1 +1 @@\n", "+++ b\n--- a\n@@\n"),
        ("one\r\ntwo\r\n", "one\r\nthree\r\n"),
        ("\n\n\n", "\n"),
    ];
    for (a, b) in cases {
        for (before, after) in [(a, b), (b, a)] {
            fs::write(fixture.path.join("before"), before).unwrap();
            fs::write(fixture.path.join("after"), after).unwrap();
            let output = Command::new("git")
                .current_dir(&fixture.path)
                .args([
                    "diff",
                    "--no-index",
                    "--text",
                    "--unified=2147483647",
                    "--no-ext-diff",
                    "--no-textconv",
                    "--no-color",
                    "--",
                    "before",
                    "after",
                ])
                .output()
                .unwrap();
            assert!(matches!(output.status.code(), Some(0 | 1)));
            let full = Document::parse(String::from_utf8(output.stdout).unwrap(), false);
            let counts =
                [before, after].map(|text| text.bytes().filter(|b| *b == b'\n').count() + 1);
            let expected = Map::new(&full, counts);
            let compact = fixture.repo.compare_editor_texts(before, after).unwrap();
            assert!(
                !compact.binary && !compact.truncated,
                "{before:?} -> {after:?}"
            );
            assert_eq!(
                compact.map.blocks().collect::<Vec<_>>(),
                expected.blocks().collect::<Vec<_>>(),
                "{before:?} -> {after:?}"
            );
            for (side, count) in counts.into_iter().enumerate() {
                for row in 0..count + 3 {
                    assert_eq!(
                        compact.map.transfer(side, row),
                        expected.transfer(side, row),
                        "side={side} row={row} {before:?} -> {after:?}"
                    );
                }
            }
        }
    }
    assert!(!fixture.path.join(".git/index").exists());
}

#[test]
fn compact_editor_diff_keeps_small_changes_in_large_line_counts_actionable() {
    let fixture = Fixture::new();
    let before = "x\n".repeat(500_000);
    let mut after = before.clone();
    after.replace_range(after.len() - 2.., "y\n");
    let comparison = fixture.repo.compare_editor_texts(&before, &after).unwrap();
    assert!(!comparison.binary && !comparison.truncated);
    assert_eq!(
        comparison.map.blocks().collect::<Vec<_>>(),
        [rustgit_client::diff_scroll::Block {
            start: [499_999, 499_999],
            end: [500_000, 500_000]
        }]
    );
    let equal = fixture.repo.compare_editor_texts(&before, &before).unwrap();
    assert!(!equal.truncated && equal.map.blocks().next().is_none());
    assert!(!fixture.path.join(".git/index").exists());
}

#[test]
fn saves_utf8_bom_crlf_and_no_final_newline_without_touching_the_index() {
    let fixture = Fixture::new();
    let path = fixture.path.join("файл.rs");
    fs::write(&path, b"\xef\xbb\xbfline one\r\nline two").unwrap();
    assert!(
        Command::new("git")
            .arg("-C")
            .arg(&fixture.path)
            .args(["add", "--", "файл.rs"])
            .status()
            .unwrap()
            .success()
    );
    let index = fs::read(fixture.path.join(".git/index")).unwrap();
    let loaded = fixture.repo.editor_file("файл.rs".as_ref()).unwrap();
    assert_eq!(loaded.text, "line one\nline two");
    let version = fixture
        .repo
        .save_editor_file(&loaded.version, "зміна\nline two")
        .unwrap();
    assert_eq!(version.text_hash, hash("зміна\nline two"));
    assert_eq!(
        fs::read(&path).unwrap(),
        "\u{feff}зміна\r\nline two".as_bytes()
    );
    assert_eq!(fs::read(fixture.path.join(".git/index")).unwrap(), index);
    fixture
        .repo
        .save_editor_file(&version, "зміна\nthree\nfour")
        .unwrap();
    assert_eq!(
        fs::read(&path).unwrap(),
        "\u{feff}зміна\r\nthree\r\nfour".as_bytes()
    );
}

#[test]
fn unchanged_save_preserves_mixed_newlines_and_empty_files() {
    let fixture = Fixture::new();
    for bytes in [b"a\r\nb\nc\r\n".as_slice(), b"", b"\xef\xbb\xbf", b"last"] {
        fs::write(fixture.path.join("file"), bytes).unwrap();
        let loaded = fixture.repo.editor_file("file".as_ref()).unwrap();
        fixture
            .repo
            .save_editor_file(&loaded.version, &loaded.text)
            .unwrap();
        assert_eq!(fs::read(fixture.path.join("file")).unwrap(), bytes);
    }
    assert!(fs::read_dir(&fixture.path).unwrap().all(|entry| {
        !entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".rustgit-save-")
    }));
}

#[test]
fn refuses_external_changes_deleted_files_and_paths_outside_the_repository() {
    let fixture = Fixture::new();
    let path = fixture.path.join("file");
    fs::write(&path, "original").unwrap();
    let loaded = fixture.repo.editor_file("file".as_ref()).unwrap();
    fs::write(&path, "external").unwrap();
    assert!(
        fixture
            .repo
            .save_editor_file(&loaded.version, "mine")
            .unwrap_err()
            .to_string()
            .contains("Another program")
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), "external");
    fs::remove_file(&path).unwrap();
    assert!(
        fixture
            .repo
            .save_editor_file(&loaded.version, "mine")
            .is_err()
    );
    assert!(!path.exists());
    assert!(fixture.repo.editor_file("../escape".as_ref()).is_err());
    assert!(fixture.repo.editor_file(&fixture.path).is_err());
    assert!(fixture.repo.editor_file("".as_ref()).is_err());
}

#[test]
fn refuses_binary_non_utf8_oversized_and_readonly_files() {
    let fixture = Fixture::new();
    let path = fixture.path.join("file");
    for bytes in [vec![0, 1], vec![0xff], vec![b'x'; DIFF_LIMIT + 1]] {
        fs::write(&path, bytes).unwrap();
        assert!(fixture.repo.editor_file("file".as_ref()).is_err());
    }
    fs::write(&path, "original").unwrap();
    let loaded = fixture.repo.editor_file("file".as_ref()).unwrap();
    assert!(
        fixture
            .repo
            .save_editor_file(&loaded.version, &"x".repeat(DIFF_LIMIT + 1))
            .is_err()
    );
    assert!(
        fixture
            .repo
            .save_editor_file(&loaded.version, "binary\0")
            .is_err()
    );
    let previous = fs::metadata(&path).unwrap().permissions();
    let mut readonly = previous.clone();
    readonly.set_readonly(true);
    fs::set_permissions(&path, readonly).unwrap();
    let refused = fixture
        .repo
        .save_editor_file(&loaded.version, "mine")
        .is_err();
    fs::set_permissions(&path, previous).unwrap();
    assert!(refused);
    assert_eq!(fs::read_to_string(&path).unwrap(), "original");
}

#[cfg(unix)]
#[test]
fn refuses_symlink_files_and_parents() {
    use std::os::unix::fs::symlink;
    let fixture = Fixture::new();
    fs::write(fixture.path.join("file"), "original").unwrap();
    symlink("file", fixture.path.join("link")).unwrap();
    symlink(&fixture.path, fixture.path.join("parent")).unwrap();
    assert!(fixture.repo.editor_file("link".as_ref()).is_err());
    assert!(fixture.repo.editor_file("parent/file".as_ref()).is_err());
}

#[test]
fn refresh_uses_content_hash_and_adopts_the_new_disk_format() {
    use rustgit_client::editor_file::Update;
    let fixture = Fixture::new();
    let path = fixture.path.join("file");
    fs::write(&path, "first\n").unwrap();
    let original = fixture.repo.editor_file("file".as_ref()).unwrap();
    assert!(matches!(
        fixture.repo.refresh_editor_file(&original.version).unwrap(),
        Update::Unchanged
    ));
    let modified = fs::metadata(&path).unwrap().modified().unwrap();
    fs::write(&path, "other\n").unwrap();
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(modified))
        .unwrap();
    let Update::Changed(changed) = fixture.repo.refresh_editor_file(&original.version).unwrap()
    else {
        panic!("The changed bytes must reload even with the same size and timestamp.");
    };
    assert_eq!(changed.text, "other\n");
    assert!(
        fixture
            .repo
            .save_editor_file(&original.version, "mine")
            .is_err()
    );
    fs::write(&path, b"\xef\xbb\xbfother\r\n").unwrap();
    let Update::Changed(format) = fixture.repo.refresh_editor_file(&changed.version).unwrap()
    else {
        panic!("The disk format changed.");
    };
    assert_eq!(format.version.text_hash, changed.version.text_hash);
    fixture
        .repo
        .save_editor_file(&format.version, "next\n")
        .unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"\xef\xbb\xbfnext\r\n");
}

#[test]
fn refresh_distinguishes_removed_files_from_unsupported_content() {
    use rustgit_client::editor_file::Update;
    let fixture = Fixture::new();
    fs::create_dir(fixture.path.join("src")).unwrap();
    let path = fixture.path.join("src/file");
    fs::write(&path, "original").unwrap();
    let mut original = fixture.repo.editor_file("src/file".as_ref()).unwrap();
    fs::write(&path, [0, 1]).unwrap();
    assert!(fixture.repo.refresh_editor_file(&original.version).is_err());
    assert_eq!(fs::read(&path).unwrap(), [0, 1]);
    fs::remove_file(&path).unwrap();
    assert!(matches!(
        fixture.repo.refresh_editor_file(&original.version).unwrap(),
        Update::Missing
    ));
    fs::remove_dir(fixture.path.join("src")).unwrap();
    assert!(matches!(
        fixture.repo.refresh_editor_file(&original.version).unwrap(),
        Update::Missing
    ));
    original.version.path = "../outside".into();
    assert!(fixture.repo.refresh_editor_file(&original.version).is_err());
}

#[test]
fn cancelling_a_conflict_preview_preserves_a_save_and_a_fresh_reload() {
    use rustgit_client::worker::{Kind, Request, Response, Worker};
    use std::{
        sync::Arc,
        thread,
        time::{Duration, Instant},
    };
    let fixture = Fixture::new();
    let path = fixture.path.join("file.txt");
    fs::write(&path, "disk before").unwrap();
    let original = Arc::new(
        fixture
            .repo
            .editor_file("file.txt".as_ref())
            .unwrap()
            .version,
    );
    let (worker, events) = Worker::new();
    assert!(worker.submit(
        1,
        Some(fixture.repo.clone()),
        Request::SaveProjectFile(original.clone(), Arc::new("saved memory".into()))
    ));
    assert!(worker.submit(
        2,
        Some(fixture.repo.clone()),
        Request::EditorConflictDiff(7, "file.txt".into(), Arc::new("preview memory".into()), 0)
    ));
    worker.cancel_editor_conflict_diff(3);
    assert!(worker.submit(
        4,
        Some(fixture.repo.clone()),
        Request::ReloadEditor(7, original.clone())
    ));
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut saved = false;
    let mut loaded = false;
    while !(saved && loaded) && Instant::now() < deadline {
        if let Ok(event) = events.try_recv() {
            if event.kind == Kind::EditorConflictDiff {
                continue;
            }
            match event.result.unwrap() {
                Response::ProjectSaved(version) => {
                    assert_eq!(version.text_hash, hash("saved memory"));
                    saved = true;
                }
                Response::EditorReloaded(id, expected, result) => {
                    assert_eq!(id, 7);
                    assert!(Arc::ptr_eq(&expected, &original));
                    assert_eq!(result.unwrap().text, "saved memory");
                    loaded = true;
                }
                _ => panic!("Unexpected editor worker response"),
            }
        } else {
            thread::sleep(Duration::from_millis(10));
        }
    }
    assert!(
        saved && loaded,
        "The save or reload was cancelled with the preview"
    );
    assert_eq!(fs::read_to_string(path).unwrap(), "saved memory");
}
