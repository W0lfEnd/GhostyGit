use crate::{
    branch_compare::{FileChange, Plan},
    git::{GitError, Repository, path_from_bytes, valid_oid},
    navigation::{Branch, same_path},
};
use std::{
    collections::{BTreeMap, BTreeSet, hash_map::DefaultHasher},
    ffi::OsString,
    fs,
    hash::{Hash, Hasher},
    io::Read,
    path::{Component, Path, PathBuf},
};

type Result<T> = std::result::Result<T, GitError>;
const PATH_LIMIT: usize = 8 * 1024 * 1024;

pub struct Prepared {
    root: PathBuf,
    branch: Branch,
    revision: String,
    head: Option<String>,
    current: Option<String>,
    checkout: Vec<PathBuf>,
    remove: Vec<PathBuf>,
    affected: Vec<PathBuf>,
    stamp: u64,
    /// The dialog needs one path or an indication that several files changed.
    modified: Vec<PathBuf>,
}

impl Prepared {
    pub fn branch(&self) -> &Branch {
        &self.branch
    }
    pub fn modified(&self) -> &[PathBuf] {
        &self.modified
    }
}

impl Repository {
    pub fn prepare_comparison_get(&self, plan: &Plan, changes: &[FileChange]) -> Result<Prepared> {
        if !same_path(&self.root, &plan.root) {
            return Err(GitError(
                "Open the original repository to get these files.".into(),
            ));
        }
        valid_oid(&plan.revision)?;
        validate_reference(&plan.branch)?;
        if changes.is_empty() {
            return Err(GitError(
                "Select at least one file to get from the branch.".into(),
            ));
        }
        let current = self.current_branch()?;
        if current.as_deref().unwrap_or("HEAD") != plan.current {
            return Err(GitError(
                "The current branch changed. Reopen the comparison.".into(),
            ));
        }
        let revision = self
            .resolve_commit(&plan.branch.reference)?
            .ok_or_else(|| {
                GitError("The selected reference was removed. Reopen the comparison.".into())
            })?;
        let mut checkout = BTreeSet::new();
        let mut remove = BTreeSet::new();
        let mut affected = BTreeSet::new();
        let mut bytes = 0usize;
        for change in changes {
            let working = change.working_path();
            if change.branch.is_none() && working.is_none() {
                return Err(GitError(
                    "The selected comparison change has no file.".into(),
                ));
            }
            for path in change
                .branch
                .as_ref()
                .map(|item| item.path.as_path())
                .into_iter()
                .chain(working)
            {
                validate_path(path)?;
                if affected.insert(path.to_path_buf()) {
                    bytes = bytes.saturating_add(path.as_os_str().len().saturating_mul(2) + 128);
                    if bytes > PATH_LIMIT {
                        return Err(GitError(
                            "The selected file paths exceed their memory limit.".into(),
                        ));
                    }
                }
            }
            if let Some(branch) = &change.branch {
                checkout.insert(branch.path.clone());
            }
            if let Some(working) = working
                && change
                    .branch
                    .as_ref()
                    .is_none_or(|branch| branch.path != working)
            {
                remove.insert(working.to_path_buf());
            }
        }
        // Git validates every selected source path before any deletion starts.
        let checkout: Vec<_> = checkout.into_iter().collect();
        let source = self.get_entries(
            &["ls-tree", "-z", "--full-tree", &revision, "--"],
            &checkout,
        )?;
        let mut entries = BTreeSet::new();
        for entry in source
            .split(|byte| *byte == 0)
            .filter(|entry| !entry.is_empty())
        {
            let tab = entry
                .iter()
                .position(|byte| *byte == b'\t')
                .ok_or_else(|| GitError("Git returned invalid source file metadata.".into()))?;
            let header = std::str::from_utf8(&entry[..tab])
                .map_err(|_| GitError("Git returned invalid source file metadata.".into()))?;
            if !header.contains(" blob ") && !header.starts_with("160000 commit ") {
                return Err(GitError(
                    "The source file type changed. Reopen the comparison.".into(),
                ));
            }
            entries.insert(path_from_bytes(&entry[tab + 1..])?);
        }
        if checkout.iter().any(|path| !entries.contains(path)) {
            return Err(GitError(
                "A selected source path was removed. Reopen the comparison.".into(),
            ));
        }
        let remove: Vec<_> = remove.into_iter().collect();
        let affected: Vec<_> = affected.into_iter().collect();
        for path in &affected {
            self.get_path(path, &remove)?;
        }
        let (stamp, modified) = self.get_state(&affected, &remove)?;
        Ok(Prepared {
            root: self.root.clone(),
            branch: plan.branch.clone(),
            revision,
            head: self.resolve_commit("HEAD")?,
            current,
            checkout,
            remove,
            affected,
            stamp,
            modified,
        })
    }

