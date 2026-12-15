use std::{num::NonZeroUsize, ops::Range, sync::Arc};

const MAX_PREVIEW_ROWS: usize = 100_000;
pub const CHANGED_LINE_COLOR: u32 = 0x25323e;
pub const INLINE_DELETE_COLOR: u32 = 0x573539;
pub const INLINE_INSERT_COLOR: u32 = 0x294436;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OneSided {
    Added,
    Removed,
}

impl OneSided {
    pub fn message(self) -> &'static str {
        match self {
            Self::Added => "Content added",
            Self::Removed => "Content removed",
        }
    }
}

pub fn compare_blocks(before: &str, after: &str) -> Option<Vec<crate::diff_scroll::Block>> {
    let [left, right] = [before, after].map(|text| {
        text.split('\n')
            .take(MAX_PREVIEW_ROWS + 1)
            .collect::<Vec<_>>()
    });
    if left.len() > MAX_PREVIEW_ROWS || right.len() > MAX_PREVIEW_ROWS {
        return None;
    }
    crate::editor_line_diff::change_blocks([&left, &right])
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
    Context,
    Added,
    Removed,
    Changed,
}

#[derive(Clone, Debug)]
pub struct SourceLine {
    number: NonZeroUsize,
    text: Range<u32>,
}

impl SourceLine {
    fn new(number: usize, text: Range<usize>) -> Option<Self> {
        Some(Self {
            number: NonZeroUsize::new(number)?,
            text: u32::try_from(text.start).ok()?..u32::try_from(text.end).ok()?,
        })
    }

    pub fn number(&self) -> usize {
        self.number.get()
    }
}

#[derive(Clone, Debug)]
pub struct DiffRow {
    pub before: Option<SourceLine>,
    pub after: Option<SourceLine>,
    pub kind: RowKind,
}

#[derive(Default)]
struct Rows {
    changed: Vec<DiffRow>,
    context: Vec<Range<u32>>,
    runs: Vec<ContextRun>,
}

struct ContextRun {
    row: u32,
    start: u32,
    len: u32,
    numbers: [usize; 2],
}

impl Rows {
    fn len(&self) -> usize {
        self.changed.len() + self.context.len()
    }

    fn push_context(&mut self, numbers: [usize; 2], text: Range<u32>) {
        let row = self.len() as u32;
        if let Some(run) = self.runs.last_mut()
            && run.row + run.len == row
            && run
                .numbers
                .map(|number| number.checked_add(run.len as usize))
                == numbers.map(Some)
        {
            run.len += 1;
        } else {
            self.runs.push(ContextRun {
                row,
                start: self.context.len() as u32,
                len: 1,
                numbers,
            });
        }
        self.context.push(text);
    }

    fn at(&self, index: usize) -> DiffRow {
        let run = self.runs.partition_point(|run| run.row as usize <= index);
        self.at_with_run(index, run)
    }

    fn at_with_run(&self, index: usize, next: usize) -> DiffRow {
        if let Some(run) = next.checked_sub(1).map(|run| &self.runs[run]) {
            let offset = index - run.row as usize;
            let (start, len) = (run.start as usize, run.len as usize);
            if offset < len {
                let text = self.context[start + offset].clone();
                let [before, after] = run.numbers.map(|number| {
                    NonZeroUsize::new(number + offset).map(|number| SourceLine {
                        number,
                        text: text.clone(),
                    })
                });
                return DiffRow {
                    before,
                    after,
                    kind: RowKind::Context,
                };
            }
            return self.changed[index - start - len].clone();
        }
        self.changed[index].clone()
    }

    fn compact(&mut self) {
        self.changed.shrink_to_fit();
        self.context.shrink_to_fit();
        self.runs.shrink_to_fit();
    }

    fn allocated_bytes(&self) -> usize {
        self.changed.capacity() * size_of::<DiffRow>()
            + self.context.capacity() * size_of::<Range<u32>>()
            + self.runs.capacity() * size_of::<ContextRun>()
    }
}

