use crate::cancellation::Cancellation;
use process_wrap::std::{ChildWrapper, CommandWrap};
use std::{
    ffi::{OsStr, OsString},
    fmt,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

pub const LOG_PAGE_SIZE: usize = 200;
pub const DIFF_LIMIT: usize = 2 * 1024 * 1024;
const STATUS_LIMIT: usize = 16 * 1024 * 1024;
const COMMAND_TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Debug)]
pub struct GitError(pub String);

impl fmt::Display for GitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl std::error::Error for GitError {}

impl From<std::io::Error> for GitError {
    fn from(error: std::io::Error) -> Self {
        Self(error.to_string())
    }
}

type Result<T> = std::result::Result<T, GitError>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub path: PathBuf,
    pub original_path: Option<PathBuf>,
    pub index: u8,
    pub worktree: u8,
}

impl Change {
    pub fn untracked(&self) -> bool {
        self.index == b'?' && self.worktree == b'?'
    }

    pub fn conflicted(&self) -> bool {
        matches!((self.index, self.worktree), (b'D', b'D') | (b'A', b'A'))
            || self.index == b'U'
            || self.worktree == b'U'
    }

    pub fn one_sided(&self) -> Option<crate::diff::OneSided> {
        use crate::diff::OneSided::{Added, Removed};

        match (self.index, self.worktree) {
            (b'A' | b'C', b'D') => None,
            _ if self.conflicted() => None,
            (_, b'D') | (b'D', b' ' | b'M' | b'T') => Some(Removed),
            (b'A' | b'C', _) | (b' ', b'A' | b'C') | (b'?', b'?') => Some(Added),
            _ => None,
        }
    }

    pub(crate) fn visible_in_changes(&self) -> bool {
        !matches!((self.index, self.worktree), (b'A' | b'C', b'D'))
    }

    pub fn can_delete_working_file(&self) -> bool {
        !self.conflicted() && self.one_sided() != Some(crate::diff::OneSided::Removed)
    }
}

#[derive(Clone, Debug, Default)]
pub struct Commit {
    pub id: String,
    pub parents: Vec<String>,
    pub author: String,
    pub email: String,
    pub date: String,
    pub subject: String,
    pub decorations: String,
}

#[derive(Debug, PartialEq, Eq)]
pub struct CommitFile {
    pub path: PathBuf,
    pub status: u8,
}

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub branch: String,
    pub tracking: crate::navigation::Tracking,
    pub changes: Vec<Change>,
    pub commits: Vec<Commit>,
    pub has_more: bool,
    pub merging: bool,
    pub saved_updates: Vec<crate::stash::SavedUpdate>,
    pub recovery_error: Option<String>,
    pub has_stashes: bool,
}

#[derive(Clone, Debug)]
pub struct Repository {
    pub root: PathBuf,
}

#[derive(Debug, Default)]
pub struct Diff {
    pub text: String,
    pub truncated: bool,
}

pub(crate) struct Output {
    pub(crate) stdout: Vec<u8>,
    pub(crate) truncated: bool,
}

pub(crate) struct Captured {
    pub output: Output,
    pub stderr: Vec<u8>,
    pub status: std::process::ExitStatus,
    input: std::io::Result<()>,
}

impl Captured {
    pub fn checked(self, allow_diff_exit: bool) -> Result<Output> {
        if !self.status.success() && !(allow_diff_exit && self.status.code() == Some(1)) {
            return Err(self.error());
        }
        self.input?;
        Ok(self.output)
    }

    pub fn error(&self) -> GitError {
        let mut message = String::from_utf8_lossy(&self.stderr).trim().to_owned();
        let available = (64 * 1024usize).saturating_sub(message.len() + 1);
        let detail =
            String::from_utf8_lossy(&self.output.stdout[..self.output.stdout.len().min(available)]);
        if !detail.trim().is_empty() {
            if !message.is_empty() {
                message.push('\n');
            }
            message.push_str(detail.trim());
        }
        GitError(if message.is_empty() {
            format!("Git exited with {}.", self.status)
        } else {
            message
        })
    }
}