    pub fn apply_comparison_get(&self, prepared: &Prepared, overwrite: bool) -> Result<()> {
        if !same_path(&self.root, &prepared.root) {
            return Err(GitError(
                "Open the original repository to get these files.".into(),
            ));
        }
        if !overwrite && !prepared.modified.is_empty() {
            return Err(GitError(
                "Confirm replacement of the locally modified files.".into(),
            ));
        }
        if self.current_branch()? != prepared.current
            || self.resolve_commit("HEAD")? != prepared.head
            || self.resolve_commit(&prepared.branch.reference)?.as_deref()
                != Some(&prepared.revision)
        {
            return Err(GitError(
                "The repository or source revision changed. Try Get from Branch again.".into(),
            ));
        }
        if self.get_state(&prepared.affected, &prepared.remove)?.0 != prepared.stamp {
            return Err(GitError(
                "The selected files changed. Try Get from Branch again.".into(),
            ));
        }
        if !prepared.remove.is_empty() {
            // Rebased uses plain git rm. Git retains its refusal for modified deletions.
            self.path_command(&["rm"], &prepared.remove)?;
        }
        if !prepared.checkout.is_empty() {
            self.path_command(&["checkout", &prepared.revision], &prepared.checkout)?;
            self.path_command(&["add", "--ignore-errors", "-A"], &prepared.checkout)?;
        }
        Ok(())
    }

    pub(crate) fn get_entries(&self, prefix: &[&str], paths: &[PathBuf]) -> Result<Vec<u8>> {
        let mut output = Vec::new();
        let mut start = 0;
        while start < paths.len() {
            let mut end = start;
            let mut length = 0;
            while end < paths.len()
                && (end == start || length + paths[end].as_os_str().len() < 4096)
            {
                length += paths[end].as_os_str().len() + 4;
                end += 1;
            }
            let mut args: Vec<OsString> = prefix.iter().map(OsString::from).collect();
            args.extend(
                paths[start..end]
                    .iter()
                    .map(|path| path.as_os_str().to_owned()),
            );
            let page = self.run(args, None, PATH_LIMIT)?;
            if page.truncated || output.len() + page.stdout.len() > PATH_LIMIT {
                return Err(GitError(
                    "The selected file metadata exceeds its memory limit.".into(),
                ));
            }
            output.extend_from_slice(&page.stdout);
            start = end;
        }
        Ok(output)
    }