#[derive(Default)]
pub struct Document {
    pub patch: String,
    before: Option<Arc<String>>,
    rows: Rows,
    pub changes: Vec<usize>,
    pub truncated: bool,
    pub binary: bool,
    pub one_sided: Option<OneSided>,
    pub images: Option<Box<crate::image_diff::Images>>,
}

impl Document {
    pub(crate) fn compare(
        before: Arc<String>,
        after: &str,
    ) -> Option<(Self, Vec<crate::diff_scroll::Block>)> {
        let lines = [before.as_str(), after].map(|text| {
            text.split('\n')
                .take(MAX_PREVIEW_ROWS + 1)
                .collect::<Vec<_>>()
        });
        if lines.iter().any(|lines| lines.len() > MAX_PREVIEW_ROWS) {
            return None;
        }
        let blocks = crate::editor_line_diff::change_blocks([&lines[0], &lines[1]])?;
        let mut document = Self::default();
        let offset = [0, before.len()];
        let text_start = [before.as_ptr() as usize, after.as_ptr() as usize];
        let line = |side: usize, index: usize| {
            let text = lines[side][index];
            let start = offset[side] + (text.as_ptr() as usize - text_start[side]);
            SourceLine::new(index + 1, start..start + text.len())
        };
        let mut cursor = [0; 2];
        let end = [lines[0].len(), lines[1].len()];
        for block in blocks
            .iter()
            .chain([&crate::diff_scroll::Block { start: end, end }])
        {
            while cursor[0] < block.start[0] {
                let text = line(0, cursor[0])?.text;
                document
                    .rows
                    .push_context(cursor.map(|index| index + 1), text);
                cursor = cursor.map(|index| index + 1);
            }
            if block.start == block.end {
                break;
            }
            document.changes.push(document.row_count());
            let width = (block.end[0] - block.start[0]).max(block.end[1] - block.start[1]);
            for row in 0..width {
                let left = block.start[0] + row;
                let right = block.start[1] + row;
                document.rows.changed.push(DiffRow {
                    before: if left < block.end[0] {
                        Some(line(0, left)?)
                    } else {
                        None
                    },
                    after: if right < block.end[1] {
                        Some(line(1, right)?)
                    } else {
                        None
                    },
                    kind: block.kind(),
                });
            }
            if document.row_count() > MAX_PREVIEW_ROWS {
                return None;
            }
            cursor = block.end;
        }
        document.before = Some(before);
        document.patch = after.to_owned();
        document.rows.compact();
        document.changes.shrink_to_fit();
        Some((document, blocks))
    }

