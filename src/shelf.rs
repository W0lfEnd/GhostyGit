use crate::git::{Change, Diff, GitError, Repository, valid_oid};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

type Result<T> = std::result::Result<T, GitError>;
const PREFIX: &str = "refs/rustgit/shelves/";
const LIST_LIMIT: usize = 4 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Active,
    Applied,
    Deleted,
    DeletedApplied,
}
impl State {
    fn name(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Applied => "applied",
            Self::Deleted => "deleted",
            Self::DeletedApplied => "deleted-applied",
        }
    }
    pub fn deleted(self) -> bool {
        matches!(self, Self::Deleted | Self::DeletedApplied)
    }
}

#[derive(Clone, Debug)]
pub struct Shelf {
    pub id: String,
    pub oid: String,
    pub message: String,
    pub timestamp: i64,
    pub state: State,
}
impl Shelf {
    fn reference(&self) -> Result<String> {
        valid_oid(&self.oid)?;
        if self.id.is_empty()
            || self.id.len() > 80
            || !self
                .id
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit() || byte == b'-')
        {
            return Err(GitError("The shelf identifier is invalid.".into()));
        }
        Ok(format!("{PREFIX}{}/{}", self.state.name(), self.id))
    }
}

impl Repository {
    pub fn shelves(&self) -> Result<Vec<Shelf>> {
        let output = self.run(
            ["for-each-ref", "--format=%(refname)%00%(objectname)%00%(contents:subject)%00%(committerdate:unix)%00", PREFIX],
            None,
            LIST_LIMIT,
        )?;
        if output.truncated {
            return Err(GitError("The shelf list exceeds its memory limit.".into()));
        }
        let mut entries = Vec::new();
        let mut records = output.stdout.split(|byte| *byte == 0);
        while let Some(reference) = records.next() {
            let reference = String::from_utf8_lossy(reference);
            let reference = reference.trim_start_matches(['\r', '\n']);
            if reference.is_empty() {
                continue;
            }
            let mut next = || -> Result<String> {
                records
                    .next()
                    .map(|value| String::from_utf8_lossy(value).into_owned())
                    .ok_or_else(|| GitError("Git returned an incomplete shelf record.".into()))
            };
            let oid = next()?;
            let message = next()?;
            let timestamp = next()?
                .parse()
                .map_err(|_| GitError("Git returned an invalid shelf date.".into()))?;
            let Some((state, id)) = reference
                .strip_prefix(PREFIX)
                .and_then(|value| value.split_once('/'))
            else {
                return Err(GitError("Git returned an invalid shelf reference.".into()));
            };
            let state = match state {
                "active" => State::Active,
                "applied" => State::Applied,
                "deleted" => State::Deleted,
                "deleted-applied" => State::DeletedApplied,
                _ => return Err(GitError("Git returned an invalid shelf state.".into())),
            };
            let shelf = Shelf {
                id: id.into(),
                oid,
                message,
                timestamp,
                state,
            };
            shelf.reference()?;
            let shelf = Shelf {
                timestamp: shelf
                    .id
                    .split_once('-')
                    .and_then(|(nonce, _)| u128::from_str_radix(nonce, 16).ok())
                    .and_then(|nonce| i64::try_from(nonce / 1_000_000_000).ok())
                    .unwrap_or(shelf.timestamp),
                ..shelf
            };
            entries.push(shelf);
        }
        entries.sort_by(|left, right| {
            right
                .timestamp
                .cmp(&left.timestamp)
                .then_with(|| right.id.cmp(&left.id))
        });
        Ok(entries)
    }

