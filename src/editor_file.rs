use crate::git::{DIFF_LIMIT, GitError, Repository};
type Result<T> = std::result::Result<T, GitError>;

impl Repository {
    pub(crate) fn writable_editor_file(&self, relative: &Path) -> Option<Loaded> {
        if !self.can_write_editor_file(relative) {
            return None;
        }
        self.editor_file(relative).ok()
    }

    pub(crate) fn can_write_editor_file(&self, relative: &Path) -> bool {
        path(&self.root, relative)
            .and_then(|absolute| Ok(fs::metadata(absolute)?.permissions()))
            .is_ok_and(|permissions| !permissions.readonly())
    }

    pub fn read_project_asset(&self, relative: &Path, limit: usize) -> Result<Vec<u8>> {
        self.read_optional_project_asset(relative, limit)?
            .ok_or_else(|| GitError("The file no longer exists.".into()))
    }

    pub fn read_optional_project_asset(
        &self,
        relative: &Path,
        limit: usize,
    ) -> Result<Option<Vec<u8>>> {
        let Some(absolute) = resolved_path(&self.root, relative)? else {
            return Ok(None);
        };
        let mut bytes = Vec::new();
        fs::File::open(absolute)?
            .take(limit as u64 + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() > limit {
            return Err(GitError(
                "The project asset exceeds the preview size limit.".into(),
            ));
        }
        Ok(Some(bytes))
    }

    pub fn read_revision_asset(
        &self,
        revision: &str,
        relative: &Path,
        limit: usize,
    ) -> Result<Option<Vec<u8>>> {
        use std::ffi::{OsStr, OsString};

        if revision != "HEAD" {
            crate::git::valid_oid(revision)?;
        }
        let mut spec = OsString::from(format!("{revision}:"));
        let mut segments = relative.components().peekable();
        if segments.peek().is_none() {
            return Err(GitError("The file path is empty.".into()));
        }
        while let Some(component) = segments.next() {
            let Component::Normal(segment) = component else {
                return Err(GitError("The file path is outside the project.".into()));
            };
            spec.push(segment);
            if segments.peek().is_some() {
                spec.push("/");
            }
        }
        let Some(id) = self.run_optional(
            ["rev-parse", "--verify", "--quiet", "--end-of-options"]
                .map(OsStr::new)
                .into_iter()
                .chain([spec.as_os_str()]),
            256,
        )?
        else {
            return Ok(None);
        };
        let id = std::str::from_utf8(&id.stdout)
            .map_err(|_| GitError("Git returned an invalid object ID.".into()))?
            .trim();
        self.read_blob_asset(id, limit).map(Some)
    }

    pub fn read_blob_asset(&self, id: &str, limit: usize) -> Result<Vec<u8>> {
        crate::git::valid_oid(id)?;
        let output = self.run(["cat-file", "blob", id], None, limit)?;
        if output.truncated {
            return Err(GitError(
                "The revision exceeds the preview size limit.".into(),
            ));
        }
        Ok(output.stdout)
    }

    pub fn compare_editor_views(
        &self,
        before: &crate::editor_fragment::Snapshot,
        after: &crate::editor_fragment::Snapshot,
    ) -> Result<crate::diff_scroll::Comparison> {
        self.compare_editor_texts(before.as_str(), after.as_str())
    }

    pub fn compare_editor_texts(
        &self,
        before: &str,
        after: &str,
    ) -> Result<crate::diff_scroll::Comparison> {
        if before.len() > DIFF_LIMIT || after.len() > DIFF_LIMIT {
            return Err(GitError("The editor text limit is 2 MiB per file.".into()));
        }
        if before == after {
            return Ok(crate::diff_scroll::Comparison::default());
        }
        let counts =
            [before, after].map(|text| text.bytes().filter(|byte| *byte == b'\n').count() + 1);
        self.diff_text_contents(before.as_bytes(), after.as_bytes())
            .map(|diff| crate::diff_scroll::Comparison::parse(&diff.text, diff.truncated, counts))
    }
}
use sha2::{Digest, Sha256};
use std::{
    cell::Cell,
    fs::{self, OpenOptions},
    io::{Read, Write},
    path::{Component, Path, PathBuf},
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
};

/// A shared text limit for editors on the UI thread.
#[derive(Clone)]
pub struct Budget {
    used: Rc<Cell<usize>>,
    limit: usize,
}
pub struct Lease {
    budget: Budget,
    bytes: usize,
}
impl Budget {
    pub fn new(limit: usize) -> Self {
        Self {
            used: Rc::new(Cell::new(0)),
            limit,
        }
    }
    pub fn reserve(&self, bytes: usize) -> Option<Lease> {
        let mut lease = Lease {
            budget: self.clone(),
            bytes: 0,
        };
        lease.resize(bytes).then_some(lease)
    }
    pub fn used(&self) -> usize {
        self.used.get()
    }
}
impl Lease {
    pub fn resize(&mut self, bytes: usize) -> bool {
        let remaining = self.budget.used.get() - self.bytes;
        if bytes > self.budget.limit.saturating_sub(remaining) {
            return false;
        }
        self.budget.used.set(remaining + bytes);
        self.bytes = bytes;
        true
    }
}
impl Drop for Lease {
    fn drop(&mut self) {
        self.budget.used.set(self.budget.used.get() - self.bytes);
    }
}

#[cfg(test)]
mod budget_tests {
    use super::*;
    #[test]
    fn text_budget_covers_open_edits_undo_and_closed_editors() {
        let budget = Budget::new(16);
        let mut first = budget.reserve(8).unwrap();
        let mut second = budget.reserve(8).unwrap();
        assert!(budget.reserve(1).is_none());
        assert!(!first.resize(9));
        assert!(second.resize(4));
        assert!(first.resize(12));
        assert!(!second.resize(8));
        drop(first);
        assert!(second.resize(16));
        drop(second);
        assert!(budget.reserve(16).is_some());
        assert!(budget.reserve(usize::MAX).is_none());
    }
}

/// The saved version contains hashes and line endings, not a second copy of the text.
#[derive(Clone, Debug)]
pub struct Version {
    pub path: PathBuf,
    disk_hash: [u8; 32],
    pub text_hash: [u8; 32],
    text_len: usize,
    bom: bool,
    crlf: Vec<bool>,
}

pub struct Loaded {
    pub text: String,
    pub version: Version,
}

pub enum Update {
    Unchanged,
    Changed(Loaded),
    Missing,
}

pub fn hash(text: &str) -> [u8; 32] {
    Sha256::digest(text.as_bytes()).into()
}

impl Version {
    pub fn matches_text(&self, text: &str) -> bool {
        text.len() == self.text_len && hash(text) == self.text_hash
    }
}

fn path(root: &Path, relative: &Path) -> Result<PathBuf> {
    resolved_path(root, relative)?.ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::NotFound, "The file no longer exists.").into()
    })
}