impl Repository {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let repo = Self {
            root: path.as_ref().to_path_buf(),
        };
        let output = repo.run(["rev-parse", "--show-toplevel"], None, 32 * 1024)?;
        let root = String::from_utf8(output.stdout)
            .map_err(|_| GitError("The repository path is not UTF-8.".into()))?;
        Ok(Self {
            root: PathBuf::from(root.trim_end_matches(['\n', '\r'])),
        })
    }

    pub fn name(&self) -> String {
        self.root
            .file_name()
            .unwrap_or(self.root.as_os_str())
            .to_string_lossy()
            .into_owned()
    }

    pub fn metadata_directories(&self) -> Result<Vec<PathBuf>> {
        let output = self.run(
            [
                "rev-parse",
                "--path-format=absolute",
                "--git-dir",
                "--git-common-dir",
            ],
            None,
            64 * 1024,
        )?;
        if output.truncated {
            return Err(GitError(
                "The Git directory path exceeds its size limit.".into(),
            ));
        }
        let text = String::from_utf8(output.stdout)
            .map_err(|_| GitError("The Git directory path is not UTF-8.".into()))?;
        let mut paths: Vec<_> = text.lines().map(PathBuf::from).collect();
        paths.sort();
        paths.dedup();
        Ok(paths)
    }

    pub fn snapshot(&self) -> Result<Snapshot> {
        self.snapshot_matching("", &self.history_revisions()?)
    }

    pub fn snapshot_matching(&self, query: &str, revisions: &[String]) -> Result<Snapshot> {
        let current = self.current_branch()?;
        let tracking = current
            .as_deref()
            .map(|branch| self.branch_tracking(branch))
            .transpose()?
            .unwrap_or_default();
        let branch = current.unwrap_or_else(|| "HEAD".into());
        let changes = self.working_changes()?;
        let (commits, has_more) = self.log_page_at(0, query, revisions)?;
        let (saved_updates, recovery_error) = match self.saved_updates() {
            Ok(entries) => (entries, None),
            Err(error) => (Vec::new(), Some(error.to_string())),
        };
        Ok(Snapshot {
            branch,
            tracking,
            changes,
            commits,
            has_more,
            merging: self.merge_in_progress()?,
            saved_updates,
            recovery_error,
            has_stashes: self
                .run_optional(["rev-parse", "--verify", "--quiet", "refs/stash"], 4096)?
                .is_some(),
        })
    }

    pub fn changes(&self) -> Result<Vec<Change>> {
        let status = self.run(
            ["status", "--porcelain=v1", "-z", "--untracked-files=all"],
            None,
            STATUS_LIMIT,
        )?;
        if status.truncated {
            return Err(GitError(
                "The change list exceeds 16 MiB. Narrow the repository scope before refreshing."
                    .into(),
            ));
        }
        parse_status(&status.stdout)
    }

    pub(crate) fn working_changes(&self) -> Result<Vec<Change>> {
        let mut changes = self.changes()?;
        changes.retain(Change::visible_in_changes);
        Ok(changes)
    }

    pub fn delete_working_files(&self, changes: &[Change]) -> Result<usize> {
        let current = self.working_changes()?;
        let current: std::collections::HashMap<_, _> = current
            .iter()
            .filter(|change| change.can_delete_working_file())
            .map(|change| (&change.path, change))
            .collect();
        let mut paths = std::collections::BTreeSet::new();
        for change in changes {
            if current.get(&change.path).copied() != Some(change) {
                return Err(GitError(
                    "The selected files changed. Select them again before deleting.".into(),
                ));
            }
            let file = self.get_path(&change.path, &[])?;
            let metadata = std::fs::symlink_metadata(&file)?;
            if metadata.is_dir() || metadata.permissions().readonly() {
                return Err(GitError(format!(
                    "Cannot delete {}.",
                    change.path.display()
                )));
            }
            paths.insert(file);
        }
        let count = paths.len();
        for (deleted, file) in paths.into_iter().enumerate() {
            if let Err(error) = std::fs::remove_file(&file) {
                let location = file.strip_prefix(&self.root).unwrap_or(&file);
                return Err(GitError(format!(
                    "Deleted {deleted} of {count} files. Cannot delete {}: {error}",
                    location.display()
                )));
            }
        }
        Ok(count)
    }

    pub fn log_page(&self, offset: usize) -> Result<(Vec<Commit>, bool)> {
        self.log_page_at(offset, "", &self.history_revisions()?)
    }

    pub fn history_revisions(&self) -> Result<Vec<String>> {
        let output = self.run(
            [
                "rev-parse",
                "--revs-only",
                "--exclude=refs/rustgit/shelves/*",
                "--all",
                "HEAD",
            ],
            None,
            4 * 1024 * 1024,
        )?;
        if output.truncated {
            return Err(GitError(
                "The reference list exceeds its memory limit.".into(),
            ));
        }
        let mut revisions: Vec<_> = String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(str::to_owned)
            .collect();
        revisions.sort_unstable();
        revisions.dedup();
        for id in &revisions {
            valid_oid(id)?;
        }
        Ok(revisions)
    }

    pub fn log_page_at(
        &self,
        offset: usize,
        query: &str,
        revisions: &[String],
    ) -> Result<(Vec<Commit>, bool)> {
        if revisions.is_empty() {
            return Ok((Vec::new(), false));
        }
        let mut args = vec![
            "log".to_owned(),
            "--stdin".into(),
            "--date-order".into(),
            "--decorate=full".into(),
            format!("--skip={offset}"),
            format!("--max-count={}", LOG_PAGE_SIZE + 1),
            "--date=format-local:%d/%m/%y, %H:%M".into(),
            "--format=%H%x00%P%x00%an%x00%ae%x00%ad%x00%s%x00%D%x00".into(),
        ];
        let mut tips = revisions.join("\n");
        tips.push('\n');
        if !query.is_empty() {
            let oid = if (4..=64).contains(&query.len())
                && query.bytes().all(|b| b.is_ascii_hexdigit())
            {
                self.run(
                    ["rev-parse", "--verify", &format!("{query}^{{commit}}")],
                    None,
                    4096,
                )
                .ok()
            } else {
                None
            };
            if let Some(output) = oid {
                tips = String::from_utf8_lossy(&output.stdout).into_owned();
                args.push("--no-walk=unsorted".into());
            } else {
                args.extend([
                    "--regexp-ignore-case".into(),
                    "--fixed-strings".into(),
                    format!("--grep={query}"),
                ]);
            }
        }
        let output = self.run(args, Some(tips.as_bytes()), 4 * 1024 * 1024)?;
        if output.truncated {
            return Err(GitError(
                "The history page exceeds its memory limit.".into(),
            ));
        }
        let mut commits = parse_log(&output.stdout)?;
        let has_more = commits.len() > LOG_PAGE_SIZE;
        commits.truncate(LOG_PAGE_SIZE);
        Ok((commits, has_more))
    }

    pub fn commit_files(&self, id: &str) -> Result<Vec<PathBuf>> {
        self.commit_file_list(id, &["--name-only"])?
            .split(|b| *b == 0)
            .filter(|p| !p.is_empty())
            .map(path_from_bytes)
            .collect()
    }

    pub fn commit_file_statuses(&self, id: &str) -> Result<Vec<CommitFile>> {
        let output = self.commit_file_list(id, &["--name-status", "--find-renames"])?;
        if output.is_empty() {
            return Ok(Vec::new());
        }
        let invalid = || GitError("Git returned incomplete commit file metadata.".into());
        let mut fields = output
            .strip_suffix(b"\0")
            .ok_or_else(invalid)?
            .split(|b| *b == 0);
        let mut files = Vec::new();
        while let Some(field) = fields.next() {
            let status = *field.first().ok_or_else(invalid)?;
            let path = fields
                .next()
                .filter(|path| !path.is_empty())
                .ok_or_else(invalid)?;
            let path = if matches!(status, b'R' | b'C') {
                fields
                    .next()
                    .filter(|path| !path.is_empty())
                    .ok_or_else(invalid)?
            } else {
                path
            };
            files.push(CommitFile {
                path: path_from_bytes(path)?,
                status,
            });
        }
        files.sort_unstable_by(|left, right| left.path.cmp(&right.path));
        Ok(files)
    }

    fn commit_file_list(&self, id: &str, options: &[&str]) -> Result<Vec<u8>> {
        valid_oid(id)?;
        let output = self.run(
            [
                "diff-tree",
                "--root",
                "--no-commit-id",
                "--diff-merges=first-parent",
                "-r",
                "-z",
            ]
            .into_iter()
            .chain(options.iter().copied())
            .chain([id]),
            None,
            STATUS_LIMIT,
        )?;
        if output.truncated {
            return Err(GitError(
                "The commit file list exceeds its memory limit.".into(),
            ));
        }
        Ok(output.stdout)
    }

    pub fn working_diff(&self, change: &Change) -> Result<Diff> {
        let has_head = self
            .run(["rev-parse", "--verify", "HEAD"], None, 4096)
            .is_ok();
        let output =
            if change.untracked() || !has_head && change.worktree != b'D' && change.index != b'D' {
                self.run_os(
                    vec![
                        "diff".into(),
                        "--no-index".into(),
                        "--unified=2147483647".into(),
                        "--no-ext-diff".into(),
                        "--no-textconv".into(),
                        "--".into(),
                        null_device().into(),
                        change.path.as_os_str().into(),
                    ],
                    None,
                    DIFF_LIMIT,
                    true,
                )?
            } else {
                let mut args: Vec<OsString> = vec![
                    "diff".into(),
                    "--unified=2147483647".into(),
                    "--no-ext-diff".into(),
                    "--no-textconv".into(),
                    "--no-color".into(),
                ];
                if has_head {
                    args.push("HEAD".into());
                } else {
                    args.push("--cached".into());
                }
                args.push("--".into());
                args.push(change.path.as_os_str().into());
                if let Some(original) = &change.original_path {
                    args.push(original.as_os_str().into());
                }
                self.run_os(args, None, DIFF_LIMIT, false)?
            };
        Ok(Diff {
            text: String::from_utf8_lossy(&output.stdout).into_owned(),
            truncated: output.truncated,
        })
    }

    pub fn commit_diff(&self, id: &str, path: &Path) -> Result<Diff> {
        valid_oid(id)?;
        let output = self.run_os(
            vec![
                "show".into(),
                "--unified=2147483647".into(),
                "--format=".into(),
                "--diff-merges=first-parent".into(),
                "--no-ext-diff".into(),
                "--no-textconv".into(),
                "--no-color".into(),
                id.into(),
                "--".into(),
                path.as_os_str().into(),
            ],
            None,
            DIFF_LIMIT,
            false,
        )?;
        Ok(Diff {
            text: String::from_utf8_lossy(&output.stdout).into_owned(),
            truncated: output.truncated,
        })
    }

    pub fn stage(&self, paths: &[PathBuf]) -> Result<()> {
        self.path_command(&["add", "--all", "--"], paths)
    }

    pub fn unstage(&self, paths: &[PathBuf]) -> Result<()> {
        if self
            .run(["rev-parse", "--verify", "HEAD"], None, 4096)
            .is_ok()
        {
            self.path_command(&["restore", "--staged", "--"], paths)
        } else {
            self.path_command(&["rm", "--cached", "--"], paths)
        }
    }

    pub fn commit(&self, message: &str, amend: bool) -> Result<String> {
        if message.trim().is_empty() {
            return Err(GitError("Enter a commit message.".into()));
        }
        let mut args = vec!["commit", "--file=-"];
        if amend {
            args.push("--amend");
        }
        let output = self.run(args, Some(message.as_bytes()), 64 * 1024)?;
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    }

    pub fn commit_selected(&self, paths: &[PathBuf], message: &str, amend: bool) -> Result<String> {
        self.commit_selected_with_exclusions(paths, message, amend, &[])
    }

    pub fn merge_in_progress(&self) -> Result<bool> {
        Ok(self
            .run_optional(["rev-parse", "--verify", "--quiet", "MERGE_HEAD"], 4096)?
            .is_some())
    }

    pub fn merge_exclusions(&self, paths: &[PathBuf]) -> Result<Vec<PathBuf>> {
        if !self.merge_in_progress()? {
            return Ok(Vec::new());
        }
        let changes = self.changes()?;
        if changes.iter().any(Change::conflicted) {
            return Err(GitError(
                "Cannot commit changes due to unresolved conflicts.".into(),
            ));
        }
        Ok(crate::merge_commit::exclusions(&changes, paths))
    }

    pub fn commit_selected_with_exclusions(
        &self,
        paths: &[PathBuf],
        message: &str,
        amend: bool,
        confirmed: &[PathBuf],
    ) -> Result<String> {
        if message.trim().is_empty() {
            return Err(GitError("Enter a commit message.".into()));
        }
        let changes = self.changes()?;
        if changes.iter().any(Change::conflicted) {
            return Err(GitError(
                "Cannot commit changes due to unresolved conflicts.".into(),
            ));
        }
        if self.merge_in_progress()? {
            if amend {
                return Err(GitError(
                    "Finish the merge before amending a commit.".into(),
                ));
            }
            let excluded = crate::merge_commit::exclusions(&changes, paths);
            if excluded != confirmed {
                return Err(GitError(
                    "Confirm the changes excluded from the merge commit.".into(),
                ));
            }
            return crate::merge_commit::commit(self, paths, &changes, message);
        }
        if paths.is_empty() {
            return Err(GitError("Select at least one file.".into()));
        }
        let untracked: Vec<_> = changes
            .iter()
            .filter(|c| c.untracked() && paths.contains(&c.path))
            .map(|c| c.path.clone())
            .collect();
        if !untracked.is_empty() {
            self.stage(&untracked)?;
        }
        let git_dir = self.run(["rev-parse", "--absolute-git-dir"], None, 32 * 1024)?;
        let git_dir =
            PathBuf::from(String::from_utf8_lossy(&git_dir.stdout).trim_end_matches(['\r', '\n']));
        let unique = format!(
            "rustgit-paths-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        );
        let path = git_dir.join(unique);
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)?;
        let temp = TemporaryPath(path);
        for path in paths {
            let text = path
                .to_str()
                .ok_or_else(|| GitError("The selected path is not UTF-8.".into()))?;
            file.write_all(text.as_bytes())?;
            file.write_all(&[0])?;
        }
        drop(file);
        let mut args: Vec<OsString> = vec![
            "commit".into(),
            "--only".into(),
            "--file=-".into(),
            format!("--pathspec-from-file={}", temp.0.display()).into(),
            "--pathspec-file-nul".into(),
        ];
        if amend {
            args.push("--amend".into());
        }
        let output = self.run_os(args, Some(message.as_bytes()), 64 * 1024, false)?;
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    }

    pub fn synchronize(&self, operation: SyncOperation) -> Result<String> {
        let args = match operation {
            SyncOperation::Fetch => vec!["fetch", "--all"],
            SyncOperation::Pull => vec!["pull"],
            SyncOperation::Push => vec!["push"],
        };
        let output = self.run(args, None, 64 * 1024)?;
        let message = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        Ok(if message.is_empty() {
            match operation {
                SyncOperation::Fetch => "Fetch completed.",
                SyncOperation::Pull => "Update completed.",
                SyncOperation::Push => "Push completed.",
            }
            .into()
        } else {
            message
        })
    }

    pub(crate) fn path_command(&self, prefix: &[&str], paths: &[PathBuf]) -> Result<()> {
        if paths.is_empty() {
            return Err(GitError("Select at least one file.".into()));
        }
        let mut args: Vec<OsString> = prefix
            .iter()
            .take_while(|s| **s != "--")
            .map(OsString::from)
            .collect();
        args.extend([
            "--pathspec-from-file=-".into(),
            "--pathspec-file-nul".into(),
        ]);
        let mut input = Vec::new();
        for path in paths {
            #[cfg(unix)]
            {
                use std::os::unix::ffi::OsStrExt;
                input.extend_from_slice(path.as_os_str().as_bytes());
            }
            #[cfg(not(unix))]
            {
                let value = path
                    .to_str()
                    .ok_or_else(|| GitError("The selected path is not UTF-8.".into()))?;
                input.extend_from_slice(value.as_bytes());
            }
            input.push(0);
        }
        self.run_os(args, Some(&input), 64 * 1024, false)?;
        Ok(())
    }

    pub(crate) fn run<I, S>(&self, args: I, stdin: Option<&[u8]>, limit: usize) -> Result<Output>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        self.run_os(
            args.into_iter().map(|s| s.as_ref().to_owned()).collect(),
            stdin,
            limit,
            false,
        )
    }

    pub(crate) fn current_branch(&self) -> Result<Option<String>> {
        let Some(output) = self.run_optional(["symbolic-ref", "--quiet", "HEAD"], 8192)? else {
            return Ok(None);
        };
        if output.truncated {
            return Err(GitError(
                "The current branch name exceeds its size limit.".into(),
            ));
        }
        let reference = String::from_utf8(output.stdout)
            .map_err(|_| GitError("The current branch name is not UTF-8.".into()))?;
        let name = reference
            .trim_end_matches(['\r', '\n'])
            .strip_prefix("refs/heads/")
            .filter(|name| crate::push::valid_ref_name(name))
            .ok_or_else(|| GitError("The current branch reference is invalid.".into()))?;
        Ok(Some(name.to_owned()))
    }

    pub(crate) fn run_with_index<I, S>(
        &self,
        index: &Path,
        args: I,
        stdin: Option<&[u8]>,
        limit: usize,
    ) -> Result<Output>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let mut command = self.command(
            args.into_iter().map(|s| s.as_ref().to_owned()).collect(),
            stdin.is_some(),
        );
        command.env("GIT_INDEX_FILE", index);
        run_command(command, stdin, limit, false, COMMAND_TIMEOUT)
    }

    pub(crate) fn commit_tree_as_author(
        &self,
        args: Vec<OsString>,
        message: &[u8],
        author: [&str; 3],
    ) -> Result<Output> {
        let mut command = self.command(args, true);
        command
            .env("GIT_AUTHOR_NAME", author[0])
            .env("GIT_AUTHOR_EMAIL", author[1])
            .env("GIT_AUTHOR_DATE", author[2]);
        run_command(command, Some(message), 4096, false, COMMAND_TIMEOUT)
    }

    pub(crate) fn run_optional<I, S>(&self, args: I, limit: usize) -> Result<Option<Output>>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let output = self.run_os(
            args.into_iter().map(|s| s.as_ref().to_owned()).collect(),
            None,
            limit,
            true,
        )?;
        Ok((!output.stdout.is_empty()).then_some(output))
    }

    fn run_os(
        &self,
        args: Vec<OsString>,
        stdin: Option<&[u8]>,
        limit: usize,
        allow_diff_exit: bool,
    ) -> Result<Output> {
        run_command(
            self.command(args, stdin.is_some()),
            stdin,
            limit,
            allow_diff_exit,
            COMMAND_TIMEOUT,
        )
    }

    pub(crate) fn capture<I, S>(&self, args: I, limit: usize) -> Result<Captured>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        capture_command(
            self.command(
                args.into_iter()
                    .map(|arg| arg.as_ref().to_owned())
                    .collect(),
                false,
            ),
            None,
            limit,
            COMMAND_TIMEOUT,
        )
    }

    pub(crate) fn spool<I, S>(&self, args: I, input: &[u8], file: std::fs::File) -> Result<()>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        capture_command_to(
            self.command(
                args.into_iter()
                    .map(|arg| arg.as_ref().to_owned())
                    .collect(),
                true,
            ),
            Some(input),
            0,
            COMMAND_TIMEOUT,
            Some(file),
        )?
        .checked(false)?;
        Ok(())
    }

    fn command(&self, mut args: Vec<OsString>, input: bool) -> Command {
        if let Some(progress) = crate::progress::Reporter::current()
            && args.first().is_some_and(|arg| {
                matches!(arg.to_str(), Some("fetch" | "pull" | "push" | "clone"))
            })
        {
            if !args.iter().any(|arg| arg == "--progress") {
                args.insert(1, "--progress".into());
            }
            progress.begin_command();
        }
        let mut command = Command::new("git");
        // Stash uses internal pathspecs such as :/ in its checkout and clean steps.
        // Its public arguments here contain options, messages, refs, and object IDs.
        let paths = if args.first().is_some_and(|arg| arg == "stash") {
            "--no-literal-pathspecs"
        } else {
            "--literal-pathspecs"
        };
        command
            .current_dir(&self.root)
            .arg(paths)
            .arg("-c")
            .arg("color.ui=false")
            .arg("-c")
            .arg("core.quotepath=false")
            .args(args)
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("LC_ALL", "C")
            .env("LANGUAGE", "C")
            .stdin(if input { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }
}

struct RunningProcess {
    child: Box<dyn ChildWrapper>,
    finished: bool,
}

enum PipeResult {
    Stdout(std::io::Result<(Vec<u8>, bool)>),
    Stderr(std::io::Result<(Vec<u8>, bool)>),
    Stdin(std::io::Result<()>),
}

impl Drop for RunningProcess {
    fn drop(&mut self) {
        if !self.finished {
            let _ = self.child.kill();
        }
    }
}

fn run_command(
    command: Command,
    stdin: Option<&[u8]>,
    limit: usize,
    allow_diff_exit: bool,
    timeout: Duration,
) -> Result<Output> {
    capture_command(command, stdin, limit, timeout)?.checked(allow_diff_exit)
}

fn capture_command(
    command: Command,
    stdin: Option<&[u8]>,
    limit: usize,
    timeout: Duration,
) -> Result<Captured> {
    capture_command_to(command, stdin, limit, timeout, None)
}

fn capture_command_to(
    command: Command,
    stdin: Option<&[u8]>,
    limit: usize,
    timeout: Duration,
    output_file: Option<std::fs::File>,
) -> Result<Captured> {
    let cancellation = Cancellation::current();
    let cancelled = || {
        cancellation
            .as_ref()
            .is_some_and(Cancellation::is_cancelled)
    };
    if cancelled() {
        return Err(GitError("The Git read was cancelled.".into()));
    }
    let start = Instant::now();
    let mut command = CommandWrap::from(command);
    #[cfg(windows)]
    {
        use process_wrap::std::{CreationFlags, JobObject};
        command
            .wrap(CreationFlags(
                windows::Win32::System::Threading::CREATE_NO_WINDOW
                    | windows::Win32::System::Threading::CREATE_SUSPENDED,
            ))
            .wrap(JobObject);
    }
    #[cfg(unix)]
    {
        command.wrap(process_wrap::std::ProcessGroup::leader());
    }
    let child = command
        .spawn()
        .map_err(|error| GitError(format!("Cannot start Git: {error}")))?;
    #[cfg(windows)]
    let io_threads: [crate::windows_process::IoThread; 3] =
        std::array::from_fn(|_| Default::default());
    thread::scope(|scope| {
        // This guard drops before the scope joins its I/O threads during unwinding.
        let mut process = RunningProcess {
            child,
            finished: false,
        };
        #[cfg(windows)]
        crate::windows_process::resume(process.child.as_ref())
            .map_err(|error| GitError(format!("Cannot resume Git: {error}")))?;
        let spawn_elapsed = start.elapsed();
        let stdout = process.child.stdout().take().expect("piped stdout");
        let stderr = process.child.stderr().take().expect("piped stderr");
        let (completed, results) = std::sync::mpsc::sync_channel(3);
        let out_completed = completed.clone();
        #[cfg(windows)]
        let out_io = &io_threads[0];
        let out_reader = scope.spawn(move || {
            let result = (|| {
                #[cfg(windows)]
                let _registered = out_io.register(&stdout)?;
                if let Some(mut file) = output_file {
                    let mut reader = stdout;
                    std::io::copy(&mut reader, &mut file)
                        .and_then(|_| file.flush())
                        .map(|()| (Vec::new(), false))
                } else {
                    read_capped(stdout, limit)
                }
            })();
            let _ = out_completed.send(PipeResult::Stdout(result));
        });
        let err_completed = completed.clone();
        let progress = crate::progress::Reporter::current();
        #[cfg(windows)]
        let err_io = &io_threads[1];
        let err_reader = scope.spawn(move || {
            let result = (|| {
                #[cfg(windows)]
                let _registered = err_io.register(&stderr)?;
                crate::progress::read_stderr(stderr, 64 * 1024, progress)
            })();
            let _ = err_completed.send(PipeResult::Stderr(result));
        });
        let writer = stdin.map(|input| {
            let mut pipe = process.child.stdin().take().expect("piped stdin");
            let completed = completed.clone();
            #[cfg(windows)]
            let input_io = &io_threads[2];
            scope.spawn(move || {
                let result = (|| {
                    #[cfg(windows)]
                    let _registered = input_io.register(&pipe)?;
                    pipe.write_all(input)
                })();
                let _ = completed.send(PipeResult::Stdin(result));
            })
        });
        drop(completed);
        let mut stdout = None;
        let mut stderr = None;
        let mut input = stdin.is_none().then_some(Ok(()));
        let mut status = None;
        let result = loop {
            if cancelled() {
                break Err(GitError("The Git read was cancelled.".into()));
            }
            if start.elapsed() >= timeout {
                break Err(GitError(format!(
                    "Git exceeded the {} second time limit.",
                    timeout.as_secs()
                )));
            }
            if status.is_none() {
                // Poll the root, not the group completion port. kill() waits on that port.
                match process.child.inner_mut().try_wait() {
                    Ok(exited) => status = exited,
                    Err(error) => break Err(error.into()),
                }
            }
            if let Some(status) = status
                && stdout.is_some()
                && stderr.is_some()
                && input.is_some()
            {
                break Ok(status);
            }
            if stdout.is_some() && stderr.is_some() && input.is_some() {
                thread::sleep(Duration::from_millis(1));
                continue;
            }
            match results.recv_timeout(Duration::from_millis(15)) {
                Ok(PipeResult::Stdout(Err(error))) => break Err(error.into()),
                Ok(PipeResult::Stdout(result)) => stdout = Some(result),
                Ok(PipeResult::Stderr(result)) => stderr = Some(result),
                Ok(PipeResult::Stdin(result)) => input = Some(result),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    break Err(GitError(
                        "A Git I/O thread stopped before returning its result.".into(),
                    ));
                }
            }
        };
        if result.is_err() {
            #[cfg(windows)]
            {
                let _ = process.child.start_kill();
                // A brokered hook can escape the Job and retain inherited pipes.
                // Interrupt our own I/O threads instead of waiting for that process.
                while !out_reader.is_finished()
                    || !err_reader.is_finished()
                    || writer.as_ref().is_some_and(|writer| !writer.is_finished())
                {
                    for io in &io_threads {
                        io.cancel();
                    }
                    thread::sleep(Duration::from_millis(5));
                }
                let _ = process.child.inner_mut().wait();
            }
            #[cfg(not(windows))]
            let _ = process.child.kill();
        }
        process.finished = true;
        let panicked = out_reader.join().is_err()
            | err_reader.join().is_err()
            | writer.is_some_and(|writer| writer.join().is_err());
        if std::env::var_os("RUSTGIT_GIT_TIMINGS").is_some() {
            crate::diagnostic!(
                "GIT_TIME spawn_us={} total_us={} cancelled={}",
                spawn_elapsed.as_micros(),
                start.elapsed().as_micros(),
                cancelled()
            );
        }
        let status = result?;
        if panicked {
            return Err(GitError("A Git I/O thread failed.".into()));
        }
        let (stdout, truncated) = stdout.expect("completed stdout")?;
        let (stderr, _) = stderr.expect("completed stderr")?;
        Ok(Captured {
            output: Output { stdout, truncated },
            stderr,
            status,
            input: input.expect("completed stdin"),
        })
    })
}

