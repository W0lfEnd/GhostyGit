use crate::git::{GitError, Repository};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{Read, Write},
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

type Result<T> = std::result::Result<T, GitError>;
const STATE_LIMIT: usize = 64 * 1024;
const ENTRY_LIMIT: usize = 128;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stash {
    pub id: String,
    pub selector: String,
    pub message: String,
    pub timestamp: i64,
}

#[derive(Clone, Debug, Default)]
pub struct CreateOptions {
    pub message: String,
    pub keep_index: bool,
    pub include_untracked: bool,
}

#[derive(Clone, Debug)]
pub struct Removal {
    root: PathBuf,
    entries: Vec<Stash>,
    selected: Option<Stash>,
}
impl Removal {
    pub fn new(root: PathBuf, entries: Vec<Stash>, selected: Option<Stash>) -> Result<Self> {
        if entries.is_empty() {
            return Err(GitError("There are no stashes to remove.".into()));
        }
        let mut bytes = 0usize;
        for (index, entry) in entries.iter().enumerate() {
            crate::git::valid_oid(&entry.id)?;
            if entry.selector != format!("stash@{{{index}}}") {
                return Err(GitError(
                    "The stash list is invalid. Refresh Stashes.".into(),
                ));
            }
            bytes = bytes
                .saturating_add(entry.id.len() + entry.selector.len() + entry.message.len() + 32);
        }
        if bytes > 4 * 1024 * 1024
            || selected
                .as_ref()
                .is_some_and(|entry| !entries.contains(entry))
        {
            return Err(GitError(
                "The selected stash is unavailable. Refresh Stashes.".into(),
            ));
        }
        Ok(Self {
            root,
            entries,
            selected,
        })
    }