fn resolved_path(root: &Path, relative: &Path) -> Result<Option<PathBuf>> {
    Ok(file_metadata(root, relative)?.map(|(path, _)| path))
}

fn file_metadata(root: &Path, relative: &Path) -> Result<Option<(PathBuf, fs::Metadata)>> {
    if relative.as_os_str().is_empty()
        || relative
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
    {
        return Err(GitError("The file path is outside the project.".into()));
    }
    let mut absolute = root.to_path_buf();
    let mut components = relative.components().peekable();
    while let Some(component) = components.next() {
        absolute.push(component);
        let metadata = match fs::symlink_metadata(&absolute) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            other => other?,
        };
        #[cfg(windows)]
        let link = {
            use std::os::windows::fs::MetadataExt;
            metadata.file_attributes() & 0x400 != 0
        };
        #[cfg(not(windows))]
        let link = metadata.is_symlink();
        if link {
            return Err(GitError("The editor cannot follow symbolic links.".into()));
        }
        if components.peek().is_none() {
            if !metadata.is_file() {
                return Err(GitError("The selected path is not a file.".into()));
            }
            return Ok(Some((absolute, metadata)));
        }
    }
    Ok(None)
}

fn read(path: &Path) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    read_into(path, &mut bytes)?;
    Ok(bytes)
}

fn read_into(path: &Path, bytes: &mut Vec<u8>) -> Result<()> {
    bytes.clear();
    fs::File::open(path)?
        .take(DIFF_LIMIT as u64 + 1)
        .read_to_end(bytes)?;
    if bytes.len() > DIFF_LIMIT {
        return Err(GitError("The file exceeds the 2 MiB editor limit.".into()));
    }
    Ok(())
}