#[derive(Clone, Copy, Debug)]
pub enum SyncOperation {
    Fetch,
    Pull,
    Push,
}

struct TemporaryPath(PathBuf);
impl Drop for TemporaryPath {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn read_capped(mut stream: impl Read, limit: usize) -> std::io::Result<(Vec<u8>, bool)> {
    let mut output = Vec::with_capacity(limit.min(32 * 1024));
    let mut buffer = [0; 8192];
    let mut truncated = false;
    loop {
        let count = stream.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        let keep = count.min(limit.saturating_sub(output.len()));
        output.extend_from_slice(&buffer[..keep]);
        truncated |= keep < count;
    }
    Ok((output, truncated))
}

pub(crate) fn path_from_bytes(bytes: &[u8]) -> Result<PathBuf> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        Ok(PathBuf::from(OsStr::from_bytes(bytes)))
    }
    #[cfg(not(unix))]
    {
        String::from_utf8(bytes.to_vec())
            .map(PathBuf::from)
            .map_err(|_| GitError("Git returned a path that is not UTF-8.".into()))
    }
}

pub fn parse_status(bytes: &[u8]) -> Result<Vec<Change>> {
    let mut records = bytes.split(|b| *b == 0).filter(|r| !r.is_empty());
    let mut changes = Vec::new();
    while let Some(record) = records.next() {
        if record.len() < 4 || record[2] != b' ' {
            return Err(GitError("Git returned an invalid status record.".into()));
        }
        let original_path =
            if record[0] == b'R' || record[0] == b'C' || record[1] == b'R' || record[1] == b'C' {
                Some(path_from_bytes(records.next().ok_or_else(|| {
                    GitError("Git returned an incomplete rename.".into())
                })?)?)
            } else {
                None
            };
        changes.push(Change {
            path: path_from_bytes(&record[3..])?,
            original_path,
            index: record[0],
            worktree: record[1],
        });
    }
    Ok(changes)
}

