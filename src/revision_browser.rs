use crate::{
    branch_compare::normalize_content,
    commit_selection::Revision,
    git::{DIFF_LIMIT, Diff, GitError, Repository, path_from_bytes, valid_oid},
};
use std::path::{Component, Path, PathBuf};

const TREE_LIMIT: usize = 4 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Kind {
    Directory,
    File,
    Symlink,
    Submodule,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Entry {
    pub name: PathBuf,
    pub oid: String,
    pub kind: Kind,
}

impl Repository {
    /// List a single level of an immutable tree. The caller loads children on demand.
    pub fn revision_entries(&self, object: &str) -> Result<Vec<Entry>, GitError> {
        valid_oid(object)?;
        let result = self.run(["ls-tree", "-z", object], None, TREE_LIMIT)?;
        if result.truncated {
            return Err(GitError(
                "This directory exceeds the revision browser limit.".into(),
            ));
        }
        let mut entries = result
            .stdout
            .split(|byte| *byte == 0)
            .filter(|record| !record.is_empty())
            .map(parse_entry)
            .collect::<Result<Vec<_>, _>>()?;
        entries.sort_by_cached_key(|entry| {
            (
                entry.kind != Kind::Directory,
                entry.name.to_string_lossy().to_lowercase(),
                entry.name.clone(),
            )
        });
        Ok(entries)
    }

    /// Read a historical file without following a link or touching the worktree.
    pub fn revision_text(&self, entry: &Entry) -> Result<String, GitError> {
        valid_oid(&entry.oid)?;
        match entry.kind {
            Kind::Directory => return Err(GitError("Select a file in the revision tree.".into())),
            Kind::Submodule => return Ok(format!("Subproject commit {}\n", entry.oid)),
            Kind::File | Kind::Symlink => {}
        }
        let result = self.run(["cat-file", "blob", &entry.oid], None, DIFF_LIMIT)?;
        if result.truncated {
            return Err(GitError("The file exceeds the 2 MiB editor limit.".into()));
        }
        if result.stdout.contains(&0) {
            return Err(GitError("The editor cannot open binary content.".into()));
        }
        let mut bytes = result.stdout;
        if bytes.starts_with(&[0xef, 0xbb, 0xbf]) {
            bytes.drain(..3);
        }
        let text =
            String::from_utf8(bytes).map_err(|_| GitError("The file is not UTF-8.".into()))?;
        if text.contains("\r\n") {
            Ok(text.replace("\r\n", "\n"))
        } else {
            Ok(text)
        }
    }

    pub fn revision_diff_with_local(&self, path: &Path, entry: &Entry) -> Result<Diff, GitError> {
        let mode = match entry.kind {
            Kind::Directory => return Err(GitError("Select a file in the revision tree.".into())),
            Kind::File => 0o100644,
            Kind::Symlink => 0o120000,
            Kind::Submodule => 0o160000,
        };
        let (mut after, after_truncated) = self.comparison_local_content(path, mode, true)?;
        let (mut before, before_truncated) = self.selected_content(&Some(Revision {
            path: path.to_owned(),
            oid: entry.oid.clone(),
            mode,
        }))?;
        normalize_content(&mut before);
        normalize_content(&mut after);
        self.diff_contents(&before, &after, before_truncated || after_truncated)
    }
}

fn parse_entry(record: &[u8]) -> Result<Entry, GitError> {
    let malformed = || GitError("Git returned an invalid tree entry.".into());
    let tab = record
        .iter()
        .position(|&byte| byte == b'\t')
        .ok_or_else(malformed)?;
    let name = path_from_bytes(&record[tab + 1..])?;
    if !matches!(name.components().next(), Some(Component::Normal(part)) if part == name.as_os_str())
    {
        return Err(malformed());
    }
    let header = std::str::from_utf8(&record[..tab]).map_err(|_| malformed())?;
    let mut fields = header.split(' ');
    let kind = match (fields.next(), fields.next()) {
        (Some("040000"), Some("tree")) => Kind::Directory,
        (Some("100644" | "100755"), Some("blob")) => Kind::File,
        (Some("120000"), Some("blob")) => Kind::Symlink,
        (Some("160000"), Some("commit")) => Kind::Submodule,
        _ => return Err(malformed()),
    };
    let oid = fields.next().ok_or_else(malformed)?;
    if fields.next().is_some() {
        return Err(malformed());
    }
    valid_oid(oid)?;
    Ok(Entry {
        name,
        oid: oid.to_owned(),
        kind,
    })
}
