use rustgit_client::{
    branch_merge::{Attempt, Outcome, SmartMerge},
    conflict::Side,
    git::Repository,
    navigation::Branch,
};
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
    time::{SystemTime, UNIX_EPOCH},
};

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "rustgit-branch-merge-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let result = Self(root);
        for args in [
            vec!["init", "--initial-branch=main"],
            vec!["config", "user.name", "Merge Test"],
            vec!["config", "user.email", "merge@example.invalid"],
            vec!["config", "commit.gpgsign", "false"],
            vec!["config", "core.autocrlf", "false"],
            vec!["config", "core.hooksPath", ".git/hooks"],
        ] {
            result.git(&args);
        }
        result.write("file.txt", "top\nmiddle\nbottom\n");
        result.commit("Base");
        result
    }
    fn output(&self, args: &[&str]) -> Output {
        Command::new("git")
            .arg("-C")
            .arg(&self.0)
            .args(args)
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
    fn write(&self, path: &str, text: &str) {
        fs::write(self.0.join(path), text).unwrap();
    }
    fn commit(&self, message: &str) -> String {
        self.git(&["add", "--all"]);
        self.git(&["commit", "--allow-empty", "-m", message]);
        self.git(&["rev-parse", "HEAD"])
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
        self.write("file.txt", "top\nmiddle\nfeature bottom\n");
        self.commit("Feature");
        self.git(&["switch", "main"]);
    }
    fn local(&self) {
        self.write("file.txt", "staged top\nmiddle\nbottom\n");
        self.git(&["add", "file.txt"]);
        self.write("file.txt", "working top\nmiddle\nbottom\n");
    }
    fn long_feature(&self) {
        self.write("file.txt", &long_content("top", "bottom"));
        self.commit("Extended base");
        self.git(&["switch", "-c", "feature"]);
        self.write("file.txt", &long_content("top", "feature bottom"));
        self.commit("Feature");
        self.git(&["switch", "main"]);
    }
    fn long_local(&self) {
        self.write("file.txt", &long_content("staged top", "bottom"));
        self.git(&["add", "file.txt"]);
        self.write("file.txt", &long_content("working top", "bottom"));
    }
    fn smart(&self) -> SmartMerge {
        match self
            .repo()
            .merge_branch(&self.branch("feature"), "main")
            .unwrap()
        {
            Attempt::Smart(smart) => smart,
            _ => panic!("expected smart merge confirmation"),
        }
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn complete(attempt: Attempt) -> Outcome {
    match attempt {
        Attempt::Complete(outcome) => outcome,
        _ => panic!("unexpected smart merge request"),
    }
}
fn long_content(top: &str, bottom: &str) -> String {
    format!("{top}\n{}{bottom}\n", "middle\n".repeat(12))
}

#[test]
fn fast_forward_and_up_to_date_preserve_nonoverlapping_local_changes_and_offer_delete() {
    let fixture = Fixture::new();
    fixture.git(&["switch", "-c", "feature"]);
    fixture.write("feature.txt", "feature\n");
    let tip = fixture.commit("Feature");
    fixture.git(&["switch", "main"]);
    fixture.local();
    fixture.write("untracked.txt", "keep\n");
    let outcome = complete(
        fixture
            .repo()
            .merge_branch(&fixture.branch("feature"), "main")
            .unwrap(),
    );
    assert!(!outcome.warning && !outcome.conflicts);
    assert!(outcome.delete_offer.is_some());
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), tip);
    assert_eq!(
        fixture.git(&["show", ":file.txt"]),
        "staged top\nmiddle\nbottom"
    );
    assert_eq!(
        fs::read_to_string(fixture.0.join("file.txt")).unwrap(),
        "working top\nmiddle\nbottom\n"
    );
    assert_eq!(
        fs::read_to_string(fixture.0.join("untracked.txt")).unwrap(),
        "keep\n"
    );
    let repeated = complete(
        fixture
            .repo()
            .merge_branch(&fixture.branch("feature"), "main")
            .unwrap(),
    );
    assert_eq!(repeated.message, "Already up to date.");
    assert!(repeated.delete_offer.is_some());
}