    pub(crate) fn get_state(
        &self,
        affected: &[PathBuf],
        remove: &[PathBuf],
    ) -> Result<(u64, Vec<PathBuf>)> {
        let index = self.get_entries(&["ls-files", "--stage", "-z", "--"], affected)?;
        let mut tracked = BTreeSet::new();
        for entry in index
            .split(|byte| *byte == 0)
            .filter(|entry| !entry.is_empty())
        {
            let tab = entry
                .iter()
                .position(|byte| *byte == b'\t')
                .ok_or_else(|| GitError("Git returned invalid index file metadata.".into()))?;
            tracked.insert(path_from_bytes(&entry[tab + 1..])?);
        }
        let changes = self.changes()?;
        let status: BTreeMap<_, _> = changes
            .iter()
            .flat_map(|change| {
                std::iter::once((&change.path, (change.index, change.worktree))).chain(
                    change
                        .original_path
                        .as_ref()
                        .map(|path| (path, (change.index, change.worktree))),
                )
            })
            .collect();
        let mut hash = DefaultHasher::new();
        index.hash(&mut hash);
        let mut modified = Vec::new();
        let mut buffer = [0; 64 * 1024];
        for path in affected {
            path.hash(&mut hash);
            status.get(path).hash(&mut hash);
            let absolute = self.get_path(path, remove)?;
            let metadata = match fs::symlink_metadata(&absolute) {
                Ok(metadata) => Some(metadata),
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                    ) =>
                {
                    None
                }
                Err(error) => return Err(error.into()),
            };
            let known = tracked.contains(path)
                || metadata.as_ref().is_some_and(|item| item.is_dir())
                    && tracked
                        .range(path.clone()..)
                        .next()
                        .is_some_and(|entry| entry.starts_with(path));
            if modified.len() < 2 && (status.contains_key(path) || metadata.is_some() && !known) {
                modified.push(absolute.clone());
            }
            metadata.is_some().hash(&mut hash);
            if let Some(metadata) = metadata {
                #[cfg(windows)]
                {
                    use std::os::windows::fs::MetadataExt;
                    if metadata.file_attributes() & 0x400 != 0 && !metadata.file_type().is_symlink()
                    {
                        return Err(GitError("The selected file is a directory junction or an unsupported reparse point.".into()));
                    }
                }
                (
                    metadata.len(),
                    metadata.modified().ok(),
                    metadata.file_type().is_symlink(),
                    metadata.is_dir(),
                )
                    .hash(&mut hash);
                if metadata.file_type().is_symlink() {
                    fs::read_link(absolute)?.hash(&mut hash);
                } else if metadata.is_file() {
                    let mut file = fs::File::open(absolute)?;
                    loop {
                        let read = file.read(&mut buffer)?;
                        if read == 0 {
                            break;
                        }
                        hash.write(&buffer[..read]);
                    }
                }
            }
        }
        Ok((hash.finish(), modified))
    }

    pub(crate) fn get_path(&self, path: &Path, remove: &[PathBuf]) -> Result<PathBuf> {
        validate_path(path)?;
        let mut absolute = self.root.clone();
        let mut relative = PathBuf::new();
        let mut parts = path.components().peekable();
        while let Some(part) = parts.next() {
            absolute.push(part);
            relative.push(part);
            if parts.peek().is_some() {
                match fs::symlink_metadata(&absolute) {
                    Ok(metadata) => {
                        #[cfg(windows)]
                        let link = {
                            use std::os::windows::fs::MetadataExt;
                            metadata.file_attributes() & 0x400 != 0
                        };
                        #[cfg(not(windows))]
                        let link = metadata.file_type().is_symlink();
                        if link || !metadata.is_dir() && remove.binary_search(&relative).is_err() {
                            return Err(GitError(
                                "The selected path crosses a symbolic link or a non-directory."
                                    .into(),
                            ));
                        }
                        if !metadata.is_dir() {
                            break;
                        }
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => break,
                    Err(error) => return Err(error.into()),
                }
            }
        }
        Ok(self.root.join(path))
    }
}

fn validate_reference(branch: &Branch) -> Result<()> {
    let prefix = if branch.tag {
        "refs/tags/"
    } else if branch.local {
        "refs/heads/"
    } else {
        "refs/remotes/"
    };
    if !crate::push::valid_ref_name(&branch.name)
        || branch.reference != format!("{prefix}{}", branch.name)
    {
        return Err(GitError("Select a branch or tag to get files.".into()));
    }
    Ok(())
}

fn validate_path(path: &Path) -> Result<()> {
    if path.as_os_str().is_empty()
        || path.components().any(|part| {
            !matches!(part, Component::Normal(_))
                || part
                    .as_os_str()
                    .to_string_lossy()
                    .eq_ignore_ascii_case(".git")
        })
    {
        return Err(GitError(
            "The selected file path is outside the working tree or names Git metadata.".into(),
        ));
    }
    Ok(())
}