    /// The private ref protects the saved objects before any working file changes.
    pub fn shelve_changes(&self, selected: &[Change], message: &str) -> Result<Shelf> {
        if selected.is_empty() {
            return Err(GitError("Select at least one file to shelve.".into()));
        }
        self.require_shelf_operation()?;
        if message.len() > 64 * 1024 || message.contains('\0') {
            return Err(GitError(
                "The shelf name is invalid or exceeds its size limit.".into(),
            ));
        }
        let changes = self.changes()?;
        if selected.iter().any(|change| !changes.contains(change)) {
            return Err(GitError(
                "The selected changes changed. Review them before shelving.".into(),
            ));
        }
        let paths: Vec<_> = selected
            .iter()
            .flat_map(|change| {
                std::iter::once(change.path.clone()).chain(change.original_path.clone())
            })
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        if paths.iter().any(|path| {
            fs::symlink_metadata(self.root.join(path))
                .is_ok_and(|metadata| metadata.is_dir() && !metadata.file_type().is_symlink())
        }) {
            return Err(GitError(
                "Shelving directories and submodules is not available yet.".into(),
            ));
        }
        let head = self.shelf_head()?;
        let stamp = self.get_state(&paths, &paths)?.0;
        let index_entries = self.get_entries(&["ls-files", "--stage", "-z", "--"], &paths)?;
        let base_entries =
            self.get_entries(&["ls-tree", "-r", "-z", "--full-tree", &head, "--"], &paths)?;
        if index_entries
            .split(|byte| *byte == 0)
            .chain(base_entries.split(|byte| *byte == 0))
            .any(|entry| entry.starts_with(b"160000 "))
        {
            return Err(GitError("Shelving submodules is not available yet.".into()));
        }
        let base_paths: BTreeSet<_> = base_entries
            .split(|byte| *byte == 0)
            .filter(|entry| !entry.is_empty())
            .map(|entry| {
                let tab = entry
                    .iter()
                    .position(|byte| *byte == b'\t')
                    .ok_or_else(|| GitError("Git returned invalid shelf file metadata.".into()))?;
                crate::git::path_from_bytes(&entry[tab + 1..])
            })
            .collect::<Result<_>>()?;
        let directory = self.run(["rev-parse", "--absolute-git-dir"], None, 32 * 1024)?;
        if directory.truncated {
            return Err(GitError(
                "The Git directory path exceeds its size limit.".into(),
            ));
        }
        let directory = PathBuf::from(
            String::from_utf8(directory.stdout)
                .map_err(|_| GitError("The Git directory is not UTF-8.".into()))?
                .trim_end_matches(['\r', '\n']),
        );
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let id = format!("{nonce:x}-{:x}", std::process::id());
        let index = TemporaryIndex(directory.join(format!("rustgit-shelf-index-{id}")));
        self.run_with_index(&index.0, ["read-tree", &head], None, 64 * 1024)?;
        let input = path_input(&paths)?;
        self.run_with_index(
            &index.0,
            ["update-index", "--force-remove", "-z", "--stdin"],
            Some(&input),
            64 * 1024,
        )?;
        if !index_entries.is_empty() {
            self.run_with_index(
                &index.0,
                ["update-index", "-z", "--index-info"],
                Some(&index_entries),
                64 * 1024,
            )?;
        }
        let staged = self.shelf_tree(&index.0)?;
        let staged = self.shelf_commit(&staged, &[&head], "Shelf index")?;
        self.run_with_index(&index.0, ["read-tree", &head], None, 64 * 1024)?;
        let working_paths: Vec<_> = paths
            .iter()
            .filter(|path| {
                base_paths.contains(*path) || fs::symlink_metadata(self.root.join(path)).is_ok()
            })
            .cloned()
            .collect();
        if !working_paths.is_empty() {
            self.run_with_index(
                &index.0,
                ["add", "-A", "--pathspec-from-file=-", "--pathspec-file-nul"],
                Some(&path_input(&working_paths)?),
                64 * 1024,
            )?;
        }
        let working = self.shelf_tree(&index.0)?;
        let oid = self.shelf_commit(
            &working,
            &[&head, &staged],
            if message.trim().is_empty() {
                "Unnamed"
            } else {
                message
            },
        )?;
        if self.shelf_head()? != head || self.get_state(&paths, &paths)?.0 != stamp {
            return Err(GitError(
                "The selected files changed. Try Shelve Changes again.".into(),
            ));
        }
        let shelf = Shelf {
            id,
            oid,
            message: message.into(),
            timestamp: 0,
            state: State::Active,
        };
        let reference = shelf.reference()?;
        self.run(
            [
                "update-ref",
                &reference,
                &shelf.oid,
                &"0".repeat(shelf.oid.len()),
            ],
            None,
            64 * 1024,
        )?;
        let rollback = (|| {
            if self.shelf_head()? != head || self.get_state(&paths, &paths)?.0 != stamp {
                return Err(GitError("The selected files changed after saving the shelf. The working files stay intact.".into()));
            }
            let tracked: Vec<_> = selected
                .iter()
                .filter(|change| !change.untracked())
                .flat_map(|change| {
                    std::iter::once(change.path.clone()).chain(change.original_path.clone())
                })
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            if !tracked.is_empty() {
                self.path_command(
                    &["restore", "--source", &head, "--staged", "--worktree"],
                    &tracked,
                )?;
            }
            for change in selected.iter().filter(|change| change.untracked()) {
                fs::remove_file(self.root.join(&change.path))?;
            }
            Ok::<_, GitError>(())
        })();
        if let Err(error) = rollback {
            return Err(GitError(format!(
                "{error}\nThe saved changes remain in shelf {}.",
                shelf.id
            )));
        }
        self.shelves()?
            .into_iter()
            .find(|entry| entry.id == shelf.id)
            .ok_or_else(|| GitError(format!("The saved shelf is unavailable: {}.", shelf.id)))
    }