    pub fn parse(patch: String, truncated: bool) -> Self {
        if patch.len() > u32::MAX as usize {
            return Self {
                truncated: true,
                ..Self::default()
            };
        }
        let mut rows = Rows::default();
        let mut changes = Vec::new();
        let mut before = 0;
        let mut after = 0;
        let mut offset = 0;
        let mut in_hunk = false;
        let mut removed = Vec::new();
        let mut added = Vec::new();
        let mut binary = false;
        let mut one_sided = None;
        let mut file_count = 0;
        let flush = |rows: &mut Rows,
                     changes: &mut Vec<usize>,
                     removed: &mut Vec<SourceLine>,
                     added: &mut Vec<SourceLine>| {
            if removed.is_empty() && added.is_empty() {
                return;
            }
            changes.push(rows.len());
            let mut left = removed.drain(..);
            let mut right = added.drain(..);
            loop {
                let before = left.next();
                let after = right.next();
                if before.is_none() && after.is_none() {
                    break;
                }
                let kind = if before.is_none() {
                    RowKind::Added
                } else if after.is_none() {
                    RowKind::Removed
                } else {
                    RowKind::Changed
                };
                rows.changed.push(DiffRow {
                    before,
                    after,
                    kind,
                });
            }
        };
        for raw in patch.split_inclusive('\n') {
            let line = raw.trim_end_matches(['\n', '\r']);
            if line.starts_with("diff --git ") {
                file_count += 1;
                in_hunk = false;
            } else if !in_hunk && file_count == 1 {
                if line.starts_with("new file mode ") {
                    one_sided = Some(OneSided::Added);
                } else if line.starts_with("deleted file mode ") {
                    one_sided = Some(OneSided::Removed);
                }
            }
            if line.starts_with("@@ ") {
                flush(&mut rows, &mut changes, &mut removed, &mut added);
                let mut parts = line.split_whitespace();
                parts.next();
                before = parts
                    .next()
                    .and_then(|p| p.strip_prefix('-'))
                    .and_then(|p| p.split(',').next())
                    .and_then(|p| p.parse().ok())
                    .unwrap_or(0);
                after = parts
                    .next()
                    .and_then(|p| p.strip_prefix('+'))
                    .and_then(|p| p.split(',').next())
                    .and_then(|p| p.parse().ok())
                    .unwrap_or(0);
                in_hunk = true;
            } else if in_hunk && !line.starts_with("\\ No newline") {
                let span = offset + 1..offset + line.len();
                match line.as_bytes().first() {
                    Some(b' ') => {
                        flush(&mut rows, &mut changes, &mut removed, &mut added);
                        rows.push_context([before, after], span.start as u32..span.end as u32);
                        before = before.saturating_add(1);
                        after = after.saturating_add(1);
                    }
                    Some(b'-') => {
                        removed.extend(SourceLine::new(before, span));
                        before = before.saturating_add(1);
                    }
                    Some(b'+') => {
                        added.extend(SourceLine::new(after, span));
                        after = after.saturating_add(1);
                    }
                    _ => {}
                }
            } else if line.starts_with("Binary files") || line.starts_with("GIT binary patch") {
                binary = true;
            }
            offset += raw.len();
            if rows.len() + added.len() + removed.len() >= MAX_PREVIEW_ROWS {
                break;
            }
        }
        let capped = rows.len() + added.len() + removed.len() >= MAX_PREVIEW_ROWS;
        flush(&mut rows, &mut changes, &mut removed, &mut added);
        rows.compact();
        changes.shrink_to_fit();
        Self {
            patch,
            before: None,
            rows,
            changes,
            truncated: truncated || capped,
            binary,
            one_sided: if file_count == 1 { one_sided } else { None },
            images: None,
        }
    }

    pub fn line(&self, line: &SourceLine) -> &str {
        let start = line.text.start as usize;
        let end = line.text.end as usize;
        if let Some(before) = &self.before {
            let boundary = before.len();
            if start < boundary {
                return &before[start..end];
            }
            return &self.patch[start - boundary..end - boundary];
        }
        &self.patch[start..end]
    }

    pub fn row_count(&self) -> usize {
        self.rows.len()
    }

    pub fn row(&self, index: usize) -> DiffRow {
        self.rows.at(index)
    }

    pub fn rows(&self) -> impl Iterator<Item = DiffRow> + '_ {
        let mut next = 0;
        (0..self.rows.len()).map(move |index| {
            if self
                .rows
                .runs
                .get(next)
                .is_some_and(|run| run.row as usize == index)
            {
                next += 1;
            }
            self.rows.at_with_run(index, next)
        })
    }

    pub fn content_bytes(&self) -> usize {
        self.patch.capacity()
            + self.before.as_ref().map_or(0, |text| text.capacity())
            + self.rows.allocated_bytes()
            + self.changes.capacity() * size_of::<usize>()
    }

    pub(crate) fn before(&self) -> Option<&Arc<String>> {
        self.before.as_ref()
    }
}

