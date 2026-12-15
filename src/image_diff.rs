use crate::{
    commit_selection::{Composer, FileChange, Revision},
    diff::{Document, OneSided},
    git::{GitError, Repository},
};
use std::path::{Path, PathBuf};

pub fn supports(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            ["png", "jpg", "jpeg", "gif", "svg", "ico", "webp", "bmp"]
                .iter()
                .any(|format| ext.eq_ignore_ascii_case(format))
        })
}

#[derive(Clone)]
pub enum Source {
    Working(PathBuf),
    Blob { path: PathBuf, oid: String },
}

impl Source {
    pub fn revision(revision: &Revision) -> Option<Self> {
        regular_file(revision.mode).then(|| Self::Blob {
            path: revision.path.clone(),
            oid: revision.oid.clone(),
        })
    }

    pub fn path(&self) -> &Path {
        match self {
            Self::Working(path) | Self::Blob { path, .. } => path,
        }
    }

    pub fn read(&self, repo: &Repository, limit: usize) -> Result<Option<Vec<u8>>, GitError> {
        match self {
            Self::Working(path) => repo.read_optional_project_asset(path, limit),
            Self::Blob { oid, .. } => repo.read_blob_asset(oid, limit).map(Some),
        }
    }
}

pub fn regular_file(mode: u32) -> bool {
    mode & 0o170000 == 0o100000
}

pub struct Images {
    pub repo: Repository,
    pub sides: [Option<Source>; 2],
}

impl Images {
    pub fn document(repo: &Repository, sides: [Option<Source>; 2]) -> Option<Document> {
        if !sides.iter().flatten().any(|source| supports(source.path())) {
            return None;
        }
        let mut document = Document::default();
        document.one_sided = match &sides {
            [None, Some(_)] => Some(OneSided::Added),
            [Some(_), None] => Some(OneSided::Removed),
            _ => None,
        };
        document.images = Some(Box::new(Self {
            repo: repo.clone(),
            sides,
        }));
        Some(document)
    }
}

impl Repository {
    pub(crate) fn selected_image_diff(&self, change: &FileChange) -> Option<Document> {
        Images::document(
            self,
            [&change.before, &change.after]
                .map(|revision| revision.as_ref().and_then(Source::revision)),
        )
    }

    pub(crate) fn commit_image_diff(
        &self,
        id: &str,
        path: &Path,
    ) -> Result<Option<Document>, GitError> {
        if !supports(path) {
            return Ok(None);
        }
        let mut composer = Composer::default();
        self.append_selected_changes(&mut composer, &[id.to_owned()])?;
        Ok(composer
            .finish()
            .iter()
            .find(|change| change.path() == path)
            .and_then(|change| self.selected_image_diff(change)))
    }
}
