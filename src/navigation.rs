use crate::git::{GitError, Repository};
use serde::{Deserialize, Serialize};
use std::{
    ffi::OsString,
    fs,
    io::{Read, Write},
    path::{Component, Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

type Result<T> = std::result::Result<T, GitError>;
const REF_LIMIT: usize = 4 * 1024 * 1024;
const RECENT_LIMIT: usize = 128 * 1024;
pub const DIRECTORY_PAGE: usize = 250;

#[derive(Clone, Debug)]
pub struct Branch {
    pub reference: String,
    pub name: String,
    pub id: String,
    pub local: bool,
    pub tag: bool,
    pub current: bool,
    pub upstream: String,
    pub ahead: usize,
    pub behind: usize,
}

pub struct Menu {
    pub references: Vec<Branch>,
    pub has_remotes: bool,
    pub recent: Vec<usize>,
    pub previous: Option<usize>,
    pub current_tag: Option<String>,
}

pub struct RenameOutcome {
    pub message: String,
    pub warning: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RecentProject {
    pub path: PathBuf,
    pub name: String,
    pub branch: String,
}

#[derive(Clone, Debug)]
pub struct DirectoryEntry {
    pub path: PathBuf,
    pub directory: bool,
    pub symlink: bool,
    pub expandable: bool,
}

#[derive(Clone, Debug)]
pub struct Directory {
    pub path: PathBuf,
    pub offset: usize,
    pub entries: Vec<DirectoryEntry>,
    pub more: bool,
}

impl Repository {
    pub fn initialize_empty_repository(path: &Path) -> Result<PathBuf> {
        if !path.is_absolute() || !path.is_dir() {
            return Err(GitError(
                "Choose an empty folder for the new repository.".into(),
            ));
        }
        if fs::read_dir(path)?.next().transpose()?.is_some() {
            return Err(GitError(
                "Choose an empty folder for the new repository.".into(),
            ));
        }
        let repository = Self {
            root: path.to_owned(),
        };
        repository.run(["init", "--initial-branch=main"], None, 64 * 1024)?;
        Ok(repository.root)
    }

    pub fn clone_repository(url: &str, destination: &Path) -> Result<PathBuf> {
        if url.trim().is_empty() || url.contains('\0') || !destination.is_absolute() {
            return Err(GitError(
                "Enter a repository URL and an absolute destination path.".into(),
            ));
        }
        let parent = destination
            .parent()
            .ok_or_else(|| GitError("Choose a destination folder.".into()))?;
        if !parent.is_dir() {
            return Err(GitError("The parent folder does not exist.".into()));
        }
        let runner = Self {
            root: parent.to_owned(),
        };
        runner.run(
            vec![
                OsString::from("clone"),
                "--".into(),
                url.trim().into(),
                destination.as_os_str().to_owned(),
            ],
            None,
            64 * 1024,
        )?;
        Ok(Self::open(destination)?.root)
    }

    pub fn new_worktree(&self, destination: &Path, branch: &str) -> Result<String> {
        self.require_navigation_operation()?;
        if !destination.is_absolute() || !crate::push::valid_ref_name(branch) {
            return Err(GitError(
                "Enter an absolute destination path and a valid new branch name.".into(),
            ));
        }
        self.run(
            vec![
                OsString::from("worktree"),
                "add".into(),
                "-b".into(),
                branch.into(),
                "--".into(),
                destination.as_os_str().to_owned(),
                "HEAD".into(),
            ],
            None,
            64 * 1024,
        )?;
        Ok(format!("Created worktree {}.", destination.display()))
    }

    pub fn project_file(&self, relative: &Path) -> Result<String> {
        if relative.as_os_str().is_empty()
            || relative
                .components()
                .any(|part| !matches!(part, Component::Normal(_)))
        {
            return Err(GitError("The file path is outside the project.".into()));
        }
        let mut path = self.root.clone();
        for component in relative.components() {
            path.push(component);
            if is_link(&fs::symlink_metadata(&path)?) {
                return Err(GitError(
                    "The file viewer does not follow symbolic links.".into(),
                ));
            }
        }
        let mut data = Vec::new();
        fs::File::open(path)?
            .take(crate::git::DIFF_LIMIT as u64 + 1)
            .read_to_end(&mut data)?;
        if data.len() > crate::git::DIFF_LIMIT {
            return Err(GitError("The file exceeds the 2 MiB preview limit.".into()));
        }
        if data.contains(&0) {
            return Err(GitError(
                "The file viewer cannot open binary content.".into(),
            ));
        }
        String::from_utf8(data)
            .map(|text| text.replace("\r\n", "\n"))
            .map_err(|_| GitError("The file is not UTF-8.".into()))
    }

    pub fn branch_tracking(&self, branch: &str) -> Result<Tracking> {
        let reference = format!("refs/heads/{branch}");
        let output = self.run(
            [
                "for-each-ref",
                "--count=1",
                "--format=%(upstream:track)",
                &reference,
            ],
            None,
            4096,
        )?;
        let tracking = String::from_utf8_lossy(&output.stdout);
        Ok(Tracking::parse(&tracking))
    }

    pub fn branches(&self) -> Result<Vec<Branch>> {
        self.references(false)
    }

    fn references(&self, tags: bool) -> Result<Vec<Branch>> {
        let mut args = vec![
            "for-each-ref",
            "--format=%(refname)%00%(objectname)%00%(HEAD)%00%(upstream:short)%00%(upstream:track)%00%(symref)%00",
            "refs/heads",
            "refs/remotes",
        ];
        if tags {
            args.push("refs/tags");
        }
        let output = self.run(args, None, REF_LIMIT)?;
        if output.truncated {
            return Err(GitError("The branch list exceeds its size limit.".into()));
        }
        let mut branches = Vec::new();
        for record in output
            .stdout
            .split(|byte| *byte == b'\n')
            .filter(|record| !record.is_empty())
        {
            let fields: Vec<_> = record.split(|byte| *byte == 0).collect();
            if fields.len() != 7 || !fields[6].is_empty() {
                return Err(GitError("Invalid branch record.".into()));
            }
            if !fields[5].is_empty() {
                continue;
            }
            let text = |index| {
                std::str::from_utf8(fields[index])
                    .map(str::to_owned)
                    .map_err(|_| GitError("A branch name is not UTF-8.".into()))
            };
            let reference = text(0)?;
            let (local, tag, name) = if let Some(name) = reference.strip_prefix("refs/heads/") {
                (true, false, name.to_owned())
            } else if let Some(name) = reference.strip_prefix("refs/remotes/") {
                (false, false, name.to_owned())
            } else if let Some(name) = reference.strip_prefix("refs/tags/") {
                (false, true, name.to_owned())
            } else {
                continue;
            };
            let id = text(1)?;
            crate::git::valid_oid(&id)?;
            let tracking = Tracking::parse(&text(4)?);
            branches.push(Branch {
                reference,
                name,
                id,
                local,
                tag,
                current: fields[2] == b"*",
                upstream: text(3)?,
                ahead: tracking.ahead,
                behind: tracking.behind,
            });
        }
        branches.sort_by_cached_key(|branch| {
            (
                !branch.local,
                !branch.current,
                !matches!(branch.name.as_str(), "main" | "master"),
                branch.name.to_lowercase(),
            )
        });
        Ok(branches)
    }

    pub fn navigation_menu(&self, preferences: &crate::branch_menu::Preferences) -> Result<Menu> {
        let mut references = self.references(preferences.show_tags)?;
        let current_tag = if !references.iter().any(|reference| reference.current) {
            self.run(["describe", "--tags", "--exact-match", "HEAD"], None, 8192)
                .ok()
                .and_then(|output| String::from_utf8(output.stdout).ok())
                .map(|name| name.trim_end_matches(['\r', '\n']).to_owned())
        } else {
            None
        };
        if let Some(name) = &current_tag
            && let Some(reference) = references
                .iter_mut()
                .find(|reference| reference.tag && reference.name == *name)
        {
            reference.current = true;
        }
        let recent = self.recent_checkout_indices(&references)?;
        let previous = crate::recent_branches::Previous::load(&self.root)
            .ok()
            .and_then(|saved| saved.branch)
            .and_then(|name| {
                references
                    .iter()
                    .position(|reference| reference.local && reference.name == name)
            });
        Ok(Menu {
            references,
            has_remotes: !self.run(["remote"], None, 1)?.stdout.is_empty(),
            recent,
            previous,
            current_tag,
        })
    }

    pub fn recent_checkout_indices(&self, references: &[Branch]) -> Result<Vec<usize>> {
        let mut recent = Vec::new();
        if let Ok(output) = self.run(
            [
                "reflog",
                "--max-count=50",
                "--grep-reflog=checkout:",
                "--format=%gs",
                "--",
            ],
            None,
            512 * 1024,
        ) {
            if output.truncated {
                return Err(GitError(
                    "The recent branch history exceeds its size limit.".into(),
                ));
            }
            let text = String::from_utf8_lossy(&output.stdout);
            for line in text.lines() {
                let Some((_, name)) = line.rsplit_once(" to ") else {
                    continue;
                };
                if let Some(index) = references
                    .iter()
                    .position(|reference| reference.local && reference.name == name)
                    && !recent.contains(&index)
                {
                    recent.push(index);
                    if recent.len() == 5 {
                        break;
                    }
                }
            }
        }
        if recent.len() < 5
            && let Some(name) = crate::recent_branches::Previous::load(&self.root)
                .ok()
                .and_then(|saved| saved.branch)
            && let Some(index) = references
                .iter()
                .position(|reference| reference.local && reference.name == name)
            && !recent.contains(&index)
        {
            recent.push(index);
        }
        Ok(recent)
    }

    pub fn checkout_branch(&self, branch: &Branch) -> Result<String> {
        self.require_navigation_operation()?;
        if branch.tag {
            if !branch.reference.starts_with("refs/tags/")
                || !crate::push::valid_ref_name(&branch.name)
            {
                return Err(GitError("The tag reference is invalid.".into()));
            }
            let current = self.references(true)?;
            let selected = current
                .iter()
                .find(|item| item.tag && item.reference == branch.reference)
                .ok_or_else(|| GitError("The tag was removed. Reopen the branch menu.".into()))?;
            return self.checkout_revision(&selected.reference);
        }
        let current = self.branches()?;
        let selected = current
            .iter()
            .find(|item| item.reference == branch.reference)
            .ok_or_else(|| GitError("The branch was removed. Reopen the branch menu.".into()))?;
        if selected.local {
            self.run(["switch", "--", &selected.name], None, 64 * 1024)?;
        } else {
            // Strip the longest matching remote name. Remote names can contain '/'.
            let output = self.run(["remote"], None, 64 * 1024)?;
            let remotes = String::from_utf8_lossy(&output.stdout);
            let (remote, local) = remotes
                .lines()
                .filter_map(|remote| {
                    selected
                        .name
                        .strip_prefix(&format!("{remote}/"))
                        .map(|name| (remote, name))
                })
                .max_by_key(|(remote, _)| remote.len())
                .ok_or_else(|| GitError("The remote branch has no configured remote.".into()))?;
            if current.iter().any(|item| item.local && item.name == local) {
                return Err(GitError(format!(
                    "Local branch {local} already exists. Select it from Local."
                )));
            }
            self.run(
                ["switch", "--no-track", "-c", local, &selected.reference],
                None,
                64 * 1024,
            )?;
            self.run(
                ["config", &format!("branch.{local}.remote"), remote],
                None,
                64 * 1024,
            )?;
            self.run(
                [
                    "config",
                    &format!("branch.{local}.merge"),
                    &format!("refs/heads/{local}"),
                ],
                None,
                64 * 1024,
            )?;
        }
        Ok(format!("Checked out {}.", selected.name))
    }

    pub fn new_branch(&self, name: &str, checkout: bool) -> Result<String> {
        self.new_branch_from(name, checkout, None)
    }

    pub fn rename_branch(
        &self,
        branch: &Branch,
        name: &str,
        unset_upstream: bool,
    ) -> Result<RenameOutcome> {
        if !branch.local || branch.tag || branch.reference != format!("refs/heads/{}", branch.name)
        {
            return Err(GitError("Select a local branch to rename.".into()));
        }
        if !crate::push::valid_ref_name(name) {
            return Err(GitError("Enter a valid branch name.".into()));
        }
        let references = self.branches()?;
        let Some(original) = references
            .iter()
            .find(|item| item.local && item.reference == branch.reference)
        else {
            return Err(GitError(
                "The branch was removed. Reopen the branch menu.".into(),
            ));
        };
        if references
            .iter()
            .any(|item| item.local && item.name == name)
        {
            return Err(GitError(format!("A branch named {name} already exists.")));
        }
        let lock = self.run(
            [
                "rev-parse",
                "--path-format=absolute",
                "--git-path",
                "config.lock",
            ],
            None,
            64 * 1024,
        )?;
        let bytes = lock.stdout.strip_suffix(b"\n").unwrap_or(&lock.stdout);
        let lock = crate::git::path_from_bytes(bytes.strip_suffix(b"\r").unwrap_or(bytes))?;
        match fs::symlink_metadata(lock) {
            Ok(_) => {
                return Err(GitError(
                    "Git configuration is locked. Finish the other Git operation before renaming."
                        .into(),
                ));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        if let Err(error) = self.run(
            ["branch", "--move", "--", &branch.name, name],
            None,
            64 * 1024,
        ) {
            // Git moves the ref before it changes the branch configuration.
            let after = self.branches()?;
            if !after.iter().any(|item| item.reference == branch.reference)
                && after
                    .iter()
                    .any(|item| item.local && item.name == name && item.id == original.id)
            {
                return Ok(RenameOutcome {
                    message: format!(
                        "The branch is now named {name}, but Git reported a rename error: {error}\nReview its upstream settings before pushing."
                    ),
                    warning: true,
                });
            }
            return Err(error);
        }
        let mut message = format!("Renamed {} to {name}.", branch.name);
        let mut warning = false;
        if unset_upstream
            && let Err(error) =
                self.run(["branch", "--unset-upstream", "--", name], None, 64 * 1024)
            && !error.0.contains("has no upstream information")
        {
            warning = true;
            message.push_str(&format!(
                "\nThe branch was renamed, but its upstream was not removed: {error}"
            ));
        }
        Ok(RenameOutcome { message, warning })
    }

    pub fn new_branch_from(
        &self,
        name: &str,
        checkout: bool,
        start: Option<&str>,
    ) -> Result<String> {
        self.require_navigation_operation()?;
        if !crate::push::valid_ref_name(name) {
            return Err(GitError("Enter a valid branch name.".into()));
        }
        let mut args = if checkout {
            vec!["switch", "-c", name]
        } else {
            vec!["branch", "--", name]
        };
        if let Some(id) = start {
            crate::git::valid_oid(id)?;
            args.push(id);
        } else {
            args.push("HEAD");
        }
        self.run(args, None, 64 * 1024)?;
        Ok(format!("Created branch {name}."))
    }

    pub fn checkout_revision(&self, revision: &str) -> Result<String> {
        self.require_navigation_operation()?;
        let revision = revision.trim();
        if revision.is_empty() || revision.contains('\0') {
            return Err(GitError("Enter a tag or revision.".into()));
        }
        let output = self.run(
            [
                "rev-parse",
                "--verify",
                "--end-of-options",
                &format!("{revision}^{{commit}}"),
            ],
            None,
            4096,
        )?;
        let id = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        crate::git::valid_oid(&id)?;
        self.run(["switch", "--detach", &id], None, 64 * 1024)?;
        Ok(format!("Checked out {revision}."))
    }

    fn require_navigation_operation(&self) -> Result<()> {
        if self.merge_in_progress()?
            || self.operation_in_progress()?
            || self.changes()?.iter().any(|change| change.conflicted())
        {
            return Err(GitError(
                "Finish the current Git operation before changing branches.".into(),
            ));
        }
        Ok(())
    }

    pub fn project_directory(&self, relative: &Path, offset: usize) -> Result<Directory> {
        if relative
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
        {
            return Err(GitError("The folder path is outside the project.".into()));
        }
        let mut path = self.root.clone();
        for component in relative.components() {
            path.push(component);
            let metadata = fs::symlink_metadata(&path)?;
            if !metadata.is_dir() || is_link(&metadata) {
                return Err(GitError(
                    "The project tree does not follow linked folders.".into(),
                ));
            }
        }
        let mut entries = Vec::new();
        let mut bytes = 0;
        for entry in fs::read_dir(path)? {
            let entry = entry?;
            let name = entry.file_name();
            if name == ".git" {
                continue;
            }
            let metadata = entry.metadata()?;
            bytes += name.len();
            if entries.len() >= 100_000 || bytes > REF_LIMIT {
                return Err(GitError(
                    "This folder exceeds the project tree limit.".into(),
                ));
            }
            let key = (
                !metadata.is_dir(),
                name.to_string_lossy().to_lowercase(),
                entries.len(),
            );
            entries.push((
                key,
                DirectoryEntry {
                    path: name.into(),
                    directory: metadata.is_dir(),
                    symlink: is_link(&metadata),
                    expandable: false,
                },
            ));
            if crate::cancellation::Cancellation::current()
                .is_some_and(|token| token.is_cancelled())
            {
                return Err(GitError("The folder read was cancelled.".into()));
            }
        }
        let compare =
            |left: &((bool, String, usize), DirectoryEntry),
             right: &((bool, String, usize), DirectoryEntry)| left.0.cmp(&right.0);
        let end = offset.saturating_add(DIRECTORY_PAGE);
        let more = entries.len() > end;
        if more {
            entries.select_nth_unstable_by(end, compare);
            entries.truncate(end);
        }
        if offset >= entries.len() {
            entries.clear();
        } else if offset != 0 {
            entries.select_nth_unstable_by(offset, compare);
            entries.drain(..offset);
        }
        entries.sort_unstable_by(compare);
        let entries = entries
            .into_iter()
            .map(|(_, mut entry)| {
                entry.path = relative.join(&entry.path);
                if entry.directory && !entry.symlink {
                    entry.expandable = std::fs::read_dir(self.root.join(&entry.path)).map_or(
                        true,
                        |mut children| {
                            children.any(|child| {
                                child.map_or(true, |child| child.file_name() != ".git")
                            })
                        },
                    );
                }
                entry
            })
            .collect();
        Ok(Directory {
            path: relative.to_owned(),
            offset,
            entries,
            more,
        })
    }

    pub fn remember_project(&self, branch: &str) -> Result<()> {
        let Some(path) = recent_path() else {
            return Ok(());
        };
        self.remember_project_at(&path, branch)
    }

    fn remember_project_at(&self, path: &Path, branch: &str) -> Result<()> {
        let mut projects = read_recent(path)?;
        projects.retain(|project| !same_path(&project.path, &self.root));
        projects.insert(
            0,
            RecentProject {
                path: self.root.clone(),
                name: self.name(),
                branch: branch.to_owned(),
            },
        );
        projects.truncate(100);
        write_recent(path, &projects)
    }

    pub fn update_recent_branch(&self, branch: &str) -> Result<()> {
        let Some(path) = recent_path() else {
            return Ok(());
        };
        self.update_recent_branch_at(&path, branch)
    }

    fn update_recent_branch_at(&self, path: &Path, branch: &str) -> Result<()> {
        let mut projects = read_recent(path)?;
        let Some(project) = projects
            .iter_mut()
            .find(|project| same_path(&project.path, &self.root))
        else {
            return Ok(());
        };
        if project.branch == branch {
            return Ok(());
        }
        project.branch = branch.into();
        write_recent(path, &projects)
    }

    pub fn recent_projects() -> Result<Vec<RecentProject>> {
        recent_path().map_or_else(|| Ok(Vec::new()), |path| read_recent(&path))
    }
}

fn write_recent(path: &Path, projects: &[RecentProject]) -> Result<()> {
    let data = serde_json::to_vec(projects).map_err(|error| GitError(error.to_string()))?;
    if data.len() > RECENT_LIMIT {
        return Err(GitError(
            "The recent project list exceeds its size limit.".into(),
        ));
    }
    fs::create_dir_all(path.parent().expect("recent project directory"))?;
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let temporary = path.with_extension(format!("{}-{nonce}.tmp", std::process::id()));
    let result = (|| -> std::io::Result<()> {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        file.write_all(&data)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, path)
    })();
    let _ = fs::remove_file(temporary);
    result.map_err(Into::into)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tracking {
    pub ahead: usize,
    pub behind: usize,
}

impl Tracking {
    fn parse(value: &str) -> Self {
        Self {
            ahead: track_count(value, "ahead"),
            behind: track_count(value, "behind"),
        }
    }
}

fn track_count(value: &str, direction: &str) -> usize {
    value
        .split(['[', ']', ','])
        .map(str::trim)
        .find_map(|value| {
            value
                .strip_prefix(direction)
                .and_then(|count| count.trim().parse().ok())
        })
        .unwrap_or(0)
}

pub fn same_path(left: &Path, right: &Path) -> bool {
    #[cfg(windows)]
    {
        let left = left.to_string_lossy();
        let right = right.to_string_lossy();
        let normalized = |character: char| match character {
            '\\' => '/',
            other => other.to_ascii_lowercase(),
        };
        left.chars()
            .map(normalized)
            .eq(right.chars().map(normalized))
    }
    #[cfg(not(windows))]
    {
        left == right
    }
}

fn recent_path() -> Option<PathBuf> {
    Some(crate::settings::data_root()?.join("recent-projects.json"))
}

fn read_recent(path: &Path) -> Result<Vec<RecentProject>> {
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    };
    let mut data = Vec::new();
    file.take(RECENT_LIMIT as u64 + 1).read_to_end(&mut data)?;
    if data.len() > RECENT_LIMIT {
        return Err(GitError(
            "The recent project list exceeds its size limit.".into(),
        ));
    }
    let projects: Vec<RecentProject> = serde_json::from_slice(&data)
        .map_err(|error| GitError(format!("Cannot read recent projects: {error}")))?;
    if projects.len() > 100 {
        return Err(GitError("Too many recent projects.".into()));
    }
    Ok(projects)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(windows)]
    fn project_paths_match_windows_case_and_separators_without_matching_prefixes() {
        assert!(same_path(
            Path::new(r"D:\Work\проєкт"),
            Path::new("d:/work/проєкт")
        ));
        assert!(!same_path(
            Path::new(r"D:\Work\проєкт"),
            Path::new("d:/work/проєкт-other")
        ));
        assert!(!same_path(Path::new(r"D:\Work\Ä"), Path::new("d:/work/ä")));
    }

    #[test]
    fn recent_projects_persist_order_names_and_branch_updates_without_duplicates() {
        let directory = std::env::temp_dir().join(format!(
            "rustgit-recent-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&directory).unwrap();
        let path = directory.join("recent.json");
        let first = Repository {
            root: directory.join("перший-проєкт"),
        };
        let second = Repository {
            root: directory.join("other-project"),
        };
        first.remember_project_at(&path, "main").unwrap();
        second.remember_project_at(&path, "feature/ї").unwrap();
        first.update_recent_branch_at(&path, "updated").unwrap();
        let projects = read_recent(&path).unwrap();
        assert_eq!(projects[0].path, second.root);
        assert_eq!(projects[1].branch, "updated");
        first.remember_project_at(&path, "updated").unwrap();
        let projects = read_recent(&path).unwrap();
        assert_eq!(projects.len(), 2);
        assert_eq!(projects[0].name, "перший-проєкт");
        assert_eq!(projects[0].path, first.root);
        assert_eq!(projects[0].branch, "updated");
        assert_eq!(projects[1].branch, "feature/ї");
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn corrupt_recent_state_is_reported_and_preserved() {
        let path = std::env::temp_dir().join(format!(
            "rustgit-recent-invalid-{}-{}.json",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let data = vec![b'x'; RECENT_LIMIT + 1];
        fs::write(&path, &data).unwrap();
        let repo = Repository {
            root: path.with_extension("project"),
        };
        assert!(repo.remember_project_at(&path, "main").is_err());
        assert_eq!(fs::read(&path).unwrap(), data);
        fs::remove_file(path).unwrap();
    }
}