fn utf8_text(bytes: &[u8]) -> Result<(bool, &str)> {
    if bytes.contains(&0) {
        return Err(GitError("The editor cannot open binary content.".into()));
    }
    let bom = bytes.starts_with(&[0xef, 0xbb, 0xbf]);
    let text = std::str::from_utf8(&bytes[if bom { 3 } else { 0 }..])
        .map_err(|_| GitError("The file is not UTF-8.".into()))?;
    Ok((bom, text))
}

fn decode(relative: PathBuf, bytes: &[u8]) -> Result<Loaded> {
    let (bom, text) = utf8_text(bytes)?;
    let crlf = text
        .bytes()
        .enumerate()
        .filter(|&(_, byte)| byte == b'\n')
        .map(|(index, _)| index > 0 && text.as_bytes()[index - 1] == b'\r')
        .collect();
    let text = text.replace("\r\n", "\n");
    Ok(Loaded {
        version: Version {
            path: relative,
            disk_hash: Sha256::digest(bytes).into(),
            text_hash: hash(&text),
            text_len: text.len(),
            bom,
            crlf,
        },
        text,
    })
}

impl Repository {
    pub(crate) fn search_file_text<'a>(
        &self,
        relative: &Path,
        bytes: &'a mut Vec<u8>,
    ) -> Option<&'a str> {
        let (path, metadata) = file_metadata(&self.root, relative).ok()??;
        if metadata.len() > DIFF_LIMIT as u64 {
            return None;
        }
        read_into(&path, bytes).ok()?;
        utf8_text(bytes).ok().map(|(_, text)| text)
    }

    pub fn refresh_editor_file(&self, version: &Version) -> Result<Update> {
        let Some(absolute) = resolved_path(&self.root, &version.path)? else {
            return Ok(Update::Missing);
        };
        let bytes = read(&absolute)?;
        let current: [u8; 32] = Sha256::digest(&bytes).into();
        if current == version.disk_hash {
            return Ok(Update::Unchanged);
        }
        Ok(Update::Changed(decode(version.path.clone(), &bytes)?))
    }

    pub fn editor_file(&self, relative: &Path) -> Result<Loaded> {
        let absolute = path(&self.root, relative)?;
        decode(relative.to_owned(), &read(&absolute)?)
    }

    pub fn save_editor_file(&self, version: &Version, text: &str) -> Result<Version> {
        if text.len() > DIFF_LIMIT || text.as_bytes().contains(&0) {
            return Err(GitError(
                "The text exceeds the editor limit or contains binary content.".into(),
            ));
        }
        let absolute = path(&self.root, &version.path)?;
        let permissions = fs::metadata(&absolute)?.permissions();
        if permissions.readonly() {
            return Err(GitError("The file is read-only.".into()));
        }
        let check = || -> Result<()> {
            path(&self.root, &version.path)?;
            let current: [u8; 32] = Sha256::digest(read(&absolute)?).into();
            if current != version.disk_hash {
                return Err(GitError("Another program changed this file. Reopen it before saving. Your edits remain in the tab.".into()));
            }
            Ok(())
        };
        check()?;
        let default_crlf =
            version.crlf.iter().filter(|&&value| value).count() * 2 > version.crlf.len();
        let mut bytes = Vec::with_capacity(text.len());
        if version.bom {
            bytes.extend_from_slice(&[0xef, 0xbb, 0xbf]);
        }
        let mut newline = 0;
        for byte in text.bytes() {
            if byte == b'\n' {
                if version.crlf.get(newline).copied().unwrap_or(default_crlf) {
                    bytes.push(b'\r');
                }
                newline += 1;
            }
            bytes.push(byte);
        }
        if bytes.len() > DIFF_LIMIT {
            return Err(GitError("The file exceeds the 2 MiB editor limit.".into()));
        }
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let temporary = absolute.with_file_name(format!(
            ".rustgit-save-{}-{}.tmp",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let mut created = false;
        let result = (|| -> Result<()> {
            let mut output = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temporary)?;
            created = true;
            output.write_all(&bytes)?;
            output.set_permissions(permissions)?;
            output.sync_all()?;
            drop(output);
            check()?;
            fs::rename(&temporary, &absolute)?;
            Ok(())
        })();
        if result.is_err() && created {
            let _ = fs::remove_file(&temporary);
        }
        result?;
        Ok(decode(version.path.clone(), &bytes)?.version)
    }
}
