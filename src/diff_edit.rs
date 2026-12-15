use crate::editor_document::Document;
use std::ops::Range;

pub struct Modification {
    pub range: Range<usize>,
    pub text: String,
}

pub trait Text {
    fn text(&self) -> &str;
    fn line_count(&self) -> usize;
    fn line_start(&self, row: usize) -> Option<usize>;
}
impl Text for Document {
    fn text(&self) -> &str {
        self.text()
    }
    fn line_count(&self) -> usize {
        self.line_starts().len()
    }
    fn line_start(&self, row: usize) -> Option<usize> {
        self.line_starts().get(row).map(|n| *n as usize)
    }
}

fn line_range(document: &impl Text, lines: Range<usize>) -> Option<Range<usize>> {
    if lines.start > lines.end || lines.end > document.line_count() {
        return None;
    }
    let start = document
        .line_start(lines.start)
        .unwrap_or(document.text().len());
    let end = if lines.is_empty() {
        start
    } else {
        document
            .line_start(lines.end)
            .map_or(document.text().len(), |n| n - 1)
    };
    Some(start..end)
}

/// Use line separators as in DiffUtil.applyModification, including the final empty line.
pub fn modification(
    target: &impl Text,
    target_lines: Range<usize>,
    source: &impl Text,
    source_lines: Range<usize>,
) -> Option<Modification> {
    let mut range = line_range(target, target_lines.clone())?;
    let source_range = line_range(source, source_lines.clone())?;
    if target_lines.is_empty() && source_lines.is_empty() {
        return None;
    }
    let mut text = source.text()[source_range].to_owned();
    if target_lines.is_empty() {
        if target_lines.start == target.line_count() {
            text.insert(0, '\n');
        } else {
            text.push('\n');
        }
    } else if source_lines.is_empty() {
        if range.start > 0 {
            range.start -= 1;
        } else if range.end < target.text().len() {
            range.end += 1;
        }
    }
    Some(Modification { range, text })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor_document::Selection;

    fn apply(target: &str, lines: Range<usize>, source: &str, other: Range<usize>) -> String {
        let mut target = Document::new(target.into(), 1024).unwrap();
        let source = Document::new(source.into(), 1024).unwrap();
        let edit = modification(&target, lines, &source, other).unwrap();
        target
            .replace(edit.range, edit.text, Selection::caret(0))
            .unwrap();
        target.text().to_owned()
    }
    #[test]
    fn insertion_and_append_preserve_line_separators() {
        assert_eq!(apply("a\nb", 1..1, "x\ny", 0..2), "a\nx\ny\nb");
        assert_eq!(apply("a\nb", 2..2, "x", 0..1), "a\nb\nx");
        assert_eq!(apply("a\n", 1..1, "x", 0..1), "a\nx\n");
        assert_eq!(apply("a\n", 2..2, "", 0..1), "a\n\n");
    }
    #[test]
    fn deletion_handles_first_middle_final_and_all_lines() {
        assert_eq!(apply("a\nb\nc", 0..1, "", 0..0), "b\nc");
        assert_eq!(apply("a\nb\nc", 1..2, "", 0..0), "a\nc");
        assert_eq!(apply("a\nb\nc", 2..3, "", 0..0), "a\nb");
        assert_eq!(apply("a\nb\n", 2..3, "", 0..0), "a\nb");
        assert_eq!(apply("a\nb\n", 0..3, "", 0..0), "");
    }
    #[test]
    fn replacement_retains_unicode_and_final_newline_state() {
        assert_eq!(apply("α\nβ\n", 1..2, "γ\nδ", 0..2), "α\nγ\nδ\n");
        assert_eq!(apply("a", 0..1, "b\n", 0..2), "b\n");
        assert_eq!(apply("a\n", 0..2, "b", 0..1), "b");
        assert_eq!(apply("", 0..1, "β", 0..1), "β");
        let doc = Document::new("a".into(), 1024).unwrap();
        assert!(modification(&doc, 0..0, &doc, 0..0).is_none());
        assert!(modification(&doc, 1..2, &doc, 0..1).is_none());
    }

    #[test]
    fn git_patch_boundaries_include_unequal_final_empty_lines() {
        use crate::{diff::Document as Diff, diff_scroll::Map};
        for (disk, memory, patch) in [
            (
                "a",
                "a\n",
                "@@ -1 +1 @@\n-a\n\\ No newline at end of file\n+a\n",
            ),
            (
                "a\n",
                "a",
                "@@ -1 +1 @@\n-a\n+a\n\\ No newline at end of file\n",
            ),
            ("a", "", "@@ -1 +0,0 @@\n-a\n\\ No newline at end of file\n"),
            ("", "a", "@@ -0,0 +1 @@\n+a\n\\ No newline at end of file\n"),
        ] {
            let source = Document::new(disk.into(), 1024).unwrap();
            let target = Document::new(memory.into(), 1024).unwrap();
            let diff = Diff::parse(patch.into(), false);
            let map = Map::new(
                &diff,
                [source.line_starts().len(), target.line_starts().len()],
            );
            let block = map.blocks().next().unwrap();
            assert_eq!(apply(memory, block.lines(1), disk, block.lines(0)), disk);
        }
    }
}
