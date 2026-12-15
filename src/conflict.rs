use crate::{
    cancellation::Cancellation,
    git::{DIFF_LIMIT, GitError, Repository, path_from_bytes},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    ffi::OsString,
    fs,
    hash::{Hash, Hasher},
    io::{Read, Write},
    path::{Component, Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

type Result<T> = std::result::Result<T, GitError>;
const LIST_LIMIT: usize = 16 * 1024 * 1024;
const CONTEXT_LIMIT: usize = 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub mode: String,
    pub id: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Yours,
    Theirs,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Stages {
    path: PathBuf,
    entries: [Option<Entry>; 3],
}

/// Metadata only. File contents are loaded for one merge editor at a time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conflict {
    pub path: PathBuf,
    stages: Stages,
    head: String,
    reversed: bool,
}

impl Conflict {
    pub fn entry(&self, side: Side) -> Option<&Entry> {
        self.stages.entries[self.stage(side) - 1].as_ref()
    }

    pub fn base(&self) -> Option<&Entry> {
        self.stages.entries[0].as_ref()
    }

    pub fn reversed(&self) -> bool {
        self.reversed
    }

    fn stage(&self, side: Side) -> usize {
        match (side, self.reversed) {
            (Side::Yours, false) | (Side::Theirs, true) => 2,
            _ => 3,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum WorkingState {
    Missing,
    File { size: u64, hash: u64 },
    Link(PathBuf),
    Directory,
}

pub struct MergeFile {
    pub conflict: Conflict,
    pub base: String,
    pub yours: String,
    pub theirs: String,
    pub result: String,
    working: WorkingState,
    crlf: bool,
}

#[derive(Serialize, Deserialize)]
struct StashContext {
    head: String,
    conflicts: Vec<Stages>,
}

impl Repository {
    fn conflict_git_dir(&self) -> Result<PathBuf> {
        let output = self.run(["rev-parse", "--absolute-git-dir"], None, 32 * 1024)?;
        if output.truncated {
            return Err(GitError(
                "The Git directory path exceeds its size limit.".into(),
            ));
        }
        let path = path_from_bytes(output.stdout.trim_ascii_end())?;
        Ok(path)
    }

    fn conflict_head(&self) -> Result<String> {
        let output = self.run(["rev-parse", "--verify", "HEAD"], None, 4096)?;
        let head = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        crate::git::valid_oid(&head)?;
        Ok(head)
    }

    fn conflict_stages(&self) -> Result<Vec<Stages>> {
        let output = self.run(["ls-files", "--unmerged", "-z"], None, LIST_LIMIT)?;
        if output.truncated {
            return Err(GitError("The conflict list exceeds its size limit.".into()));
        }
        parse_stages(&output.stdout)
    }

    pub fn conflicts(&self) -> Result<Vec<Conflict>> {
        let stages = self.conflict_stages()?;
        if stages.is_empty() {
            return Ok(Vec::new());
        }
        let head = self.conflict_head()?;
        let directory = self.conflict_git_dir()?;
        let rebasing =
            directory.join("rebase-merge").is_dir() || directory.join("rebase-apply").is_dir();
        let another_operation = ["MERGE_HEAD", "CHERRY_PICK_HEAD", "REVERT_HEAD", "sequencer"]
            .iter()
            .any(|name| directory.join(name).exists());
        let stash = read_stash_context(&directory)?;
        Ok(stages
            .into_iter()
            .map(|stages| {
                let reversed = rebasing
                    || !another_operation
                        && stash.as_ref().is_some_and(|context| {
                            context.head == head && context.conflicts.contains(&stages)
                        });
                Conflict {
                    path: stages.path.clone(),
                    stages,
                    head: head.clone(),
                    reversed,
                }
            })
            .collect())
    }

    /// Stash restore uses the reverse provider in Rebased, including after restart.
    pub(crate) fn remember_stash_conflicts(&self) -> Result<()> {
        let conflicts = self.conflict_stages()?;
        if conflicts.is_empty() {
            return Ok(());
        }
        let context = StashContext {
            head: self.conflict_head()?,
            conflicts,
        };
        let data = serde_json::to_vec(&context).map_err(|error| GitError(error.to_string()))?;
        if data.len() > CONTEXT_LIMIT {
            return Err(GitError(
                "The stash conflict state exceeds its size limit.".into(),
            ));
        }
        atomic_write(
            &self
                .conflict_git_dir()?
                .join("rustgit-stash-conflicts.json"),
            &data,
            None,
        )
    }

    fn require_conflict(&self, expected: &Conflict) -> Result<()> {
        if !self.conflicts()?.iter().any(|current| current == expected) {
            return Err(GitError(
                "The conflict changed. Reopen the file before resolving it.".into(),
            ));
        }
        Ok(())
    }

    /// Yours/Theirs follow the reference provider, rather than raw Git stage names.
    pub fn accept_conflict(&self, conflict: &Conflict, side: Side) -> Result<String> {
        self.require_conflict(conflict)?;
        let path = self.conflict_working_path(&conflict.path)?;
        if conflict
            .entry(side)
            .is_some_and(|entry| entry.mode == "160000")
            || fs::symlink_metadata(&path)
                .is_ok_and(|metadata| metadata.is_dir() && !is_link(&metadata))
        {
            return Err(GitError(
                "Resolve the submodule or directory conflict separately.".into(),
            ));
        }
        if conflict.entry(side).is_none() {
            self.run(
                vec![
                    OsString::from("rm"),
                    "--force".into(),
                    "--sparse".into(),
                    "--".into(),
                    conflict.path.as_os_str().to_owned(),
                ],
                None,
                64 * 1024,
            )?;
        } else {
            self.run(
                vec![
                    OsString::from("checkout"),
                    if conflict.stage(side) == 2 {
                        "--ours"
                    } else {
                        "--theirs"
                    }
                    .into(),
                    "--".into(),
                    conflict.path.as_os_str().to_owned(),
                ],
                None,
                64 * 1024,
            )?;
            self.require_conflict(conflict)?;
            self.stage_merge_file(&conflict.path)?;
        }
        Ok(format!("Resolved {}.", conflict.path.display()))
    }

    pub fn load_merge_file(&self, conflict: &Conflict) -> Result<MergeFile> {
        self.require_conflict(conflict)?;
        if conflict
            .stages
            .entries
            .iter()
            .flatten()
            .any(|entry| !matches!(entry.mode.as_str(), "100644" | "100755"))
        {
            return Err(GitError(
                "This conflict cannot be opened as a text merge.".into(),
            ));
        }
        let path = self.conflict_working_path(&conflict.path)?;
        if fs::symlink_metadata(&path).is_ok_and(|metadata| metadata.len() > DIFF_LIMIT as u64) {
            return Err(GitError("This file exceeds the 2 MiB text merge limit. Accept a side or use another editor.".into()));
        }
        let before = working_state(&path)?;
        if matches!(before, WorkingState::Directory | WorkingState::Link(_)) {
            return Err(GitError(
                "This conflict cannot be opened as a text merge.".into(),
            ));
        }
        let working = read_working_text(&path)?;
        let crlf = working.contains("\r\n");
        let result = normalize_text(working);
        let read = |entry: Option<&Entry>| -> Result<String> {
            let Some(entry) = entry else {
                return Ok(String::new());
            };
            let output = self.run(["cat-file", "blob", &entry.id], None, DIFF_LIMIT)?;
            if output.truncated {
                return Err(GitError("This file exceeds the 2 MiB text merge limit. Accept a side or use another editor.".into()));
            }
            Ok(normalize_text(decode_text(output.stdout)?))
        };
        let yours = read(conflict.entry(Side::Yours))?;
        let theirs = read(conflict.entry(Side::Theirs))?;
        // The reference uses the working file when an add/add conflict has no base.
        let base = if conflict.base().is_some() {
            read(conflict.base())?
        } else {
            result.clone()
        };
        self.require_conflict(conflict)?;
        if working_state(&path)? != before {
            return Err(GitError(
                "The working file changed while it was loaded. Reopen it.".into(),
            ));
        }
        Ok(MergeFile {
            conflict: conflict.clone(),
            base,
            yours,
            theirs,
            result,
            working: before,
            crlf,
        })
    }

    pub fn save_merge_file(&self, file: &MergeFile, result: &str) -> Result<String> {
        if result.len() > DIFF_LIMIT || result.contains('\0') {
            return Err(GitError(
                "The merge result exceeds the text merge limits.".into(),
            ));
        }
        self.require_conflict(&file.conflict)?;
        let path = self.conflict_working_path(&file.conflict.path)?;
        if working_state(&path)? != file.working {
            return Err(GitError(
                "The working file changed. Reopen it before saving the merge result.".into(),
            ));
        }
        let permissions = fs::symlink_metadata(&path)
            .ok()
            .map(|metadata| metadata.permissions());
        let encoded = if file.crlf {
            normalize_text(result.to_owned()).replace('\n', "\r\n")
        } else {
            normalize_text(result.to_owned())
        };
        atomic_write(&path, encoded.as_bytes(), permissions)?;
        self.require_conflict(&file.conflict).map_err(|error| {
            GitError(format!(
                "The working file was saved, but was not staged: {error}"
            ))
        })?;
        self.stage_merge_file(&file.conflict.path)
            .map_err(|error| {
                GitError(format!(
                    "The working file was saved, but staging failed: {error}"
                ))
            })?;
        Ok(format!("Resolved {}.", file.conflict.path.display()))
    }

    fn stage_merge_file(&self, path: &Path) -> Result<()> {
        self.run(
            vec![
                "add".into(),
                OsString::from("--force"),
                "--sparse".into(),
                "--".into(),
                path.as_os_str().to_owned(),
            ],
            None,
            64 * 1024,
        )?;
        Ok(())
    }

    fn conflict_working_path(&self, path: &Path) -> Result<PathBuf> {
        if path.as_os_str().is_empty()
            || path
                .components()
                .any(|part| !matches!(part, Component::Normal(_)))
        {
            return Err(GitError(
                "The conflict path is not relative to the repository.".into(),
            ));
        }
        let mut absolute = self.root.clone();
        let mut components = path.components().peekable();
        while let Some(component) = components.next() {
            absolute.push(component);
            if components.peek().is_some() {
                let metadata = fs::symlink_metadata(&absolute)?;
                if !metadata.is_dir() || is_link(&metadata) {
                    return Err(GitError(
                        "The conflict path crosses a symbolic link or a non-directory.".into(),
                    ));
                }
            }
        }
        Ok(absolute)
    }
}

fn parse_stages(data: &[u8]) -> Result<Vec<Stages>> {
    let mut paths: BTreeMap<PathBuf, [Option<Entry>; 3]> = BTreeMap::new();
    for record in data
        .split(|byte| *byte == 0)
        .filter(|part| !part.is_empty())
    {
        let tab = record
            .iter()
            .position(|byte| *byte == b'\t')
            .ok_or_else(|| GitError("Invalid conflict record.".into()))?;
        let fields = std::str::from_utf8(&record[..tab])
            .map_err(|_| GitError("Invalid conflict metadata.".into()))?;
        let fields: Vec<_> = fields.split(' ').collect();
        if fields.len() != 3 || !matches!(fields[0], "100644" | "100755" | "120000" | "160000") {
            return Err(GitError("Invalid conflict mode.".into()));
        }
        crate::git::valid_oid(fields[1])?;
        let stage = match fields[2] {
            "1" => 0,
            "2" => 1,
            "3" => 2,
            _ => return Err(GitError("Invalid conflict stage.".into())),
        };
        let path = path_from_bytes(&record[tab + 1..])?;
        let entries = paths.entry(path).or_default();
        if entries[stage].is_some() {
            return Err(GitError("Duplicate conflict stage.".into()));
        }
        entries[stage] = Some(Entry {
            mode: fields[0].to_owned(),
            id: fields[1].to_owned(),
        });
    }
    Ok(paths
        .into_iter()
        .map(|(path, entries)| Stages { path, entries })
        .collect())
}

fn read_stash_context(directory: &Path) -> Result<Option<StashContext>> {
    let file = match fs::File::open(directory.join("rustgit-stash-conflicts.json")) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let mut data = Vec::new();
    file.take(CONTEXT_LIMIT as u64 + 1).read_to_end(&mut data)?;
    if data.len() > CONTEXT_LIMIT {
        return Err(GitError(
            "The stash conflict state exceeds its size limit.".into(),
        ));
    }
    let state = serde_json::from_slice(&data)
        .map_err(|error| GitError(format!("Cannot read the stash conflict state: {error}")))?;
    Ok(Some(state))
}

fn read_working_text(path: &Path) -> Result<String> {
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(String::new()),
        Err(error) => return Err(error.into()),
    };
    let mut data = Vec::new();
    file.take(DIFF_LIMIT as u64 + 1).read_to_end(&mut data)?;
    if data.len() > DIFF_LIMIT {
        return Err(GitError(
            "This file exceeds the 2 MiB text merge limit. Accept a side or use another editor."
                .into(),
        ));
    }
    decode_text(data)
}

fn decode_text(data: Vec<u8>) -> Result<String> {
    if data.contains(&0) {
        return Err(GitError(
            "This is a binary file. Accept a side or use another editor.".into(),
        ));
    }
    String::from_utf8(data).map_err(|_| {
        GitError("This file is not UTF-8. Accept a side or use another editor.".into())
    })
}

fn normalize_text(text: String) -> String {
    if text.contains("\r\n") {
        text.replace("\r\n", "\n")
    } else {
        text
    }
}

fn working_state(path: &Path) -> Result<WorkingState> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(WorkingState::Missing);
        }
        Err(error) => return Err(error.into()),
    };
    if is_link(&metadata) {
        return Ok(WorkingState::Link(fs::read_link(path)?));
    }
    if metadata.is_dir() {
        return Ok(WorkingState::Directory);
    }
    if !metadata.is_file() {
        return Err(GitError("The conflict is not a regular file.".into()));
    }
    let mut file = fs::File::open(path)?;
    let mut buffer = [0u8; 16 * 1024];
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    let mut size = 0;
    loop {
        if Cancellation::current().is_some_and(|token| token.is_cancelled()) {
            return Err(GitError("The merge file read was cancelled.".into()));
        }
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hash.write(&buffer[..count]);
        size += count as u64;
    }
    metadata.permissions().readonly().hash(&mut hash);
    Ok(WorkingState::File {
        size,
        hash: hash.finish(),
    })
}

fn is_link(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

fn atomic_write(path: &Path, data: &[u8], permissions: Option<fs::Permissions>) -> Result<()> {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let temporary =
        path.with_file_name(format!(".rustgit-merge-{}-{nonce}.tmp", std::process::id()));
    let result = (|| -> std::io::Result<()> {
        let mut file = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&temporary)?;
        file.write_all(data)?;
        file.sync_all()?;
        if let Some(permissions) = permissions {
            file.set_permissions(permissions)?;
        }
        drop(file);
        fs::rename(&temporary, path)
    })();
    let _ = fs::remove_file(temporary);
    result.map_err(Into::into)
}