pub fn parse_log(bytes: &[u8]) -> Result<Vec<Commit>> {
    let mut fields = bytes.split(|b| *b == 0);
    let mut commits = Vec::new();
    while let Some(id) = fields.next() {
        let id = String::from_utf8_lossy(id)
            .trim_start_matches(['\n', '\r'])
            .to_owned();
        if id.is_empty() {
            continue;
        }
        valid_oid(&id)?;
        let mut next = || {
            fields
                .next()
                .map(|b| String::from_utf8_lossy(b).into_owned())
                .ok_or_else(|| GitError("Git returned an incomplete history record.".into()))
        };
        commits.push(Commit {
            id,
            parents: next()?.split_whitespace().map(str::to_owned).collect(),
            author: next()?,
            email: next()?,
            date: next()?,
            subject: next()?,
            decorations: next()?,
        });
    }
    Ok(commits)
}

pub(crate) fn valid_oid(id: &str) -> Result<()> {
    if !matches!(id.len(), 40 | 64) || !id.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(GitError("Invalid commit ID.".into()));
    }
    Ok(())
}

fn null_device() -> &'static str {
    if cfg!(windows) { "NUL" } else { "/dev/null" }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };

    #[test]
    fn preserves_special_names_and_rename_order() {
        let changes =
            parse_status(b" M a space\nfile.txt\0R  new\0old\0?? :(glob)*.txt\0UU conflict\0")
                .unwrap();
        assert_eq!(changes.len(), 4);
        assert_eq!(changes[0].path, Path::new("a space\nfile.txt"));
        assert_eq!(changes[1].path, Path::new("new"));
        assert_eq!(changes[1].original_path.as_deref(), Some(Path::new("old")));
        assert!(changes[2].untracked());
        assert!(changes[3].conflicted());
    }

    #[test]
    fn rejects_incomplete_git_records() {
        assert!(parse_status(b"R  new\0").is_err());
        assert!(parse_log(b"not-an-id\0").is_err());
    }

    #[test]
    fn drains_output_without_retaining_more_than_limit() {
        let bytes = vec![b'x'; 100_000];
        let (kept, truncated) = read_capped(bytes.as_slice(), 1024).unwrap();
        assert_eq!(kept.len(), 1024);
        assert!(truncated);
    }

    struct CommandFixture {
        root: PathBuf,
        done: Arc<AtomicBool>,
    }
    impl CommandFixture {
        fn new() -> Self {
            let unique = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let root = std::env::temp_dir()
                .join(format!("rustgit-command-{}-{unique}", std::process::id()));
            std::fs::create_dir(&root).unwrap();
            let done = Arc::new(AtomicBool::new(false));
            let token = done.clone();
            let stop = root.join("stop");
            thread::spawn(move || {
                let start = Instant::now();
                while !token.load(Ordering::Acquire) {
                    if start.elapsed() > Duration::from_secs(8) {
                        let _ = std::fs::write(stop, "watchdog");
                        return;
                    }
                    thread::sleep(Duration::from_millis(20));
                }
            });
            Self { root, done }
        }
        fn command(&self, mode: &str, piped_input: bool) -> Command {
            let mut command = Command::new(std::env::current_exe().unwrap());
            command
                .args([
                    "--ignored",
                    "--exact",
                    "git::tests::command_fixture",
                    "--nocapture",
                ])
                .env("RUSTGIT_COMMAND_FIXTURE", &self.root)
                .env("RUSTGIT_COMMAND_MODE", mode)
                .stdin(if piped_input {
                    Stdio::piped()
                } else {
                    Stdio::null()
                })
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            command
        }
        fn pid(&self, name: &str) -> u32 {
            std::fs::read_to_string(self.root.join(name))
                .unwrap()
                .parse()
                .unwrap()
        }
    }
    impl Drop for CommandFixture {
        fn drop(&mut self) {
            self.done.store(true, Ordering::Release);
            let _ = std::fs::write(self.root.join("stop"), "cleanup");
            if self.root.parent() == Some(std::env::temp_dir().as_path())
                && self
                    .root
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("rustgit-command-")
            {
                let _ = std::fs::remove_dir_all(&self.root);
            }
        }
    }

    fn wait_until(condition: impl Fn() -> bool) {
        let start = Instant::now();
        while !condition() {
            assert!(
                start.elapsed() < Duration::from_secs(3),
                "The command fixture did not reach its expected state."
            );
            thread::sleep(Duration::from_millis(10));
        }
    }

    #[cfg(windows)]
    fn process_alive(pid: u32) -> bool {
        use windows::Win32::{
            Foundation::{CloseHandle, WAIT_TIMEOUT},
            System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject},
        };
        unsafe {
            let Ok(handle) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) else {
                return false;
            };
            let running = WaitForSingleObject(handle, 0) == WAIT_TIMEOUT;
            CloseHandle(handle).unwrap();
            running
        }
    }
    #[cfg(unix)]
    fn process_alive(pid: u32) -> bool {
        #[cfg(target_os = "linux")]
        if let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat"))
            && stat
                .rsplit_once(')')
                .is_some_and(|(_, tail)| tail.trim_start().starts_with('Z'))
        {
            return false;
        }
        unsafe extern "C" {
            fn kill(pid: i32, signal: i32) -> i32;
        }
        unsafe { kill(pid as i32, 0) == 0 }
    }

    #[test]
    #[ignore = "subprocess fixture"]
    #[allow(
        clippy::zombie_processes,
        reason = "The fixture leaves a child holding its pipes until the command tree is cancelled."
    )]
    fn command_fixture() {
        let Some(directory) = std::env::var_os("RUSTGIT_COMMAND_FIXTURE") else {
            return;
        };
        let root = PathBuf::from(directory);
        let mode = std::env::var("RUSTGIT_COMMAND_MODE").unwrap();
        if mode == "child" {
            std::fs::write(root.join("child.pid"), std::process::id().to_string()).unwrap();
        } else {
            std::fs::write(root.join("root.pid"), std::process::id().to_string()).unwrap();
        }
        if mode == "parent-exits" {
            let mut command = Command::new(std::env::current_exe().unwrap());
            command
                .args([
                    "--ignored",
                    "--exact",
                    "git::tests::command_fixture",
                    "--nocapture",
                ])
                .env("RUSTGIT_COMMAND_MODE", "child")
                .stdin(Stdio::null())
                .stdout(Stdio::inherit())
                .stderr(Stdio::inherit());
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                command.creation_flags(0x08000000);
            }
            // Dropping Child deliberately leaves a descendant holding both output pipes.
            let _child = command.spawn().unwrap();
            wait_until(|| {
                std::fs::read_to_string(root.join("child.pid"))
                    .is_ok_and(|pid| pid.parse::<u32>().is_ok())
            });
            std::fs::write(root.join("ready"), "parent exits").unwrap();
            return;
        }
        std::fs::write(root.join("ready"), "blocked").unwrap();
        while !root.join("stop").exists() {
            thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn cancellation_interrupts_a_blocked_stdin_writer() {
        let fixture = CommandFixture::new();
        let cancellation = Cancellation::new();
        let input = vec![b'x'; 8 * 1024 * 1024];
        let start = Instant::now();
        thread::scope(|scope| {
            scope.spawn(|| {
                wait_until(|| fixture.root.join("ready").exists());
                cancellation.cancel();
            });
            let error = cancellation
                .run(|| {
                    run_command(
                        fixture.command("unread-input", true),
                        Some(&input),
                        4096,
                        false,
                        COMMAND_TIMEOUT,
                    )
                })
                .err()
                .unwrap();
            assert!(error.0.contains("cancelled"));
        });
        assert!(start.elapsed() < Duration::from_secs(2));
        wait_until(|| !process_alive(fixture.pid("root.pid")));
    }

    #[test]
    fn cancellation_closes_descendant_pipes_after_the_parent_exits() {
        let fixture = CommandFixture::new();
        let cancellation = Cancellation::new();
        let start = Instant::now();
        thread::scope(|scope| {
            scope.spawn(|| {
                wait_until(|| fixture.root.join("ready").exists());
                wait_until(|| !process_alive(fixture.pid("root.pid")));
                cancellation.cancel();
            });
            let error = cancellation
                .run(|| {
                    run_command(
                        fixture.command("parent-exits", false),
                        None,
                        4096,
                        false,
                        COMMAND_TIMEOUT,
                    )
                })
                .err()
                .unwrap();
            assert!(error.0.contains("cancelled"));
        });
        assert!(start.elapsed() < Duration::from_secs(2));
        wait_until(|| !process_alive(fixture.pid("child.pid")));
    }
}
