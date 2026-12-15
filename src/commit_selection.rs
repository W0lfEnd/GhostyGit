use crate::git::{DIFF_LIMIT, Diff, GitError, Repository, path_from_bytes, valid_oid};
use std::{
    collections::{BTreeMap, VecDeque},
    ffi::OsString,
    fs,
    ops::Range,
    path::{Path, PathBuf},
};

type Result<T> = std::result::Result<T, GitError>;
const CHANGE_LIMIT: usize = 16 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Revision {
    pub path: PathBuf,
    pub oid: String,
    pub mode: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileChange {
    pub before: Option<Revision>,
    pub after: Option<Revision>,
}

impl FileChange {
    pub fn path(&self) -> &Path {
        &self
            .after
            .as_ref()
            .or(self.before.as_ref())
            .expect("file revision")
            .path
    }
    pub fn kind(&self) -> u8 {
        match (&self.before, &self.after) {
            (None, _) => b'A',
            (_, None) => b'D',
            (Some(before), Some(after)) if before.path != after.path => b'R',
            _ => b'M',
        }
    }
    fn bytes(&self) -> usize {
        std::mem::size_of::<Self>()
            + [&self.before, &self.after]
                .into_iter()
                .flatten()
                .map(|revision| revision.path.as_os_str().len() * 2 + revision.oid.capacity())
                .sum::<usize>()
    }
}

#[derive(Default)]
pub(crate) struct Composer {
    buckets: BTreeMap<Option<PathBuf>, VecDeque<FileChange>>,
    order: Vec<Option<PathBuf>>,
    bytes: usize,
}

impl Composer {
    fn insert(&mut self, change: FileChange) -> Result<()> {
        let key = change.after.as_ref().map(|revision| revision.path.clone());
        self.bytes += change.bytes();
        if !self.buckets.contains_key(&key) {
            self.bytes += key.as_ref().map_or(0, |path| path.as_os_str().len() * 4) + 128;
            self.order.push(key.clone());
        }
        if self.bytes > CHANGE_LIMIT {
            return Err(GitError(
                "The selected file changes exceed their memory limit.".into(),
            ));
        }
        self.buckets.entry(key).or_default().push_back(change);
        Ok(())
    }

    fn push(&mut self, mut change: FileChange) -> Result<()> {
        if let Some(before) = &change.before
            && let Some(old) = self
                .buckets
                .get_mut(&Some(before.path.clone()))
                .and_then(VecDeque::pop_front)
        {
            self.bytes = self.bytes.saturating_sub(old.bytes());
            change.before = old.before;
            if change.before.is_none() && change.after.is_none() {
                return Ok(());
            }
        }
        self.insert(change)
    }

    pub(crate) fn finish(mut self) -> Vec<FileChange> {
        // Rebased moves deletions from the null bucket to their original paths last.
        let deleted = self.buckets.remove(&None).unwrap_or_default();
        for change in deleted {
            let key = Some(
                change
                    .before
                    .as_ref()
                    .expect("deleted revision")
                    .path
                    .clone(),
            );
            if !self.buckets.contains_key(&key) {
                self.order.push(key.clone());
            }
            self.buckets.entry(key).or_default().push_back(change);
        }
        let mut result = Vec::new();
        for key in self.order {
            if let Some(bucket) = self.buckets.remove(&key) {
                result.extend(bucket);
            }
        }
        result
    }
}

impl Repository {
    pub fn selected_commit_changes(&self, chronological_ids: &[String]) -> Result<Vec<FileChange>> {
        let mut composer = Composer::default();
        for chunk in chronological_ids.chunks(crate::git::LOG_PAGE_SIZE) {
            self.append_selected_changes(&mut composer, chunk)?;
        }
        Ok(composer.finish())
    }

    pub(crate) fn append_selected_changes(
        &self,
        composer: &mut Composer,
        ids: &[String],
    ) -> Result<()> {
        if ids.len() > crate::git::LOG_PAGE_SIZE {
            return Err(GitError("Too many selected commits in one batch.".into()));
        }
        for id in ids {
            valid_oid(id)?;
        }
        if ids.is_empty() {
            return Ok(());
        }
        let input = ids.join("\n") + "\n";
        let output = self.run(
            [
                "diff-tree",
                "--stdin",
                "--root",
                "--always",
                "--raw",
                "-z",
                "-r",
                "-M",
                "--no-abbrev",
                "--diff-merges=first-parent",
            ],
            Some(input.as_bytes()),
            8 * 1024 * 1024,
        )?;
        if output.truncated {
            return Err(GitError(
                "The selected commit batch exceeds its memory limit.".into(),
            ));
        }
        let mut fields = output
            .stdout
            .split(|byte| *byte == 0)
            .filter(|field| !field.is_empty());
        let cancellation = crate::cancellation::Cancellation::current();
        let mut commit_count = 0;
        while let Some(header) = fields.next() {
            if cancellation
                .as_ref()
                .is_some_and(|scope| scope.is_cancelled())
            {
                return Err(GitError("The selected commit read was cancelled.".into()));
            }
            let header = std::str::from_utf8(header.trim_ascii_start())
                .map_err(|_| GitError("Git returned invalid change metadata.".into()))?;
            if !header.starts_with(':') {
                valid_oid(header)?;
                if ids.get(commit_count).map(String::as_str) != Some(header) {
                    return Err(GitError("A selected commit is no longer available.".into()));
                }
                commit_count += 1;
                continue;
            }
            let values: Vec<_> = header.strip_prefix(':').unwrap_or("").split(' ').collect();
            if values.len() != 5 {
                return Err(GitError("Git returned incomplete change metadata.".into()));
            }
            let mode = |text: &str| {
                u32::from_str_radix(text, 8)
                    .map_err(|_| GitError("Git returned an invalid file mode.".into()))
            };
            let before_mode = mode(values[0])?;
            let after_mode = mode(values[1])?;
            valid_oid(values[2])?;
            valid_oid(values[3])?;
            let status = values[4].as_bytes().first().copied().unwrap_or(0);
            if !matches!(status, b'A' | b'D' | b'M' | b'R' | b'C' | b'T') {
                return Err(GitError("Git returned an unsupported file change.".into()));
            }
            let old_path = path_from_bytes(
                fields
                    .next()
                    .ok_or_else(|| GitError("Git returned an incomplete file path.".into()))?,
            )?;
            let new_path =
                if matches!(status, b'R' | b'C') {
                    path_from_bytes(fields.next().ok_or_else(|| {
                        GitError("Git returned an incomplete renamed path.".into())
                    })?)?
                } else {
                    old_path.clone()
                };
            composer.push(FileChange {
                before: (before_mode != 0).then(|| Revision {
                    path: old_path,
                    oid: values[2].into(),
                    mode: before_mode,
                }),
                after: (after_mode != 0).then(|| Revision {
                    path: new_path,
                    oid: values[3].into(),
                    mode: after_mode,
                }),
            })?;
        }
        if commit_count != ids.len() {
            return Err(GitError("A selected commit is no longer available.".into()));
        }
        Ok(())
    }

    pub(crate) fn selected_content(&self, revision: &Option<Revision>) -> Result<(Vec<u8>, bool)> {
        let Some(revision) = revision else {
            return Ok((Vec::new(), false));
        };
        valid_oid(&revision.oid)?;
        if revision.mode == 0o160000 {
            return Ok((
                format!("Subproject commit {}\n", revision.oid).into_bytes(),
                false,
            ));
        }
        let output = self.run(["cat-file", "blob", &revision.oid], None, DIFF_LIMIT)?;
        Ok((output.stdout, output.truncated))
    }

    pub fn selected_change_diff(&self, change: &FileChange) -> Result<Diff> {
        let (before, before_truncated) = self.selected_content(&change.before)?;
        let (after, after_truncated) = self.selected_content(&change.after)?;
        let truncated = before_truncated || after_truncated;
        self.diff_contents(&before, &after, truncated)
    }

    pub(crate) fn diff_contents(
        &self,
        before: &[u8],
        after: &[u8],
        truncated: bool,
    ) -> Result<Diff> {
        self.diff_contents_mode(before, after, truncated, false)
    }

    pub(crate) fn diff_text_contents(&self, before: &[u8], after: &[u8]) -> Result<Diff> {
        self.diff_contents_mode(before, after, false, true)
    }

    fn diff_contents_mode(
        &self,
        before: &[u8],
        after: &[u8],
        truncated: bool,
        text_only: bool,
    ) -> Result<Diff> {
        if before == after && !truncated {
            if before.contains(&0) && !text_only {
                return Ok(Diff {
                    text: "Binary files are identical\n".into(),
                    truncated: false,
                });
            }
            let text = String::from_utf8_lossy(before);
            let mut patch = format!(
                "@@ -1,{} +1,{} @@\n",
                text.lines().count(),
                text.lines().count()
            );
            let mut limited = false;
            for line in text.lines() {
                if patch.len() + line.len() + 2 > DIFF_LIMIT {
                    limited = true;
                    break;
                }
                patch.push(' ');
                patch.push_str(line);
                patch.push('\n');
            }
            return Ok(Diff {
                text: patch,
                truncated: limited,
            });
        }
        let temp = DiffFiles::new(before, after)?;
        let mut args: Vec<OsString> = [
            "diff",
            "--no-index",
            "--unified=2147483647",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "--",
        ]
        .into_iter()
        .map(OsString::from)
        .collect();
        if text_only {
            args[2] = "--unified=0".into();
            args.insert(args.len() - 1, "--text".into());
        }
        args.extend([
            temp.0.join("before").into_os_string(),
            temp.0.join("after").into_os_string(),
        ]);
        let output = self.capture(args, DIFF_LIMIT)?.checked(true)?;
        Ok(Diff {
            text: String::from_utf8_lossy(&output.stdout).into_owned(),
            truncated: truncated || output.truncated,
        })
    }
}

struct DiffFiles(PathBuf);
impl DiffFiles {
    fn new(before: &[u8], after: &[u8]) -> Result<Self> {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "rustgit-review-diff-{}-{unique}",
            std::process::id()
        ));
        fs::create_dir(&root)?;
        let result = Self(root);
        fs::write(result.0.join("before"), before)?;
        fs::write(result.0.join("after"), after)?;
        Ok(result)
    }
}
impl Drop for DiffFiles {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[derive(Default, Clone, Debug)]
pub struct Selection {
    pub cursor: Option<usize>,
    anchor: Option<usize>,
    ranges: Vec<Range<usize>>,
}

impl Selection {
    pub fn contains(&self, index: usize) -> bool {
        let position = self.ranges.partition_point(|range| range.end <= index);
        self.ranges
            .get(position)
            .is_some_and(|range| range.contains(&index))
    }
    pub fn ranges(&self) -> &[Range<usize>] {
        &self.ranges
    }
    pub fn len(&self) -> usize {
        self.ranges.iter().map(|range| range.len()).sum()
    }
    pub fn is_empty(&self) -> bool {
        self.ranges.is_empty()
    }
    pub fn all(&mut self, count: usize) {
        self.ranges.clear();
        self.cursor = None;
        self.anchor = None;
        if count > 0 {
            self.ranges.push(0..count);
            self.cursor = Some(count - 1);
            self.anchor = Some(0);
        }
    }
    pub fn choose(&mut self, index: usize, extend: bool, toggle: bool) {
        let anchor = self.anchor.or(self.cursor).unwrap_or(index);
        if extend {
            let range = anchor.min(index)..anchor.max(index) + 1;
            if !toggle {
                self.ranges.clear();
                self.add(range);
            } else if self.contains(anchor) {
                self.add(range);
            } else {
                self.remove(range);
            }
            self.anchor = Some(anchor);
        } else {
            if toggle {
                if self.contains(index) {
                    self.remove(index..index + 1);
                } else {
                    self.add(index..index + 1);
                }
            } else {
                self.ranges.clear();
                self.ranges.push(index..index + 1);
            }
            self.anchor = Some(index);
        }
        self.cursor = Some(index);
    }
    fn add(&mut self, mut range: Range<usize>) {
        let first = self.ranges.partition_point(|item| item.end < range.start);
        let mut end = first;
        while let Some(item) = self.ranges.get(end).filter(|item| item.start <= range.end) {
            range.start = range.start.min(item.start);
            range.end = range.end.max(item.end);
            end += 1;
        }
        self.ranges.splice(first..end, [range]);
    }
    fn remove(&mut self, range: Range<usize>) {
        let mut result = Vec::with_capacity(self.ranges.len() + 1);
        for item in self.ranges.drain(..) {
            if item.end <= range.start || item.start >= range.end {
                result.push(item);
                continue;
            }
            if item.start < range.start {
                result.push(item.start..range.start);
            }
            if item.end > range.end {
                result.push(range.end..item.end);
            }
        }
        self.ranges = result;
    }
}

#[cfg(test)]
mod tests {
    use super::Selection;

