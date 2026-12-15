use crate::{
    git::{Change, GitError, Repository, path_from_bytes},
    navigation::same_path,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};

type Result<T> = std::result::Result<T, GitError>;
type States = BTreeMap<PathBuf, [u8; 32]>;

pub struct Entry {
    pub change: Change,
    pub added: bool,
    moved: bool,
}

impl Entry {
    fn paths(&self) -> impl Iterator<Item = &PathBuf> {
        std::iter::once(&self.change.path)
            .chain(self.change.original_path.as_ref().filter(|_| self.moved))
    }
}

pub struct Prepared {
    root: PathBuf,
    head: Option<String>,
    branch: Option<String>,
    states: States,
    pub entries: Vec<Entry>,
    pub included: Vec<usize>,
    pub preferences: Preferences,
}

#[derive(Clone, Copy, Default, Serialize, Deserialize)]
pub struct Preferences {
    pub delete_added: bool,
    pub size: Option<[f32; 2]>,
}

impl Preferences {
    fn location(project: &Path) -> io::Result<PathBuf> {
        crate::settings::PushPreferences::location(project)
            .map(|path| path.with_extension("rollback.json"))
            .ok_or_else(|| io::Error::other("The application data directory is unavailable."))
    }

    pub fn load(project: &Path) -> io::Result<Self> {
        let mut bytes = Vec::new();
        match fs::File::open(Self::location(project)?) {
            Ok(file) => file.take(4097).read_to_end(&mut bytes)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(error) => return Err(error),
        };
        if bytes.len() > 4096 {
            return Err(io::Error::other(
                "The Rollback preferences exceed their size limit.",
            ));
        }
        let (key, preferences): (String, Self) = serde_json::from_slice(&bytes)?;
        if key != crate::settings::project_key(project)
            || preferences.size.is_some_and(|size| {
                !size
                    .iter()
                    .all(|value| value.is_finite() && (240.0..=4096.0).contains(value))
            })
        {
            return Err(io::Error::other(
                "The Rollback preferences are invalid for this project.",
            ));
        }
        Ok(preferences)
    }

    pub fn save(self, project: &Path) -> io::Result<()> {
        crate::persistence::write_json_atomic(
            &Self::location(project)?,
            &(crate::settings::project_key(project), self),
            4096,
        )
    }
}

impl Repository {
    pub fn prepare_rollback(&self, selected: &[Change]) -> Result<Prepared> {
        let changes: Vec<_> = self
            .changes()?
            .into_iter()
            .filter(|change| !change.untracked())
            .collect();
        let current: BTreeMap<_, _> = changes
            .iter()
            .map(|change| (&change.path, change))
            .collect();
        if selected.is_empty()
            || selected.iter().any(|change| {
                change.untracked() || current.get(&change.path).copied() != Some(change)
            })
        {
            return Err(GitError(
                "The selected changes are unavailable. Refresh Changes and try Rollback again."
                    .into(),
            ));
        }
        let head = self.resolve_commit("HEAD")?;
        let branch = self.current_branch()?;
        let paths: Vec<_> = changes
            .iter()
            .flat_map(|change| {
                std::iter::once(change.path.clone()).chain(change.original_path.clone())
            })
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        for path in &paths {
            self.get_path(path, &[])?;
        }
        let mut head_paths = BTreeSet::new();
        if let Some(head) = &head {
            let output =
                self.get_entries(&["ls-tree", "-r", "--name-only", "-z", head, "--"], &paths)?;
            for raw in output
                .split(|byte| *byte == 0)
                .filter(|raw| !raw.is_empty())
            {
                head_paths.insert(path_from_bytes(raw)?);
            }
        }
        let order = crate::changes::flat_order(&changes);
        let entries: Vec<_> = order
            .into_iter()
            .map(|index| {
                let change = changes[index].clone();
                let moved = (change.index == b'R' || change.worktree == b'R')
                    && change.original_path.is_some();
                let added = !moved && !head_paths.contains(&change.path);
                Entry {
                    change,
                    added,
                    moved,
                }
            })
            .collect();
        let selected: BTreeSet<_> = selected.iter().map(|change| &change.path).collect();
        let included = entries
            .iter()
            .enumerate()
            .filter_map(|(index, entry)| selected.contains(&entry.change.path).then_some(index))
            .collect();
        let states = self.rollback_states(&paths)?;
        if self.resolve_commit("HEAD")? != head
            || self.current_branch()? != branch
            || self
                .changes()?
                .into_iter()
                .filter(|change| !change.untracked())
                .collect::<Vec<_>>()
                != changes
        {
            return Err(GitError(
                "The repository changed. Try Rollback again.".into(),
            ));
        }
        Ok(Prepared {
            root: self.root.clone(),
            head,
            branch,
            states,
            entries,
            included,
            preferences: Preferences::load(&self.root)?,
        })
    }