    pub fn apply_shelf(&self, shelf: &Shelf, remove: bool) -> Result<String> {
        self.require_shelf_operation()?;
        self.require_shelf(shelf)?;
        if shelf.state != State::Active && shelf.state != State::Applied {
            return Err(GitError(
                "Restore the deleted shelf before applying it.".into(),
            ));
        }
        if let Err(error) = self.run(["stash", "apply", &shelf.oid], None, 64 * 1024) {
            let context = self
                .remember_stash_conflicts()
                .err()
                .map_or(String::new(), |error| format!("\n{error}"));
            return Err(GitError(format!(
                "{error}\nThe saved changes remain in the shelf.{context}"
            )));
        }
        if remove && shelf.state == State::Active {
            self.move_shelf(shelf, State::Applied).map_err(|error| GitError(format!("The changes were applied. Moving the shelf to Already Unshelved failed: {error}")))?;
        }
        Ok("Changes unshelved successfully.".into())
    }

    pub fn delete_shelf(&self, shelf: &Shelf) -> Result<()> {
        self.require_shelf(shelf)?;
        let next = match shelf.state {
            State::Active => State::Deleted,
            State::Applied => State::DeletedApplied,
            _ => return Err(GitError("The shelf is already deleted.".into())),
        };
        self.move_shelf(shelf, next)
    }

    pub fn rename_shelf(&self, shelf: &Shelf, name: &str) -> Result<()> {
        self.require_shelf(shelf)?;
        if name.trim().is_empty() || name.len() > 64 * 1024 || name.contains('\0') {
            return Err(GitError("Enter a shelf name within 64 KiB.".into()));
        }
        let output = self.run(["rev-list", "--parents", "-n", "1", &shelf.oid], None, 4096)?;
        let text = String::from_utf8_lossy(&output.stdout);
        let parents: Vec<_> = text.split_whitespace().skip(1).collect();
        if output.truncated || parents.len() != 2 {
            return Err(GitError("The shelf has invalid parent revisions.".into()));
        }
        for parent in &parents {
            valid_oid(parent)?;
        }
        let tree = self.run(
            ["rev-parse", &format!("{}^{{tree}}", shelf.oid)],
            None,
            4096,
        )?;
        let tree = String::from_utf8_lossy(&tree.stdout);
        valid_oid(tree.trim())?;
        let oid = self.shelf_commit(tree.trim(), &parents, name)?;
        self.run(
            ["update-ref", &shelf.reference()?, &oid, &shelf.oid],
            None,
            64 * 1024,
        )?;
        Ok(())
    }