    pub fn selected(&self) -> Option<&Stash> {
        self.selected.as_ref()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Phase {
    Ready,
    Restoring,
    Failed,
    Restored,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SavedUpdate {
    pub id: String,
    pub branch: String,
    pub phase: Phase,
}

impl Repository {
    pub fn create_stash(&self, options: &CreateOptions) -> Result<(Option<Stash>, String)> {
        if options.message.len() > 256 * 1024 || options.message.contains('\0') {
            return Err(GitError(
                "The stash message is invalid or exceeds 256 KiB.".into(),
            ));
        }
        let mut args = vec!["stash", "push"];
        if options.keep_index {
            args.push("--keep-index");
        }
        if options.include_untracked {
            args.push("--include-untracked");
        }
        let message = options.message.trim();
        if !message.is_empty() {
            args.extend(["--message", message]);
        }
        let output = self.run(args, None, 64 * 1024)?;
        let message = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        let created = if message.contains("No local changes to save") {
            None
        } else {
            self.stashes()?.into_iter().next()
        };
        Ok((created, message))
    }

    pub fn remove_stashes(&self, removal: &Removal) -> Result<String> {
        if !crate::navigation::same_path(&self.root, &removal.root) {
            return Err(GitError(
                "The repository changed. Open the stash confirmation again.".into(),
            ));
        }
        if self.stashes()? != removal.entries {
            return Err(GitError(
                "The stash list changed. Review it before removing stashes.".into(),
            ));
        }
        let removed: Vec<_> = if let Some(selected) = &removal.selected {
            self.run(["stash", "drop", &selected.selector], None, 64 * 1024)?;
            vec![selected.id.as_str()]
        } else {
            // The expected tip also rejects a newer stash at the ref transaction.
            self.run(
                ["update-ref", "-d", "refs/stash", &removal.entries[0].id],
                None,
                64 * 1024,
            )?;
            removal
                .entries
                .iter()
                .map(|entry| entry.id.as_str())
                .collect()
        };
        let result = (|| {
            let remaining = self.stashes()?;
            let mut saved = self.read_saved_updates()?;
            let previous = saved.len();
            saved.retain(|entry| {
                !removed.contains(&entry.id.as_str())
                    || remaining.iter().any(|stash| stash.id == entry.id)
            });
            if saved.len() != previous {
                self.write_saved_updates(&saved)?;
            }
            Ok::<_, GitError>(())
        })();
        result.map_err(|error| {
            GitError(format!(
                "The stashes were removed. Updating the saved recovery state failed: {error}"
            ))
        })?;
        Ok(if removal.selected.is_some() {
            "Stash removed."
        } else {
            "All stashes removed."
        }
        .into())
    }

    pub fn restore_stash_entry(
        &self,
        entry: &Stash,
        pop: bool,
        reinstate_index: bool,
    ) -> Result<String> {
        self.require_stash_restore(&entry.id)?;
        let removal = Removal::new(self.root.clone(), self.stashes()?, Some(entry.clone()))?;
        let mut args = vec!["stash", "apply"];
        if reinstate_index {
            args.push("--index");
        }
        args.push(&entry.id);
        self.apply_stash_command(&entry.id, args, pop.then_some(removal))
    }

    pub fn branch_from_stash_entry(&self, entry: &Stash, branch: &str) -> Result<String> {
        self.require_stash_restore(&entry.id)?;
        if !crate::push::valid_ref_name(branch) {
            return Err(GitError("Enter a valid branch name.".into()));
        }
        let removal = Removal::new(self.root.clone(), self.stashes()?, Some(entry.clone()))?;
        self.apply_stash_command(
            &entry.id,
            vec!["stash", "branch", branch, &entry.id],
            Some(removal),
        )
    }

    pub fn stash_files(&self, id: &str) -> Result<Vec<PathBuf>> {
        crate::git::valid_oid(id)?;
        let mut paths = self.commit_files(id)?;
        let index = self.run(["rev-parse", "--verify", &format!("{id}^2")], None, 4096)?;
        let index = String::from_utf8_lossy(&index.stdout).trim().to_owned();
        paths.extend(self.commit_files(&index)?);
        if let Some(untracked) = self.run_optional(
            ["rev-parse", "--verify", "--quiet", &format!("{id}^3")],
            4096,
        )? {
            let untracked = String::from_utf8_lossy(&untracked.stdout).trim().to_owned();
            paths.extend(self.commit_files(&untracked)?);
        }
        paths.sort();
        paths.dedup();
        Ok(paths)
    }

    pub fn stash_diff(&self, id: &str, path: &std::path::Path) -> Result<crate::git::Diff> {
        self.stash_diff_revision(id, path).map(|(diff, _)| diff)
    }

    pub(crate) fn stash_diff_revision(
        &self,
        id: &str,
        path: &std::path::Path,
    ) -> Result<(crate::git::Diff, String)> {
        crate::git::valid_oid(id)?;
        let working = self.commit_diff(id, path)?;
        if !working.text.trim().is_empty() || working.truncated {
            return Ok((working, id.to_owned()));
        }
        let index = self.run(["rev-parse", "--verify", &format!("{id}^2")], None, 4096)?;
        let index = String::from_utf8_lossy(&index.stdout).trim().to_owned();
        let staged = self.commit_diff(&index, path)?;
        if !staged.text.trim().is_empty() || staged.truncated {
            return Ok((staged, index));
        }
        if let Some(untracked) = self.run_optional(
            ["rev-parse", "--verify", "--quiet", &format!("{id}^3")],
            4096,
        )? {
            let revision = String::from_utf8_lossy(&untracked.stdout).trim().to_owned();
            return Ok((self.commit_diff(&revision, path)?, revision));
        }
        Ok((working, id.to_owned()))
    }

    fn saved_update_path(&self) -> Result<PathBuf> {
        let output = self.run(["rev-parse", "--absolute-git-dir"], None, 32 * 1024)?;
        if output.truncated {
            return Err(GitError(
                "The Git directory path exceeds its size limit.".into(),
            ));
        }
        let directory = String::from_utf8(output.stdout)
            .map_err(|_| GitError("The Git directory is not UTF-8.".into()))?;
        Ok(PathBuf::from(directory.trim_end_matches(['\r', '\n']))
            .join("rustgit-saved-updates.json"))
    }

    fn read_saved_updates(&self) -> Result<Vec<SavedUpdate>> {
        let file = match fs::File::open(self.saved_update_path()?) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error.into()),
        };
        let mut data = Vec::new();
        file.take(STATE_LIMIT as u64 + 1).read_to_end(&mut data)?;
        if data.len() > STATE_LIMIT {
            return Err(GitError(
                "The saved update state exceeds its size limit.".into(),
            ));
        }
        let entries: Vec<SavedUpdate> = serde_json::from_slice(&data)
            .map_err(|error| GitError(format!("Cannot read saved update state: {error}")))?;
        if entries.len() > ENTRY_LIMIT {
            return Err(GitError("Too many saved updates.".into()));
        }
        for entry in &entries {
            crate::git::valid_oid(&entry.id)?;
        }
        Ok(entries)
    }

    fn write_saved_updates(&self, entries: &[SavedUpdate]) -> Result<()> {
        let data = serde_json::to_vec(entries).map_err(|error| GitError(error.to_string()))?;
        if entries.len() > ENTRY_LIMIT || data.len() > STATE_LIMIT {
            return Err(GitError(
                "The saved update state exceeds its size limit.".into(),
            ));
        }
        let path = self.saved_update_path()?;
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let temporary = path.with_extension(format!("{}-{nonce}.tmp", std::process::id()));
        let result = (|| {
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temporary)?;
            file.write_all(&data)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&temporary, &path)
        })();
        let _ = fs::remove_file(temporary);
        result.map_err(Into::into)
    }

    pub fn saved_updates(&self) -> Result<Vec<SavedUpdate>> {
        Ok(self
            .read_saved_updates()?
            .into_iter()
            .filter(|entry| entry.phase != Phase::Restored)
            .collect())
    }

    pub(crate) fn require_saved_update_capacity(&self) -> Result<()> {
        if self.saved_updates()?.len() >= ENTRY_LIMIT {
            return Err(GitError(
                "Restore saved local changes before starting another update.".into(),
            ));
        }
        Ok(())
    }

    pub(crate) fn record_saved_update(&self, id: &str) -> Result<()> {
        crate::git::valid_oid(id)?;
        let branch = self.current_branch()?.unwrap_or_else(|| "HEAD".into());
        let mut entries = self.saved_updates()?;
        entries.push(SavedUpdate {
            id: id.into(),
            branch,
            phase: Phase::Ready,
        });
        self.write_saved_updates(&entries).map_err(|error| {
            GitError(format!(
                "{error}\nLocal changes remain saved in stash {id}."
            ))
        })
    }

    fn set_saved_phase(&self, id: &str, phase: Phase) -> Result<()> {
        let mut entries = self.read_saved_updates()?;
        let mut found = false;
        for entry in &mut entries {
            if entry.id == id {
                entry.phase = phase;
                found = true;
            }
        }
        if found {
            self.write_saved_updates(&entries)?;
        }
        Ok(())
    }

    pub fn stashes(&self) -> Result<Vec<Stash>> {
        let output = self.run(
            ["stash", "list", "-z", "--format=%H%x00%gd%x00%gs%x00%ct"],
            None,
            4 * 1024 * 1024,
        )?;
        if output.truncated {
            return Err(GitError("The stash list exceeds its memory limit.".into()));
        }
        let mut fields = output.stdout.split(|byte| *byte == 0).peekable();
        let mut entries = Vec::new();
        while let Some(id) = fields.next() {
            if id.is_empty() && fields.peek().is_none() {
                break;
            }
            let id = String::from_utf8(id.to_vec())
                .map_err(|_| GitError("Git returned an invalid stash hash.".into()))?;
            crate::git::valid_oid(&id)?;
            let mut next = || {
                fields
                    .next()
                    .map(|field| String::from_utf8_lossy(field).into_owned())
                    .ok_or_else(|| GitError("Git returned an incomplete stash record.".into()))
            };
            let selector = next()?;
            let message = next()?;
            let timestamp = next()?
                .parse()
                .map_err(|_| GitError("Git returned an invalid stash date.".into()))?;
            entries.push(Stash {
                id,
                selector,
                message,
                timestamp,
            });
        }
        Ok(entries)
    }

    pub fn restore_stash(&self, id: &str, pop: bool, reinstate_index: bool) -> Result<String> {
        self.require_stash_restore(id)?;
        let mut args = vec!["stash", "apply"];
        if reinstate_index {
            args.push("--index");
        }
        args.push(id);
        let removal = if pop { self.removal_for_id(id)? } else { None };
        self.apply_stash_command(id, args, removal)
    }

    pub fn branch_from_stash(&self, id: &str, branch: &str) -> Result<String> {
        self.require_stash_restore(id)?;
        if !crate::push::valid_ref_name(branch) {
            return Err(GitError("Enter a valid branch name.".into()));
        }
        let removal = self.removal_for_id(id)?;
        self.apply_stash_command(id, vec!["stash", "branch", branch, id], removal)
    }

    fn require_stash_restore(&self, id: &str) -> Result<()> {
        crate::git::valid_oid(id)?;
        if self.merge_in_progress()?
            || self.operation_in_progress()?
            || self.changes()?.iter().any(|change| change.conflicted())
        {
            return Err(GitError("Finish the current Git operation and resolve conflicts before restoring saved changes.".into()));
        }
        if self
            .saved_updates()?
            .iter()
            .any(|entry| entry.id == id && entry.phase != Phase::Ready)
        {
            return Err(GitError("The earlier restoration did not finish. Review the working files, resolve conflicts, then finish restoring.".into()));
        }
        Ok(())
    }

    fn apply_stash_command(
        &self,
        id: &str,
        args: Vec<&str>,
        removal: Option<Removal>,
    ) -> Result<String> {
        self.set_saved_phase(id, Phase::Restoring)?;
        if let Err(error) = self.run(args, None, 64 * 1024) {
            let state = self.set_saved_phase(id, Phase::Failed);
            let context = self.remember_stash_conflicts();
            return Err(GitError(format!(
                "{error}\nLocal changes remain saved in stash {id}.{}{}",
                state
                    .err()
                    .map_or(String::new(), |error| format!("\n{error}")),
                context
                    .err()
                    .map_or(String::new(), |error| format!("\n{error}"))
            )));
        }
        self.set_saved_phase(id, Phase::Restored).map_err(|error| {
            GitError(format!(
                "Changes were restored, but saving the restoration state failed: {error}"
            ))
        })?;
        if let Some(removal) = removal {
            self.remove_stashes(&removal).map_err(|error| {
                GitError(format!(
                    "Local changes were restored. Removing the stash failed: {error}"
                ))
            })?;
        }
        Ok("Local changes restored.".into())
    }

    pub fn finish_stash_restore(&self, id: &str, pop: bool) -> Result<String> {
        crate::git::valid_oid(id)?;
        if self.merge_in_progress()?
            || self.operation_in_progress()?
            || self.changes()?.iter().any(|change| change.conflicted())
        {
            return Err(GitError(
                "Resolve conflicts and finish the current Git operation first.".into(),
            ));
        }
        if !self
            .saved_updates()?
            .iter()
            .any(|entry| entry.id == id && matches!(entry.phase, Phase::Restoring | Phase::Failed))
        {
            return Err(GitError(
                "There is no interrupted restoration for this stash.".into(),
            ));
        }
        self.set_saved_phase(id, Phase::Restored)?;
        if pop && let Some(removal) = self.removal_for_id(id)? {
            self.remove_stashes(&removal)?;
        }
        Ok("Restoration finished.".into())
    }

    fn removal_for_id(&self, id: &str) -> Result<Option<Removal>> {
        let entries = self.stashes()?;
        let selected = entries.iter().find(|entry| entry.id == id).cloned();
        selected
            .map(|selected| Removal::new(self.root.clone(), entries, Some(selected)))
            .transpose()
    }
}
