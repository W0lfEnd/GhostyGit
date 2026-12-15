use crate::{
    diff_edit::Modification,
    editor_document::{Change, Document, Error, Selection},
};
use std::{ops::Range, sync::Arc};

/// An immutable text slice for a background comparison. The source buffer stays shared.
#[derive(Clone)]
pub struct Snapshot {
    text: Arc<String>,
    range: Range<usize>,
}
impl Snapshot {
    pub fn whole(text: Arc<String>) -> Self {
        let end = text.len();
        Self {
            text,
            range: 0..end,
        }
    }
    pub fn as_str(&self) -> &str {
        &self.text[self.range.clone()]
    }
}

/// A greedy selection marker in one document. Feed every committed change to `follow`.
pub struct Fragment {
    range: Option<Range<usize>>,
    revision: u64,
    max_columns: usize,
}
impl Fragment {
    pub fn new(document: &Document, range: Range<usize>) -> Result<Self, Error> {
        if document.text().get(range.clone()).is_none() {
            return Err(Error::InvalidRange);
        }
        Ok(Self {
            max_columns: document.text()[range.clone()]
                .split('\n')
                .map(str::len)
                .max()
                .unwrap_or(0),
            range: Some(range),
            revision: document.revision(),
        })
    }
    pub fn previous_range(&self) -> Option<Range<usize>> {
        self.range.clone()
    }
    pub fn max_columns(&self) -> usize {
        self.max_columns
    }

    pub fn range(&self, document: &Document) -> Result<Range<usize>, Error> {
        if self.revision != document.revision() {
            return Err(Error::InvalidRange);
        }
        self.range
            .clone()
            .filter(|range| document.text().get(range.clone()).is_some())
            .ok_or(Error::InvalidRange)
    }

    pub fn text<'a>(&self, document: &'a Document) -> Result<&'a str, Error> {
        Ok(&document.text()[self.range(document)?])
    }

    pub fn snapshot(&self, document: &Document) -> Result<Snapshot, Error> {
        Ok(Snapshot {
            text: document.snapshot(),
            range: self.range(document)?,
        })
    }

    pub fn first_line(&self, document: &Document) -> Result<usize, Error> {
        Ok(document.row_for_offset(self.range(document)?.start))
    }

    pub fn line_count(&self, document: &Document) -> Result<usize, Error> {
        let range = self.range(document)?;
        Ok(document.row_for_offset(range.end) - document.row_for_offset(range.start) + 1)
    }

    pub fn line_range(&self, document: &Document, row: usize) -> Result<Range<usize>, Error> {
        if row >= self.line_count(document)? {
            return Err(Error::InvalidRange);
        }
        let range = self.range(document)?;
        let line = document.line_range(document.row_for_offset(range.start) + row);
        Ok(line.start.max(range.start) - range.start..line.end.min(range.end) - range.start)
    }

    pub fn source_range(
        &self,
        document: &Document,
        local: Range<usize>,
    ) -> Result<Range<usize>, Error> {
        let range = self.range(document)?;
        if self.text(document)?.get(local.clone()).is_none() {
            return Err(Error::InvalidRange);
        }
        Ok(range.start + local.start..range.start + local.end)
    }

    pub fn source_selection(
        &self,
        document: &Document,
        local: &Selection,
    ) -> Result<Selection, Error> {
        let range = self.source_range(document, local.range.clone())?;
        let anchor = self
            .source_range(document, local.anchor..local.anchor)?
            .start;
        Ok(Selection::new(range, anchor)
            .with_caret(self.source_range(document, local.caret..local.caret)?.start))
    }

    pub fn local_selection(
        &self,
        document: &Document,
        source: &Selection,
    ) -> Result<Selection, Error> {
        let range = self.range(document)?;
        let map = |offset: usize| {
            let mut offset = offset.clamp(range.start, range.end);
            while !document.text().is_char_boundary(offset) {
                offset -= 1;
            }
            offset - range.start
        };
        Ok(Selection::new(
            map(source.range.start)..map(source.range.end),
            map(source.anchor),
        )
        .with_caret(map(source.caret)))
    }

    pub fn replace(
        &mut self,
        document: &mut Document,
        local: Range<usize>,
        value: String,
        selection: &Selection,
    ) -> Result<Change, Error> {
        let range = self.source_range(document, local)?;
        let selection = self.source_selection(document, selection)?;
        let change = document.replace(range, value, selection)?;
        self.follow(&change, document);
        Ok(change)
    }

    pub fn replace_batch(
        &mut self,
        document: &mut Document,
        edits: Vec<Modification>,
        selection: &Selection,
    ) -> Result<Option<Change>, Error> {
        let selection = self.source_selection(document, selection)?;
        let edits = edits
            .into_iter()
            .map(|edit| {
                Ok(Modification {
                    range: self.source_range(document, edit.range)?,
                    text: edit.text,
                })
            })
            .collect::<Result<Vec<_>, Error>>()?;
        let change = document.replace_batch(edits, selection)?;
        if let Some(change) = &change {
            self.follow(change, document);
        }
        Ok(change)
    }

    /// Match RangeMarkerImpl with both greedy boundaries, including zero-length markers.
    pub fn follow(&mut self, change: &Change, document: &Document) -> bool {
        let mut touched = false;
        if document.revision() != self.revision.wrapping_add(1) {
            self.range = None;
        } else {
            change.for_each_replacement(|range, inserted| {
                touched |= self
                    .range
                    .as_ref()
                    .is_some_and(|marker| range.start <= marker.end && range.end >= marker.start);
                self.range = self
                    .range
                    .take()
                    .and_then(|marker| move_marker(marker, range, inserted));
            });
        }
        self.revision = document.revision();
        if self
            .range
            .as_ref()
            .is_some_and(|range| document.text().get(range.clone()).is_none())
        {
            self.range = None;
        }
        if self.range.is_none() {
            self.max_columns = 0;
        } else if touched {
            self.max_columns = self
                .text(document)
                .map_or(0, |text| text.split('\n').map(str::len).max().unwrap_or(0));
        }
        self.range.is_some()
    }
}