    pub fn apply_rollback(
        &self,
        prepared: &Prepared,
        included: &[usize],
        delete_added: bool,
    ) -> Result<()> {
        if !same_path(&self.root, &prepared.root) {
            return Err(GitError(
                "Open the original repository to roll back these files.".into(),
            ));
        }
        let included: BTreeSet<_> = included.iter().copied().collect();
        if included.is_empty()
            || included
                .iter()
                .any(|index| *index >= prepared.entries.len())
        {
            return Err(GitError("Select at least one file to roll back.".into()));
        }
        if self.current_branch()? != prepared.branch
            || self.resolve_commit("HEAD")? != prepared.head
        {
            return Err(GitError(
                "The current branch or HEAD changed. Try Rollback again.".into(),
            ));
        }
        let entries: Vec<_> = included
            .iter()
            .map(|index| &prepared.entries[*index])
            .collect();
        let current = self.changes()?;
        let current: BTreeMap<_, _> = current
            .iter()
            .map(|change| (&change.path, change))
            .collect();
        if entries
            .iter()
            .any(|entry| current.get(&entry.change.path).copied() != Some(&entry.change))
        {
            return Err(GitError(
                "The selected changes changed. Try Rollback again.".into(),
            ));
        }
        let paths: Vec<_> = entries
            .iter()
            .flat_map(|entry| entry.paths().cloned())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let states = self.rollback_states(&paths)?;
        if states
            .iter()
            .any(|(path, state)| prepared.states.get(path) != Some(state))
        {
            return Err(GitError(
                "The selected files changed. Try Rollback again.".into(),
            ));
        }
        let mut unindex = Vec::new();
        let mut remove = Vec::new();
        let mut checkout = BTreeSet::new();
        for entry in entries {
            if entry.added || entry.moved {
                unindex.push(entry.change.path.clone());
            }
            if entry.moved || entry.added && delete_added {
                let path = self.get_path(&entry.change.path, &[])?;
                match fs::symlink_metadata(&path) {
                    Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => {
                        if fs::read_dir(&path)?.next().is_some() {
                            return Err(GitError(format!(
                                "The selected directory is not empty: {}",
                                entry.change.path.display()
                            )));
                        }
                        remove.push((path, true));
                    }
                    Ok(_) => remove.push((path, false)),
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                    Err(error) => return Err(error.into()),
                }
            }
            if entry.moved {
                checkout.insert(
                    entry
                        .change
                        .original_path
                        .as_ref()
                        .expect("a moved path has its original path")
                        .clone(),
                );
            } else if !entry.added {
                checkout.insert(entry.change.path.clone());
            }
        }
        if !unindex.is_empty() {
            self.path_command(&["rm", "--cached", "-f"], &unindex)?;
        }
        for (path, directory) in remove {
            if directory {
                fs::remove_dir(path)?;
            } else {
                fs::remove_file(path)?;
            }
        }
        if !checkout.is_empty() {
            self.path_command(
                &["checkout", "HEAD"],
                &checkout.into_iter().collect::<Vec<_>>(),
            )?;
        }
        Ok(())
    }

    fn rollback_states(&self, paths: &[PathBuf]) -> Result<States> {
        let output = self.get_entries(&["ls-files", "--stage", "-z", "--"], paths)?;
        let mut index = BTreeMap::<PathBuf, Vec<&[u8]>>::new();
        for raw in output
            .split(|byte| *byte == 0)
            .filter(|raw| !raw.is_empty())
        {
            let tab = raw
                .iter()
                .position(|byte| *byte == b'\t')
                .ok_or_else(|| GitError("Git returned invalid index metadata.".into()))?;
            index
                .entry(path_from_bytes(&raw[tab + 1..])?)
                .or_default()
                .push(raw);
        }
        let mut states = BTreeMap::new();
        let mut buffer = [0; 64 * 1024];
        for path in paths {
            let absolute = self.get_path(path, &[])?;
            let mut hash = Sha256::new();
            if let Some(entries) = index.get(path) {
                for entry in entries {
                    hash.update(entry);
                    hash.update([0]);
                }
            }
            match fs::symlink_metadata(&absolute) {
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                    ) =>
                {
                    hash.update([0])
                }
                Err(error) => return Err(error.into()),
                Ok(metadata) => {
                    #[cfg(windows)]
                    {
                        use std::os::windows::fs::MetadataExt;
                        if metadata.file_attributes() & 0x400 != 0
                            && !metadata.file_type().is_symlink()
                        {
                            return Err(GitError(
                                "The selected file is an unsupported reparse point.".into(),
                            ));
                        }
                    }
                    hash.update([
                        1,
                        u8::from(metadata.is_dir()),
                        u8::from(metadata.file_type().is_symlink()),
                        u8::from(metadata.permissions().readonly()),
                    ]);
                    hash.update(metadata.len().to_le_bytes());
                    if metadata.file_type().is_symlink() {
                        hash.update(fs::read_link(&absolute)?.as_os_str().as_encoded_bytes());
                    } else if metadata.is_file() {
                        let mut file = fs::File::open(&absolute)?;
                        loop {
                            let read = file.read(&mut buffer)?;
                            if read == 0 {
                                break;
                            }
                            hash.update(&buffer[..read]);
                        }
                    }
                }
            }
            states.insert(path.clone(), hash.finalize().into());
        }
        Ok(states)
    }
}
