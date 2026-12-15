use crate::git::{Change, GitError, Repository, path_from_bytes};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

type Result<T> = std::result::Result<T, GitError>;

pub(crate) fn exclusions(changes: &[Change], selected: &[PathBuf]) -> Vec<PathBuf> {
    let mut excluded: Vec<_> = changes
        .iter()
        .filter(|change| !change.untracked() && !selected.contains(&change.path))
        .map(|change| change.path.clone())
        .collect();
    excluded.sort();
    excluded
}

pub(crate) fn commit(
    repo: &Repository,
    paths: &[PathBuf],
    changes: &[Change],
    message: &str,
) -> Result<String> {
    let mut selected: HashSet<_> = paths.iter().cloned().collect();
    for change in changes {
        if selected.contains(&change.path)
            && let Some(original) = &change.original_path
        {
            selected.insert(original.clone());
        }
    }
    let mut saved = StagingArea::prepare(repo, &selected)?;
    let working: Vec<_> = changes
        .iter()
        .filter(|change| selected.contains(&change.path) && change.worktree != b' ')
        .map(|change| change.path.clone())
        .collect();
    let result = (|| {
        if !working.is_empty() {
            repo.stage(&working)?;
        }
        repo.commit(message, false)
    })();
    match (result, saved.restore()) {
        (Ok(message), Ok(())) => Ok(message),
        (Err(error), Ok(())) => Err(error),
        (Ok(message), Err(error)) => Ok(format!(
            "{message}\nCommit completed, but restoring excluded staged changes failed: {error}"
        )),
        (Err(commit), Err(restore)) => Err(GitError(format!(
            "{commit}\nRestoring excluded staged changes failed: {restore}"
        ))),
    }
}

struct StagingArea<'a> {
    repo: &'a Repository,
    restore: Vec<u8>,
    backup: Option<PathBuf>,
    active: bool,
}

impl<'a> StagingArea<'a> {
    fn prepare(repo: &'a Repository, selected: &HashSet<PathBuf>) -> Result<Self> {
        let output = repo.run(
            [
                "diff",
                "--cached",
                "--raw",
                "--no-renames",
                "--no-abbrev",
                "-z",
            ],
            None,
            16 * 1024 * 1024,
        )?;
        if output.truncated {
            return Err(GitError(
                "The staged change list exceeds its size limit.".into(),
            ));
        }
        let mut reset = Vec::new();
        let mut restore = Vec::new();
        let mut records = output
            .stdout
            .split(|byte| *byte == 0)
            .filter(|record| !record.is_empty());
        while let Some(header) = records.next() {
            let path = records
                .next()
                .ok_or_else(|| GitError("Git returned an incomplete staged change.".into()))?;
            let fields: Vec<_> = header
                .strip_prefix(b":")
                .ok_or_else(|| GitError("Git returned an invalid staged change.".into()))?
                .split(|byte| *byte == b' ')
                .collect();
            if fields.len() != 5 {
                return Err(GitError("Git returned an invalid staged change.".into()));
            }
            if selected.contains(&path_from_bytes(path)?) {
                continue;
            }
            index_record(&mut reset, fields[0], fields[2], path);
            index_record(&mut restore, fields[1], fields[3], path);
        }
        let mut saved = Self {
            repo,
            restore,
            backup: None,
            active: false,
        };
        if !reset.is_empty() {
            let directory = repo.run(["rev-parse", "--absolute-git-dir"], None, 32 * 1024)?;
            if directory.truncated {
                return Err(GitError(
                    "The Git directory path exceeds its size limit.".into(),
                ));
            }
            let directory = PathBuf::from(
                String::from_utf8_lossy(&directory.stdout).trim_end_matches(['\r', '\n']),
            );
            let nonce = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos();
            let backup = directory.join(format!(
                "rustgit-staged-recovery-{}-{nonce}",
                std::process::id()
            ));
            use std::io::Write;
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&backup)?;
            file.write_all(&saved.restore)?;
            drop(file);
            saved.backup = Some(backup);
            saved.active = true;
            saved.apply(&reset)?;
        }
        Ok(saved)
    }

    fn apply(&self, data: &[u8]) -> Result<()> {
        self.repo.run(
            ["update-index", "-z", "--index-info"],
            Some(data),
            64 * 1024,
        )?;
        Ok(())
    }

    fn restore(&mut self) -> Result<()> {
        if !self.active {
            return Ok(());
        }
        self.active = false;
        self.apply(&self.restore).map_err(|error| {
            GitError(format!(
                "{error}. Recovery data: {}",
                self.backup.as_deref().unwrap_or(Path::new("")).display()
            ))
        })?;
        if let Some(backup) = self.backup.take() {
            let _ = fs::remove_file(backup);
        }
        Ok(())
    }
}

impl Drop for StagingArea<'_> {
    fn drop(&mut self) {
        let _ = self.restore();
    }
}

fn index_record(output: &mut Vec<u8>, mode: &[u8], hash: &[u8], path: &[u8]) {
    output.extend_from_slice(mode);
    output.push(b' ');
    output.extend_from_slice(hash);
    output.push(b'\t');
    output.extend_from_slice(path);
    output.push(0);
}
