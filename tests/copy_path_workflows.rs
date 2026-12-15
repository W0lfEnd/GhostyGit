use rustgit_client::copy_path::{Format, Paths};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

static NEXT: AtomicU64 = AtomicU64::new(0);
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "rustgit-copy-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        fs::create_dir(path.join(".git")).unwrap();
        Self(path)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn repository_paths_use_the_nearest_git_root_and_keep_the_project_content_root() {
    let fixture = Fixture::new();
    fs::create_dir_all(fixture.0.join("nested/src")).unwrap();
    fs::write(
        fixture.0.join("nested/.git"),
        "gitdir: ../.git/modules/nested\n",
    )
    .unwrap();
    fs::write(fixture.0.join("nested/src/ї.rs"), "unchanged").unwrap();
    fs::write(fixture.0.join("README.md"), "unchanged").unwrap();
    let paths = Paths::prepare(
        &fixture.0,
        vec!["nested/src/ї.rs".into(), "README.md".into()],
    )
    .unwrap();
    assert_eq!(
        paths.text(Format::ContentRoot),
        "nested/src/ї.rs\nREADME.md"
    );
    assert_eq!(paths.text(Format::RepositoryRoot), "src/ї.rs\nREADME.md");
    assert_eq!(
        fs::read_to_string(fixture.0.join("nested/src/ї.rs")).unwrap(),
        "unchanged"
    );
    let directory = Paths::prepare(&fixture.0, vec!["nested".into()]).unwrap();
    assert_eq!(directory.text(Format::ContentRoot), "nested");
    assert!(!directory.available(Format::RepositoryRoot));
    let project = Paths::prepare(&fixture.0, vec![PathBuf::new()]).unwrap();
    assert_eq!(
        project.text(Format::Name),
        fixture.0.file_name().unwrap().to_str().unwrap()
    );
    assert_eq!(Path::new(&project.text(Format::Absolute)), fixture.0);
    assert!(!project.available(Format::ContentRoot));
    assert!(!project.available(Format::RepositoryRoot));
}

#[test]
fn absent_files_are_omitted_and_path_traversal_is_refused_before_any_io_outside_the_project() {
    let fixture = Fixture::new();
    fs::write(fixture.0.join("present"), "keep").unwrap();
    let paths = Paths::prepare(
        &fixture.0,
        vec!["missing".into(), "present".into(), "present".into()],
    )
    .unwrap();
    assert_eq!(paths.len(), 1);
    assert_eq!(paths.text(Format::Name), "present");
    assert!(Paths::prepare(&fixture.0, vec!["../outside".into()]).is_err());
    assert!(Paths::prepare(&fixture.0, vec![fixture.0.join("present")]).is_err());
    assert_eq!(
        fs::read_to_string(fixture.0.join("present")).unwrap(),
        "keep"
    );
}