#[test]
fn divergent_merge_uses_full_ref_names_and_preserves_remote_and_tag_identity() {
    let fixture = Fixture::new();
    fixture.git(&["switch", "-c", "feature"]);
    fixture.write("feature.txt", "feature\n");
    let feature = fixture.commit("Feature");
    fixture.git(&["switch", "main"]);
    fixture.write("main.txt", "main\n");
    let main = fixture.commit("Main");
    fixture.git(&["tag", "feature"]);
    fixture.git(&["update-ref", "refs/remotes/origin/feature", &feature]);
    complete(
        fixture
            .repo()
            .merge_branch(&fixture.branch("feature"), "main")
            .unwrap(),
    );
    let parents = fixture.git(&["rev-list", "--parents", "-n", "1", "HEAD"]);
    assert!(parents.ends_with(&format!("{main} {feature}")));
    assert_eq!(fixture.git(&["rev-parse", "refs/tags/feature"]), main);
    assert!(
        complete(
            fixture
                .repo()
                .merge_branch(&fixture.branch("origin/feature"), "main")
                .unwrap()
        )
        .delete_offer
        .is_none()
    );
    let menu = fixture
        .repo()
        .navigation_menu(&rustgit_client::branch_menu::Preferences::default())
        .unwrap();
    let tag = menu
        .references
        .iter()
        .find(|branch| branch.tag && branch.name == "feature")
        .unwrap();
    assert!(
        complete(fixture.repo().merge_branch(tag, "main").unwrap())
            .delete_offer
            .is_none()
    );
}

#[test]
fn smart_merge_preserves_both_index_versions_untracked_files_and_an_older_stash() {
    let fixture = Fixture::new();
    fixture.long_feature();
    fixture.write("file.txt", "older saved work\n");
    fixture.git(&["stash", "push", "-m", "Earlier stash"]);
    let old = fixture.git(&["rev-parse", "refs/stash"]);
    fixture.long_local();
    fixture.write("untracked.txt", "keep\n");
    let head = fixture.git(&["rev-parse", "HEAD"]);
    let index = fixture.git(&["write-tree"]);
    let smart = fixture.smart();
    assert_eq!(smart.paths, vec![PathBuf::from("file.txt")]);
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), head);
    assert_eq!(fixture.git(&["write-tree"]), index);
    assert_eq!(fixture.git(&["rev-parse", "refs/stash"]), old);
    let outcome = fixture.repo().smart_merge_branch(&smart).unwrap();
    assert!(!outcome.warning && !outcome.conflicts);
    assert_eq!(
        fixture.git(&["show", ":file.txt"]),
        long_content("staged top", "feature bottom").trim_end()
    );
    assert_eq!(
        fs::read_to_string(fixture.0.join("file.txt")).unwrap(),
        long_content("working top", "feature bottom")
    );
    assert_eq!(fixture.git(&["rev-parse", "refs/stash"]), old);
    assert!(fixture.repo().saved_updates().unwrap().is_empty());
    assert_eq!(
        fs::read_to_string(fixture.0.join("untracked.txt")).unwrap(),
        "keep\n"
    );
}

#[test]
fn an_index_restore_failure_keeps_both_local_versions_in_a_persistent_saved_stash() {
    let fixture = Fixture::new();
    fixture.feature();
    fixture.local();
    let outcome = fixture.repo().smart_merge_branch(&fixture.smart()).unwrap();
    assert!(outcome.warning);
    let saved = fixture.repo().saved_updates().unwrap().remove(0);
    assert_eq!(saved.phase, rustgit_client::stash::Phase::Failed);
    assert_eq!(
        fixture.git(&["show", &format!("{}:file.txt", saved.id)]),
        "working top\nmiddle\nbottom"
    );
    assert_eq!(
        fixture.git(&["show", &format!("{}^2:file.txt", saved.id)]),
        "staged top\nmiddle\nbottom"
    );
    assert_eq!(
        Repository::open(&fixture.0)
            .unwrap()
            .saved_updates()
            .unwrap()[0]
            .id,
        saved.id
    );
}