/// Rebased compares words first and matches punctuation and whitespace between them.
pub fn word_changes(before: &str, after: &str) -> [Vec<Range<usize>>; 2] {
    if before == after {
        return [Vec::new(), Vec::new()];
    }
    if before.len() + after.len() > 8192 {
        return inline_changes(before, after);
    }
    let words = [word_ranges(before), word_ranges(after)];
    let Some(matches) = crate::editor_line_diff::matching(
        words[0]
            .iter()
            .map(|range| &before[range.clone()])
            .enumerate(),
        words[1]
            .iter()
            .map(|range| &after[range.clone()])
            .enumerate(),
    ) else {
        return inline_changes(before, after);
    };
    let text = [before, after];
    let mut changes = [Vec::new(), Vec::new()];
    let mut cursor = [0; 2];
    for (left, right) in matches
        .into_iter()
        .chain([(words[0].len(), words[1].len())])
    {
        let next = [left, right];
        let ranges = [0, 1].map(|side| {
            words[side]
                .get(next[side])
                .cloned()
                .unwrap_or(text[side].len()..text[side].len())
        });
        let gaps = [0, 1].map(|side| cursor[side]..ranges[side].start);
        let delimiters = [0, 1].map(|side| &text[side][gaps[side].clone()]);
        if delimiters.iter().any(|gap| gap.chars().any(is_word)) {
            // Keep unmatched words intact. Peel matching delimiters off the outside.
            let prefix = delimiters[0]
                .chars()
                .zip(delimiters[1].chars())
                .take_while(|(a, b)| a == b && !is_word(*a))
                .map(|(ch, _)| ch.len_utf8())
                .sum::<usize>();
            let suffix = delimiters[0][prefix..]
                .chars()
                .rev()
                .zip(delimiters[1][prefix..].chars().rev())
                .take_while(|(a, b)| a == b && !is_word(*a))
                .map(|(ch, _)| ch.len_utf8())
                .sum::<usize>();
            for side in 0..2 {
                let range = gaps[side].start + prefix..gaps[side].end - suffix;
                if !range.is_empty() {
                    changes[side].push(range);
                }
            }
        } else {
            let [left, right] = inline_changes(delimiters[0], delimiters[1]);
            for (side, spans) in [left, right].into_iter().enumerate() {
                changes[side].extend(
                    spans
                        .into_iter()
                        .map(|range| cursor[side] + range.start..cursor[side] + range.end),
                );
            }
        }
        cursor = ranges.map(|range| range.end);
    }
    changes
}

fn is_word(ch: char) -> bool {
    !matches!(ch, ' ' | '\r' | '\n' | '\t') && (!ch.is_ascii_punctuation() || ch == '_')
}

fn word_ranges(text: &str) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let mut start = None;
    for (index, ch) in text.char_indices() {
        let continuous = !ch.is_ascii()
            && !ch.is_numeric()
            && (!ch.is_alphabetic()
                || ch.len_utf16() > 1
                || matches!(u32::from(ch),
                    0x0e00..=0x0e7f | 0x3040..=0x30ff | 0x3400..=0x9fff
                        | 0xa980..=0xa9df | 0xf900..=0xfaff));
        if continuous {
            if let Some(start) = start.take() {
                ranges.push(start..index);
            }
            ranges.push(index..index + ch.len_utf8());
            continue;
        }
        if is_word(ch) {
            start.get_or_insert(index);
        } else if let Some(start) = start.take() {
            ranges.push(start..index);
        }
    }
    if let Some(start) = start {
        ranges.push(start..text.len());
    }
    ranges
}

