use crate::{
    commit_selection::Revision,
    git::{DIFF_LIMIT, Diff, GitError, Repository, path_from_bytes, valid_oid},
    navigation::{Branch, same_path},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashSet, hash_map::DefaultHasher},
    fs,
    hash::{Hash, Hasher},
    io::{self, BufRead, BufReader, Read, Seek},
    path::{Component, Path, PathBuf},
};

type Result<T> = std::result::Result<T, GitError>;

#[derive(Clone, Debug)]
pub struct Plan {
    pub root: PathBuf,
    pub branch: Branch,
    pub revision: String,
    pub current: String,
}

#[derive(Clone, Debug)]
pub struct FileChange {
    pub branch: Option<Revision>,
    working: WorkingPath,
    pub working_mode: u32,
}

#[derive(Clone, Debug)]
enum WorkingPath {
    Missing,
    Branch,
    Separate(PathBuf),
}

impl FileChange {
    pub fn new(branch: Option<Revision>, working: Option<PathBuf>, working_mode: u32) -> Self {
        let working = match working {
            Some(path) if branch.as_ref().is_some_and(|branch| branch.path == path) => {
                WorkingPath::Branch
            }
            Some(path) => WorkingPath::Separate(path),
            None => WorkingPath::Missing,
        };
        Self {
            branch,
            working,
            working_mode,
        }
    }

    pub fn working_path(&self) -> Option<&Path> {
        match &self.working {
            WorkingPath::Missing => None,
            WorkingPath::Branch => self.branch.as_ref().map(|branch| branch.path.as_path()),
            WorkingPath::Separate(path) => Some(path),
        }
    }

    pub fn path(&self, swapped: bool) -> &Path {
        match (&self.branch, self.working_path()) {
            (Some(branch), Some(working)) => {
                if swapped {
                    working
                } else {
                    &branch.path
                }
            }
            (Some(branch), None) => &branch.path,
            (None, Some(working)) => working,
            (None, None) => unreachable!("a comparison change has a revision"),
        }
    }
    pub fn kind(&self, swapped: bool) -> u8 {
        match (&self.branch, self.working_path()) {
            (None, _) => {
                if swapped {
                    b'A'
                } else {
                    b'D'
                }
            }
            (_, None) => {
                if swapped {
                    b'D'
                } else {
                    b'A'
                }
            }
            (Some(branch), Some(working)) if branch.path != working => b'R',
            _ => b'M',
        }
    }
}

pub struct Comparison {
    pub plan: Plan,
    pub changes: Vec<FileChange>,
}

#[derive(Default)]
pub struct ComparisonTree {
    pub rows: Vec<ComparisonRow>,
    pub folders: Vec<(PathBuf, String)>,
    pub file_order: Vec<usize>,
}

pub struct ComparisonRow {
    pub depth: usize,
    pub end: usize,
    pub node: ComparisonNode,
}

#[derive(Clone, Copy)]
pub enum ComparisonNode {
    File(usize),
    Folder(usize),
}

impl ComparisonRow {
    pub fn change(&self) -> Option<usize> {
        match self.node {
            ComparisonNode::File(index) => Some(index),
            ComparisonNode::Folder(_) => None,
        }
    }
}

impl ComparisonTree {
    pub fn new(changes: &[FileChange], swapped: bool) -> Self {
        use crate::tree::{Item, visit};
        let mut tree = Self {
            rows: Vec::with_capacity(changes.len()),
            file_order: Vec::with_capacity(changes.len()),
            ..Self::default()
        };
        let mut ancestors: Vec<usize> = Vec::new();
        visit(
            changes.iter().map(|change| change.path(swapped)),
            &HashSet::new(),
            |depth, item| {
                let at = tree.rows.len();
                while let Some(&parent) = ancestors.last() {
                    if tree.rows[parent].depth < depth {
                        break;
                    }
                    tree.rows[parent].end = at;
                    ancestors.pop();
                }
                let node = match item {
                    Item::Folder { path, label, .. } => {
                        let index = tree.folders.len();
                        tree.folders.push((path, label));
                        ancestors.push(at);
                        ComparisonNode::Folder(index)
                    }
                    Item::File { index, .. } => {
                        tree.file_order.push(index);
                        ComparisonNode::File(index)
                    }
                };
                tree.rows.push(ComparisonRow {
                    depth,
                    end: at + 1,
                    node,
                });
            },
        );
        tree.rows.shrink_to_fit();
        for parent in ancestors {
            tree.rows[parent].end = tree.rows.len();
        }
        tree
    }
}

