use crate::{
    diff::{Document, RowKind},
    diff_edit,
    diff_scroll::Block,
    editor_document,
    editor_file::{Loaded, Version},
    git::{Change, DIFF_LIMIT, GitError, Repository},
};
use std::sync::Arc;

pub struct Preview {
    pub document: Document,
    pub edits: Option<Edits>,
    pub after: Option<Loaded>,
}

pub struct Edits {
    pub version: Arc<Version>,
    pub head: String,
    blocks: Vec<Block>,
}

impl Preview {
    pub fn load(repo: &Repository, change: &Change) -> Result<Self, GitError> {
        let one_sided = change.one_sided();
        if one_sided.is_none()
            && let Some(preview) = Self::load_text(repo, change)
        {
            return Ok(preview);
        }
        let diff = repo.working_diff(change)?;
        let mut document = Document::parse(diff.text, diff.truncated);
        document.one_sided = one_sided.or(document.one_sided);
        let after = (document.one_sided == Some(crate::diff::OneSided::Added)
            && !document.binary
            && !change.conflicted())
        .then(|| repo.writable_editor_file(&change.path))
        .flatten();
        Ok(Self {
            document,
            edits: None,
            after,
        })
    }

    fn load_text(repo: &Repository, change: &Change) -> Option<Self> {
        let original = change.original_path.as_deref().unwrap_or(&change.path);
        let head = repo.resolve_commit("HEAD").ok()??;
        let before = repo
            .read_revision_asset(&head, original, DIFF_LIMIT)
            .ok()??;
        let before = decode_text(before)?;
        let loaded = repo.editor_file(&change.path).ok()?;
        let (document, blocks) = Document::compare(Arc::new(before), &loaded.text)?;
        let writable = !change.conflicted() && repo.can_write_editor_file(&change.path);
        let edits = writable.then_some(Edits {
            version: Arc::new(loaded.version.clone()),
            head,
            blocks,
        });
        let after = writable.then_some(loaded);
        Some(Self {
            document,
            edits,
            after,
        })
    }

    pub fn before(&self) -> Option<&Arc<String>> {
        self.edits.as_ref().and(self.document.before())
    }
}

impl Edits {
    pub fn apply(&self, document: &Document, index: usize, append: bool) -> Option<String> {
        let block = self.blocks.get(index)?;
        if append && block.kind() != RowKind::Changed {
            return None;
        }
        let source =
            editor_document::Document::from_shared(document.before()?.clone(), DIFF_LIMIT).ok()?;
        let mut target = editor_document::Document::new(document.patch.clone(), DIFF_LIMIT).ok()?;
        let target_lines = if append {
            block.end[1]..block.end[1]
        } else {
            block.lines(1)
        };
        let edit = diff_edit::modification(&target, target_lines, &source, block.lines(0))?;
        target
            .replace(edit.range, edit.text, editor_document::Selection::caret(0))
            .ok()?;
        Some(target.text().to_owned())
    }
}

impl Repository {
    pub fn apply_working_block(
        &self,
        version: &Version,
        head: &str,
        text: &str,
    ) -> Result<(), GitError> {
        if self.resolve_commit("HEAD")?.as_deref() != Some(head) {
            return Err(GitError(
                "HEAD changed. Refresh the comparison and try again.".into(),
            ));
        }
        self.save_editor_file(version, text)?;
        Ok(())
    }
}

fn decode_text(bytes: Vec<u8>) -> Option<String> {
    if bytes.contains(&0) {
        return None;
    }
    let mut text = String::from_utf8(bytes).ok()?;
    if text.starts_with('\u{feff}') {
        text.drain(..'\u{feff}'.len_utf8());
    }
    if text.contains("\r\n") {
        text = text.replace("\r\n", "\n");
    }
    Some(text)
}