/// Return changed UTF-8 byte ranges on each side of one aligned line.
pub fn inline_changes(before: &str, after: &str) -> [Vec<Range<usize>>; 2] {
    let prefix = before
        .chars()
        .zip(after.chars())
        .take_while(|(left, right)| left == right)
        .map(|(ch, _)| ch.len_utf8())
        .sum::<usize>();
    let before = &before[prefix..];
    let after = &after[prefix..];
    let suffix = before
        .chars()
        .rev()
        .zip(after.chars().rev())
        .take_while(|(left, right)| left == right)
        .map(|(ch, _)| ch.len_utf8())
        .sum::<usize>();
    let before = &before[..before.len() - suffix];
    let after = &after[..after.len() - suffix];
    if before.is_empty() || after.is_empty() || before.len().saturating_mul(after.len()) > 16_384 {
        return [before, after].map(|text| {
            if text.is_empty() {
                Vec::new()
            } else {
                std::iter::once(prefix..prefix + text.len()).collect()
            }
        });
    }

    let left: Vec<_> = before.char_indices().collect();
    let right: Vec<_> = after.char_indices().collect();
    let stride = right.len() + 1;
    let mut scores = vec![0u16; (left.len() + 1) * stride];
    for (i, &(_, a)) in left.iter().enumerate().rev() {
        for (j, &(_, b)) in right.iter().enumerate().rev() {
            let index = i * stride + j;
            scores[index] = if a == b {
                scores[index + stride + 1] + 1
            } else {
                scores[index + stride].max(scores[index + 1])
            };
        }
    }
    let mut spans = [Vec::new(), Vec::new()];
    let (mut i, mut j) = (0, 0);
    while i < left.len() || j < right.len() {
        if i < left.len() && j < right.len() && left[i].1 == right[j].1 {
            i += 1;
            j += 1;
        } else {
            let (offset, ch, side) = if i < left.len()
                && (j == right.len() || scores[(i + 1) * stride + j] >= scores[i * stride + j + 1])
            {
                let (offset, ch) = left[i];
                i += 1;
                (offset, ch, 0)
            } else {
                let (offset, ch) = right[j];
                j += 1;
                (offset, ch, 1)
            };
            let start = prefix + offset;
            let end = start + ch.len_utf8();
            match spans[side].last_mut() {
                Some(Range { end: previous, .. }) if *previous == start => *previous = end,
                _ => spans[side].push(start..end),
            }
        }
    }
    spans
}

#[cfg(test)]
mod tests {
    #[test]
    fn inline_changes_preserve_added_whitespace_and_utf8_boundaries() {
        let before = "  characterSequence:";
        let [left, right] = super::inline_changes(before, "  characterSequence: ");
        assert!(left.is_empty());
        assert_eq!(right, vec![before.len()..before.len() + 1]);

        let before = "код: α середина β";
        let after = "код: γ середина β!";
        let [left, right] = super::inline_changes(before, after);
        assert_eq!(
            left.into_iter()
                .map(|span| &before[span])
                .collect::<Vec<_>>(),
            ["α"]
        );
        assert_eq!(
            right
                .into_iter()
                .map(|span| &after[span])
                .collect::<Vec<_>>(),
            ["γ", "!"]
        );
    }
    use super::*;
    #[test]
    fn large_diff_keeps_compact_rows_and_exact_utf8_ranges() {
        let mut patch = String::from("@@ -1,80000 +1,80000 @@\n");
        patch.push_str(&" рядок αβ\n".repeat(79_999));
        patch.push_str("-before\n+after\n");
        let document = Document::parse(patch, false);
        assert!(!document.truncated);
        assert_eq!(document.row_count(), 80_000);
        assert_eq!(document.rows.runs.len(), 1);
        assert!(document.rows.allocated_bytes() < 641_000);
        let first = document.row(0).before.unwrap();
        assert_eq!(document.line(&first), "рядок αβ");
        let last = document.row(79_999);
        assert_eq!(last.before.as_ref().unwrap().number(), 80_000);
        assert_eq!(document.line(last.after.as_ref().unwrap()), "after");
    }