    pub fn restore_shelf(&self, shelf: &Shelf) -> Result<()> {
        self.require_shelf(shelf)?;
        let next = match shelf.state {
            State::Deleted => State::Active,
            State::DeletedApplied => State::Applied,
            _ => return Err(GitError("The shelf is not deleted.".into())),
        };
        self.move_shelf(shelf, next)
    }

    pub fn shelf_diff(&self, shelf: &Shelf, path: &Path) -> Result<Diff> {
        self.require_shelf(shelf)?;
        self.stash_diff(&shelf.oid, path)
    }

    fn require_shelf(&self, shelf: &Shelf) -> Result<()> {
        let reference = shelf.reference()?;
        let output = self.run(["rev-parse", "--verify", &reference], None, 4096)?;
        if String::from_utf8_lossy(&output.stdout).trim() != shelf.oid {
            return Err(GitError(
                "The shelf changed. Refresh Shelf before continuing.".into(),
            ));
        }
        Ok(())
    }

    fn move_shelf(&self, shelf: &Shelf, state: State) -> Result<()> {
        let old = shelf.reference()?;
        let new = Shelf {
            state,
            ..shelf.clone()
        }
        .reference()?;
        let input = format!(
            "start\ncreate {new} {}\ndelete {old} {}\nprepare\ncommit\n",
            shelf.oid, shelf.oid
        );
        self.run(["update-ref", "--stdin"], Some(input.as_bytes()), 64 * 1024)?;
        Ok(())
    }

    fn require_shelf_operation(&self) -> Result<()> {
        if self.merge_in_progress()?
            || self.operation_in_progress()?
            || self.changes()?.iter().any(Change::conflicted)
        {
            return Err(GitError(
                "Finish the current Git operation and resolve conflicts first.".into(),
            ));
        }
        Ok(())
    }

    fn shelf_head(&self) -> Result<String> {
        let output = self
            .run(["rev-parse", "--verify", "HEAD"], None, 4096)
            .map_err(|_| GitError("Create the first commit before shelving changes.".into()))?;
        let id = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        valid_oid(&id)?;
        Ok(id)
    }

    fn shelf_tree(&self, index: &Path) -> Result<String> {
        let output = self.run_with_index(index, ["write-tree"], None, 4096)?;
        let id = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        valid_oid(&id)?;
        Ok(id)
    }

    fn shelf_commit(&self, tree: &str, parents: &[&str], message: &str) -> Result<String> {
        let mut args = vec![
            "-c",
            "user.name=RustGit",
            "-c",
            "user.email=shelf@rustgit.invalid",
            "commit-tree",
            tree,
        ];
        for parent in parents {
            args.extend(["-p", parent]);
        }
        let output = self.run(args, Some(message.as_bytes()), 4096)?;
        let id = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        valid_oid(&id)?;
        Ok(id)
    }
}

fn path_input(paths: &[PathBuf]) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    for path in paths {
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            bytes.extend_from_slice(path.as_os_str().as_bytes());
        }
        #[cfg(not(unix))]
        bytes.extend_from_slice(
            path.to_str()
                .ok_or_else(|| GitError("The selected path is not UTF-8.".into()))?
                .as_bytes(),
        );
        bytes.push(0);
    }
    Ok(bytes)
}

struct TemporaryIndex(PathBuf);
impl Drop for TemporaryIndex {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
        let _ = fs::remove_file(self.0.with_extension("lock"));
    }
}