/// Folder selection includes hidden descendants and removes duplicate file identities.
pub fn selected_files<'a>(
    changes: &[FileChange],
    swapped: bool,
    nodes: impl IntoIterator<Item = (Option<usize>, &'a Path)>,
) -> Vec<usize> {
    let mut files = Vec::new();
    let mut folders = Vec::new();
    for (change, path) in nodes {
        if let Some(index) = change {
            if index < changes.len() {
                files.push(index);
            }
        } else {
            folders.push(path);
        }
    }
    files.sort_unstable();
    files.dedup();
    if folders.is_empty() {
        return files;
    }
    folders.sort_unstable();
    let mut count = 0;
    for index in 0..folders.len() {
        if count == 0 || !folders[index].starts_with(folders[count - 1]) {
            folders[count] = folders[index];
            count += 1;
        }
    }
    folders.truncate(count);
    changes
        .iter()
        .enumerate()
        .filter_map(|(index, change)| {
            let path = change.path(swapped);
            let position = folders.partition_point(|folder| *folder <= path);
            (files.binary_search(&index).is_ok()
                || position
                    .checked_sub(1)
                    .is_some_and(|position| path.starts_with(folders[position])))
            .then_some(index)
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp(u64);

pub struct Preview {
    pub diff: Option<Diff>,
    pub stamp: Stamp,
}

#[derive(Clone, Copy, Default, Serialize, Deserialize)]
pub struct Preferences {
    pub swapped: bool,
}

impl Preferences {
    pub fn load(project: &Path) -> io::Result<Self> {
        let path = Self::location(project)?;
        Self::read(&path, &crate::settings::project_key(project))
    }
    fn read(path: &Path, project: &str) -> io::Result<Self> {
        let file = match fs::File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(error) => return Err(error),
        };
        let mut bytes = Vec::new();
        file.take(4097).read_to_end(&mut bytes)?;
        if bytes.len() > 4096 {
            return Err(io::Error::other(
                "The comparison preferences exceed their size limit.",
            ));
        }
        let (key, value): (String, Self) = serde_json::from_slice(&bytes)?;
        if key != project {
            return Err(io::Error::other(
                "The comparison preferences do not match this project.",
            ));
        }
        Ok(value)
    }
    fn location(project: &Path) -> io::Result<PathBuf> {
        crate::settings::PushPreferences::location(project)
            .map(|path| path.with_extension("comparison.json"))
            .ok_or_else(|| io::Error::other("The application data directory is unavailable."))
    }
}

impl crate::persistence::Stored for Preferences {
    fn save(&self, project: &Path) -> io::Result<()> {
        Self::load(project)?;
        crate::persistence::write_json_atomic(
            &Self::location(project)?,
            &(crate::settings::project_key(project), self),
            4096,
        )
    }
}

impl Repository {
    pub(crate) fn comparison_image_preview(
        &self,
        plan: &Plan,
        change: &FileChange,
        swapped: bool,
    ) -> Result<Option<(crate::diff::Document, Stamp)>> {
        use crate::image_diff::{Images, Source, regular_file};
        let working = change
            .working_path()
            .filter(|_| change.working_mode == 0 || regular_file(change.working_mode));
        let mut sides = [
            working.map(|path| Source::Working(path.to_path_buf())),
            change.branch.as_ref().and_then(Source::revision),
        ];
        if swapped {
            sides.swap(0, 1);
        }
        let Some(document) = Images::document(self, sides) else {
            return Ok(None);
        };
        if !same_path(&self.root, &plan.root) {
            return Err(GitError(
                "Open the original repository to read this comparison.".into(),
            ));
        }
        valid_oid(&plan.revision)?;
        let metadata = working
            .map(|path| self.comparison_working_path(path, true))
            .transpose()?
            .flatten()
            .and_then(|path| fs::symlink_metadata(path).ok());
        let mut hash = DefaultHasher::new();
        plan.revision.hash(&mut hash);
        working.hash(&mut hash);
        swapped.hash(&mut hash);
        if let Some(metadata) = metadata {
            (metadata.len(), metadata.modified().ok()).hash(&mut hash);
        }
        Ok(Some((document, Stamp(hash.finish()))))
    }

    pub fn compare_working_tree(&self, branch: &Branch) -> Result<Comparison> {
        let namespace = if branch.tag {
            "refs/tags/"
        } else if branch.local {
            "refs/heads/"
        } else {
            "refs/remotes/"
        };
        let commit = branch.reference == branch.id && valid_oid(&branch.id).is_ok();
        if !commit
            && (!crate::push::valid_ref_name(&branch.name)
                || branch.reference != format!("{namespace}{}", branch.name))
        {
            return Err(GitError("Select a branch or tag to compare.".into()));
        }
        let revision = self
            .resolve_commit(&branch.reference)?
            .ok_or_else(|| GitError("The selected reference does not point to a commit.".into()))?;
        let mut spool = crate::temporary::spool()?;
        self.spool(
            [
                "diff",
                "--raw",
                "-z",
                "--no-abbrev",
                "-M",
                "--no-ext-diff",
                "--no-textconv",
                "--ignore-submodules=none",
                &revision,
                "--",
            ],
            &[],
            spool.try_clone()?,
        )?;
        spool.rewind()?;
        let mut reader = BufReader::new(spool);
        let mut header = Vec::new();
        let mut path = Vec::new();
        let mut changes = Vec::new();
        let cancellation = crate::cancellation::Cancellation::current();
        while read_comparison_field(&mut reader, &mut header)? {
            if cancellation
                .as_ref()
                .is_some_and(|scope| scope.is_cancelled())
            {
                return Err(GitError("The comparison read was cancelled.".into()));
            }
            let text = std::str::from_utf8(&header)
                .map_err(|_| GitError("Git returned invalid comparison metadata.".into()))?;
            let parts: Vec<_> = text.strip_prefix(':').unwrap_or("").split(' ').collect();
            if parts.len() != 5 {
                return Err(GitError(
                    "Git returned incomplete comparison metadata.".into(),
                ));
            }
            let mode = |value: &str| {
                u32::from_str_radix(value, 8)
                    .map_err(|_| GitError("Git returned an invalid file mode.".into()))
            };
            let branch_mode = mode(parts[0])?;
            let working_mode = mode(parts[1])?;
            valid_oid(parts[2])?;
            valid_oid(parts[3])?;
            let status = parts[4].as_bytes().first().copied().unwrap_or(0);
            if !matches!(status, b'A' | b'D' | b'M' | b'R' | b'C' | b'T') {
                return Err(GitError(
                    "Git returned an unsupported comparison change.".into(),
                ));
            }
            let first = read_comparison_path(&mut reader, &mut path)?;
            let renamed = matches!(status, b'R' | b'C')
                .then(|| read_comparison_path(&mut reader, &mut path))
                .transpose()?;
            let (before, working) = match (branch_mode, working_mode, renamed) {
                (0, 0, _) => return Err(GitError("A comparison change has no file.".into())),
                (0, _, renamed) => (None, WorkingPath::Separate(renamed.unwrap_or(first))),
                (_, 0, _) => (Some(first), WorkingPath::Missing),
                (_, _, Some(after)) => (Some(first), WorkingPath::Separate(after)),
                (_, _, None) => (Some(first), WorkingPath::Branch),
            };
            changes.push(FileChange {
                branch: before.map(|path| Revision {
                    path,
                    oid: parts[2].into(),
                    mode: branch_mode,
                }),
                working,
                working_mode,
            });
        }
        Ok(Comparison {
            plan: Plan {
                root: self.root.clone(),
                branch: branch.clone(),
                revision,
                current: self.current_branch()?.unwrap_or_else(|| "HEAD".into()),
            },
            changes,
        })
    }

    pub fn comparison_diff(&self, plan: &Plan, change: &FileChange, swapped: bool) -> Result<Diff> {
        self.comparison_preview(plan, change, swapped, None)
            .map(|preview| preview.diff.expect("a new preview includes its diff"))
    }

    pub fn comparison_preview(
        &self,
        plan: &Plan,
        change: &FileChange,
        swapped: bool,
        previous: Option<Stamp>,
    ) -> Result<Preview> {
        if !same_path(&self.root, &plan.root) {
            return Err(GitError(
                "Open the original repository to read this comparison.".into(),
            ));
        }
        valid_oid(&plan.revision)?;
        let working_path = change.working_path();
        let (mut working, working_truncated) = match working_path {
            None => (Vec::new(), false),
            Some(path) => self.comparison_local_content(path, change.working_mode, false)?,
        };
        normalize_content(&mut working);
        let mut hash = DefaultHasher::new();
        plan.revision.hash(&mut hash);
        plan.root.hash(&mut hash);
        if let Some(branch) = &change.branch {
            (&branch.oid, &branch.path, branch.mode).hash(&mut hash);
        }
        (
            working_path,
            change.working_mode,
            swapped,
            working_truncated,
            &working,
        )
            .hash(&mut hash);
        let stamp = Stamp(hash.finish());
        if previous == Some(stamp) {
            return Ok(Preview { diff: None, stamp });
        }
        let (mut branch, branch_truncated) = self.selected_content(&change.branch)?;
        normalize_content(&mut branch);
        let truncated = branch_truncated || working_truncated;
        let diff = if swapped {
            self.diff_contents(&branch, &working, truncated)
        } else {
            self.diff_contents(&working, &branch, truncated)
        }?;
        Ok(Preview {
            diff: Some(diff),
            stamp,
        })
    }

    pub(crate) fn comparison_local_content(
        &self,
        path: &Path,
        mode: u32,
        absent_is_empty: bool,
    ) -> Result<(Vec<u8>, bool)> {
        let Some(absolute) = self.comparison_working_path(path, absent_is_empty)? else {
            return Ok((Vec::new(), false));
        };
        let metadata = match fs::symlink_metadata(&absolute) {
            Ok(metadata) => metadata,
            Err(error) if absent_is_empty && error.kind() == io::ErrorKind::NotFound => {
                return Ok((Vec::new(), false));
            }
            Err(error) => return Err(error.into()),
        };
        if metadata.file_type().is_symlink() {
            Ok((
                fs::read_link(absolute)?
                    .to_string_lossy()
                    .replace('\\', "/")
                    .into_bytes(),
                false,
            ))
        } else if mode == 0o160000 && (!absent_is_empty || absolute.join(".git").exists()) {
            let output = self.run(
                vec![
                    "-C".into(),
                    absolute.into_os_string(),
                    "rev-parse".into(),
                    "--verify".into(),
                    "HEAD".into(),
                ],
                None,
                4096,
            )?;
            let id = std::str::from_utf8(&output.stdout)
                .map_err(|_| GitError("Git returned an invalid submodule revision.".into()))?
                .trim();
            valid_oid(id)?;
            Ok((format!("Subproject commit {id}\n").into_bytes(), false))
        } else if metadata.is_file() {
            let mut bytes = Vec::new();
            fs::File::open(absolute)?
                .take((DIFF_LIMIT + 1) as u64)
                .read_to_end(&mut bytes)?;
            let truncated = bytes.len() > DIFF_LIMIT;
            bytes.truncate(DIFF_LIMIT);
            Ok((bytes, truncated))
        } else if absent_is_empty {
            Ok((Vec::new(), false))
        } else {
            Err(GitError(
                "The comparison path is no longer a file. Refresh the comparison.".into(),
            ))
        }
    }

    fn comparison_working_path(
        &self,
        path: &Path,
        absent_is_empty: bool,
    ) -> Result<Option<PathBuf>> {
        if path.as_os_str().is_empty()
            || path
                .components()
                .any(|part| !matches!(part, Component::Normal(_)))
        {
            return Err(GitError(
                "The comparison path is not relative to the repository.".into(),
            ));
        }
        let mut absolute = self.root.clone();
        let mut parts = path.components().peekable();
        while let Some(part) = parts.next() {
            absolute.push(part);
            if parts.peek().is_some() {
                let metadata = match fs::symlink_metadata(&absolute) {
                    Ok(metadata) => metadata,
                    Err(error) if absent_is_empty && error.kind() == io::ErrorKind::NotFound => {
                        return Ok(None);
                    }
                    Err(error) => return Err(error.into()),
                };
                #[cfg(windows)]
                let link = {
                    use std::os::windows::fs::MetadataExt;
                    metadata.file_attributes() & 0x400 != 0
                };
                #[cfg(not(windows))]
                let link = metadata.file_type().is_symlink();
                if !link && !metadata.is_dir() && absent_is_empty {
                    return Ok(None);
                }
                if !metadata.is_dir() || link {
                    return Err(GitError(
                        "The comparison path crosses a symbolic link or a non-directory.".into(),
                    ));
                }
            }
        }
        Ok(Some(absolute))
    }
}

fn read_comparison_field(reader: &mut impl BufRead, field: &mut Vec<u8>) -> Result<bool> {
    field.clear();
    if reader.take(256 * 1024).read_until(0, field)? == 0 {
        return Ok(false);
    }
    if field.pop() != Some(0) || field.is_empty() {
        return Err(GitError(
            "Git returned an incomplete comparison field.".into(),
        ));
    }
    Ok(true)
}

fn read_comparison_path(reader: &mut impl BufRead, field: &mut Vec<u8>) -> Result<PathBuf> {
    if !read_comparison_field(reader, field)? {
        return Err(GitError(
            "Git returned an incomplete comparison path.".into(),
        ));
    }
    let path = path_from_bytes(field)?;
    if path.components().count() > 128 {
        return Err(GitError(
            "The comparison path has more than 128 components.".into(),
        ));
    }
    Ok(path)
}

pub(crate) fn normalize_content(bytes: &mut Vec<u8>) {
    if !bytes.contains(&0) {
        let mut end = 0;
        for index in 0..bytes.len() {
            if bytes[index] != b'\r' || bytes.get(index + 1) != Some(&b'\n') {
                bytes[end] = bytes[index];
                end += 1;
            }
        }
        bytes.truncate(end);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change(branch: &str, working: &str) -> FileChange {
        FileChange::new(
            Some(Revision {
                path: branch.into(),
                oid: "a".repeat(40),
                mode: 0o100644,
            }),
            Some(working.into()),
            0o100644,
        )
    }

    #[test]
    fn comparison_index_reuses_paths_and_preserves_file_order_in_each_orientation() {
        let changes = [
            change("dir/Z.txt", "dir/Z.txt"),
            change("dir/a.txt", "renamed.txt"),
            change("root.txt", "root.txt"),
        ];
        let unchanged = &changes[0];
        assert!(std::ptr::eq(
            unchanged.working_path().unwrap(),
            unchanged.path(false)
        ));
        let normal = ComparisonTree::new(&changes, false);
        assert_eq!(normal.file_order, [1, 0, 2]);
        assert_eq!(normal.rows[0].end, 3);
        let swapped = ComparisonTree::new(&changes, true);
        assert_eq!(swapped.file_order, [0, 1, 2]);
        assert_eq!(swapped.rows[0].end, 2);
    }

    #[test]
    fn folder_selection_includes_hidden_files_once_and_uses_the_visible_side_of_renames() {
        let changes = vec![
            change("src/generated/ї.rs", "moved/generated/ї.rs"),
            change("src/main.rs", "src/main.rs"),
            change("src2/other.rs", "src2/other.rs"),
            change("README.md", "README.md"),
        ];
        let nodes = [
            (None, Path::new("src")),
            (None, Path::new("src/generated")),
            (Some(0), Path::new("src/generated/ї.rs")),
            (Some(3), Path::new("README.md")),
            (Some(3), Path::new("README.md")),
        ];
        assert_eq!(selected_files(&changes, false, nodes), vec![0, 1, 3]);
        assert_eq!(
            selected_files(&changes, true, [(None, Path::new("src"))]),
            vec![1]
        );
        assert_eq!(
            selected_files(&changes, true, [(None, Path::new("moved"))]),
            vec![0]
        );
        assert!(selected_files(&changes, false, []).is_empty());
    }

    #[test]
    fn large_folder_and_leaf_selection_keeps_only_unique_file_indices() {
        let changes: Vec<_> = (0..10_000)
            .map(|index| {
                let path = format!("src/generated/{index:05}.rs");
                change(&path, &path)
            })
            .collect();
        let nodes = changes
            .iter()
            .enumerate()
            .map(|(index, change)| (Some(index), change.path(false)))
            .chain([(None, Path::new("src")), (None, Path::new("src/generated"))]);
        let selected = selected_files(&changes, false, nodes);
        assert_eq!(selected.len(), changes.len());
        assert!(
            selected
                .iter()
                .enumerate()
                .all(|(index, selected)| index == *selected)
        );
        let mut rows = crate::commit_selection::Selection::default();
        rows.all(10_002);
        assert_eq!(rows.ranges(), std::slice::from_ref(&(0..10_002)));
    }

    #[test]
    fn comparison_preferences_reject_invalid_and_oversized_files() {
        let path = std::env::temp_dir().join(format!(
            "rustgit-comparison-prefs-{}-{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        assert!(!Preferences::read(&path, "project").unwrap().swapped);
        crate::persistence::write_json_atomic(
            &path,
            &("project", Preferences { swapped: true }),
            4096,
        )
        .unwrap();
        assert!(Preferences::read(&path, "project").unwrap().swapped);
        assert!(Preferences::read(&path, "other").is_err());
        fs::write(&path, b"invalid").unwrap();
        assert!(Preferences::read(&path, "project").is_err());
        fs::write(&path, vec![b' '; 4097]).unwrap();
        assert!(Preferences::read(&path, "project").is_err());
        fs::remove_file(path).unwrap();
    }
}