    #[test]
    fn aligns_replacements_insertions_and_line_numbers_without_copying_text() {
        let document = Document::parse(
            "--- a/a.rs\n+++ b/a.rs\n@@ -1,3 +1,4 @@\n first\n-old\n+зміни\n+extra\n last\n".into(),
            false,
        );
        assert_eq!(document.row_count(), 4);
        assert_eq!(document.row(1).kind, RowKind::Changed);
        assert_eq!(
            document.line(document.row(1).before.as_ref().unwrap()),
            "old"
        );
        assert_eq!(
            document.line(document.row(1).after.as_ref().unwrap()),
            "зміни"
        );
        assert_eq!(document.row(2).kind, RowKind::Added);
        assert!(document.row(2).before.is_none());
        assert_eq!(document.row(3).before.as_ref().unwrap().number(), 3);
        assert_eq!(document.row(3).after.as_ref().unwrap().number(), 4);
        assert_eq!(document.changes, vec![1]);
    }

    #[test]
    fn context_index_preserves_line_number_gaps_between_hunks() {
        let document = Document::parse(
            "@@ -3,2 +5,3 @@\n a\n-b\n+c\n+d\n@@ -11 +16 @@\n e\n@@ -20 +30 @@\n f\n-g\n".into(),
            false,
        );
        let numbers =
            |row: DiffRow| [row.before, row.after].map(|line| line.map(|line| line.number()));
        let expected = [
            [Some(3), Some(5)],
            [Some(4), Some(6)],
            [None, Some(7)],
            [Some(11), Some(16)],
            [Some(20), Some(30)],
            [Some(21), None],
        ];
        assert_eq!(document.rows().map(numbers).collect::<Vec<_>>(), expected);
        for (index, expected) in expected.into_iter().enumerate() {
            assert_eq!(numbers(document.row(index)), expected);
        }
    }

    #[test]
    fn word_highlights_keep_asset_property_names_whole_and_preserve_added_spaces() {
        let before = "  m_IndirectSpecularColor: 0";
        let after = "  m_UseRadianceAmbientProbe: 0";
        let [left, right] = word_changes(before, after);
        assert_eq!(
            left.iter()
                .map(|range| &before[range.clone()])
                .collect::<Vec<_>>(),
            ["m_IndirectSpecularColor"]
        );
        assert_eq!(
            right
                .iter()
                .map(|range| &after[range.clone()])
                .collect::<Vec<_>>(),
            ["m_UseRadianceAmbientProbe"]
        );
        let [left, right] = word_changes("key:", "key: ");
        assert!(left.is_empty());
        assert_eq!(right.len(), 1);
        assert_eq!(right[0], 4..5);
    }

    #[test]
    fn matching_uses_important_lines_and_keeps_the_alignment_after_a_removal() {
        let before = "item:\n  serializedVersion: 11\n  m_GIWorkflowMode: 0\n  shared: 1\n  remove: 8\n  tail: 5\n";
        let after =
            "item:\n  serializedVersion: 13\n  m_BakeOnSceneLoad: 1\n  shared: 1\n  tail: 5\n";
        let (doc, blocks) = Document::compare(Arc::new(before.to_owned()), after).unwrap();
        assert_eq!(blocks[0].lines(0), 1..3);
        assert_eq!(blocks[0].lines(1), 1..3);
        assert_eq!(blocks[1].lines(0), 4..5);
        assert_eq!(blocks[1].lines(1), 4..4);
        assert_eq!(doc.row(4).kind, RowKind::Removed);
        assert_eq!(doc.row(5).after.as_ref().unwrap().number(), 5);
    }
    #[test]
    fn handles_empty_files_and_binary_patches() {
        assert!(Document::parse(String::new(), false).row_count() == 0);
        assert!(
            Document::parse(
                "Binary files a/icon.png and b/icon.png differ\n".into(),
                false
            )
            .binary
        );
    }
    #[test]
    fn preserves_headers_as_file_content_and_missing_final_newlines() {
        let document = Document::parse(
            "@@ -1 +1 @@\n---- old header\n++++ new header\n\\ No newline at end of file\n".into(),
            true,
        );
        assert_eq!(
            document.line(document.row(0).before.as_ref().unwrap()),
            "--- old header"
        );
        assert_eq!(
            document.line(document.row(0).after.as_ref().unwrap()),
            "+++ new header"
        );
        assert!(document.truncated);
    }
}