pub struct View<'a> {
    document: &'a Document,
    range: Range<usize>,
    first: usize,
}
impl<'a> View<'a> {
    pub fn new(document: &'a Document, range: Range<usize>) -> Result<Self, Error> {
        if document.text().get(range.clone()).is_none() {
            return Err(Error::InvalidRange);
        }
        Ok(Self {
            document,
            first: document.row_for_offset(range.start),
            range,
        })
    }
}
impl crate::diff_edit::Text for View<'_> {
    fn text(&self) -> &str {
        &self.document.text()[self.range.clone()]
    }
    fn line_count(&self) -> usize {
        self.document.row_for_offset(self.range.end) - self.first + 1
    }
    fn line_start(&self, row: usize) -> Option<usize> {
        if row >= self.line_count() {
            None
        } else if row == 0 {
            Some(0)
        } else {
            self.document
                .line_starts()
                .get(self.first + row)
                .map(|n| *n as usize - self.range.start)
        }
    }
}

fn move_marker(marker: Range<usize>, edit: Range<usize>, inserted: usize) -> Option<Range<usize>> {
    let start = marker.start;
    let end = marker.end;
    let delta = inserted as isize - edit.len() as isize;
    if marker.is_empty() {
        if edit.start < start && start < edit.end {
            return None;
        }
        if edit.start == start && edit.is_empty() {
            return Some(start..start + inserted);
        }
        if start > edit.end || start == edit.end && !edit.is_empty() {
            let point = start.checked_add_signed(delta)?;
            return Some(point..point);
        }
        return Some(marker);
    }
    if edit.start > end {
        return Some(marker);
    }
    if start > edit.end {
        return Some(start.checked_add_signed(delta)?..end.checked_add_signed(delta)?);
    }
    if start <= edit.start && edit.end <= end {
        return Some(start..end.checked_add_signed(delta)?);
    }
    if edit.start <= start && start <= edit.end && edit.end < end {
        return Some(edit.start + inserted..end.checked_add_signed(delta)?);
    }
    if start < edit.start && edit.end >= end {
        return Some(start..edit.start);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor_file::Budget;

    #[test]
    fn all_small_boundaries_match_the_original_rebased_range_marker_oracle() {
        let mut count = 0;
        for line in include_str!("../tests/data/rebased-range-marker.tsv")
            .lines()
            .filter(|line| !line.starts_with('#'))
        {
            let values: Vec<isize> = line
                .split('\t')
                .map(|value| value.parse().unwrap())
                .collect();
            assert_eq!(values.len(), 7);
            let actual = move_marker(
                values[0] as usize..values[1] as usize,
                values[2] as usize..values[3] as usize,
                values[4] as usize,
            );
            let expected = (values[5] >= 0).then(|| values[5] as usize..values[6] as usize);
            assert_eq!(actual, expected, "Original Rebased case: {line}");
            count += 1;
        }
        assert_eq!(count, 2352);
    }

    #[test]
    fn fragment_batch_edits_share_source_history_and_keep_outside_text() {
        let mut document = Document::new("prefix|α one\nβ two|suffix".into(), 1024).unwrap();
        let original = document.text().to_owned();
        let start = document.text().find('α').unwrap();
        let end = document.text().find("|suffix").unwrap();
        let mut fragment = Fragment::new(&document, start..end).unwrap();
        let before = Selection::new(0..2, 2);
        let second = fragment.text(&document).unwrap().find('β').unwrap();
        let change = fragment
            .replace_batch(
                &mut document,
                vec![
                    Modification {
                        range: 0..2,
                        text: "γγ".into(),
                    },
                    Modification {
                        range: second..second + 2,
                        text: "δ".into(),
                    },
                ],
                &before,
            )
            .unwrap()
            .unwrap();
        assert_eq!(fragment.text(&document).unwrap(), "γγ one\nδ two");
        assert_eq!(document.text(), "prefix|γγ one\nδ two|suffix");
        assert!(
            fragment
                .local_selection(&document, &change.selection)
                .is_ok()
        );
        let change = document.undo().unwrap().unwrap();
        assert!(fragment.follow(&change, &document));
        assert_eq!(document.text(), original);
        assert_eq!(
            fragment
                .local_selection(&document, &change.selection)
                .unwrap(),
            before
        );
        let revision = document.revision();
        assert!(
            fragment
                .replace_batch(
                    &mut document,
                    vec![
                        Modification {
                            range: 0..2,
                            text: "ok".into()
                        },
                        Modification {
                            range: 0..1,
                            text: "bad".into()
                        }
                    ],
                    &before
                )
                .is_err()
        );
        assert_eq!(document.revision(), revision);
        assert_eq!(document.text(), original);
        let change = document.redo().unwrap().unwrap();
        assert!(fragment.follow(&change, &document));
        assert_eq!(document.text(), "prefix|γγ one\nδ two|suffix");
    }

    #[test]
    fn unicode_fragment_uses_shared_text_and_original_line_numbers() {
        let document = Document::new("head α\nβeta\nγamma\ntail".into(), 1024).unwrap();
        let start = document.text().find("eta").unwrap();
        let end = document.text().find("amma").unwrap() + 2;
        let fragment = Fragment::new(&document, start..end).unwrap();
        assert_eq!(fragment.text(&document).unwrap(), "eta\nγam");
        assert_eq!(fragment.first_line(&document).unwrap(), 1);
        assert_eq!(fragment.line_count(&document).unwrap(), 2);
        assert_eq!(fragment.line_range(&document, 0).unwrap(), 0..3);
        assert_eq!(fragment.line_range(&document, 1).unwrap(), 4..8);
        let snapshot = fragment.snapshot(&document).unwrap();
        assert!(Arc::ptr_eq(&snapshot.text, &document.snapshot()));
        assert_eq!(snapshot.as_str(), "eta\nγam");
        assert!(Fragment::new(&document, start + 4..start + 5).is_err());
    }

    #[test]
    fn greedy_edges_and_source_undo_redo_keep_one_history() {
        let mut document = Document::new("before|αβ|after".into(), 1024).unwrap();
        let mut fragment = Fragment::new(&document, 7..11).unwrap();
        let before = Selection::new(0..2, 0);
        let change = fragment
            .replace(&mut document, 0..0, "Ж".into(), &before)
            .unwrap();
        assert_eq!(fragment.text(&document).unwrap(), "Жαβ");
        assert_eq!(
            fragment
                .local_selection(&document, &change.selection)
                .unwrap(),
            Selection::caret(2)
        );
        let change = document.undo().unwrap().unwrap();
        assert!(fragment.follow(&change, &document));
        assert_eq!(fragment.text(&document).unwrap(), "αβ");
        assert_eq!(
            fragment
                .local_selection(&document, &change.selection)
                .unwrap(),
            before
        );
        let change = document.redo().unwrap().unwrap();
        assert!(fragment.follow(&change, &document));
        let len = fragment.text(&document).unwrap().len();
        fragment
            .replace(&mut document, len..len, "!".into(), &Selection::caret(len))
            .unwrap();
        assert_eq!(fragment.text(&document).unwrap(), "Жαβ!");
        assert_eq!(document.text(), "before|Жαβ!|after");
    }

    #[test]
    fn grouped_changes_do_not_destroy_a_fragment_in_the_unchanged_gap() {
        let mut document = Document::new("α left\nKEEP β\nright γ".into(), 1024).unwrap();
        let start = document.text().find("KEEP").unwrap();
        let mut fragment = Fragment::new(&document, start..start + "KEEP β".len()).unwrap();
        let end = document.text().len();
        let change = document
            .replace_batch(
                vec![
                    Modification {
                        range: 0..2,
                        text: "head".into(),
                    },
                    Modification {
                        range: end - 2..end,
                        text: "tail".into(),
                    },
                ],
                Selection::caret(0),
            )
            .unwrap()
            .unwrap();
        assert!(fragment.follow(&change, &document));
        assert_eq!(fragment.text(&document).unwrap(), "KEEP β");
        assert_eq!(fragment.range(&document).unwrap().start, start + 2);
        let change = document.undo().unwrap().unwrap();
        assert!(fragment.follow(&change, &document));
        assert_eq!(fragment.range(&document).unwrap().start, start);
        let change = document.redo().unwrap().unwrap();
        assert!(fragment.follow(&change, &document));
        assert_eq!(fragment.text(&document).unwrap(), "KEEP β");
    }

    #[test]
    fn partial_external_replacement_trims_marker_and_full_coverage_invalidates_it() {
        let mut document = Document::new("0123456789".into(), 1024).unwrap();
        let mut fragment = Fragment::new(&document, 3..7).unwrap();
        let change = document
            .replace(1..5, "X".into(), Selection::caret(0))
            .unwrap();
        assert!(fragment.follow(&change, &document));
        assert_eq!(fragment.text(&document).unwrap(), "56");
        let change = document
            .replace(0..document.text().len(), "new".into(), Selection::caret(0))
            .unwrap();
        assert!(!fragment.follow(&change, &document));
        assert!(fragment.text(&document).is_err());
        let change = document.undo().unwrap().unwrap();
        assert!(!fragment.follow(&change, &document));
    }

    #[test]
    fn empty_fragment_can_accept_text_and_rejected_edits_preserve_budget_and_undo() {
        let budget = Budget::new(8);
        let mut document = Document::new("abcdef".into(), 32).unwrap();
        document.attach_budget(budget.reserve(6).unwrap()).unwrap();
        let mut fragment = Fragment::new(&document, 2..4).unwrap();
        fragment
            .replace(&mut document, 0..2, String::new(), &Selection::caret(0))
            .unwrap();
        assert_eq!(fragment.text(&document).unwrap(), "");
        assert_eq!(fragment.line_count(&document).unwrap(), 1);
        fragment
            .replace(&mut document, 0..0, "β".into(), &Selection::caret(0))
            .unwrap();
        let revision = document.revision();
        let history = document.history_bytes();
        assert_eq!(
            fragment
                .replace(&mut document, 0..0, "123".into(), &Selection::caret(0))
                .unwrap_err(),
            Error::Limit
        );
        assert_eq!(
            fragment
                .replace(&mut document, 1..1, "x".into(), &Selection::caret(0))
                .unwrap_err(),
            Error::InvalidRange
        );
        assert_eq!(document.revision(), revision);
        assert_eq!(document.history_bytes(), history);
        assert_eq!(fragment.text(&document).unwrap(), "β");
        let change = document.undo().unwrap().unwrap();
        assert!(fragment.follow(&change, &document));
        assert_eq!(fragment.text(&document).unwrap(), "");
    }

    #[test]
    fn stale_fragment_cannot_read_or_edit_a_new_revision() {
        let mut document = Document::new("one\ntwo\n".into(), 1024).unwrap();
        let mut fragment = Fragment::new(&document, 4..8).unwrap();
        assert_eq!(fragment.line_count(&document).unwrap(), 2);
        assert_eq!(fragment.line_range(&document, 1).unwrap(), 4..4);
        let snapshot = fragment.snapshot(&document).unwrap();
        let change = document
            .replace(0..0, "new\n".into(), Selection::caret(0))
            .unwrap();
        assert!(fragment.text(&document).is_err());
        assert!(
            fragment
                .replace(&mut document, 0..0, "bad".into(), &Selection::caret(0))
                .is_err()
        );
        assert!(fragment.follow(&change, &document));
        assert_eq!(fragment.first_line(&document).unwrap(), 2);
        assert_eq!(snapshot.as_str(), "two\n");
    }
}