    #[test]
    fn control_shift_uses_the_anchor_state_and_keeps_other_intervals() {
        let mut selection = Selection::default();
        selection.choose(2, false, false);
        selection.choose(5, false, true);
        assert_eq!(selection.ranges(), &[2..3, 5..6]);
        selection.choose(7, true, false);
        assert_eq!(selection.ranges(), std::slice::from_ref(&(5..8)));
        selection.choose(3, true, true);
        assert_eq!(selection.ranges(), std::slice::from_ref(&(3..8)));
        selection.choose(5, false, true);
        assert_eq!(selection.ranges(), &[3..5, 6..8]);
        selection.choose(7, true, true);
        assert_eq!(selection.ranges(), std::slice::from_ref(&(3..5)));
        assert_eq!(selection.cursor, Some(7));
    }

    #[test]
    fn a_million_selected_rows_use_one_interval_and_a_toggle_splits_and_joins_it() {
        let mut selection = Selection::default();
        selection.all(1_000_000);
        assert_eq!(selection.ranges(), std::slice::from_ref(&(0..1_000_000)));
        selection.choose(500_000, false, true);
        assert_eq!(selection.len(), 999_999);
        assert_eq!(selection.ranges(), &[0..500_000, 500_001..1_000_000]);
        selection.choose(500_000, false, true);
        assert_eq!(selection.ranges(), std::slice::from_ref(&(0..1_000_000)));
        assert!(selection.contains(999_999));
        assert!(!selection.contains(1_000_000));
    }

    #[test]
    fn moving_the_lead_preserves_selection_and_empty_all_resets_the_anchor() {
        let mut selection = Selection::default();
        selection.choose(4, false, false);
        selection.cursor = Some(8);
        assert_eq!(selection.ranges(), std::slice::from_ref(&(4..5)));
        selection.choose(9, true, false);
        assert_eq!(selection.ranges(), std::slice::from_ref(&(4..10)));
        selection.all(0);
        assert!(selection.is_empty());
        assert_eq!(selection.cursor, None);
        selection.choose(3, true, false);
        assert_eq!(selection.ranges(), std::slice::from_ref(&(3..4)));
    }
}