#[test]
fn smart_confirmation_rejects_changed_refs_heads_and_repositories_before_stashing() {
    let fixture = Fixture::new();
    fixture.feature();
    fixture.local();
    let smart = fixture.smart();
    let source = fixture.git(&["rev-parse", "feature"]);
    let head = fixture.git(&["rev-parse", "HEAD"]);
    fixture.git(&["update-ref", "refs/heads/feature", &head]);
    assert!(fixture.repo().smart_merge_branch(&smart).is_err());
    fixture.git(&["update-ref", "refs/heads/feature", &source]);
    fixture.git(&["update-ref", "refs/heads/main", &source]);
    assert!(fixture.repo().smart_merge_branch(&smart).is_err());
    fixture.git(&["update-ref", "refs/heads/main", &head]);
    assert!(Fixture::new().repo().smart_merge_branch(&smart).is_err());
    assert!(fixture.git(&["stash", "list"]).is_empty());
    assert!(fixture.repo().saved_updates().unwrap().is_empty());
    assert_eq!(
        fs::read_to_string(fixture.0.join("file.txt")).unwrap(),
        "working top\nmiddle\nbottom\n"
    );
}

#[test]
fn merge_conflicts_complete_with_a_hook_retry_and_keep_the_original_merge_head() {
    let fixture = Fixture::new();
    fixture.feature();
    let feature = fixture.git(&["rev-parse", "feature"]);
    fixture.write("file.txt", "top\nmiddle\nmain bottom\n");
    let main = fixture.commit("Main");
    let outcome = complete(
        fixture
            .repo()
            .merge_branch(&fixture.branch("feature"), "main")
            .unwrap(),
    );
    assert!(outcome.conflicts);
    let continuation = outcome.resume.unwrap();
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), main);
    let conflict = fixture.repo().conflicts().unwrap().remove(0);
    fixture
        .repo()
        .accept_conflict(&conflict, Side::Theirs)
        .unwrap();
    fixture.write(".git/hooks/pre-commit", "#!/bin/sh\nexit 1\n");
    assert!(fixture.repo().finish_branch_merge(&continuation).is_err());
    assert!(fixture.repo().merge_in_progress().unwrap());
    fs::remove_file(fixture.0.join(".git/hooks/pre-commit")).unwrap();
    fixture.git(&["update-ref", "refs/heads/feature", &main]);
    let done = fixture.repo().finish_branch_merge(&continuation).unwrap();
    assert!(!done.conflicts);
    assert!(done.delete_offer.is_some());
    assert!(
        fixture
            .git(&["rev-list", "--parents", "-n", "1", "HEAD"])
            .ends_with(&format!("{main} {feature}"))
    );
    assert_eq!(
        fs::read_to_string(fixture.0.join("file.txt")).unwrap(),
        "top\nmiddle\nfeature bottom\n"
    );
}

#[test]
fn smart_conflicts_keep_local_work_until_merge_and_stash_conflicts_are_resolved() {
    let fixture = Fixture::new();
    fixture.feature();
    fixture.write("file.txt", "top\nmiddle\nmain bottom\n");
    fixture.commit("Main");
    fixture.write("file.txt", "top\nmiddle\nlocal bottom\n");
    let outcome = fixture.repo().smart_merge_branch(&fixture.smart()).unwrap();
    assert!(outcome.conflicts);
    let continuation = outcome.resume.unwrap();
    let saved = fixture.repo().saved_updates().unwrap().remove(0);
    assert_eq!(saved.phase, rustgit_client::stash::Phase::Ready);
    let conflict = fixture.repo().conflicts().unwrap().remove(0);
    fixture
        .repo()
        .accept_conflict(&conflict, Side::Theirs)
        .unwrap();
    let done = fixture.repo().finish_branch_merge(&continuation).unwrap();
    assert!(done.warning && done.conflicts);
    assert!(done.resume.is_none());
    assert!(!fixture.repo().merge_in_progress().unwrap());
    let conflict = fixture.repo().conflicts().unwrap().remove(0);
    fixture
        .repo()
        .accept_conflict(&conflict, Side::Yours)
        .unwrap();
    fixture
        .repo()
        .finish_stash_restore(&saved.id, true)
        .unwrap();
    assert_eq!(
        fs::read_to_string(fixture.0.join("file.txt")).unwrap(),
        "top\nmiddle\nlocal bottom\n"
    );
    assert!(fixture.repo().saved_updates().unwrap().is_empty());
}

#[test]
fn untracked_collisions_and_existing_operations_are_refused_without_saving_or_overwriting() {
    let fixture = Fixture::new();
    fixture.git(&["switch", "-c", "feature"]);
    fixture.write("new.txt", "feature\n");
    fixture.commit("Feature");
    fixture.git(&["switch", "main"]);
    fixture.write("new.txt", "untracked\n");
    let head = fixture.git(&["rev-parse", "HEAD"]);
    assert!(
        fixture
            .repo()
            .merge_branch(&fixture.branch("feature"), "main")
            .is_err()
    );
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), head);
    assert_eq!(
        fs::read_to_string(fixture.0.join("new.txt")).unwrap(),
        "untracked\n"
    );
    assert!(fixture.git(&["stash", "list"]).is_empty());
    fixture.git(&["commit", "--allow-empty", "-m", "Diverge main"]);
    let head = fixture.git(&["rev-parse", "HEAD"]);
    fixture.local();
    let index = fixture.git(&["write-tree"]);
    let smart = fixture.smart();
    assert!(fixture.repo().smart_merge_branch(&smart).is_err());
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), head);
    assert_eq!(fixture.git(&["write-tree"]), index);
    assert_eq!(
        fs::read_to_string(fixture.0.join("file.txt")).unwrap(),
        "working top\nmiddle\nbottom\n"
    );
    assert_eq!(
        fs::read_to_string(fixture.0.join("new.txt")).unwrap(),
        "untracked\n"
    );
    assert!(fixture.git(&["stash", "list"]).is_empty());
    assert!(fixture.repo().saved_updates().unwrap().is_empty());
    fixture.write(".git/CHERRY_PICK_HEAD", &head);
    assert!(
        fixture
            .repo()
            .merge_branch(&fixture.branch("feature"), "main")
            .is_err()
    );
}

#[test]
fn detached_smart_merge_and_git_autostash_and_fast_forward_preferences_are_supported() {
    let fixture = Fixture::new();
    fixture.long_feature();
    fixture.git(&["switch", "--detach", "main"]);
    fixture.long_local();
    let Attempt::Smart(smart) = fixture
        .repo()
        .merge_branch(&fixture.branch("feature"), "HEAD")
        .unwrap()
    else {
        panic!("expected detached smart merge")
    };
    let done = fixture.repo().smart_merge_branch(&smart).unwrap();
    assert!(!done.warning);
    assert_eq!(fixture.git(&["branch", "--show-current"]), "");
    assert!(fixture.repo().saved_updates().unwrap().is_empty());
    let other = Fixture::new();
    other.long_feature();
    other.write("file.txt", &long_content("working top", "bottom"));
    other.git(&["config", "merge.autoStash", "true"]);
    other.git(&["config", "merge.ff", "false"]);
    let done = complete(
        other
            .repo()
            .merge_branch(&other.branch("feature"), "main")
            .unwrap(),
    );
    assert!(!done.warning);
    assert_eq!(
        other
            .git(&["rev-list", "--parents", "-n", "1", "HEAD"])
            .split_whitespace()
            .count(),
        3
    );
    assert_eq!(
        fs::read_to_string(other.0.join("file.txt")).unwrap(),
        long_content("working top", "feature bottom")
    );
    assert!(
        other
            .repo()
            .merge_branch(&other.branch("main"), "wrong-current")
            .is_err()
    );
    other.git(&["switch", "-c", "topic"]);
    assert!(
        complete(
            other
                .repo()
                .merge_branch(&other.branch("main"), "topic")
                .unwrap()
        )
        .delete_offer
        .is_none()
    );
}
